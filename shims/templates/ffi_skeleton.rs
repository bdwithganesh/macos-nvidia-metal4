//! Skeleton for one crate's `extern "C"` wrapper.
//!
//! This file is illustrative only: it is not part of any crate and is not
//! compiled. It shows the pattern a `nv-ffi` shell crate would use for every
//! entry point in `shims/include/nv_*.h`.
//!
//! Rules demonstrated here:
//!   * `unsafe` lives only in this shell crate; the pure crate keeps
//!     `#![forbid(unsafe_code)]`.
//!   * one `#[no_mangle] pub extern "C"` per header declaration;
//!   * opaque handles are `Box<T>` behind a raw pointer;
//!   * errors map to the stable `nv_status` integers from `nv_common.h`;
//!   * no panic may cross the boundary: `catch_unwind` is not available with
//!     `panic=abort`, so every fallible step returns `Err` before any slice
//!     is indexed.

use core::ffi::c_char;
use core::ptr;
use core::slice;

// The pure crate. No changes to it are needed or allowed.
use nvgsp_gsp::control;
use nvgsp_gsp::msgq;

/// `nv_status` values, copied from `shims/include/nv_common.h`.
const NV_OK: i32 = 0;
const NV_ERR_BAD_ARGUMENT: i32 = -1;
const NV_ERR_NO_SPACE: i32 = -4;
const NV_ERR_ABI: i32 = -13;

#[repr(C)]
pub struct NvAbi {
    pub size: u32,
    pub abi_version: u16,
    pub flags: u16,
    pub crate_id: u32,
    pub crate_version: u32,
}

#[repr(C)]
pub struct NvCbuf {
    pub data: *const u8,
    pub len: usize,
}

#[repr(C)]
pub struct NvBuf {
    pub data: *mut u8,
    pub len: usize,
}

/// Opaque handle. `nv_gsp_control_queue` in the header.
pub struct NvGspControlQueue {
    write: u32,
}

#[inline]
unsafe fn cbuf<'a>(b: NvCbuf) -> Result<&'a [u8], i32> {
    if b.data.is_null() {
        return if b.len == 0 { Ok(&[]) } else { Err(NV_ERR_BAD_ARGUMENT) };
    }
    if b.len > isize::MAX as usize {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    Ok(slice::from_raw_parts(b.data, b.len))
}

#[inline]
unsafe fn buf<'a>(b: NvBuf) -> Result<&'a mut [u8], i32> {
    if b.data.is_null() {
        return if b.len == 0 { Ok(&mut []) } else { Err(NV_ERR_BAD_ARGUMENT) };
    }
    if b.len > isize::MAX as usize {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    Ok(slice::from_raw_parts_mut(b.data, b.len))
}

#[no_mangle]
pub extern "C" fn nv_gsp_control_abi_info(out: *mut NvAbi) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let dst = unsafe { &mut *out };
    if dst.size < core::mem::size_of::<NvAbi>() as u32 {
        return NV_ERR_ABI;
    }
    *dst = NvAbi {
        size: core::mem::size_of::<NvAbi>() as u32,
        abi_version: 1,
        flags: 0,
        crate_id: 2, // NV_CRATE_GSP_CONTROL
        crate_version: env!("CARGO_PKG_VERSION_MAJOR").parse().unwrap_or(0) << 16,
    };
    NV_OK
}

#[no_mangle]
pub extern "C" fn nv_gsp_control_function_count() -> i32 {
    22
}

#[no_mangle]
pub extern "C" fn nv_gsp_control_build(
    client: u32,
    object: u32,
    command: u32,
    params: NvCbuf,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let (Ok(params), Ok(out)) = (unsafe { cbuf(params) }, unsafe { buf(out) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    match control::build_control_into(out, client, object, command, params) {
        Ok(n) => {
            unsafe { *out_written = n as u64 };
            NV_OK
        }
        Err(control::Error::ShortBuffer { .. }) => NV_ERR_NO_SPACE,
        Err(_) => NV_ERR_BAD_ARGUMENT,
    }
}

#[no_mangle]
pub extern "C" fn nv_gsp_control_queue_create(write: u32, out: *mut *mut NvGspControlQueue) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let handle = Box::into_raw(Box::new(NvGspControlQueue { write }));
    unsafe { *out = handle };
    NV_OK
}

#[no_mangle]
pub extern "C" fn nv_gsp_control_queue_destroy(handle: *mut NvGspControlQueue) -> i32 {
    if handle.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    drop(unsafe { Box::from_raw(handle) });
    NV_OK
}

/// `msgq::plan_enqueue` is the pure decision; the wrapper only checks pointers.
#[no_mangle]
pub extern "C" fn nv_gsp_control_enqueue_plan(
    write: u32,
    tail: u32,
    record_bytes: u64,
    out_slot: *mut u32,
    out_elements: *mut u32,
) -> i32 {
    if out_slot.is_null() || out_elements.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match msgq::plan_enqueue(write, tail, record_bytes as usize) {
        Ok(plan) => {
            unsafe {
                *out_slot = plan.slot(0);
                *out_elements = plan.elements;
            }
            NV_OK
        }
        Err(_) => NV_ERR_NO_SPACE,
    }
}

/// C-string helper for the handful of `const char *` inputs.
#[inline]
unsafe fn cstr<'a>(p: *const c_char) -> Result<&'a str, i32> {
    if p.is_null() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    core::ffi::CStr::from_ptr(p)
        .to_str()
        .map_err(|_| NV_ERR_BAD_ARGUMENT)
}

#[no_mangle]
pub extern "C" fn nv_gsp_control_key_is_registry(key: *const c_char) -> i32 {
    match unsafe { cstr(key) } {
        Ok("NVGspControl-registry") => 1,
        Ok(_) => 0,
        Err(_) => NV_ERR_BAD_ARGUMENT,
    }
}
