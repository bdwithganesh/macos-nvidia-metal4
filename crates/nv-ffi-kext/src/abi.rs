//! Byte-for-byte mirrors of `nv_common.h` plus the status and crate-id
//! constants every export uses.
//!
//! Only the value types the exported subset touches are mirrored here. A
//! `const _: () = assert!(...)` next to each struct pins the size the C
//! compiler produces for the declarations in `shims/include/nv_common.h` and
//! `shims/include/nv_gsp_*.h`.

use core::mem::size_of;

// ---------------------------------------------------------------------------
// nv_status
// ---------------------------------------------------------------------------

pub(crate) const NV_OK: i32 = 0;
pub(crate) const NV_ERR_BAD_ARGUMENT: i32 = -1;
pub(crate) const NV_ERR_TRUNCATED: i32 = -2;
pub(crate) const NV_ERR_UNSUPPORTED: i32 = -3;
pub(crate) const NV_ERR_NO_SPACE: i32 = -4;
pub(crate) const NV_ERR_NOT_READY: i32 = -5;
pub(crate) const NV_ERR_NO_MEMORY: i32 = -7;
pub(crate) const NV_ERR_RANGE: i32 = -10;
pub(crate) const NV_ERR_NOT_FOUND: i32 = -11;
pub(crate) const NV_ERR_STATE: i32 = -12;
pub(crate) const NV_ERR_ABI: i32 = -13;
pub(crate) const NV_ERR_FULL: i32 = -17;

// ---------------------------------------------------------------------------
// nv_crate_id
// ---------------------------------------------------------------------------

pub(crate) const NV_CRATE_GSP_FW: u32 = 1;
pub(crate) const NV_CRATE_GSP_MEM: u32 = 3;
pub(crate) const NV_CRATE_GSP_VA: u32 = 4;
pub(crate) const NV_CRATE_GSP_FIFO: u32 = 5;

/// `NV_ABI_VERSION`.
pub(crate) const NV_ABI_VERSION: u16 = 1;

/// Workspace version 0.1.0 in the `nv_abi.crate_version` encoding.
pub(crate) const CRATE_VERSION: u32 = 0x0001_0000;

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

/// `nv_span`: half-open range with an absolute base included.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvSpan {
    /// Absolute physical/GPU address.
    pub addr: u64,
    /// Length in bytes.
    pub bytes: u64,
}

const _: () = assert!(size_of::<NvAbi>() == 16);
const _: () = assert!(size_of::<NvSpan>() == 16);

/// Builds the `nv_abi` header written into an output struct `T`.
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

/// `true` when the caller's `hdr.size` covers all of `T`.
///
/// # Safety
///
/// `out` must be non-null and point to a readable `nv_abi` (rule 3 of
/// `nv_common.h`: the caller fills `hdr.size` before the first call).
#[inline]
pub(crate) unsafe fn out_covers<T>(out: *const NvAbi) -> bool {
    // SAFETY: guaranteed by the caller per the `# Safety` contract.
    unsafe { (*out).size as usize >= size_of::<T>() }
}

/// `*_abi_info` body shared by the three headers.
///
/// # Safety
///
/// `out` must be null or point to a writable `nv_abi`.
pub(crate) unsafe fn abi_info(out: *mut NvAbi, crate_id: u32) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null, writable per the caller contract. Only `size` is read
    // before the 16-byte header is overwritten.
    unsafe {
        if (*out).size < size_of::<NvAbi>() as u32 {
            return NV_ERR_ABI;
        }
        *out = NvAbi {
            size: size_of::<NvAbi>() as u32,
            abi_version: NV_ABI_VERSION,
            flags: 0,
            crate_id,
            crate_version: CRATE_VERSION,
        };
    }
    NV_OK
}
