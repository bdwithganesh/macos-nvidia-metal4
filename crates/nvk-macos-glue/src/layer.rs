//! Windowed `VK_EXT_metal_surface` swapchain glue (`nvk_macos_layer_wsi.c`,
//! `nvk_macos_layer.m`).
//!
//! There is no Metal device on the target, so Mesa's Metal WSI cannot run.
//! This backend takes over the METAL surface slot: images are linear
//! host-visible images, a per-swapchain present thread waits for the image's
//! fence, CPU-copies it into an IOSurface, hands that IOSurface to the CALayer
//! as `contents` and returns the image to `vkAcquireNextImageKHR`. FIFO is
//! emulated at 60 Hz on the present thread; a window resize reports
//! `VK_SUBOPTIMAL_KHR` so the app recreates its swapchain.

use crate::handles::{HandleError, IosurfaceId, LayerSurface, LayerToken};
use crate::vk::{
    ColorSpace, CompositeAlpha, Extent2D, Format, ImageUsage, PresentMode, SurfaceTransform,
};
use crate::wsi::{
    AcquireError, CreateError, FenceWait, LAYER_FRAME_NS, PresentError, PresentQueue,
    PresentStatus, QUEUE_STOP, TIMEOUT_INFINITE, WsiPlatform, fifo_sleep_us,
    layer_acquire_from_queue,
};

/// Maximum swapchain images (`NVK_MACOS_LAYER_MAX_IMAGES`).
pub const LAYER_MAX_IMAGES: u32 = 8;
/// Minimum swapchain images (`get_capabilities2`).
pub const LAYER_MIN_IMAGES: u32 = 2;

/// The two formats the layer backend accepts, in source order.
pub const LAYER_FORMATS: [Format; 2] = [Format::B8g8r8a8Unorm, Format::B8g8r8a8Srgb];

/// Present modes the layer surface reports.
pub const LAYER_PRESENT_MODES: [PresentMode; 2] = [PresentMode::Fifo, PresentMode::Immediate];

pub fn layer_format_supported(format: Format) -> bool {
    LAYER_FORMATS.contains(&format)
}

/// Surface formats, both `SRGB_NONLINEAR`.
pub fn layer_surface_formats() -> Vec<(Format, ColorSpace)> {
    LAYER_FORMATS
        .iter()
        .map(|format| (*format, ColorSpace::SrgbNonlinear))
        .collect()
}

/// Layer capabilities (`nvk_macos_layer_wsi.c:87-140`).
pub fn layer_capabilities(
    extent: Extent2D,
    base_usage: ImageUsage,
) -> crate::display::SurfaceCapabilities {
    crate::display::SurfaceCapabilities {
        min_image_count: LAYER_MIN_IMAGES,
        max_image_count: LAYER_MAX_IMAGES,
        current_extent: extent,
        min_image_extent: extent,
        max_image_extent: extent,
        max_image_array_layers: 1,
        supported_transform: SurfaceTransform::Identity,
        current_transform: SurfaceTransform::Identity,
        composite_alpha: CompositeAlpha::Opaque,
        supported_usage: base_usage.union(ImageUsage::COLOR_ATTACHMENT),
    }
}

/// Pixels of a CALayer: `bounds.size * contentsScale`
/// (`nvk_macos_layer.m:14-25`).
///
/// The C cast of a negative/NaN `CGFloat` product is undefined; the port
/// saturates to 0 and lets [`layer_extent`] apply the documented `MAX2(w,1)`.
pub fn layer_pixels(points_width: f64, points_height: f64, contents_scale: f64) -> (u32, u32) {
    fn one(points: f64, scale: f64) -> u32 {
        let value = points * scale;
        if !value.is_finite() || value <= 0.0 {
            0
        } else if value >= u32::MAX as f64 {
            u32::MAX
        } else {
            value as u32
        }
    }
    (
        one(points_width, contents_scale),
        one(points_height, contents_scale),
    )
}

/// `layer_extent()`: `MAX2(w, 1)` on both axes.
pub fn layer_extent(points_width: f64, points_height: f64, contents_scale: f64) -> Extent2D {
    let (width, height) = layer_pixels(points_width, points_height, contents_scale);
    Extent2D::new(width.max(1), height.max(1))
}

/// CALayer contents operations the present thread needs.
pub trait LayerContents {
    /// `nvk_macos_layer_size`: bounds in points x backing scale, in pixels.
    fn layer_extent(&self, layer: LayerToken) -> Result<Extent2D, HandleError>;

    /// `nvk_macos_layer_set_contents`: explicit `CATransaction` with actions
    /// disabled, `contentsGravity = kCAGravityResize`, `contents = surface`.
    fn set_contents(&mut self, layer: LayerToken, surface: IosurfaceId) -> Result<(), HandleError>;
}

/// The gravity the C code pins on every present.
pub const LAYER_CONTENTS_GRAVITY: &str = "kCAGravityResize";

/// The `VK_EXT_metal_surface` surface object. The drawable size is re-read from
/// the CALayer on every query, so the value here is a snapshot taken when the
/// surface was created or last queried.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LayerBackend {
    pub extent: Extent2D,
}

impl WsiPlatform for LayerBackend {
    fn surface_formats(&self) -> Vec<(Format, ColorSpace)> {
        layer_surface_formats()
    }

    fn present_modes(&self) -> Vec<PresentMode> {
        LAYER_PRESENT_MODES.to_vec()
    }

    fn capabilities(&self, base_usage: ImageUsage) -> crate::display::SurfaceCapabilities {
        layer_capabilities(self.extent, base_usage)
    }

    fn present_rectangles(&self) -> Vec<crate::vk::Rect2D> {
        vec![crate::vk::Rect2D::new(
            crate::vk::Offset2D { x: 0, y: 0 },
            self.extent,
        )]
    }

    fn surface_supported(&self, _queue_family_index: u32) -> bool {
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LayerSwapchainCreate {
    pub surface: LayerSurface,
    pub format: Format,
    pub extent: Extent2D,
    pub min_image_count: u32,
    pub present_mode: PresentMode,
}

/// What one present-thread iteration did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StepOutcome {
    /// Present queue empty.
    Idle,
    /// Stop marker consumed (destroy, or a prior error).
    Stopped,
    Presented {
        image: u32,
        surface: IosurfaceId,
        /// FIFO sleep the thread performs before touching the layer.
        sleep_us: u64,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LayerDestroyReport {
    pub joined_thread: bool,
    /// Images the thread still had queued; it shows them before exiting.
    pub drained: u32,
    pub released_surfaces: u32,
    /// The layer keeps its own reference to the last IOSurface it showed.
    pub retained_contents: Option<IosurfaceId>,
    pub already_destroyed: bool,
}

/// One windowed swapchain plus the modelled present thread.
#[derive(Debug)]
pub struct LayerSwapchain {
    layer: LayerToken,
    image_count: u32,
    extent: Extent2D,
    present_mode: PresentMode,
    fifo: bool,
    last_present_ns: u64,
    surface_count: u32,
    next_surface: u32,
    surfaces: Vec<IosurfaceId>,
    acquire: PresentQueue,
    present: PresentQueue,
    status: Option<PresentError>,
    thread_started: bool,
    stopped: bool,
    destroyed: bool,
    shown: Vec<u32>,
    contents: Option<IosurfaceId>,
}

impl LayerSwapchain {
    /// `layer_create_swapchain`.
    ///
    /// `num_images = CLAMP(minImageCount, 2, 8)` and one extra IOSurface so a
    /// new frame never overwrites the one WindowServer may still composite.
    pub fn new(create: LayerSwapchainCreate) -> Result<Self, CreateError> {
        if !layer_format_supported(create.format) {
            return Err(CreateError::FormatNotSupported);
        }
        let present_mode = crate::wsi::layer_present_mode(create.present_mode)?;
        if create.extent.is_zero() {
            // IOSurfaceCreate() cannot size a 0x0 surface.
            return Err(CreateError::ZeroExtent);
        }
        let image_count = create
            .min_image_count
            .clamp(LAYER_MIN_IMAGES, LAYER_MAX_IMAGES);
        let surface_count = image_count + 1;
        let surfaces = (0..surface_count).map(IosurfaceId::new).collect();
        let mut acquire = PresentQueue::new((image_count + 1) as usize);
        for image in 0..image_count {
            let _ = acquire.push(image);
        }
        Ok(Self {
            layer: create.surface.layer(),
            image_count,
            extent: create.extent,
            present_mode,
            fifo: present_mode.is_fifo(),
            last_present_ns: 0,
            surface_count,
            next_surface: 0,
            surfaces,
            acquire,
            present: PresentQueue::new((image_count + 1) as usize),
            status: None,
            thread_started: true,
            stopped: false,
            destroyed: false,
            shown: Vec::new(),
            contents: None,
        })
    }

    pub fn image_count(&self) -> u32 {
        self.image_count
    }

    pub fn extent(&self) -> Extent2D {
        self.extent
    }

    pub fn present_mode(&self) -> PresentMode {
        self.present_mode
    }

    pub fn is_fifo(&self) -> bool {
        self.fifo
    }

    pub fn layer(&self) -> LayerToken {
        self.layer
    }

    pub fn surface_count(&self) -> u32 {
        self.surface_count
    }

    /// Images the present thread has put on the layer, in order.
    pub fn shown(&self) -> &[u32] {
        &self.shown
    }

    pub fn contents(&self) -> Option<IosurfaceId> {
        self.contents
    }

    pub fn status(&self) -> Option<PresentError> {
        self.status
    }

    pub fn is_destroyed(&self) -> bool {
        self.destroyed
    }

    /// `layer_swapchain_acquire_next_image`.
    pub fn acquire(&mut self, timeout_ns: u64) -> Result<u32, AcquireError> {
        if self.destroyed {
            return Err(AcquireError::InvalidState);
        }
        layer_acquire_from_queue(&mut self.acquire, timeout_ns, self.status)
    }

    /// `layer_swapchain_queue_present`: enqueue for the present thread, then
    /// compare the drawable size and ask for a rebuild if it moved.
    pub fn queue_present(
        &mut self,
        image: u32,
        drawable_extent: Extent2D,
    ) -> Result<PresentStatus, PresentError> {
        if self.destroyed || self.stopped {
            return Err(PresentError::InvalidState);
        }
        if let Some(error) = self.status {
            return Err(error);
        }
        if image >= self.image_count {
            return Err(PresentError::InvalidImage);
        }
        self.present
            .push(image)
            .map_err(|_| PresentError::InvalidState)?;
        if drawable_extent != self.extent {
            Ok(PresentStatus::Suboptimal)
        } else {
            Ok(PresentStatus::Ok)
        }
    }

    /// One present-thread iteration: fence wait, IOSurface choice, FIFO pacing,
    /// `setContents`, then hand the image back.
    pub fn present_step<L: LayerContents>(
        &mut self,
        now_ns: u64,
        fence: FenceWait,
        surfaces_in_use: &[bool],
        layer: &mut L,
    ) -> Result<StepOutcome, PresentError> {
        if self.destroyed {
            return Err(PresentError::InvalidState);
        }
        if self.stopped || !self.thread_started {
            return Ok(StepOutcome::Stopped);
        }
        let image = match self.present.pull(TIMEOUT_INFINITE) {
            crate::wsi::Pull::Item(QUEUE_STOP) => {
                self.stopped = true;
                return Ok(StepOutcome::Stopped);
            }
            crate::wsi::Pull::Item(image) => image,
            crate::wsi::Pull::NotReady | crate::wsi::Pull::Timeout => return Ok(StepOutcome::Idle),
        };
        if fence == FenceWait::Failed {
            return Err(self.fail(PresentError::FenceWaitFailed));
        }
        let surface_index = self.choose_surface(surfaces_in_use);
        let surface = self.surfaces[surface_index as usize];
        let sleep_us = if self.fifo {
            fifo_sleep_us(self.last_present_ns, now_ns, LAYER_FRAME_NS)
        } else {
            0
        };
        if let Err(error) = layer.set_contents(self.layer, surface) {
            let mapped = match error {
                HandleError::LayerDestroyed | HandleError::UnknownLayer => {
                    PresentError::LayerDestroyed
                }
                HandleError::NullLayer
                | HandleError::MisalignedLayer
                | HandleError::AlreadyDestroyed
                | HandleError::NoBackingLayer
                | HandleError::PlatformMismatch => PresentError::LayerDestroyed,
            };
            return Err(self.fail(mapped));
        }
        self.last_present_ns = now_ns;
        self.contents = Some(surface);
        self.shown.push(image);
        if self.acquire.push(image).is_err() {
            return Err(self.fail(PresentError::DeviceLost));
        }
        Ok(StepOutcome::Presented {
            image,
            surface,
            sleep_us,
        })
    }

    /// Pick the next IOSurface WindowServer is not compositing; when every
    /// surface is busy reuse the oldest (may tear once).
    fn choose_surface(&mut self, in_use: &[bool]) -> u32 {
        for _ in 0..self.surface_count {
            let candidate = self.next_surface;
            self.next_surface = (self.next_surface + 1) % self.surface_count;
            if !in_use.get(candidate as usize).copied().unwrap_or(false) {
                return candidate;
            }
        }
        // The loop advanced once per surface, so next_surface is back at the
        // surface it started from: the oldest one.
        self.next_surface
    }

    fn fail(&mut self, error: PresentError) -> PresentError {
        self.status = Some(error);
        self.stopped = true;
        let _ = self.acquire.push(QUEUE_STOP);
        error
    }

    /// `layer_swapchain_destroy`: stop and join the present thread (it shows
    /// what is already queued), destroy the queues and images, release the
    /// IOSurface references.
    pub fn destroy(&mut self) -> LayerDestroyReport {
        if self.destroyed {
            return LayerDestroyReport {
                joined_thread: false,
                drained: 0,
                released_surfaces: 0,
                retained_contents: None,
                already_destroyed: true,
            };
        }
        self.destroyed = true;
        let mut drained = 0;
        let mut joined = false;
        if self.thread_started && !self.stopped {
            let _ = self.present.push(QUEUE_STOP);
            while let crate::wsi::Pull::Item(image) = self.present.pull(0) {
                if image == QUEUE_STOP {
                    break;
                }
                drained += 1;
                self.shown.push(image);
            }
            joined = true;
        } else if self.thread_started {
            joined = true;
        }
        self.stopped = true;
        self.acquire.clear();
        self.present.clear();
        let released = self.surfaces.len() as u32;
        LayerDestroyReport {
            joined_thread: joined,
            drained,
            released_surfaces: released,
            retained_contents: self.contents,
            already_destroyed: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handles::LayerKind;

    #[test]
    fn pixels_and_extent_rules() {
        assert_eq!(layer_pixels(1280.0, 720.0, 2.0), (2560, 1440));
        assert_eq!(layer_extent(0.0, 0.0, 2.0), Extent2D::new(1, 1));
        assert_eq!(layer_extent(-4.0, f64::NAN, 1.0), Extent2D::new(1, 1));
        assert_eq!(layer_extent(640.0, 360.0, 1.0), Extent2D::new(640, 360));
    }

    #[test]
    fn formats_and_caps() {
        assert!(layer_format_supported(Format::B8g8r8a8Unorm));
        assert!(!layer_format_supported(Format::R8g8b8a8Unorm));
        assert_eq!(layer_surface_formats().len(), 2);
        let caps = layer_capabilities(Extent2D::new(1280, 720), ImageUsage::SAMPLED);
        assert_eq!(caps.min_image_count, 2);
        assert_eq!(caps.max_image_count, 8);
        assert!(caps.supported_usage.contains(ImageUsage::COLOR_ATTACHMENT));
    }

    #[test]
    fn create_clamps_images() {
        let mut registry = crate::handles::LayerRegistry::new();
        let token = registry.register(LayerKind::CametalLayer);
        let surface = registry.create_surface(token).unwrap();
        let create = |min| LayerSwapchainCreate {
            surface,
            format: Format::B8g8r8a8Unorm,
            extent: Extent2D::new(1280, 720),
            min_image_count: min,
            present_mode: PresentMode::Fifo,
        };
        assert_eq!(LayerSwapchain::new(create(0)).unwrap().image_count(), 2);
        assert_eq!(LayerSwapchain::new(create(3)).unwrap().image_count(), 3);
        assert_eq!(LayerSwapchain::new(create(99)).unwrap().image_count(), 8);
        assert_eq!(LayerSwapchain::new(create(3)).unwrap().surface_count(), 4);
    }
}
