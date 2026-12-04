//! C ABI layer for the NVIDIA driver crates.
//!
//! This crate is the only place in the workspace that may contain `unsafe` at
//! the C boundary: `nvgsp-fw` and `nvmtl-caps` are `#![forbid(unsafe_code)]`
//! and `nvgsp-gsp` is a pure codec crate. Everything here is glue —
//! pointer/size validation, `Box`-free opaque handles (none of the three
//! headers in this pass need one), and the exact `nv_status` mapping.
//!
//! # Scope of this pass
//!
//! Implemented end to end:
//!
//! * [`gsp_fw`]      — `shims/include/nv_gsp_fw.h`      (21 declared, 20 exported)
//! * [`gsp_control`] — `shims/include/nv_gsp_control.h` (22 declared, 22 exported)
//! * [`mtl_caps`]    — `shims/include/nv_mtl_caps.h`    (11 declared, 11 exported)
//!
//! [`inventory`] is the machine-readable list of declarations, exports and the
//! one deliberate gap (`nv_gsp_fw_fwsec_patch_frts`, which the header cannot
//! express; see `docs/PORT-nv-ffi.md` §3). The remaining twelve headers are
//! out of scope for this pass and are listed in the same document.
//!
//! # `no_std` status
//!
//! This crate is `#![no_std]` and never allocates itself. Two dependencies
//! still decide what a staticlib pulls in:
//!
//! * `nvgsp-gsp` uses `alloc` for its `Vec`-returning builders. The wrappers
//!   copy the result into the caller's buffer and drop the `Vec`, but the
//!   allocator symbols must resolve when the staticlib is linked. A kext build
//!   needs a `#[global_allocator]` (see `shims/README.md` §3).
//! * `nvmtl-caps` is not `no_std` today (its only `std` use is
//!   `PerProcessFlags::from_env`, which this ABI never calls). Linking the
//!   `mtl_caps` half into a kext therefore pulls in `std` until that crate
//!   grows a `no_std` gate. The GSP half is `std`-free.
//!
//! # Panics
//!
//! No branch in this crate can panic: no `unwrap`, no `expect`, no slice
//! indexing that a validated length does not bound. With `panic = "abort"`
//! (root `[profile.release]`) a panic would abort the kext rather than unwind
//! across the C boundary, but the rule is that there is nothing to panic on.

#![no_std]
#![deny(rust_2018_idioms, unused_qualifications)]
#![forbid(unsafe_op_in_unsafe_fn)]
#![allow(non_camel_case_types)]
// A C entry point cannot be marked `unsafe fn`: the caller is C. Every one of
// these functions validates its pointers before use; the lint only sees the
// signature, so it is allowed crate-wide with that contract stated here.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

pub mod common;
pub mod gsp_control;
pub mod gsp_fw;
pub mod inventory;
pub mod mtl_caps;

pub use common::{
    NV_ABI_VERSION, NV_CRATE_GSP_CONTROL, NV_CRATE_GSP_FW, NV_CRATE_MTL_CAPS, NV_ERR_ABI,
    NV_ERR_AGAIN, NV_ERR_BAD_ARGUMENT, NV_ERR_BUSY, NV_ERR_CHECKSUM, NV_ERR_FULL, NV_ERR_HW,
    NV_ERR_IO, NV_ERR_NO_MEMORY, NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND, NV_ERR_NOT_READY,
    NV_ERR_PERMISSION, NV_ERR_RANGE, NV_ERR_STATE, NV_ERR_TIMEOUT, NV_ERR_TRUNCATED,
    NV_ERR_UNSUPPORTED, NV_OK, NvAbi, NvBuf, NvCbuf, NvRange, NvSpan, NvUuid,
};
