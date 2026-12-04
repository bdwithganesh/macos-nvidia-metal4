//! CALayer / CAMetalLayer handle and lifetime rules.
//!
//! `nvk_macos_layer.m` casts whatever `VkMetalSurfaceCreateInfoEXT::pLayer`
//! held to `CALayer *` and uses only `bounds`, `contentsScale` and `contents`.
//! The C glue stores that pointer in the swapchain without retaining it
//! (`nvk_macos_layer_wsi.c:448`), so the layer must outlive the swapchain and
//! the window that owns it. There is no validation in C — a dead pointer is
//! undefined behaviour. This module makes the same rules explicit and turns
//! the misuse into a typed error: tokens are opaque, alignment-checked, only
//! obtainable from a registry, and every use after destruction fails.

use core::fmt;
use std::collections::BTreeMap;

/// Objective-C object pointers are at least 8-byte aligned.
pub const LAYER_ALIGN: usize = 8;
/// First token; 8-aligned and far from small forged values.
pub const FIRST_LAYER_ID: usize = 0x1_0000_0000;

/// Opaque `CALayer *`/`CAMetalLayer *` handle.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct LayerToken(usize);

impl LayerToken {
    /// Reject the two malformed pointer shapes the C bridge can never see:
    /// nil and a non-aligned value.
    pub fn from_raw(raw: usize) -> Result<Self, HandleError> {
        if raw == 0 {
            return Err(HandleError::NullLayer);
        }
        if raw % LAYER_ALIGN != 0 {
            return Err(HandleError::MisalignedLayer);
        }
        Ok(Self(raw))
    }

    pub const fn raw(self) -> usize {
        self.0
    }
}

/// Which CALayer flavour the app handed over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayerKind {
    Calayer,
    CametalLayer,
}

impl LayerKind {
    pub const fn name(self) -> &'static str {
        match self {
            LayerKind::Calayer => "CALayer",
            LayerKind::CametalLayer => "CAMetalLayer",
        }
    }
}

/// Opaque IOSurface reference. The layer keeps its own reference to whatever
/// it currently shows, so the swapchain must release its references without
/// assuming the pixels are gone (`nvk_macos_layer_wsi.c:398-400`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct IosurfaceId(u32);

impl IosurfaceId {
    pub const fn new(id: u32) -> Self {
        Self(id)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// Handle/lifetime errors.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HandleError {
    /// nil pointer.
    NullLayer,
    /// Not 8-byte aligned.
    MisalignedLayer,
    /// Never registered, or already destroyed.
    UnknownLayer,
    /// Destroyed while a surface/swapchain still referred to it.
    LayerDestroyed,
    /// Second destroy of the same token.
    AlreadyDestroyed,
    /// The view never created a backing layer (`wantsLayer` was false).
    NoBackingLayer,
    /// A `VK_KHR_display` surface was given a layer, or a Metal surface was
    /// not.
    PlatformMismatch,
}

impl fmt::Display for HandleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            HandleError::NullLayer => "nil CALayer handle",
            HandleError::MisalignedLayer => "misaligned CALayer handle",
            HandleError::UnknownLayer => "unknown CALayer handle",
            HandleError::LayerDestroyed => "CALayer was destroyed",
            HandleError::AlreadyDestroyed => "CALayer already destroyed",
            HandleError::NoBackingLayer => "view has no backing layer",
            HandleError::PlatformMismatch => "surface platform/handle mismatch",
        };
        f.write_str(text)
    }
}

impl std::error::Error for HandleError {}

/// A surface bound to a live layer (what `vkCreateMetalSurfaceEXT` stores).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LayerSurface {
    layer: LayerToken,
    kind: LayerKind,
}

impl LayerSurface {
    pub const fn layer(&self) -> LayerToken {
        self.layer
    }

    pub const fn kind(&self) -> LayerKind {
        self.kind
    }
}

/// What a `VkSurfaceKHR` is bound to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SurfacePlatform {
    /// `VK_KHR_display`: no layer.
    Display,
    /// `VK_EXT_metal_surface`: requires a `pLayer`.
    Metal,
}

/// Registry of live layers, standing in for the Objective-C object graph.
#[derive(Clone, Debug)]
pub struct LayerRegistry {
    next: usize,
    live: BTreeMap<usize, LayerKind>,
}

impl Default for LayerRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl LayerRegistry {
    pub fn new() -> Self {
        Self {
            next: FIRST_LAYER_ID,
            live: BTreeMap::new(),
        }
    }

    /// Register a layer the app owns (normally the view's backing layer).
    pub fn register(&mut self, kind: LayerKind) -> LayerToken {
        let token = LayerToken(self.next);
        self.next += LAYER_ALIGN;
        self.live.insert(token.0, kind);
        token
    }

    pub fn contains(&self, token: LayerToken) -> bool {
        self.live.contains_key(&token.0)
    }

    pub fn kind(&self, token: LayerToken) -> Result<LayerKind, HandleError> {
        self.live
            .get(&token.0)
            .copied()
            .ok_or(HandleError::UnknownLayer)
    }

    /// The layer's owner released it (window closed, view deallocated).
    pub fn destroy(&mut self, token: LayerToken) -> Result<LayerKind, HandleError> {
        self.live
            .remove(&token.0)
            .ok_or(HandleError::AlreadyDestroyed)
    }

    /// Bind a Metal surface to a layer that exists right now.
    pub fn create_surface(&self, token: LayerToken) -> Result<LayerSurface, HandleError> {
        let kind = self
            .live
            .get(&token.0)
            .copied()
            .ok_or(HandleError::LayerDestroyed)?;
        Ok(LayerSurface { layer: token, kind })
    }

    /// Surface creation for either platform, rejecting cross-platform handles.
    pub fn bind_surface(
        &self,
        platform: SurfacePlatform,
        layer: Option<LayerToken>,
    ) -> Result<SurfaceBinding, HandleError> {
        match (platform, layer) {
            (SurfacePlatform::Display, None) => Ok(SurfaceBinding::Display),
            (SurfacePlatform::Display, Some(_)) => Err(HandleError::PlatformMismatch),
            (SurfacePlatform::Metal, None) => Err(HandleError::NullLayer),
            (SurfacePlatform::Metal, Some(token)) => {
                Ok(SurfaceBinding::Metal(self.create_surface(token)?))
            }
        }
    }
}

/// Result of [`LayerRegistry::bind_surface`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SurfaceBinding {
    Display,
    Metal(LayerSurface),
}

/// The `VkView`/`NSWindow` rules from `vkwindow.m`.
///
/// A window only has a backing layer when the view's `wantsLayer` is true; the
/// view's `makeBackingLayer` returns a `CAMetalLayer`; the Vulkan surface is
/// created *after* the window is on screen; closing the last window terminates
/// the app (`applicationShouldTerminateAfterLastWindowClosed`).
#[derive(Debug)]
pub struct WindowModel {
    layer: LayerToken,
    wants_layer: bool,
    window_alive: bool,
    view_alive: bool,
}

impl WindowModel {
    /// Create the window/view pair. `wants_layer` is `view.wantsLayer = YES`.
    pub fn create(registry: &mut LayerRegistry, wants_layer: bool) -> Self {
        let layer = registry.register(LayerKind::CametalLayer);
        Self {
            layer,
            wants_layer,
            window_alive: true,
            view_alive: true,
        }
    }

    pub fn is_alive(&self) -> bool {
        self.window_alive && self.view_alive
    }

    /// `view.layer`: only valid once the view asked for a layer.
    pub fn backing_layer(&self) -> Result<LayerToken, HandleError> {
        if !self.is_alive() {
            return Err(HandleError::NoBackingLayer);
        }
        if !self.wants_layer {
            return Err(HandleError::NoBackingLayer);
        }
        Ok(self.layer)
    }

    /// The surface may only be created after the window is shown; the C test
    /// calls `makeKeyAndOrderFront:` before `vkCreateMetalSurfaceEXT`.
    pub fn create_surface(&self, registry: &LayerRegistry) -> Result<LayerSurface, HandleError> {
        registry.create_surface(self.backing_layer()?)
    }

    /// `applicationShouldTerminateAfterLastWindowClosed:` returns `YES`.
    pub const fn terminates_after_last_window_closed(&self) -> bool {
        true
    }

    /// Window closed: the view and its backing layer go away with it.
    pub fn close(&mut self, registry: &mut LayerRegistry) -> WindowCloseReport {
        let layer_destroyed = if self.view_alive {
            let _ = registry.destroy(self.layer);
            true
        } else {
            false
        };
        self.window_alive = false;
        self.view_alive = false;
        WindowCloseReport {
            layer_destroyed,
            terminate_app: self.terminates_after_last_window_closed(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WindowCloseReport {
    pub layer_destroyed: bool,
    pub terminate_app: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_layer_pointers_are_rejected() {
        assert_eq!(LayerToken::from_raw(0), Err(HandleError::NullLayer));
        assert_eq!(LayerToken::from_raw(1), Err(HandleError::MisalignedLayer));
        assert_eq!(LayerToken::from_raw(4), Err(HandleError::MisalignedLayer));
        assert!(LayerToken::from_raw(8).is_ok());
    }

    #[test]
    fn registry_lifetime() {
        let mut registry = LayerRegistry::new();
        let token = registry.register(LayerKind::CametalLayer);
        assert!(registry.contains(token));
        let surface = registry.create_surface(token).expect("live layer");
        assert_eq!(surface.kind(), LayerKind::CametalLayer);
        registry.destroy(token).expect("first destroy");
        assert_eq!(registry.destroy(token), Err(HandleError::AlreadyDestroyed));
        assert_eq!(
            registry.create_surface(token),
            Err(HandleError::LayerDestroyed)
        );
    }

    #[test]
    fn surface_platform_binding() {
        let mut registry = LayerRegistry::new();
        let token = registry.register(LayerKind::Calayer);
        assert_eq!(
            registry.bind_surface(SurfacePlatform::Display, None),
            Ok(SurfaceBinding::Display)
        );
        assert_eq!(
            registry.bind_surface(SurfacePlatform::Display, Some(token)),
            Err(HandleError::PlatformMismatch)
        );
        assert_eq!(
            registry.bind_surface(SurfacePlatform::Metal, None),
            Err(HandleError::NullLayer)
        );
        assert!(matches!(
            registry.bind_surface(SurfacePlatform::Metal, Some(token)),
            Ok(SurfaceBinding::Metal(_))
        ));
    }

    #[test]
    fn window_rules() {
        let mut registry = LayerRegistry::new();
        let mut window = WindowModel::create(&mut registry, true);
        let layer = window.backing_layer().expect("wantsLayer=YES");
        let surface = window.create_surface(&registry).expect("surface");
        assert_eq!(surface.layer(), layer);
        let report = window.close(&mut registry);
        assert!(report.layer_destroyed);
        assert!(report.terminate_app);
        assert_eq!(window.backing_layer(), Err(HandleError::NoBackingLayer));
        assert_eq!(
            window.create_surface(&registry),
            Err(HandleError::NoBackingLayer)
        );

        let mut registry = LayerRegistry::new();
        let window = WindowModel::create(&mut registry, false);
        assert_eq!(window.backing_layer(), Err(HandleError::NoBackingLayer));
    }
}
