//! C ABI layer for the display, video and AIR Rust crates.
//!
//! This crate is the only place where the media headers may contain `unsafe`
//! at the C boundary: `nvgsp-display` is `#![deny(unsafe_code)]`,
//! `nvgsp-video` and `nvmtl-air` are `#![forbid(unsafe_code)]`. Everything
//! here is glue — pointer/size validation, opaque handles and the exact
//! `nv_status` mapping.
//!
//! # Scope
//!
//! Implemented end to end:
//!
//! * [`display`] — `shims/include/nv_gsp_display.h` (32 declared, 32 exported)
//! * [`video`]   — `shims/include/nv_gsp_video.h`   (30 declared, 29 exported)
//! * [`air`]     — `shims/include/nv_mtl_air.h`     (10 declared, 10 exported)
//!
//! [`inventory`] is the machine-readable list of declarations, exports and the
//! one deliberate gap (`nv_gsp_video_sem_release`, which needs arguments the
//! header does not carry; see `docs/PORT-nv-ffi-media.md` §4).
//!
//! # `no_std` status
//!
//! This crate uses `std` (the two handles with containers need `Vec`), which
//! is allowed by its contract. The three dependencies are allocation-free or
//! `alloc`-only; the staticlib this crate produces therefore still carries the
//! Rust allocator through `nvmtl-air` (the AIR handle copies names and the
//! function table). A kext link needs a `#[global_allocator]`; see
//! `shims/README.md` §3.
//!
//! # Panics
//!
//! No branch here can panic on caller input: every slice is created from a
//! checked length, every array index is bounded by a count that was clamped to
//! the array length, and no `unwrap` is used. With `panic = "abort"` (root
//! `[profile.release]`) a panic would abort rather than unwind across the C
//! boundary, but there is nothing to panic on.

#![deny(rust_2018_idioms, unused_qualifications)]
#![forbid(unsafe_op_in_unsafe_fn)]
#![allow(non_camel_case_types)]
// A C entry point cannot be marked `unsafe fn`: the caller is C. Every one of
// these functions validates its pointers before use; the lint only sees the
// signature, so it is allowed crate-wide with that contract stated here.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

pub mod air;
pub mod common;
pub mod display;
pub mod inventory;
pub mod video;

pub use common::{
    NV_ABI_VERSION, NV_CRATE_GSP_DISPLAY, NV_CRATE_GSP_VIDEO, NV_CRATE_MTL_AIR, NV_ERR_ABI,
    NV_ERR_AGAIN, NV_ERR_BAD_ARGUMENT, NV_ERR_BUSY, NV_ERR_CHECKSUM, NV_ERR_FULL, NV_ERR_HW,
    NV_ERR_IO, NV_ERR_NO_MEMORY, NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND, NV_ERR_NOT_READY,
    NV_ERR_PERMISSION, NV_ERR_RANGE, NV_ERR_STATE, NV_ERR_TIMEOUT, NV_ERR_TRUNCATED,
    NV_ERR_UNSUPPORTED, NV_OK, NvAbi, NvBuf, NvCbuf, NvRange,
};
