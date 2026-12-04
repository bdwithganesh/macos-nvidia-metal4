//! macOS-specific NVK glue, ported from `C:\hw\src\drivers\nvidia-metal-drivers-macos\nvk-macos`.
//!
//! This crate is the non-Mesa part of the macOS NVK backend:
//!
//! * [`abi`] — the NVGspControl user-client ABI: selectors, exact scalar/struct
//!   layouts, reply decoding, kext version gating, VA bind-window arithmetic and
//!   the `IOConnectMapMemory64` type/flags rules.
//! * [`submit`] — selector-21 batching: chain validation, 64-segment batches,
//!   GPU semaphore acquire words and placement of cross-engine waits.
//! * [`display`] — `VK_KHR_display` surface capabilities and the zero-copy
//!   scan-out swapchain state machine (`shown[0]`/`shown[1]`, present queue).
//! * [`layer`] — `VK_EXT_metal_surface` windowed WSI: drawable-size changes,
//!   IOSurface rotation, FIFO pacing and the present-thread model.
//! * [`handles`] — CALayer/CAMetalLayer/NSWindow handle and lifetime rules.
//! * [`extensions`] — the complete macOS extension/feature gating delta.
//!
//! Everything is pure: no IOKit, no Metal, no Vulkan loader, no `unsafe`.
//! The platform boundaries are traits ([`abi::KextUserClient`],
//! [`layer::LayerContents`], [`wsi::WsiPlatform`]) so a shim performs the actual
//! calls and host tests exercise the exact bytes and state transitions.
//!
//! # Example
//!
//! ```
//! use nvk_macos_glue::display::{Blit, DisplaySwapchain, DisplaySwapchainCreate};
//! use nvk_macos_glue::vk::{Extent2D, Format};
//! use nvk_macos_glue::wsi::{FenceWait, MemoryKind, PresentCall};
//!
//! let mut chain = DisplaySwapchain::new(DisplaySwapchainCreate {
//!     format: Format::B8g8r8a8Unorm,
//!     extent: Extent2D::new(3840, 2160),
//!     min_image_count: 3,
//!     blit: Blit::None,
//! })
//! .unwrap();
//!
//! let image = chain.try_acquire().expect("first image");
//! chain
//!     .present(image, FenceWait::Signaled, MemoryKind::Vram, PresentCall::Accepted)
//!     .unwrap();
//! assert_eq!(chain.shown(), [-1, 0]);
//! ```

#![forbid(unsafe_code)]

pub mod abi;
pub mod display;
pub mod extensions;
pub mod handles;
pub mod layer;
pub mod submit;
pub mod vk;
pub mod wsi;

pub use abi::{
    ExecSegment, Kext, KextAbi, KextUserClient, MemAllocReply, MemInfoReply, PresentParams,
    Selector,
};
pub use display::{
    DisplayModeParameters, DisplaySwapchain, DisplaySwapchainCreate, SurfaceCapabilities,
};
pub use extensions::{KextEnv, MacOsFeatures, PlatformConfig};
pub use handles::{IosurfaceId, LayerKind, LayerRegistry, LayerSurface, LayerToken, WindowModel};
pub use layer::{LayerBackend, LayerContents, LayerSwapchain, LayerSwapchainCreate, StepOutcome};
pub use wsi::{AcquireError, CreateError, PresentError, PresentQueue, PresentStatus, WsiPlatform};
