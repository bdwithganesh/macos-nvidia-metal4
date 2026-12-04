//! Shared C ABI types from `shims/include/nv_common.h`.
//!
//! Every type here is a byte-for-byte mirror of the C declaration. `#[repr(C)]`
//! plus the same field order and widths gives the size/alignment the C compiler
//! produces; `tests/header_agreement.rs` asserts those sizes.
//!
//! No type in this module owns memory. Pointers that cross the boundary are
//! either opaque handles created by a `_create` call or caller-owned arrays
//! borrowed for one call.

use core::mem::size_of;

/// `NV_ABI_VERSION` (`nv_common.h`).
pub const NV_ABI_VERSION: u16 = 1;

// ---------------------------------------------------------------------------
// nv_status
// ---------------------------------------------------------------------------

/// `NV_OK`.
pub const NV_OK: i32 = 0;
/// `NV_ERR_BAD_ARGUMENT`: null pointer, bad enum, zero where non-zero is needed.
pub const NV_ERR_BAD_ARGUMENT: i32 = -1;
/// `NV_ERR_TRUNCATED`: parser input shorter than the header.
pub const NV_ERR_TRUNCATED: i32 = -2;
/// `NV_ERR_UNSUPPORTED`: valid but unimplemented path.
pub const NV_ERR_UNSUPPORTED: i32 = -3;
/// `NV_ERR_NO_SPACE`: capacity/quota/output buffer exhausted.
pub const NV_ERR_NO_SPACE: i32 = -4;
/// `NV_ERR_NOT_READY`: no ring is handed out for the engine.
pub const NV_ERR_NOT_READY: i32 = -5;
/// `NV_ERR_BUSY`: another client holds the runtime.
pub const NV_ERR_BUSY: i32 = -6;
/// `NV_ERR_NO_MEMORY`: allocation refusal.
pub const NV_ERR_NO_MEMORY: i32 = -7;
/// `NV_ERR_IO`: transport/MMIO/backend callback failure.
pub const NV_ERR_IO: i32 = -8;
/// `NV_ERR_CHECKSUM`: package/EDID integrity check failed.
pub const NV_ERR_CHECKSUM: i32 = -9;
/// `NV_ERR_RANGE`: address/length outside the allowed window.
pub const NV_ERR_RANGE: i32 = -10;
/// `NV_ERR_NOT_FOUND`: no fit, no victim, no free slot, no bounds.
pub const NV_ERR_NOT_FOUND: i32 = -11;
/// `NV_ERR_STATE`: call sequence or handle ownership violated.
pub const NV_ERR_STATE: i32 = -12;
/// `NV_ERR_ABI`: `hdr.size` mismatch.
pub const NV_ERR_ABI: i32 = -13;
/// `NV_ERR_HW`: GPU reported a fault.
pub const NV_ERR_HW: i32 = -14;
/// `NV_ERR_TIMEOUT`: fence/stall deadline.
pub const NV_ERR_TIMEOUT: i32 = -15;
/// `NV_ERR_PERMISSION`: non-admin selector / root receipt.
pub const NV_ERR_PERMISSION: i32 = -16;
/// `NV_ERR_FULL`: stamp queue / registry table full.
pub const NV_ERR_FULL: i32 = -17;
/// `NV_ERR_AGAIN`: transient, retry.
pub const NV_ERR_AGAIN: i32 = -18;

// ---------------------------------------------------------------------------
// nv_crate_id
// ---------------------------------------------------------------------------

/// `NV_CRATE_GSP_MEM`.
pub const NV_CRATE_GSP_MEM: u32 = 3;
/// `NV_CRATE_GSP_VA`.
pub const NV_CRATE_GSP_VA: u32 = 4;
/// `NV_CRATE_GSP_FIFO`.
pub const NV_CRATE_GSP_FIFO: u32 = 5;

// ---------------------------------------------------------------------------
// Value types
// ---------------------------------------------------------------------------

/// `nv_abi`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvAbi {
    /// In: `sizeof` the caller's struct. Out: `sizeof` the callee understood.
    pub size: u32,
    /// Out: [`NV_ABI_VERSION`].
    pub abi_version: u16,
    /// Out: reserved, 0.
    pub flags: u16,
    /// Out: `nv_crate_id`.
    pub crate_id: u32,
    /// Out: major<<16 | minor<<8 | patch.
    pub crate_version: u32,
}

/// `nv_span`: a half-open `[addr, addr + bytes)` range.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvSpan {
    /// Absolute physical/GPU address.
    pub addr: u64,
    /// Length in bytes.
    pub bytes: u64,
}

// Compile-time checks for the frozen value types. These mirror `nv_common.h`
// literally; a change here is an ABI break, not a refactor.
const _: () = assert!(size_of::<NvAbi>() == 16);
const _: () = assert!(size_of::<NvSpan>() == 16);

/// Crate version in the `nv_abi.crate_version` encoding.
///
/// Parsed at compile time from the workspace package version so the FFI layer
/// cannot disagree with `Cargo.toml`.
pub(crate) const CRATE_VERSION: u32 = (decimal(env!("CARGO_PKG_VERSION_MAJOR").as_bytes()) << 16)
    | (decimal(env!("CARGO_PKG_VERSION_MINOR").as_bytes()) << 8)
    | decimal(env!("CARGO_PKG_VERSION_PATCH").as_bytes());

const fn decimal(bytes: &[u8]) -> u32 {
    let mut value = 0u32;
    let mut index = 0usize;
    while index < bytes.len() {
        value = value * 10 + (bytes[index] - b'0') as u32;
        index += 1;
    }
    value
}

/// Builds the `nv_abi` header of an output struct `T`.
///
/// `size` is written as `sizeof(T)`, i.e. the size the callee understood, so a
/// newer shim can detect an older build (`nv_common.h` rule 3).
#[inline]
pub(crate) fn hdr_for<T>(crate_id: u32) -> NvAbi {
    NvAbi {
        size: size_of::<T>() as u32,
        abi_version: NV_ABI_VERSION,
        flags: 0,
        crate_id,
        crate_version: CRATE_VERSION,
    }
}

/// `*_abi_info` body, shared by the three headers.
pub(crate) fn abi_info(out: *mut NvAbi, crate_id: u32) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` is non-null and the C contract says it points to a writable
    // `nv_abi` (or a struct that begins with one). Only `size` is read before
    // the whole 16-byte header is overwritten.
    let out = unsafe { &mut *out };
    if out.size < size_of::<NvAbi>() as u32 {
        return NV_ERR_ABI;
    }
    *out = NvAbi {
        size: size_of::<NvAbi>() as u32,
        abi_version: NV_ABI_VERSION,
        flags: 0,
        crate_id,
        crate_version: CRATE_VERSION,
    };
    NV_OK
}

/// `true` when the caller declared an output header large enough for `T`.
///
/// v1 has no smaller prefix, so "below the version-1 prefix" is simply
/// "smaller than the struct this build knows". A larger size is accepted: the
/// wrapper only writes the fields it knows.
#[inline]
pub(crate) fn output_fits(hdr: &NvAbi, need: usize) -> bool {
    hdr.size as usize >= need
}

/// `true` when a const input header covers the version-1 prefix.
///
/// Const inputs cannot be written back (`hdr.size` is `const` in C), so the
/// wrapper only validates them.
#[inline]
pub(crate) fn input_covers<T>(hdr: &NvAbi) -> bool {
    hdr.size as usize >= size_of::<T>()
}

/// Rejects an element count that no C table can hold.
///
/// `nv_gsp_mem`'s object arrays are the kext's `GpuMem[]`, whose handle space is
/// `kMaxMem == 65534`; a larger count cannot name real slots and would force an
/// allocation proportional to an attacker-controlled `u32`.
#[inline]
pub(crate) fn checked_object_count(count: u32) -> Result<usize, i32> {
    if count > nvgsp_mem::MAX_OBJECTS {
        return Err(NV_ERR_RANGE);
    }
    Ok(count as usize)
}
