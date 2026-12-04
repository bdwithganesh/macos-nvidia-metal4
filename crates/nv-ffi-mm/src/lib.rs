//! C ABI layer for `nvgsp-mem`, `nvgsp-va` and `nvgsp-fifo`.
//!
//! This crate is the only place in this lane that may contain `unsafe` at the C
//! boundary: the three pure crates are `#![forbid(unsafe_code)]`.  Everything
//! here is glue — pointer/size validation, `Box`-backed opaque handles, the
//! exact `nv_status` mapping and struct marshalling.  No policy is
//! reimplemented: every decision comes from the crate call named in the
//! function's doc comment.
//!
//! # Scope of this pass
//!
//! | Module | Header | Declared | Exported | Missing |
//! |---|---|---:|---:|---:|
//! | [`mem`]  | `shims/include/nv_gsp_mem.h`  | 30 | 30 | 0 |
//! | [`va`]   | `shims/include/nv_gsp_va.h`   | 27 | 26 | 1 |
//! | [`fifo`] | `shims/include/nv_gsp_fifo.h` | 31 | 31 | 0 |
//! | **total** | | **88** | **87** | **1** |
//!
//! The single deferred symbol is `nv_gsp_va_owns_range`; the reason and the
//! unblocking ABI change are in [`inventory`] and
//! `docs/PORT-nv-ffi-mm.md` §4.3.  One export
//! (`nv_gsp_va_arena_unbind_owner`) carries a documented caveat because the
//! header's range-scoped signature and the crate's arena-wide `unbind_owner`
//! disagree; the wrapper implements the declared range operation.
//!
//! # ABI rules (from `nv_common.h`)
//!
//! 1. Every output struct that starts with `nv_abi` is validated
//!    (`hdr.size >= sizeof`) before a field is written and comes back with the
//!    size this build understood; a short header is `NV_ERR_ABI`.
//! 2. Const input structs with a header are validated the same way.
//! 3. Handles are opaque, created and destroyed by their own pair.  NULL is
//!    never valid.  A handle is only ever dereferenced inside the call that
//!    owns it.
//! 4. Buffers are caller-owned; nothing is allocated on the caller's behalf.
//!    The only internal allocations are bounded conversions of caller arrays
//!    (`Vec` of `VramObject`, at most `kMaxMem` entries; `Vec<bool>` of the
//!    slot table, at most `kMaxMem` bytes).
//! 5. Negative returns are `nv_status`; zero or positive values are counts or
//!    1/0 predicates.  No function returns success for work it did not do.
//!
//! # Panics
//!
//! There is no `unwrap`/`expect`/`panic!` and no indexing on a caller-controlled
//! length in this crate.  Every fallible step returns an error.  The exports
//! are plain `extern "C"` functions, for which Rust inserts the abort-on-unwind
//! shim, so even an unforeseen panic (for example an allocation failure) cannot
//! unwind into C.  `[profile.release]` additionally sets `panic = "abort"`.
//!
//! # Ring / scheduler aliasing
//!
//! `nv_gsp_fifo_scheduler` borrows the ring handles it was created with; see
//! [`fifo`] for the exact rule.  The caller must destroy the scheduler before
//! the rings, and must not use a ring from two threads while a scheduler call
//! is in flight.

#![deny(rust_2018_idioms, unused_qualifications)]
#![forbid(unsafe_op_in_unsafe_fn)]
#![allow(non_camel_case_types)]
// A C entry point cannot be marked `unsafe fn`: the caller is C. Every one of
// these functions validates its pointers before use; the lint only sees the
// signature, so it is allowed crate-wide with that contract stated here.
#![allow(clippy::not_unsafe_ptr_arg_deref)]

pub mod common;
pub mod fifo;
pub mod inventory;
pub mod mem;
pub mod va;

pub use common::{
    NV_ABI_VERSION, NV_CRATE_GSP_FIFO, NV_CRATE_GSP_MEM, NV_CRATE_GSP_VA, NV_ERR_ABI, NV_ERR_AGAIN,
    NV_ERR_BAD_ARGUMENT, NV_ERR_BUSY, NV_ERR_CHECKSUM, NV_ERR_FULL, NV_ERR_HW, NV_ERR_IO,
    NV_ERR_NO_MEMORY, NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND, NV_ERR_NOT_READY, NV_ERR_PERMISSION,
    NV_ERR_RANGE, NV_ERR_STATE, NV_ERR_TIMEOUT, NV_ERR_TRUNCATED, NV_ERR_UNSUPPORTED, NV_OK, NvAbi,
    NvSpan,
};
