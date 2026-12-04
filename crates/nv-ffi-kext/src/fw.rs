//! The original three `nvgsp-fw` exports: ABI handshake, function count and a
//! read-only package validation. Unchanged in behaviour; moved out of
//! `lib.rs` when the mem/va/fifo modules were added.

use core::slice;

use crate::abi::{
    NV_ABI_VERSION, NV_CRATE_GSP_FW, NV_ERR_BAD_ARGUMENT, NV_ERR_TRUNCATED, NV_OK, NvAbi,
};

/// `nv_cbuf` from `shims/include/nv_common.h`.
#[repr(C)]
pub struct NvCbuf {
    pub data: *const u8,
    pub len: usize,
}

/// Size/version handshake, same contract as the user-space `nv_gsp_fw_abi_info`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_abi_info(out: *mut NvAbi) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: caller passed a non-null pointer to a writable nv_abi (header rule 3).
    unsafe {
        let needed = (*out).size;
        if needed < core::mem::size_of::<NvAbi>() as u32 {
            return NV_ERR_BAD_ARGUMENT;
        }
        (*out).abi_version = NV_ABI_VERSION;
        (*out).flags = 0;
        (*out).crate_id = NV_CRATE_GSP_FW;
        (*out).crate_version = crate::abi::CRATE_VERSION;
        (*out).size = core::mem::size_of::<NvAbi>() as u32;
    }
    NV_OK
}

/// Number of ABI functions exported by this kernel subset.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_function_count() -> i32 {
    3
}

/// Read-only firmware package validation: OK when the container parses,
/// TRUNCATED/BAD_ARGUMENT otherwise. No allocation, no hardware.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fw_kext_package_check(buf: NvCbuf) -> i32 {
    if buf.len == 0 || buf.data.is_null() {
        return NV_ERR_TRUNCATED;
    }
    // SAFETY: the caller guarantees [data, data+len) is readable (nv_cbuf rule).
    let bytes = unsafe { slice::from_raw_parts(buf.data, buf.len) };
    match nvgsp_fw::parse_package(bytes) {
        Ok(_) => NV_OK,
        Err(_) => NV_ERR_TRUNCATED,
    }
}
