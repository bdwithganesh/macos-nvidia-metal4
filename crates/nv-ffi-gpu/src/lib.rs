//! C ABI layer over `nvaccel` and `nvdisplay-native`.
//!
//! This crate is the glue for the two GPU headers:
//!
//! * [`accel`]   - `shims/include/nv_accel.h`   (42 declared, 42 exported)
//! * [`display`] - `shims/include/nv_display.h` (32 declared, 32 exported)
//!
//! [`inventory`] is the machine-readable declaration/export ledger, including
//! the 22 entries that carry a documented interpretation because the v1 header
//! cannot express a value shape or convention. No declaration is skipped;
//! `docs/PORT-nv-ffi-gpu.md` explains every caveat and the callback lifetime
//! rules.
//!
//! # Scope
//!
//! The crate contains pointer/size validation, the opaque-handle owners and the
//! callback adapters. Every decision comes from `nvaccel` or
//! `nvdisplay-native`; nothing here touches IOKit, MMIO, VRAM, AUX hardware or
//! the GSP transport, and no function makes a hardware claim.
//!
//! # Panics and allocation
//!
//! * There is no `unwrap`/`expect` and no indexing on caller-controlled
//!   lengths; a malformed argument is an `nv_status`, never a panic. Release
//!   builds inherit the workspace's `panic = "abort"`, so an unforeseen bug
//!   aborts instead of unwinding across the C boundary.
//! * `nvaccel` is `std`: property dictionaries and AGDC overrides allocate
//!   through the global allocator. A kext staticlib must provide one, exactly
//!   as `shims/README.md` §3 says for `nvgsp-gsp`.
//! * `nv_accel_start` interns the bundle version (the crate's
//!   `StartInputs::version` is `&'static str`); each distinct version is leaked
//!   once, bounded by the number of versions a process ever passes.
//!
//! # Threading
//!
//! Nothing here starts a thread or takes an internal lock (apart from the
//! version intern pool). A handle is not thread-safe: the caller serialises
//! calls with the kext's existing lock, as the C++ does.

#![deny(rust_2018_idioms, unused_qualifications)]
#![forbid(unsafe_op_in_unsafe_fn)]
#![allow(non_camel_case_types)]
// A C entry point cannot be an `unsafe fn` from C's point of view; the wrapper
// validates every pointer before use. The lint only inspects the signature.
#![allow(clippy::not_unsafe_ptr_arg_deref)]
// Each export is `unsafe extern "C"` for Rust callers, but its contract is the
// C header's: the module docs and every function doc state which pointers must
// be valid. A per-function `# Safety` section would repeat that 74 times.
#![allow(clippy::missing_safety_doc)]

pub mod accel;
pub mod common;
pub mod display;
pub mod inventory;

pub use common::{
    NV_ABI_VERSION, NV_CRATE_ACCEL, NV_CRATE_DISPLAY_NATIVE, NV_ERR_ABI, NV_ERR_AGAIN,
    NV_ERR_BAD_ARGUMENT, NV_ERR_BUSY, NV_ERR_CHECKSUM, NV_ERR_FULL, NV_ERR_HW, NV_ERR_IO,
    NV_ERR_NO_MEMORY, NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND, NV_ERR_NOT_READY, NV_ERR_PERMISSION,
    NV_ERR_RANGE, NV_ERR_STATE, NV_ERR_TIMEOUT, NV_ERR_TRUNCATED, NV_ERR_UNSUPPORTED, NV_OK, NvAbi,
    NvBuf, NvCbuf, NvRange, NvSpan, NvUuid,
};
