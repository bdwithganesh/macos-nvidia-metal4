//! `VK_KHR_display` surface and swapchain glue (`vk_macos_wsi.c`).
//!
//! One head, one mode, one plane: 3840x2160 @ 60 Hz on the DP output the kext
//! drives. Swapchain images are linear, dedicated, device-local VRAM objects
//! and `vkQueuePresentKHR` points window 0 at one of them (zero-copy scan-out).
//! The state machine below is the C code's: `shown[0]` is latched on screen,
//! `shown[1]` is the flip still pending, and neither may be acquired. The kext
//! window channel accepts one flip per vblank, so a successful selector-27 call
//! means the previous flip has latched.

use crate::vk::{
    ColorSpace, CompositeAlpha, Extent2D, Format, ImageUsage, PresentMode, QueueFlags,
    SurfaceTransform,
};
use crate::wsi::{
    AcquireError, CreateError, FenceWait, MemoryKind, PresentCall, PresentError, TIMEOUT_INFINITE,
    WsiPlatform, display_present_rect,
};

/// Native panel geometry (`nvk_macos_wsi.c:39-45`).
pub const DISPLAY_WIDTH: u32 = 3840;
pub const DISPLAY_HEIGHT: u32 = 2160;
pub const DISPLAY_REFRESH_MHZ: u32 = 60_000;
/// BenQ PD2705U, 27" 16:9.
pub const DISPLAY_PHYSICAL_WIDTH_MM: u32 = 597;
pub const DISPLAY_PHYSICAL_HEIGHT_MM: u32 = 336;
/// One flip per vblank (`nvk_macos_wsi.c:11-14`).
pub const MIN_PRESENT_INTERVAL: u32 = 1;

/// `VkFormat` -> `NVC67E_SET_PARAMS_FORMAT` word. Order and values are the
/// table at `nvk_macos_wsi.c:65-74`; zero means unsupported.
pub const DISPLAY_FORMAT_TABLE: [(Format, u32); 5] = [
    (Format::B8g8r8a8Unorm, 0xCF), // A8R8G8B8
    (Format::B8g8r8a8Srgb, 0xCF),
    (Format::R8g8b8a8Unorm, 0xD5), // A8B8G8R8
    (Format::R8g8b8a8Srgb, 0xD5),
    (Format::A2b10g10r10UnormPack32, 0xD1), // A2B10G10R10
];

/// `wnd_format()`: `None` where the C helper returns 0.
pub fn wnd_format(format: Format) -> Option<u32> {
    DISPLAY_FORMAT_TABLE
        .iter()
        .find(|(candidate, _)| *candidate == format)
        .map(|(_, wnd)| *wnd)
}

/// The only present mode the display surface reports.
pub const DISPLAY_PRESENT_MODES: [PresentMode; 1] = [PresentMode::Fifo];

/// `VkSurfaceCapabilitiesKHR` subset the macOS surfaces fill in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SurfaceCapabilities {
    pub min_image_count: u32,
    pub max_image_count: u32,
    pub current_extent: Extent2D,
    pub min_image_extent: Extent2D,
    pub max_image_extent: Extent2D,
    pub max_image_array_layers: u32,
    pub supported_transform: SurfaceTransform,
    pub current_transform: SurfaceTransform,
    pub composite_alpha: CompositeAlpha,
    pub supported_usage: ImageUsage,
}

/// Display capabilities (`nvk_macos_wsi.c:230-287`): fixed extent, triple
/// buffering minimum, eight images maximum.
pub fn display_capabilities(base_usage: ImageUsage) -> SurfaceCapabilities {
    let full = Extent2D::new(DISPLAY_WIDTH, DISPLAY_HEIGHT);
    SurfaceCapabilities {
        min_image_count: 3,
        max_image_count: 8,
        current_extent: full,
        min_image_extent: full,
        max_image_extent: full,
        max_image_array_layers: 1,
        supported_transform: SurfaceTransform::Identity,
        current_transform: SurfaceTransform::Identity,
        composite_alpha: CompositeAlpha::Opaque,
        supported_usage: base_usage.union(ImageUsage::COLOR_ATTACHMENT),
    }
}

/// Surface formats: all five in table order, all `SRGB_NONLINEAR`.
pub fn display_surface_formats() -> Vec<(Format, ColorSpace)> {
    DISPLAY_FORMAT_TABLE
        .iter()
        .map(|(format, _)| (*format, ColorSpace::SrgbNonlinear))
        .collect()
}

/// `VkDisplayModeParametersKHR`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DisplayModeParameters {
    pub visible_width: u32,
    pub visible_height: u32,
    pub refresh_mhz: u32,
}

pub const DISPLAY_MODE: DisplayModeParameters = DisplayModeParameters {
    visible_width: DISPLAY_WIDTH,
    visible_height: DISPLAY_HEIGHT,
    refresh_mhz: DISPLAY_REFRESH_MHZ,
};

/// `nvk_CreateDisplayModeKHR`: only the current mode/refresh exists, and a
/// refresh of 0 is invalid too.
pub fn validate_display_mode(parameters: DisplayModeParameters) -> Result<(), CreateError> {
    if parameters.visible_width == DISPLAY_WIDTH
        && parameters.visible_height == DISPLAY_HEIGHT
        && parameters.refresh_mhz == DISPLAY_REFRESH_MHZ
    {
        Ok(())
    } else {
        Err(CreateError::ExtentNotSupported)
    }
}

/// Display plane capabilities (`nvk_macos_wsi.c:170-189`): one opaque,
/// unscaled, unmoved plane covering the full mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PlaneCapabilities {
    pub min_src_position: (i32, i32),
    pub max_src_position: (i32, i32),
    pub min_src_extent: Extent2D,
    pub max_src_extent: Extent2D,
    pub min_dst_position: (i32, i32),
    pub max_dst_position: (i32, i32),
    pub min_dst_extent: Extent2D,
    pub max_dst_extent: Extent2D,
    pub opaque: bool,
}

pub const fn display_plane_capabilities() -> PlaneCapabilities {
    let full = Extent2D::new(DISPLAY_WIDTH, DISPLAY_HEIGHT);
    PlaneCapabilities {
        min_src_position: (0, 0),
        max_src_position: (0, 0),
        min_src_extent: full,
        max_src_extent: full,
        min_dst_position: (0, 0),
        max_dst_position: (0, 0),
        min_dst_extent: full,
        max_dst_extent: full,
        opaque: true,
    }
}

/// Swapchain image source: Mesa's blit path is refused because a blit
/// intermediate cannot be scanned out (`nvk_macos_wsi.c:546-551`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Blit {
    None,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DisplaySwapchainCreate {
    pub format: Format,
    pub extent: Extent2D,
    pub min_image_count: u32,
    pub blit: Blit,
}

/// One `VK_KHR_display` swapchain.
#[derive(Clone, Debug)]
pub struct DisplaySwapchain {
    wnd_format: u32,
    extent: Extent2D,
    image_count: u32,
    busy_on_host: Vec<bool>,
    /// `shown[0]`: latched; `shown[1]`: flip pending; -1 = none.
    shown: [i32; 2],
    presented: bool,
    destroyed: bool,
}

/// One step of the blocking acquire loop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AcquireStep {
    Image(u32),
    /// `os_time_sleep(100)` microseconds, then retry.
    Wait {
        sleep_us: u32,
    },
    /// `VK_NOT_READY`: zero timeout and nothing free.
    NotReady,
    /// `VK_TIMEOUT`.
    TimedOut,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DisplayDestroyReport {
    /// `nvkmd_macos_present_stop` must run before the images are freed.
    pub present_stop: bool,
    pub destroyed_images: u32,
    pub already_destroyed: bool,
}

impl DisplaySwapchain {
    /// `macos_surface_create_swapchain`. `num_images = MAX2(minImageCount, 3)`;
    /// the C code does not clamp to `maxImageCount` (validation does).
    pub fn new(create: DisplaySwapchainCreate) -> Result<Self, CreateError> {
        let wnd_format = wnd_format(create.format).ok_or(CreateError::FormatNotSupported)?;
        if create.extent != Extent2D::new(DISPLAY_WIDTH, DISPLAY_HEIGHT) {
            return Err(CreateError::ExtentNotSupported);
        }
        if create.blit != Blit::None {
            return Err(CreateError::BlitRequired);
        }
        let image_count = create.min_image_count.max(3);
        Ok(Self {
            wnd_format,
            extent: create.extent,
            image_count,
            busy_on_host: vec![false; image_count as usize],
            shown: [-1, -1],
            presented: false,
            destroyed: false,
        })
    }

    pub fn image_count(&self) -> u32 {
        self.image_count
    }

    pub fn wnd_format(&self) -> u32 {
        self.wnd_format
    }

    pub fn extent(&self) -> Extent2D {
        self.extent
    }

    /// `shown[0]` (on screen) and `shown[1]` (pending flip), -1 for none.
    pub fn shown(&self) -> [i32; 2] {
        self.shown
    }

    pub fn presented(&self) -> bool {
        self.presented
    }

    pub fn is_destroyed(&self) -> bool {
        self.destroyed
    }

    pub fn is_busy(&self, image: u32) -> bool {
        self.busy_on_host
            .get(image as usize)
            .copied()
            .unwrap_or(false)
    }

    /// `image_on_screen`: either shown slot excludes the image.
    pub fn is_on_screen(&self, image: u32) -> bool {
        self.shown[0] == image as i32 || self.shown[1] == image as i32
    }

    /// First image that is neither held by the app nor on screen.
    pub fn try_acquire(&mut self) -> Option<u32> {
        if self.destroyed || self.image_count == 0 {
            return None;
        }
        for index in 0..self.image_count {
            if self.busy_on_host[index as usize] || self.is_on_screen(index) {
                continue;
            }
            self.busy_on_host[index as usize] = true;
            return Some(index);
        }
        None
    }

    /// One iteration of `macos_swapchain_acquire_next_image`.
    pub fn acquire_step(&mut self, timeout_ns: u64, waited_ns: u64) -> AcquireStep {
        if self.destroyed {
            return AcquireStep::NotReady;
        }
        if let Some(image) = self.try_acquire() {
            return AcquireStep::Image(image);
        }
        if timeout_ns == 0 {
            return AcquireStep::NotReady;
        }
        if timeout_ns != TIMEOUT_INFINITE && waited_ns >= timeout_ns {
            return AcquireStep::TimedOut;
        }
        AcquireStep::Wait { sleep_us: 100 }
    }

    /// Drive [`Self::acquire_step`] with the source's 100 us poll interval.
    ///
    /// A blocking (`TIMEOUT_INFINITE`) acquire cannot make progress in a
    /// single-threaded model; [`AcquireError::Stalled`] reports that instead of
    /// hanging. `max_steps` bounds the loop for tests.
    pub fn acquire(
        &mut self,
        timeout_ns: u64,
        max_steps: u32,
        waited_ns: &mut u64,
    ) -> Result<u32, AcquireError> {
        for _ in 0..max_steps {
            match self.acquire_step(timeout_ns, *waited_ns) {
                AcquireStep::Image(image) => return Ok(image),
                AcquireStep::NotReady => return Err(AcquireError::NotReady),
                AcquireStep::TimedOut => return Err(AcquireError::Timeout),
                AcquireStep::Wait { sleep_us } => {
                    *waited_ns += u64::from(sleep_us) * 1_000;
                }
            }
        }
        Err(AcquireError::Stalled)
    }

    /// `macos_swapchain_queue_present`.
    ///
    /// Order matters and is the C order: the image is released to the pool
    /// before the fence wait, so a failed wait or a rejected flip leaves the
    /// image acquirable and the shown slots unchanged.
    pub fn present(
        &mut self,
        image: u32,
        fence: FenceWait,
        memory: MemoryKind,
        call: PresentCall,
    ) -> Result<(), PresentError> {
        if self.destroyed {
            return Err(PresentError::InvalidState);
        }
        if image >= self.image_count {
            return Err(PresentError::InvalidImage);
        }
        self.busy_on_host[image as usize] = false;
        if fence == FenceWait::Failed {
            return Err(PresentError::FenceWaitFailed);
        }
        if memory == MemoryKind::System {
            return Err(PresentError::SurfaceLost);
        }
        if let Some(error) = call.to_error() {
            return Err(error);
        }
        // The flip returned, so the previous pending flip has latched.
        self.shown[0] = self.shown[1];
        self.shown[1] = image as i32;
        self.presented = true;
        Ok(())
    }

    /// `macos_swapchain_destroy`: hand the screen back first when anything was
    /// presented, then destroy every created image.
    pub fn destroy(&mut self) -> DisplayDestroyReport {
        if self.destroyed {
            return DisplayDestroyReport {
                present_stop: false,
                destroyed_images: 0,
                already_destroyed: true,
            };
        }
        self.destroyed = true;
        let report = DisplayDestroyReport {
            present_stop: self.presented,
            destroyed_images: self.image_count,
            already_destroyed: false,
        };
        self.busy_on_host.iter_mut().for_each(|busy| *busy = false);
        self.image_count = 0;
        report
    }
}

/// Queue family of the display present queue: one graphics family, no sparse
/// binding on macOS (`nvk_physical_device.c` queue table with
/// `NVK_HAS_SPARSE=false`).
pub const DISPLAY_QUEUE_FLAGS: QueueFlags = QueueFlags(
    QueueFlags::GRAPHICS.bits() | QueueFlags::COMPUTE.bits() | QueueFlags::TRANSFER.bits(),
);

/// The `VK_KHR_display` surface object (one head, one plane, no state).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DisplayBackend;

impl WsiPlatform for DisplayBackend {
    fn surface_formats(&self) -> Vec<(Format, ColorSpace)> {
        display_surface_formats()
    }

    fn present_modes(&self) -> Vec<PresentMode> {
        DISPLAY_PRESENT_MODES.to_vec()
    }

    fn capabilities(&self, base_usage: ImageUsage) -> SurfaceCapabilities {
        display_capabilities(base_usage)
    }

    fn present_rectangles(&self) -> Vec<crate::vk::Rect2D> {
        vec![display_present_rect(DISPLAY_WIDTH, DISPLAY_HEIGHT)]
    }

    fn surface_supported(&self, queue_family_index: u32) -> bool {
        display_surface_supports(queue_family_index)
    }
}

/// The surface is compatible with every queue family:
/// `macos_surface_get_support` answers `VK_TRUE` unconditionally
/// (`nvk_macos_wsi.c:222-228`).
pub const fn display_surface_supports(_queue_family_index: u32) -> bool {
    true
}
