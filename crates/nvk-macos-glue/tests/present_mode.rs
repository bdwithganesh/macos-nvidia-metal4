//! Present-mode mapping, vsync/pacing policy and queue stop-marker semantics.

use nvk_macos_glue::abi::KernReturn;
use nvk_macos_glue::vk::PresentMode;
use nvk_macos_glue::wsi::{
    LAYER_FRAME_NS, PresentCall, PresentError, PresentQueue, Pull, QUEUE_STOP, TIMEOUT_INFINITE,
    display_present_mode, fifo_sleep_us, layer_acquire_from_queue, layer_present_mode,
    vsync_enabled, wsi_present_mode,
};

#[test]
fn display_accepts_only_fifo() {
    assert_eq!(
        display_present_mode(PresentMode::Fifo),
        Ok(PresentMode::Fifo)
    );
    for rejected in [
        PresentMode::Immediate,
        PresentMode::Mailbox,
        PresentMode::FifoRelaxed,
    ] {
        assert!(display_present_mode(rejected).is_err(), "{rejected:?}");
    }
}

#[test]
fn layer_accepts_fifo_and_immediate_only() {
    assert_eq!(layer_present_mode(PresentMode::Fifo), Ok(PresentMode::Fifo));
    assert_eq!(
        layer_present_mode(PresentMode::Immediate),
        Ok(PresentMode::Immediate)
    );
    assert!(layer_present_mode(PresentMode::Mailbox).is_err());
    assert!(layer_present_mode(PresentMode::FifoRelaxed).is_err());
}

#[test]
fn wsi_mode_selection_falls_back_to_fifo() {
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
        wsi_present_mode(PresentMode::FifoRelaxed, &[PresentMode::Fifo]),
        PresentMode::Fifo
    );
}

#[test]
fn vsync_is_on_for_fifo_modes() {
    assert!(vsync_enabled(PresentMode::Fifo));
    assert!(vsync_enabled(PresentMode::FifoRelaxed));
    assert!(!vsync_enabled(PresentMode::Immediate));
    assert!(!vsync_enabled(PresentMode::Mailbox));
}

#[test]
fn pacing_uses_the_rounded_60hz_interval() {
    assert_eq!(LAYER_FRAME_NS, 16_666_667);
    assert_eq!(fifo_sleep_us(0, 0, LAYER_FRAME_NS), 0);
    assert_eq!(fifo_sleep_us(0, 1_000_000_000, LAYER_FRAME_NS), 0);
    assert_eq!(fifo_sleep_us(1_000_000, 11_000_000, LAYER_FRAME_NS), 6_666);
    assert_eq!(
        fifo_sleep_us(1_000_000, 1_000_001, LAYER_FRAME_NS),
        16_666,
        "one microsecond after the last present still owes a full frame"
    );
    assert_eq!(fifo_sleep_us(1_000_000, 17_666_667, LAYER_FRAME_NS), 0);
}

#[test]
fn kext_present_result_mapping() {
    assert_eq!(
        PresentCall::from_kern_return(KernReturn::Success),
        PresentCall::Accepted
    );
    assert_eq!(
        PresentCall::from_kern_return(KernReturn::BadArgument),
        PresentCall::BadArgument
    );
    assert_eq!(
        PresentCall::from_kern_return(KernReturn::IoError),
        PresentCall::Failed
    );
    assert_eq!(PresentCall::Accepted.to_error(), None);
    assert_eq!(
        PresentCall::BadArgument.to_error(),
        Some(PresentError::OutOfDate)
    );
    assert_eq!(
        PresentCall::Failed.to_error(),
        Some(PresentError::SurfaceLost)
    );
}

#[test]
fn queue_stop_marker_is_pushed_back() {
    let mut queue = PresentQueue::new(2);
    queue.push(QUEUE_STOP).unwrap();
    assert_eq!(
        layer_acquire_from_queue(&mut queue, TIMEOUT_INFINITE, None),
        Err(nvk_macos_glue::wsi::AcquireError::OutOfDate)
    );
    assert_eq!(queue.len(), 1);
    assert_eq!(queue.pull(0), Pull::Item(QUEUE_STOP));

    let mut queue = PresentQueue::new(2);
    assert_eq!(queue.pull(0), Pull::NotReady);
    assert_eq!(queue.pull(1), Pull::Timeout);

    let mut queue = PresentQueue::new(2);
    queue.push(7).unwrap();
    assert_eq!(layer_acquire_from_queue(&mut queue, 0, None), Ok(7));
}

fn surface_report(platform: &dyn nvk_macos_glue::wsi::WsiPlatform) -> (usize, usize, u32, u32) {
    let formats = platform.surface_formats().len();
    let modes = platform.present_modes().len();
    let caps = platform.capabilities(nvk_macos_glue::vk::ImageUsage::SAMPLED);
    assert!(platform.surface_supported(0));
    assert_eq!(platform.present_rectangles().len(), 1);
    (
        formats,
        modes,
        caps.current_extent.width,
        caps.current_extent.height,
    )
}

#[test]
fn wsi_platform_trait_covers_both_backends() {
    use nvk_macos_glue::display::DisplayBackend;
    use nvk_macos_glue::layer::LayerBackend;

    assert_eq!(surface_report(&DisplayBackend), (5, 1, 3840, 2160));
    assert_eq!(
        surface_report(&LayerBackend {
            extent: nvk_macos_glue::vk::Extent2D::new(1280, 720)
        }),
        (2, 2, 1280, 720)
    );
}
