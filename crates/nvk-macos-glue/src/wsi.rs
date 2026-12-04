//! WSI vocabulary shared by both macOS presentation backends: present-mode
//! mapping, FIFO pacing arithmetic and the bounded present/acquire queues.
//!
//! The C sources use Mesa's `wsi_common` for the queue itself, so the queue
//! here models only the *use* the macOS glue makes of it (bounded ring, one
//! stop marker, zero-timeout poll vs blocking pull). Mesa's exact condvar
//! implementation is deferred, not re-invented.

use crate::abi::{KernReturn, KextPresentError};
use crate::vk::{ColorSpace, Format, ImageUsage, PresentMode, Rect2D};

/// `UINT64_MAX` acquire/present timeouts mean "block forever".
pub const TIMEOUT_INFINITE: u64 = u64::MAX;

/// Stop marker pushed through a WSI queue (`UINT32_MAX` in
/// `nvk_macos_layer_wsi.c:215-216, 280-283, 342-351, 387`).
pub const QUEUE_STOP: u32 = u32::MAX;

/// One vblank at the panel's 60 Hz, rounded up exactly like
/// `NVK_MACOS_LAYER_FRAME_NS` (`nvk_macos_layer_wsi.c:45`).
pub const LAYER_FRAME_NS: u64 = 16_666_667;

/// `VkResult` failures the acquire paths can return.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AcquireError {
    /// `VK_NOT_READY`: timeout 0 and no image free right now.
    NotReady,
    /// `VK_TIMEOUT`: a finite timeout expired.
    Timeout,
    /// `VK_ERROR_OUT_OF_DATE_KHR`: the drawable changed or the present thread
    /// stopped without a more specific error.
    OutOfDate,
    /// A negative status recorded by the present thread.
    DeviceLost,
    /// The swapchain was destroyed (the C code would have been called on a
    /// freed object).
    InvalidState,
    /// A blocking acquire made no progress inside the caller's step budget.
    Stalled,
}

/// `VkResult` failures the present paths can return.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PresentError {
    /// `image_index >= image_count`; the C code asserts instead.
    InvalidImage,
    /// The image's rendering fence did not signal.
    FenceWaitFailed,
    /// Display scan-out only reads VRAM; a system-memory image cannot be
    /// presented (`nvkmd_macos.c:1243-1244`).
    SurfaceLost,
    /// The kext rejected the surface parameters
    /// (`kIOReturnBadArgument`): rebuild the swapchain.
    OutOfDate,
    /// Any other kext failure, or a stopped present thread.
    DeviceLost,
    /// Destroyed swapchain.
    InvalidState,
    /// The CALayer backing the surface is gone.
    LayerDestroyed,
}

/// Accepted-present / rebuild-requested (`VK_SUCCESS` / `VK_SUBOPTIMAL_KHR`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PresentStatus {
    Ok,
    Suboptimal,
}

/// Outcome of waiting for the image's rendering fence.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FenceWait {
    Signaled,
    Failed,
}

/// Where the presented image lives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemoryKind {
    Vram,
    System,
}

/// Outcome of the kext selector-27 call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PresentCall {
    Accepted,
    BadArgument,
    Failed,
}

impl PresentCall {
    pub const fn from_kern_return(ret: KernReturn) -> Self {
        match ret {
            KernReturn::Success => PresentCall::Accepted,
            KernReturn::BadArgument => PresentCall::BadArgument,
            _ => PresentCall::Failed,
        }
    }

    pub const fn to_error(self) -> Option<PresentError> {
        match self {
            PresentCall::Accepted => None,
            PresentCall::BadArgument => Some(PresentError::OutOfDate),
            PresentCall::Failed => Some(PresentError::SurfaceLost),
        }
    }
}

impl From<KextPresentError> for PresentError {
    fn from(error: KextPresentError) -> Self {
        match error {
            KextPresentError::OutOfDate => PresentError::OutOfDate,
            KextPresentError::SurfaceLost => PresentError::SurfaceLost,
        }
    }
}

/// The Vulkan WSI-entrypoint boundary: the surface query set NVK answers for a
/// platform, independent of the Mesa `wsi_interface` plumbing.
///
/// Implemented by [`crate::display::DisplayBackend`] and
/// [`crate::layer::LayerBackend`]; a shim can hand either to generic code that
/// fills `VkSurfaceCapabilitiesKHR`/`VkSurfaceFormatKHR` and friends.
pub trait WsiPlatform {
    fn surface_formats(&self) -> Vec<(Format, ColorSpace)>;
    fn present_modes(&self) -> Vec<PresentMode>;
    fn capabilities(&self, base_usage: ImageUsage) -> crate::display::SurfaceCapabilities;
    fn present_rectangles(&self) -> Vec<Rect2D>;
    /// `vkGetPhysicalDeviceSurfaceSupportKHR`: both macOS surfaces accept every
    /// queue family.
    fn surface_supported(&self, queue_family_index: u32) -> bool;
}

/// Swapchain-creation failures.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CreateError {
    FormatNotSupported,
    ExtentNotSupported,
    PresentModeNotSupported,
    /// A blit swapchain (e.g. `MESA_VK_WSI_DEBUG=buffer`) is refused by the
    /// display backend; its images must be linear and directly scannable.
    BlitRequired,
    /// A zero-sized drawable cannot back an IOSurface.
    ZeroExtent,
}

/// Present-mode acceptance for the `VK_KHR_display` backend.
///
/// The surface advertises exactly one mode and the swapchain hard-codes FIFO
/// (`nvk_macos_wsi.c:319-328, 562`).
pub const fn display_present_mode(requested: PresentMode) -> Result<PresentMode, CreateError> {
    match requested {
        PresentMode::Fifo => Ok(PresentMode::Fifo),
        _ => Err(CreateError::PresentModeNotSupported),
    }
}

/// Present-mode acceptance for the layer backend.
///
/// `layer_present_modes` lists FIFO and IMMEDIATE only
/// (`nvk_macos_layer_wsi.c:171-186`).
pub const fn layer_present_mode(requested: PresentMode) -> Result<PresentMode, CreateError> {
    match requested {
        PresentMode::Fifo | PresentMode::Immediate => Ok(requested),
        _ => Err(CreateError::PresentModeNotSupported),
    }
}

/// `wsi_swapchain_get_present_mode`: keep the requested mode when the surface
/// supports it, otherwise fall back to FIFO.
pub fn wsi_present_mode(requested: PresentMode, supported: &[PresentMode]) -> PresentMode {
    if supported.contains(&requested) {
        requested
    } else {
        PresentMode::Fifo
    }
}

/// Vsync is on for the two FIFO modes.
pub const fn vsync_enabled(mode: PresentMode) -> bool {
    mode.is_fifo()
}

/// FIFO pacing: `last + frame` is the earliest next present. A zero
/// `last_present_ns` means "nothing presented yet", which never sleeps
/// (`nvk_macos_layer_wsi.c:324-329`).
pub const fn fifo_sleep_us(last_present_ns: u64, now_ns: u64, frame_ns: u64) -> u64 {
    if last_present_ns == 0 {
        return 0;
    }
    let due = last_present_ns + frame_ns;
    if now_ns >= due {
        0
    } else {
        (due - now_ns) / 1000
    }
}

/// Display present rectangles (`nvk_macos_wsi.c:330-341`).
pub const fn display_present_rect(width: u32, height: u32) -> Rect2D {
    Rect2D::new(
        crate::vk::Offset2D { x: 0, y: 0 },
        crate::vk::Extent2D::new(width, height),
    )
}

/// Bounded FIFO queue with one stop marker slot.
#[derive(Clone, Debug)]
pub struct PresentQueue {
    capacity: usize,
    items: std::collections::VecDeque<u32>,
}

/// Push result when the queue is full.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct QueueFull;

/// Result of a non-blocking model pull.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pull {
    Item(u32),
    /// Empty and the caller asked for a zero timeout (`VK_NOT_READY`).
    NotReady,
    /// Empty and the caller asked to wait (`VK_TIMEOUT`).
    Timeout,
}

impl PresentQueue {
    /// `wsi_queue_init(&q, length)`.
    pub fn new(capacity: usize) -> Self {
        assert!(capacity > 0);
        Self {
            capacity,
            items: std::collections::VecDeque::with_capacity(capacity),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// `wsi_queue_push`; the C code asserts the queue is not full.
    pub fn push(&mut self, value: u32) -> Result<(), QueueFull> {
        if self.items.len() >= self.capacity {
            return Err(QueueFull);
        }
        self.items.push_back(value);
        Ok(())
    }

    pub fn pull(&mut self, timeout_ns: u64) -> Pull {
        if let Some(value) = self.items.pop_front() {
            return Pull::Item(value);
        }
        if timeout_ns == 0 {
            Pull::NotReady
        } else {
            Pull::Timeout
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
    }

    pub fn snapshot(&self) -> Vec<u32> {
        self.items.iter().copied().collect()
    }
}

/// `wsi_queue_pull` + `UINT32_MAX` stop handling in
/// `layer_swapchain_acquire_next_image` (`nvk_macos_layer_wsi.c:265-286`).
pub fn layer_acquire_from_queue(
    queue: &mut PresentQueue,
    timeout_ns: u64,
    thread_status: Option<PresentError>,
) -> Result<u32, AcquireError> {
    // The C code reads the atomic status before touching the queue.
    if let Some(error) = thread_status {
        return Err(error_to_acquire(error));
    }
    match queue.pull(timeout_ns) {
        Pull::Item(QUEUE_STOP) => {
            let _ = queue.push(QUEUE_STOP);
            Err(AcquireError::OutOfDate)
        }
        Pull::Item(value) => Ok(value),
        Pull::NotReady => Err(AcquireError::NotReady),
        Pull::Timeout => Err(AcquireError::Timeout),
    }
}

const fn error_to_acquire(error: PresentError) -> AcquireError {
    match error {
        PresentError::OutOfDate => AcquireError::OutOfDate,
        PresentError::LayerDestroyed => AcquireError::InvalidState,
        PresentError::InvalidState => AcquireError::InvalidState,
        PresentError::InvalidImage
        | PresentError::FenceWaitFailed
        | PresentError::SurfaceLost
        | PresentError::DeviceLost => AcquireError::DeviceLost,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_only_accepts_fifo() {
        assert_eq!(
            display_present_mode(PresentMode::Fifo),
            Ok(PresentMode::Fifo)
        );
        for mode in [
            PresentMode::Immediate,
            PresentMode::Mailbox,
            PresentMode::FifoRelaxed,
        ] {
            assert_eq!(
                display_present_mode(mode),
                Err(CreateError::PresentModeNotSupported)
            );
        }
    }

    #[test]
    fn layer_accepts_fifo_and_immediate() {
        assert_eq!(
            layer_present_mode(PresentMode::Immediate),
            Ok(PresentMode::Immediate)
        );
        assert_eq!(layer_present_mode(PresentMode::Fifo), Ok(PresentMode::Fifo));
        assert_eq!(
            layer_present_mode(PresentMode::Mailbox),
            Err(CreateError::PresentModeNotSupported)
        );
    }

    #[test]
    fn fallback_present_mode() {
        assert_eq!(
            wsi_present_mode(PresentMode::Immediate, &[PresentMode::Fifo]),
            PresentMode::Fifo
        );
        assert_eq!(
            wsi_present_mode(
                PresentMode::Immediate,
                &[PresentMode::Fifo, PresentMode::Immediate]
            ),
            PresentMode::Immediate
        );
        assert_eq!(
            wsi_present_mode(PresentMode::Mailbox, &[]),
            PresentMode::Fifo
        );
    }

    #[test]
    fn pacing_arithmetic() {
        assert_eq!(fifo_sleep_us(0, 1_000_000, LAYER_FRAME_NS), 0);
        assert_eq!(fifo_sleep_us(1_000_000, 11_000_000, LAYER_FRAME_NS), 6_666);
        assert_eq!(fifo_sleep_us(1_000_000, 18_000_000, LAYER_FRAME_NS), 0);
    }

    #[test]
    fn queue_roundtrip_and_stop() {
        let mut queue = PresentQueue::new(3);
        assert_eq!(queue.pull(0), Pull::NotReady);
        assert_eq!(queue.pull(1), Pull::Timeout);
        queue.push(4).unwrap();
        queue.push(QUEUE_STOP).unwrap();
        assert_eq!(queue.pull(0), Pull::Item(4));
        assert_eq!(queue.pull(0), Pull::Item(QUEUE_STOP));
        assert!(queue.is_empty());
        assert_eq!(queue.push(1), Ok(()));
        assert_eq!(queue.push(2), Ok(()));
        assert_eq!(queue.push(3), Ok(()));
        assert_eq!(queue.push(4), Err(QueueFull));
    }

    #[test]
    fn stopped_thread_reports_out_of_date() {
        let mut queue = PresentQueue::new(2);
        queue.push(QUEUE_STOP).unwrap();
        assert_eq!(
            layer_acquire_from_queue(&mut queue, 1_000, None),
            Err(AcquireError::OutOfDate)
        );
        assert_eq!(queue.len(), 1, "the marker is pushed back");
        let mut queue = PresentQueue::new(2);
        queue.push(QUEUE_STOP).unwrap();
        assert_eq!(
            layer_acquire_from_queue(&mut queue, 1_000, Some(PresentError::SurfaceLost)),
            Err(AcquireError::DeviceLost)
        );
    }
}
