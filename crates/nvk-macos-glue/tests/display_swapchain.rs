//! Golden state transitions of the `VK_KHR_display` swapchain.

use nvk_macos_glue::display::{
    AcquireStep, Blit, DISPLAY_FORMAT_TABLE, DISPLAY_HEIGHT, DISPLAY_MODE, DISPLAY_PRESENT_MODES,
    DISPLAY_REFRESH_MHZ, DISPLAY_WIDTH, MIN_PRESENT_INTERVAL, display_capabilities,
    display_plane_capabilities, display_surface_formats, display_surface_supports, wnd_format,
};
use nvk_macos_glue::display::{DisplaySwapchain, DisplaySwapchainCreate};
use nvk_macos_glue::vk::{CompositeAlpha, Extent2D, Format, ImageUsage, PresentMode};
use nvk_macos_glue::wsi::display_present_rect;
use nvk_macos_glue::wsi::{
    AcquireError, CreateError, FenceWait, MemoryKind, PresentCall, PresentError, TIMEOUT_INFINITE,
};

fn full() -> Extent2D {
    Extent2D::new(DISPLAY_WIDTH, DISPLAY_HEIGHT)
}

fn create(min_image_count: u32) -> DisplaySwapchainCreate {
    DisplaySwapchainCreate {
        format: Format::B8g8r8a8Unorm,
        extent: full(),
        min_image_count,
        blit: Blit::None,
    }
}

#[test]
fn surface_capabilities_are_the_source_values() {
    let caps = display_capabilities(ImageUsage::SAMPLED);
    assert_eq!(caps.min_image_count, 3);
    assert_eq!(caps.max_image_count, 8);
    assert_eq!(caps.current_extent, Extent2D::new(3840, 2160));
    assert_eq!(caps.min_image_extent, caps.current_extent);
    assert_eq!(caps.max_image_extent, caps.current_extent);
    assert_eq!(caps.max_image_array_layers, 1);
    assert_eq!(caps.composite_alpha, CompositeAlpha::Opaque);
    assert!(
        caps.supported_usage.contains(ImageUsage::COLOR_ATTACHMENT),
        "the display swapchain always adds color attachment usage"
    );
    assert!(!caps.supported_usage.contains(ImageUsage::TRANSFER_SRC));

    assert_eq!(DISPLAY_WIDTH, 3840);
    assert_eq!(DISPLAY_HEIGHT, 2160);
    assert_eq!(DISPLAY_REFRESH_MHZ, 60_000);
    assert_eq!(MIN_PRESENT_INTERVAL, 1);
    assert_eq!(DISPLAY_PRESENT_MODES, [PresentMode::Fifo]);
    assert!(display_surface_supports(0));
    assert!(display_surface_supports(7));
}

#[test]
fn format_table_golden() {
    assert_eq!(
        DISPLAY_FORMAT_TABLE,
        [
            (Format::B8g8r8a8Unorm, 0xCF),
            (Format::B8g8r8a8Srgb, 0xCF),
            (Format::R8g8b8a8Unorm, 0xD5),
            (Format::R8g8b8a8Srgb, 0xD5),
            (Format::A2b10g10r10UnormPack32, 0xD1),
        ]
    );
    assert_eq!(wnd_format(Format::B8g8r8a8Unorm), Some(0xCF));
    assert_eq!(wnd_format(Format::B8g8r8a8Srgb), Some(0xCF));
    assert_eq!(wnd_format(Format::R8g8b8a8Srgb), Some(0xD5));
    assert_eq!(wnd_format(Format::A2b10g10r10UnormPack32), Some(0xD1));

    let formats = display_surface_formats();
    assert_eq!(formats.len(), 5);
    assert!(
        formats
            .iter()
            .all(|(_, space)| matches!(space, nvk_macos_glue::vk::ColorSpace::SrgbNonlinear))
    );
}

#[test]
fn mode_and_plane_capabilities() {
    assert_eq!(DISPLAY_MODE.visible_width, 3840);
    assert_eq!(DISPLAY_MODE.refresh_mhz, 60_000);
    assert!(nvk_macos_glue::display::validate_display_mode(DISPLAY_MODE).is_ok());
    let mut wrong = DISPLAY_MODE;
    wrong.refresh_mhz = 0;
    assert_eq!(
        nvk_macos_glue::display::validate_display_mode(wrong),
        Err(CreateError::ExtentNotSupported)
    );

    let plane = display_plane_capabilities();
    assert!(plane.opaque);
    assert_eq!(plane.min_src_extent, full());
    assert_eq!(plane.max_src_position, (0, 0));
    assert_eq!(
        display_present_rect(DISPLAY_WIDTH, DISPLAY_HEIGHT).extent,
        full()
    );
}

#[test]
fn create_rules_match_source() {
    assert!(DisplaySwapchain::new(create(3)).is_ok());

    // num_images = MAX2(minImageCount, 3), no upper clamp in the C code.
    assert_eq!(DisplaySwapchain::new(create(0)).unwrap().image_count(), 3);
    assert_eq!(DisplaySwapchain::new(create(2)).unwrap().image_count(), 3);
    assert_eq!(DisplaySwapchain::new(create(9)).unwrap().image_count(), 9);

    let mut bad_format = create(3);
    bad_format.format = Format::R16g16b16a16Sfloat;
    assert_eq!(
        DisplaySwapchain::new(bad_format).unwrap_err(),
        CreateError::FormatNotSupported
    );

    let mut bad_extent = create(3);
    bad_extent.extent = Extent2D::new(1920, 1080);
    assert_eq!(
        DisplaySwapchain::new(bad_extent).unwrap_err(),
        CreateError::ExtentNotSupported
    );

    let mut blit = create(3);
    blit.blit = Blit::Other;
    assert_eq!(
        DisplaySwapchain::new(blit).unwrap_err(),
        CreateError::BlitRequired
    );
}

#[test]
fn triple_buffer_cycle_golden() {
    let mut chain = DisplaySwapchain::new(create(3)).unwrap();
    assert_eq!(chain.shown(), [-1, -1]);
    assert!(!chain.presented());

    assert_eq!(chain.try_acquire(), Some(0));
    assert_eq!(chain.try_acquire(), Some(1));
    assert_eq!(chain.try_acquire(), Some(2));
    assert_eq!(chain.try_acquire(), None, "all three held");

    chain
        .present(
            0,
            FenceWait::Signaled,
            MemoryKind::Vram,
            PresentCall::Accepted,
        )
        .unwrap();
    assert_eq!(chain.shown(), [-1, 0], "pending flip, nothing latched yet");
    assert!(chain.presented());
    assert!(chain.is_on_screen(0));
    assert_eq!(chain.try_acquire(), None);

    chain
        .present(
            1,
            FenceWait::Signaled,
            MemoryKind::Vram,
            PresentCall::Accepted,
        )
        .unwrap();
    assert_eq!(chain.shown(), [0, 1]);
    assert_eq!(chain.try_acquire(), None);

    chain
        .present(
            2,
            FenceWait::Signaled,
            MemoryKind::Vram,
            PresentCall::Accepted,
        )
        .unwrap();
    assert_eq!(chain.shown(), [1, 2]);
    assert_eq!(chain.try_acquire(), Some(0), "image 0 is free again");
    assert!(chain.is_busy(0));
}

#[test]
fn acquire_timeout_semantics() {
    let mut chain = DisplaySwapchain::new(create(3)).unwrap();
    for _ in 0..3 {
        assert!(chain.try_acquire().is_some());
    }
    assert_eq!(chain.acquire_step(0, 0), AcquireStep::NotReady);
    assert_eq!(
        chain.acquire_step(TIMEOUT_INFINITE, 0),
        AcquireStep::Wait { sleep_us: 100 }
    );
    assert_eq!(
        chain.acquire_step(1_000, 999),
        AcquireStep::Wait { sleep_us: 100 }
    );
    assert_eq!(chain.acquire_step(1_000, 1_000), AcquireStep::TimedOut);

    let mut waited = 0u64;
    assert_eq!(
        chain.acquire(1_000, 100, &mut waited),
        Err(AcquireError::Timeout)
    );
    assert!(waited >= 1_000);

    let mut waited = 0;
    assert_eq!(
        chain.acquire(0, 10, &mut waited),
        Err(AcquireError::NotReady)
    );

    let mut waited = 0;
    assert_eq!(
        chain.acquire(TIMEOUT_INFINITE, 3, &mut waited),
        Err(AcquireError::Stalled),
        "a blocking acquire cannot progress in a single-threaded model"
    );
}

#[test]
fn failed_present_releases_the_image_first() {
    let mut chain = DisplaySwapchain::new(create(3)).unwrap();
    let image = chain.try_acquire().unwrap();
    assert!(chain.is_busy(image));

    assert_eq!(
        chain.present(
            image,
            FenceWait::Failed,
            MemoryKind::Vram,
            PresentCall::Accepted
        ),
        Err(PresentError::FenceWaitFailed)
    );
    assert!(
        !chain.is_busy(image),
        "the image was released before the wait"
    );
    assert_eq!(chain.shown(), [-1, -1]);
    assert!(!chain.presented());
    assert_eq!(chain.try_acquire(), Some(image));

    assert_eq!(
        chain.present(
            image,
            FenceWait::Signaled,
            MemoryKind::System,
            PresentCall::Accepted
        ),
        Err(PresentError::SurfaceLost),
        "scan-out reads VRAM only"
    );
    assert_eq!(chain.shown(), [-1, -1]);

    assert_eq!(
        chain.present(
            image,
            FenceWait::Signaled,
            MemoryKind::Vram,
            PresentCall::BadArgument
        ),
        Err(PresentError::OutOfDate)
    );
    assert_eq!(
        chain.present(
            image,
            FenceWait::Signaled,
            MemoryKind::Vram,
            PresentCall::Failed
        ),
        Err(PresentError::SurfaceLost)
    );
    assert!(!chain.presented());
}

#[test]
fn present_rejects_invalid_image_and_destroyed_chain() {
    let mut chain = DisplaySwapchain::new(create(3)).unwrap();
    let image = chain.try_acquire().unwrap();
    assert_eq!(
        chain.present(
            3,
            FenceWait::Signaled,
            MemoryKind::Vram,
            PresentCall::Accepted
        ),
        Err(PresentError::InvalidImage)
    );
    assert!(chain.is_busy(image), "a rejected index changes nothing");

    chain.destroy();
    assert_eq!(
        chain.present(
            image,
            FenceWait::Signaled,
            MemoryKind::Vram,
            PresentCall::Accepted
        ),
        Err(PresentError::InvalidState)
    );
}

#[test]
fn destroy_hands_the_screen_back_before_freeing() {
    let mut never_presented = DisplaySwapchain::new(create(3)).unwrap();
    let report = never_presented.destroy();
    assert!(!report.present_stop);
    assert_eq!(report.destroyed_images, 3);
    assert!(!report.already_destroyed);
    assert!(never_presented.is_destroyed());

    let second = never_presented.destroy();
    assert!(second.already_destroyed);
    assert!(!second.present_stop);
    assert_eq!(second.destroyed_images, 0);

    let mut presented = DisplaySwapchain::new(create(3)).unwrap();
    let image = presented.try_acquire().unwrap();
    presented
        .present(
            image,
            FenceWait::Signaled,
            MemoryKind::Vram,
            PresentCall::Accepted,
        )
        .unwrap();
    let report = presented.destroy();
    assert!(report.present_stop, "selector 28 must run before free");
    assert_eq!(report.destroyed_images, 3);
}
