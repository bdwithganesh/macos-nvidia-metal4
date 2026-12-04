//! Handle/lifetime rules for CALayer, CAMetalLayer, IOSurface and NSWindow.

use nvk_macos_glue::handles::{
    HandleError, IosurfaceId, LayerKind, LayerRegistry, LayerToken, SurfaceBinding,
    SurfacePlatform, WindowModel,
};
use nvk_macos_glue::layer::{
    LayerContents, LayerSwapchain, LayerSwapchainCreate, LayerSwapchainCreate as Create,
};
use nvk_macos_glue::vk::{Extent2D, Format, PresentMode};
use nvk_macos_glue::wsi::{FenceWait, PresentError};

#[test]
fn malformed_layer_handles_are_rejected() {
    assert_eq!(LayerToken::from_raw(0), Err(HandleError::NullLayer));
    for misaligned in [1usize, 2, 3, 4, 6, 12] {
        assert_eq!(
            LayerToken::from_raw(misaligned),
            Err(HandleError::MisalignedLayer),
            "{misaligned}"
        );
    }
    assert!(LayerToken::from_raw(8).is_ok());
    assert!(LayerToken::from_raw(0x1_0000_0000).is_ok());
}

#[test]
fn unknown_and_destroyed_layers_are_distinguishable() {
    let mut registry = LayerRegistry::new();
    let token = registry.register(LayerKind::CametalLayer);

    let forged = LayerToken::from_raw(0xdead_beef_0000_0000).unwrap();
    assert_eq!(registry.kind(forged), Err(HandleError::UnknownLayer));
    assert_eq!(
        registry.create_surface(forged),
        Err(HandleError::LayerDestroyed),
        "a well-formed but unregistered token reads as gone"
    );

    assert_eq!(registry.kind(token), Ok(LayerKind::CametalLayer));
    assert_eq!(registry.destroy(token), Ok(LayerKind::CametalLayer));
    assert_eq!(registry.destroy(token), Err(HandleError::AlreadyDestroyed));
    assert_eq!(
        registry.create_surface(token),
        Err(HandleError::LayerDestroyed)
    );
}

#[test]
fn platform_binding_rejects_mismatches() {
    let mut registry = LayerRegistry::new();
    let token = registry.register(LayerKind::Calayer);

    assert_eq!(
        registry.bind_surface(SurfacePlatform::Display, Some(token)),
        Err(HandleError::PlatformMismatch)
    );
    assert_eq!(
        registry.bind_surface(SurfacePlatform::Metal, None),
        Err(HandleError::NullLayer)
    );
    assert_eq!(
        registry.bind_surface(SurfacePlatform::Display, None),
        Ok(SurfaceBinding::Display)
    );
    match registry
        .bind_surface(SurfacePlatform::Metal, Some(token))
        .unwrap()
    {
        SurfaceBinding::Metal(surface) => {
            assert_eq!(surface.layer(), token);
            assert_eq!(surface.kind(), LayerKind::Calayer);
        }
        SurfaceBinding::Display => panic!("wrong binding"),
    }
}

#[test]
fn window_owns_the_layer_it_lends_out() {
    let mut registry = LayerRegistry::new();
    let mut window = WindowModel::create(&mut registry, true);
    let layer = window.backing_layer().unwrap();
    assert_eq!(
        LayerToken::from_raw(layer.raw()).unwrap(),
        layer,
        "registry tokens are aligned pointers by construction"
    );
    let surface = window.create_surface(&registry).unwrap();
    assert_eq!(surface.layer(), layer);
    assert!(window.is_alive());
    assert!(window.terminates_after_last_window_closed());

    let report = window.close(&mut registry);
    assert!(report.layer_destroyed);
    assert!(report.terminate_app);
    assert!(!window.is_alive());
    assert_eq!(window.backing_layer(), Err(HandleError::NoBackingLayer));
    assert_eq!(
        window.create_surface(&registry),
        Err(HandleError::NoBackingLayer)
    );
    assert_eq!(registry.kind(layer), Err(HandleError::UnknownLayer));
}

#[test]
fn view_without_wants_layer_has_no_backing_layer() {
    let mut registry = LayerRegistry::new();
    let window = WindowModel::create(&mut registry, false);
    assert_eq!(window.backing_layer(), Err(HandleError::NoBackingLayer));
    assert_eq!(
        window.create_surface(&registry),
        Err(HandleError::NoBackingLayer)
    );
}

struct RegistryContents<'a> {
    registry: &'a LayerRegistry,
    extent: Extent2D,
}

impl LayerContents for RegistryContents<'_> {
    fn layer_extent(&self, layer: LayerToken) -> Result<Extent2D, HandleError> {
        self.registry.kind(layer).map(|_| self.extent)
    }

    fn set_contents(
        &mut self,
        layer: LayerToken,
        _surface: IosurfaceId,
    ) -> Result<(), HandleError> {
        self.registry.kind(layer).map(|_| ())
    }
}

#[test]
fn swapchain_created_from_a_live_surface_dies_with_the_layer() {
    let mut registry = LayerRegistry::new();
    let mut window = WindowModel::create(&mut registry, true);
    let surface = window.create_surface(&registry).unwrap();
    let token = surface.layer();

    let mut chain = LayerSwapchain::new(Create {
        surface,
        format: Format::B8g8r8a8Unorm,
        extent: Extent2D::new(640, 360),
        min_image_count: 2,
        present_mode: PresentMode::Fifo,
    })
    .unwrap();
    assert_eq!(chain.layer(), token);

    {
        let mut contents = RegistryContents {
            registry: &registry,
            extent: Extent2D::new(640, 360),
        };
        let image = chain.acquire(0).unwrap();
        chain.queue_present(image, contents.extent).unwrap();
        assert!(
            chain
                .present_step(1_000_000, FenceWait::Signaled, &[], &mut contents)
                .is_ok()
        );
    }

    // Closing the window deallocates the layer; the C code would now hand CA
    // a dead pointer.
    window.close(&mut registry);
    let mut contents = RegistryContents {
        registry: &registry,
        extent: Extent2D::new(640, 360),
    };
    let image = chain.acquire(0).unwrap();
    chain.queue_present(image, contents.extent).unwrap();
    assert_eq!(
        chain.present_step(2_000_000, FenceWait::Signaled, &[], &mut contents),
        Err(PresentError::LayerDestroyed)
    );
}

#[test]
fn swapchain_creation_does_not_validate_the_layer() {
    // Source-faithful: the C swapchain create only copies the pointer.
    let mut registry = LayerRegistry::new();
    let token = registry.register(LayerKind::CametalLayer);
    let surface = registry.create_surface(token).unwrap();
    registry.destroy(token).unwrap();
    let chain = LayerSwapchain::new(LayerSwapchainCreate {
        surface,
        format: Format::B8g8r8a8Unorm,
        extent: Extent2D::new(64, 64),
        min_image_count: 2,
        present_mode: PresentMode::Fifo,
    });
    assert!(chain.is_ok(), "no validation in the create path");
}
