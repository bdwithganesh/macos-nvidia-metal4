//! Safe, allocation-free port of the pure parsing/encoding logic under
//! `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVGspCore`.
//!
//! Everything here is derived from the C++ headers and the matching parsing
//! sites in `NVGspControl/NVGspControl.cpp`. Constants, field order, byte
//! offsets, masks and bounds checks are copied one-for-one; each check carries
//! the source line it came from. The crate is `#![no_std]` and never allocates:
//! parsers borrow the caller's buffers and encoders write into caller-provided
//! slices, exactly like the C++ (`parsePackage(..., PackageView (&views)[N])`,
//! `buildGmcInit(uint8_t *record, size_t capacity, ...)`).
//!
//! No `unsafe` is used. `repr(C)` layouts are declared for ABI parity and the
//! expected `size_of`/`offset_of` values are asserted at compile time, but all
//! byte access goes through explicit little-endian field reads/writes, so no
//! pointer casting (and therefore no `unsafe`) is required.
//!
//! Mapping of source files and deferred items is in `docs/PORT-nvgsp-fw.md`
//! (repo root).
//!
//! # Deferred (hardware-boundary, not pure parsing)
//! - `GspStaging::stage`, `BooterStaging::stage`, `FwsecStaging::stage` and
//!   `GspInitStaging::stage` as a whole: they allocate DMA buffers, sync them
//!   and program the GPU. Only their validation/patch cores are ported here
//!   ([`booter::BooterStagingPlan`], [`fwsec::FwsecStagingPlan`]).
//! - `executeFwsecFrts` / `executeBooterLoad` / `sec2DmaTransfer` register
//!   programming (the C++ `Io` template). Only the register constants and the
//!   sequencer interpreter (which is message-decode logic) are ported.

#![no_std]
#![forbid(unsafe_code)]
#![deny(rust_2018_idioms, unused_qualifications)]

pub mod booter;
pub mod fwsec;
pub mod gmc;
pub mod initargs;
pub mod initq;
pub mod package;
pub mod regs;
pub mod sequencer;
pub mod staging;
pub mod unload_blob;
mod util;
pub mod vbios;
pub mod wpr;

pub use booter::{BooterView, FalconLayout, FirmwareWrapperHeader, HsHeaderV2, parse_booter_load};
pub use fwsec::{FwsecDescV3, FwsecView, parse_fwsec_v3};
pub use gmc::{GmcHeader, build_gmc_init, parse_gmc_init_response, parse_gmc_mmu_notice615};
pub use package::{Package, PackageHeader, parse_package};
pub use vbios::{VbiosFwsecView, parse_vbios_fwsec};
pub use wpr::{FbLayout, WprMeta, build_ad103_wpr_meta, plan_ad103_fb_layout, radix_layout};

/// The user-supplied 570.144 AD10x Booter Unload image (empty when none was
/// provided at build time; see [`unload_blob`]).
pub use unload_blob::{UNLOAD_AD10X, unload_blob_available};
