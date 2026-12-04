//! Shared C ABI types from `shims/include/nv_common.h`.
//!
//! Every type here is a byte-for-byte mirror of the C declaration. The
//! `#[repr(C)]` layout plus the same field order and widths gives the same
//! size/alignment the C compiler produces; `tests/abi_calls.rs` asserts the
//! sizes the headers state and the sizes the C layout implies.
//!
//! No type in this module owns memory. `nv_buf`/`nv_cbuf` are the caller's
//! borrow for the duration of one call, which is what the helpers below
//! encode.

use core::mem::size_of;

/// `NV_ABI_VERSION` (`nv_common.h`).
pub const NV_ABI_VERSION: u16 = 1;

// ---------------------------------------------------------------------------
// nv_status
// ---------------------------------------------------------------------------

/// `NV_OK`.
pub const NV_OK: i32 = 0;
/// `NV_ERR_BAD_ARGUMENT`: null pointer, bad enum, size 0.
pub const NV_ERR_BAD_ARGUMENT: i32 = -1;
/// `NV_ERR_TRUNCATED`: parser input shorter than the header.
pub const NV_ERR_TRUNCATED: i32 = -2;
/// `NV_ERR_UNSUPPORTED`: valid but unimplemented path.
pub const NV_ERR_UNSUPPORTED: i32 = -3;
/// `NV_ERR_NO_SPACE`: output buffer too small / ring full.
pub const NV_ERR_NO_SPACE: i32 = -4;
/// `NV_ERR_NOT_READY`: runtime not booted, queue not linked.
pub const NV_ERR_NOT_READY: i32 = -5;
/// `NV_ERR_BUSY`: another client holds the runtime.
pub const NV_ERR_BUSY: i32 = -6;
/// `NV_ERR_NO_MEMORY`: allocation refusal.
pub const NV_ERR_NO_MEMORY: i32 = -7;
/// `NV_ERR_IO`: transport/MMIO failure.
pub const NV_ERR_IO: i32 = -8;
/// `NV_ERR_CHECKSUM`: EDID/package integrity check failed.
pub const NV_ERR_CHECKSUM: i32 = -9;
/// `NV_ERR_RANGE`: address/length outside the allowed window.
pub const NV_ERR_RANGE: i32 = -10;
/// `NV_ERR_NOT_FOUND`: no component/function/victim.
pub const NV_ERR_NOT_FOUND: i32 = -11;
/// `NV_ERR_STATE`: call sequence violated.
pub const NV_ERR_STATE: i32 = -12;
/// `NV_ERR_ABI`: `hdr.size`/version mismatch.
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

/// `NV_CRATE_GSP_FW`.
pub const NV_CRATE_GSP_FW: u32 = 1;
/// `NV_CRATE_GSP_CONTROL`.
pub const NV_CRATE_GSP_CONTROL: u32 = 2;
/// `NV_CRATE_MTL_CAPS`.
pub const NV_CRATE_MTL_CAPS: u32 = 9;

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

/// `nv_buf`: caller-owned writable output.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvBuf {
    /// May be NULL only when `len == 0`.
    pub data: *mut u8,
    /// Bytes available.
    pub len: usize,
}

/// `nv_cbuf`: caller-owned read-only input.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvCbuf {
    /// May be NULL only when `len == 0`.
    pub data: *const u8,
    /// Bytes readable.
    pub len: usize,
}

/// `nv_range`: half-open byte range relative to a base the call documents.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvRange {
    /// Offset from the documented base.
    pub offset: u64,
    /// Length in bytes.
    pub bytes: u64,
}

/// `nv_span`: half-open range with an absolute base included.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvSpan {
    /// Absolute physical/GPU address.
    pub addr: u64,
    /// Length in bytes.
    pub bytes: u64,
}

/// `nv_uuid`: 128-bit identity.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvUuid {
    /// Raw bytes.
    pub bytes: [u8; 16],
}

// Compile-time checks for the frozen value types. These mirror `nv_common.h`
// literally; a change here is an ABI break, not a refactor.
const _: () = assert!(size_of::<NvAbi>() == 16);
const _: () = assert!(size_of::<NvCbuf>() == 16);
const _: () = assert!(size_of::<NvBuf>() == 16);
const _: () = assert!(size_of::<NvRange>() == 16);
const _: () = assert!(size_of::<NvSpan>() == 16);
const _: () = assert!(size_of::<NvUuid>() == 16);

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
/// newer shim can detect an older build (`nv_common.h` rule 4).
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

/// Borrows an `nv_cbuf` as a slice.
///
/// Null with `len == 0` is the documented empty input and yields `&[]`; null
/// with a non-zero length, and a length no slice can represent, are refused.
///
/// # Safety
///
/// When `data` is non-null it must point to `len` readable bytes that stay
/// valid for the whole call. `nv_common.h` states this is the contract for
/// every `nv_cbuf` argument.
#[inline]
pub(crate) unsafe fn cbuf<'a>(buffer: NvCbuf) -> Result<&'a [u8], i32> {
    if buffer.data.is_null() {
        return if buffer.len == 0 {
            Ok(&[])
        } else {
            Err(NV_ERR_BAD_ARGUMENT)
        };
    }
    if buffer.len > isize::MAX as usize {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: guaranteed by the caller per the `# Safety` contract; null and
    // `isize::MAX` were rejected above, so the slice is well-formed.
    Ok(unsafe { core::slice::from_raw_parts(buffer.data, buffer.len) })
}

/// Borrows an `nv_buf` as a mutable slice.
///
/// # Safety
///
/// When `data` is non-null it must point to `len` writable bytes that stay
/// valid and unaliased for the whole call. `nv_common.h` states this is the
/// contract for every `nv_buf` argument.
#[inline]
pub(crate) unsafe fn buf<'a>(buffer: NvBuf) -> Result<&'a mut [u8], i32> {
    if buffer.data.is_null() {
        return if buffer.len == 0 {
            Ok(&mut [])
        } else {
            Err(NV_ERR_BAD_ARGUMENT)
        };
    }
    if buffer.len > isize::MAX as usize {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: guaranteed by the caller per the `# Safety` contract; null and
    // `isize::MAX` were rejected above, so the slice is well-formed.
    Ok(unsafe { core::slice::from_raw_parts_mut(buffer.data, buffer.len) })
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
