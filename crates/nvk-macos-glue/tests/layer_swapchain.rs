//! Golden transitions of the windowed `VK_EXT_metal_surface` swapchain: drawable
//! size changes, image hand-back, IOSurface rotation and FIFO pacing.

use nvk_macos_glue::handles::{HandleError, IosurfaceId, LayerKind, LayerRegistry, LayerToken};
use nvk_macos_glue::layer::{
    LAYER_FORMATS, LAYER_MAX_IMAGES, LAYER_MIN_IMAGES, LAYER_PRESENT_MODES, LayerContents,
    LayerSwapchain, LayerSwapchainCreate, StepOutcome, layer_capabilities, layer_extent,
    layer_format_supported, layer_pixels, layer_surface_formats,
};
use nvk_macos_glue::vk::{Extent2D, Format, ImageUsage, PresentMode};
use nvk_macos_glue::wsi::{AcquireError, CreateError, FenceWait, PresentError, PresentStatus};

struct MockLayer {
    extent: Extent2D,
    alive: bool,
    sets: Vec<(LayerToken, IosurfaceId)>,
}

impl MockLayer {
    fn new(extent: Extent2D) -> Self {
        Self {
            extent,
            alive: true,
            sets: Vec::new(),
        }
    }
}

impl LayerContents for MockLayer {
    fn layer_extent(&self, _layer: LayerToken) -> Result<Extent2D, HandleError> {
        if self.alive {
            Ok(self.extent)
        } else {
            Err(HandleError::LayerDestroyed)
        }
    }

    fn set_contents(&mut self, layer: LayerToken, surface: IosurfaceId) -> Result<(), HandleError> {
        if !self.alive {
            return Err(HandleError::LayerDestroyed);
        }
        self.sets.push((layer, surface));
        Ok(())
    }
}

fn swapchain(
    min_image_count: u32,
    mode: PresentMode,
    extent: Extent2D,
) -> (LayerRegistry, LayerSwapchain, MockLayer, LayerToken) {
    let mut registry = LayerRegistry::new();
    let token = registry.register(LayerKind::CametalLayer);
    let surface = registry.create_surface(token).unwrap();
    let chain = LayerSwapchain::new(LayerSwapchainCreate {
        surface,
        format: Format::B8g8r8a8Unorm,
        extent,
        min_image_count,
        present_mode: mode,
    })
    .unwrap();
    (registry, chain, MockLayer::new(extent), token)
}

#[test]
fn surface_capabilities_and_formats() {
    assert_eq!(LAYER_MIN_IMAGES, 2);
    assert_eq!(LAYER_MAX_IMAGES, 8);
    assert_eq!(LAYER_FORMATS.len(), 2);
    assert_eq!(
        LAYER_PRESENT_MODES,
        [PresentMode::Fifo, PresentMode::Immediate]
    );
    assert!(layer_format_supported(Format::B8g8r8a8Srgb));
    assert!(!layer_format_supported(Format::R8g8b8a8Unorm));
    assert!(!layer_format_supported(Format::R16g16b16a16Sfloat));

    let ext = Extent2D::new(1280, 720);
    let caps = layer_capabilities(ext, ImageUsage::TRANSFER_DST);
    assert_eq!(caps.min_image_count, 2);
    assert_eq!(caps.max_image_count, 8);
    assert_eq!(caps.current_extent, ext);
    assert_eq!(caps.min_image_extent, ext);
    assert!(caps.supported_usage.contains(ImageUsage::COLOR_ATTACHMENT));
    assert!(caps.supported_usage.contains(ImageUsage::TRANSFER_DST));
    assert_eq!(layer_surface_formats().len(), 2);
}

#[test]
fn drawable_size_math() {
    assert_eq!(layer_pixels(1280.0, 720.0, 2.0), (2560, 1440));
    assert_eq!(layer_extent(0.0, 0.0, 2.0), Extent2D::new(1, 1));
    assert_eq!(layer_extent(-10.0, 5.0, 1.0), Extent2D::new(1, 5));
    assert_eq!(layer_extent(1.0, 1.0, 1.0), Extent2D::new(1, 1));
}

#[test]
fn create_rules() {
    let ext = Extent2D::new(1280, 720);

    // CLAMP(minImageCount, 2, 8), plus one IOSurface.
    let (_, chain, _, _) = swapchain(0, PresentMode::Fifo, ext);
    assert_eq!(chain.image_count(), 2);
    assert_eq!(chain.surface_count(), 3);
    let (_, chain, _, _) = swapchain(3, PresentMode::Fifo, ext);
    assert_eq!(chain.image_count(), 3);
    assert_eq!(chain.surface_count(), 4);
    let (_, chain, _, _) = swapchain(99, PresentMode::Fifo, ext);
    assert_eq!(chain.image_count(), 8);
    assert_eq!(chain.surface_count(), 9);

    let mut registry = LayerRegistry::new();
    let token = registry.register(LayerKind::CametalLayer);
    let surface = registry.create_surface(token).unwrap();
    let base = LayerSwapchainCreate {
        surface,
        format: Format::B8g8r8a8Unorm,
        extent: ext,
        min_image_count: 3,
        present_mode: PresentMode::Fifo,
    };
    assert_eq!(
        LayerSwapchain::new(LayerSwapchainCreate {
            format: Format::R8g8b8a8Unorm,
            ..base
        })
        .unwrap_err(),
        CreateError::FormatNotSupported
    );
    assert_eq!(
        LayerSwapchain::new(LayerSwapchainCreate {
            present_mode: PresentMode::Mailbox,
            ..base
        })
        .unwrap_err(),
        CreateError::PresentModeNotSupported
    );
    assert_eq!(
        LayerSwapchain::new(LayerSwapchainCreate {
            extent: Extent2D::new(0, 720),
            ..base
        })
        .unwrap_err(),
        CreateError::ZeroExtent
    );
    let immediate = LayerSwapchain::new(LayerSwapchainCreate {
        present_mode: PresentMode::Immediate,
        ..base
    })
    .unwrap();
    assert!(!immediate.is_fifo());
    assert_eq!(immediate.present_mode(), PresentMode::Immediate);
}

#[test]
fn acquire_hands_out_every_image_once() {
    let (_, mut chain, _, _) = swapchain(3, PresentMode::Fifo, Extent2D::new(1280, 720));
    assert_eq!(chain.acquire(0), Ok(0));
    assert_eq!(chain.acquire(0), Ok(1));
    assert_eq!(chain.acquire(0), Ok(2));
    assert_eq!(chain.acquire(0), Err(AcquireError::NotReady));
    assert_eq!(chain.acquire(1_000), Err(AcquireError::Timeout));
}

#[test]
fn present_thread_golden_and_fifo_pacing() {
    let (_, mut chain, mut layer, token) =
        swapchain(3, PresentMode::Fifo, Extent2D::new(1280, 720));

    let image = chain.acquire(0).unwrap();
    assert_eq!(
        chain.queue_present(image, layer.extent),
        Ok(PresentStatus::Ok)
    );
    let step = chain
        .present_step(1_000_000, FenceWait::Signaled, &[], &mut layer)
        .unwrap();
    assert_eq!(
        step,
        StepOutcome::Presented {
            image: 0,
            surface: IosurfaceId::new(0),
            sleep_us: 0
        },
        "the first present never waits: last_present_ns is 0"
    );
    assert_eq!(chain.shown(), [0]);
    assert_eq!(chain.contents(), Some(IosurfaceId::new(0)));
    assert_eq!(layer.sets, vec![(token, IosurfaceId::new(0))]);

    // Image 0 comes back at the tail of the acquire queue, behind the two
    // images the app never took.
    assert_eq!(chain.acquire(0), Ok(1));

    let image = chain.acquire(0).unwrap();
    chain.queue_present(image, layer.extent).unwrap();
    let step = chain
        .present_step(11_000_000, FenceWait::Signaled, &[], &mut layer)
        .unwrap();
    match step {
        StepOutcome::Presented { sleep_us, .. } => {
            assert_eq!(sleep_us, 6_666, "FIFO paces to the 60 Hz frame interval");
        }
        other => panic!("unexpected {other:?}"),
    }

    // IMMEDIATE does not sleep at all.
    let (_, mut chain, mut layer, _) =
        swapchain(2, PresentMode::Immediate, Extent2D::new(640, 360));
    let image = chain.acquire(0).unwrap();
    chain.queue_present(image, layer.extent).unwrap();
    chain
        .present_step(1_000_000, FenceWait::Signaled, &[], &mut layer)
        .unwrap();
    let image = chain.acquire(0).unwrap();
    chain.queue_present(image, layer.extent).unwrap();
    let step = chain
        .present_step(11_000_000, FenceWait::Signaled, &[], &mut layer)
        .unwrap();
    match step {
        StepOutcome::Presented { sleep_us, .. } => assert_eq!(sleep_us, 0),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn resize_reports_suboptimal_but_still_presents() {
    let (_, mut chain, mut layer, _) = swapchain(3, PresentMode::Fifo, Extent2D::new(1280, 720));
    let image = chain.acquire(0).unwrap();
    assert_eq!(
        chain.queue_present(image, Extent2D::new(2560, 1440)),
        Ok(PresentStatus::Suboptimal)
    );
    let step = chain
        .present_step(1_000_000, FenceWait::Signaled, &[], &mut layer)
        .unwrap();
    assert!(matches!(step, StepOutcome::Presented { image: 0, .. }));
    assert_eq!(chain.shown(), [0]);
    assert_eq!(
        chain.extent(),
        Extent2D::new(1280, 720),
        "extent until recreate"
    );
}

#[test]
fn iosurface_rotation_and_all_busy_fallback() {
    let (_, mut chain, mut layer, _) = swapchain(3, PresentMode::Immediate, Extent2D::new(64, 64));
    for _ in 0..3 {
        let image = chain.acquire(0).unwrap();
        chain.queue_present(image, layer.extent).unwrap();
    }

    let step = chain
        .present_step(1, FenceWait::Signaled, &[], &mut layer)
        .unwrap();
    assert!(
        matches!(step, StepOutcome::Presented { surface, .. } if surface == IosurfaceId::new(0))
    );

    let busy_one = [false, true, false, false];
    let step = chain
        .present_step(2, FenceWait::Signaled, &busy_one, &mut layer)
        .unwrap();
    assert!(
        matches!(step, StepOutcome::Presented { surface, .. } if surface == IosurfaceId::new(2))
    );

    let step = chain
        .present_step(3, FenceWait::Signaled, &[true; 4], &mut layer)
        .unwrap();
    assert!(
        matches!(step, StepOutcome::Presented { surface, .. } if surface == IosurfaceId::new(3)),
        "all busy: reuse the oldest, may tear once"
    );
}

#[test]
fn fence_failure_stops_the_thread_and_fails_acquires() {
    let (_, mut chain, mut layer, _) = swapchain(3, PresentMode::Fifo, Extent2D::new(640, 360));
    let image = chain.acquire(0).unwrap();
    chain.queue_present(image, layer.extent).unwrap();
    assert_eq!(
        chain.present_step(1, FenceWait::Failed, &[], &mut layer),
        Err(PresentError::FenceWaitFailed)
    );
    assert_eq!(chain.status(), Some(PresentError::FenceWaitFailed));
    assert_eq!(chain.acquire(0), Err(AcquireError::DeviceLost));
    assert_eq!(
        chain.present_step(2, FenceWait::Signaled, &[], &mut layer),
        Ok(StepOutcome::Stopped)
    );
    assert!(chain.shown().is_empty());
}

#[test]
fn queue_present_rejects_invalid_index_and_state() {
    let (_, mut chain, mut layer, _) = swapchain(2, PresentMode::Fifo, Extent2D::new(64, 64));
    assert_eq!(
        chain.queue_present(2, layer.extent),
        Err(PresentError::InvalidImage)
    );
    chain.destroy();
    assert_eq!(
        chain.queue_present(0, layer.extent),
        Err(PresentError::InvalidState)
    );
    assert_eq!(
        chain.present_step(1, FenceWait::Signaled, &[], &mut layer),
        Err(PresentError::InvalidState)
    );
}

#[test]
fn destroy_shows_queued_frames_then_releases_surfaces() {
    let (_, mut chain, layer, _) = swapchain(3, PresentMode::Fifo, Extent2D::new(64, 64));
    for _ in 0..2 {
        let image = chain.acquire(0).unwrap();
        chain.queue_present(image, layer.extent).unwrap();
    }
    let report = chain.destroy();
    assert!(report.joined_thread);
    assert_eq!(
        report.drained, 2,
        "the thread shows queued frames before exit"
    );
    assert_eq!(report.released_surfaces, 4);
    assert_eq!(report.retained_contents, None);
    assert_eq!(chain.shown(), [0, 1]);
    assert!(report.retained_contents.is_none());

    let again = chain.destroy();
    assert!(again.already_destroyed);
    assert_eq!(again.drained, 0);
}

#[test]
fn destroy_reports_the_surface_the_layer_keeps() {
    let (_, mut chain, mut layer, _) = swapchain(2, PresentMode::Fifo, Extent2D::new(64, 64));
    let image = chain.acquire(0).unwrap();
    chain.queue_present(image, layer.extent).unwrap();
    chain
        .present_step(1, FenceWait::Signaled, &[], &mut layer)
        .unwrap();
    let report = chain.destroy();
    assert_eq!(report.retained_contents, Some(IosurfaceId::new(0)));
    assert_eq!(report.released_surfaces, 3);
    assert_eq!(report.drained, 0);
}

#[test]
fn destroyed_layer_fails_the_present_thread() {
    let (mut registry, mut chain, mut layer, token) =
        swapchain(2, PresentMode::Fifo, Extent2D::new(64, 64));
    let image = chain.acquire(0).unwrap();
    chain.queue_present(image, layer.extent).unwrap();

    registry.destroy(token).unwrap();
    layer.alive = false;

    assert_eq!(
        chain.present_step(1, FenceWait::Signaled, &[], &mut layer),
        Err(PresentError::LayerDestroyed)
    );
    assert_eq!(chain.status(), Some(PresentError::LayerDestroyed));
    assert_eq!(chain.acquire(0), Err(AcquireError::InvalidState));
    assert!(layer.sets.is_empty());
}
