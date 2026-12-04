//! `shims/include/nv_mtl_air.h` — the `nvmtl-air` C ABI.
//!
//! `nv_mtl_air_metallib` copies the parsed function table out of the crate's
//! `Metallib` (names, type, hash, module offset/size) and records each module
//! range relative to the container, so the handle does not borrow Rust
//! lifetimes. The header still requires the caller to keep the container bytes
//! alive for the handle's lifetime, because `nv_mtl_air_function.module` names
//! them.

use core::ffi::c_void;
use core::mem::size_of;

use nvmtl_air::{
    Error, Metallib, is_bitcode, is_cacheable_air, is_cacheable_metallib, is_function_bitcode,
    unwrap_bitcode,
};

use crate::common::{
    NV_CRATE_MTL_AIR, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_CHECKSUM, NV_ERR_NOT_FOUND,
    NV_ERR_RANGE, NV_ERR_TRUNCATED, NV_OK, NvAbi, NvCbuf, NvRange, abi_info, cbuf, cstr_bytes,
    hdr_for, output_fits,
};

/// `NV_MTL_AIR_MAX_NAME_BYTES`.
pub const NV_MTL_AIR_MAX_NAME_BYTES: usize = 256;
/// `NV_MTL_AIR_HASH_BYTES`.
pub const NV_MTL_AIR_HASH_BYTES: usize = 32;

/// `nv_mtl_air_function` (344 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvMtlAirFunction {
    /// ABI header.
    pub hdr: NvAbi,
    /// NUL-terminated UTF-8 name.
    pub name: [u8; NV_MTL_AIR_MAX_NAME_BYTES],
    /// Raw `TYPE` byte.
    pub function_type: u8,
    /// Reserved, zero.
    pub reserved0: [u8; 3],
    /// `HASH` payload.
    pub hash: [u8; NV_MTL_AIR_HASH_BYTES],
    /// Module offset from the bitcode section base.
    pub module_offset: u64,
    /// Module size.
    pub module_size: u64,
    /// Module range relative to the container.
    pub module: NvRange,
}

impl Default for NvMtlAirFunction {
    fn default() -> Self {
        Self {
            hdr: NvAbi::default(),
            name: [0; NV_MTL_AIR_MAX_NAME_BYTES],
            function_type: 0,
            reserved0: [0; 3],
            hash: [0; NV_MTL_AIR_HASH_BYTES],
            module_offset: 0,
            module_size: 0,
            module: NvRange::default(),
        }
    }
}

/// `nv_mtl_air_kind` (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvMtlAirKind {
    /// ABI header.
    pub hdr: NvAbi,
    /// `is_cacheable_metallib()`.
    pub metallib: u32,
    /// `is_cacheable_air()`.
    pub air: u32,
    /// `is_function_bitcode()`.
    pub function_bitcode: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

/// `nv_mtl_air_defines_fn`.
pub type NvMtlAirDefinesFn =
    Option<unsafe extern "C" fn(ctx: *mut c_void, module: *const u8, len: usize) -> i32>;

/// `nv_mtl_air_metallib`: parsed function table, names copied out.
#[repr(C)]
pub struct NvMtlAirMetallib {
    functions: Vec<NvMtlAirFunction>,
}

const _: () = assert!(size_of::<NvMtlAirFunction>() == 344);
const _: () = assert!(size_of::<NvMtlAirKind>() == 32);

fn air_error(error: Error) -> i32 {
    match error {
        Error::TooShort { .. } => NV_ERR_TRUNCATED,
        Error::NotMetallib
        | Error::UniversalWithoutAirSlice
        | Error::UniversalTableTruncated { .. }
        | Error::UniversalNestingTooDeep { .. }
        | Error::NotBitcode => NV_ERR_CHECKSUM,
        Error::SectionsOutOfRange { .. }
        | Error::FunctionCountTooLarge { .. }
        | Error::FunctionCountExceedsEntryRegion { .. }
        | Error::FunctionListTruncated { .. }
        | Error::FunctionEntryOutOfRange { .. }
        | Error::BadBitcodeRange { .. }
        | Error::WrapperOutOfRange { .. } => NV_ERR_RANGE,
    }
}

/// Byte offset of `module` inside `container`; both borrow the same buffer.
fn relative_range(container: &[u8], module: &[u8]) -> Result<NvRange, i32> {
    let base = container.as_ptr() as usize;
    let start = module.as_ptr() as usize;
    let Some(offset) = start.checked_sub(base) else {
        return Err(NV_ERR_CHECKSUM);
    };
    if offset > container.len() || module.len() > container.len() - offset {
        return Err(NV_ERR_CHECKSUM);
    }
    Ok(NvRange {
        offset: offset as u64,
        bytes: module.len() as u64,
    })
}

/// `NV_MTL_AIR_ABI_VERSION`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_air_abi_info(out: *mut NvAbi) -> i32 {
    abi_info(out, NV_CRATE_MTL_AIR)
}

/// Number of declarations in `nv_mtl_air.h` (10).
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_air_function_count() -> i32 {
    crate::inventory::MTL_AIR_DECLARED as i32
}

/// `is_bitcode()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_air_is_bitcode(bytes: NvCbuf, out_is: *mut u32) -> i32 {
    if out_is.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `bytes` is the caller's read-only input for this call.
    let bytes = match unsafe { cbuf(bytes) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    // SAFETY: `out_is` is non-null and writable.
    unsafe { *out_is = is_bitcode(bytes) as u32 };
    NV_OK
}

/// `unwrap_bitcode()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_air_unwrap_bitcode(bytes: NvCbuf, out_module: *mut NvRange) -> i32 {
    if out_module.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `bytes` is the caller's read-only input for this call.
    let bytes = match unsafe { cbuf(bytes) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    let module = match unwrap_bitcode(bytes) {
        Ok(module) => module,
        Err(error) => return air_error(error),
    };
    let range = match relative_range(bytes, module) {
        Ok(range) => range,
        Err(status) => return status,
    };
    // SAFETY: `out_module` is non-null and writable.
    unsafe { *out_module = range };
    NV_OK
}

/// `is_cacheable_metallib()` / `is_cacheable_air()` / `is_function_bitcode()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_air_cacheable(bytes: NvCbuf, out: *mut NvMtlAirKind) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `bytes` is the caller's read-only input for this call.
    let bytes = match unsafe { cbuf(bytes) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvMtlAirKind>()) {
        return NV_ERR_ABI;
    }
    *out = NvMtlAirKind {
        hdr: hdr_for::<NvMtlAirKind>(NV_CRATE_MTL_AIR),
        metallib: is_cacheable_metallib(bytes) as u32,
        air: is_cacheable_air(bytes) as u32,
        function_bitcode: is_function_bitcode(bytes) as u32,
        reserved: 0,
    };
    NV_OK
}

/// `Metallib::parse()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_air_metallib_create(
    container: NvCbuf,
    out: *mut *mut NvMtlAirMetallib,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` is non-null and writable; NULL is the failure value.
    unsafe { *out = core::ptr::null_mut() };
    // SAFETY: `container` is the caller's read-only input for this call.
    let container = match unsafe { cbuf(container) } {
        Ok(container) => container,
        Err(status) => return status,
    };
    let metallib = match Metallib::parse(container) {
        Ok(metallib) => metallib,
        Err(error) => return air_error(error),
    };
    let mut functions = Vec::new();
    for function in metallib.functions() {
        let module = match relative_range(container, function.module()) {
            Ok(module) => module,
            Err(status) => return status,
        };
        let mut name = [0u8; NV_MTL_AIR_MAX_NAME_BYTES];
        let bytes = function.name().as_bytes();
        let count = bytes.len().min(NV_MTL_AIR_MAX_NAME_BYTES - 1);
        name[..count].copy_from_slice(&bytes[..count]);
        functions.push(NvMtlAirFunction {
            hdr: hdr_for::<NvMtlAirFunction>(NV_CRATE_MTL_AIR),
            name,
            function_type: function.function_type(),
            reserved0: [0; 3],
            hash: *function.hash(),
            module_offset: function.module_offset(),
            module_size: function.module_size(),
            module,
        });
    }
    let handle = Box::new(NvMtlAirMetallib { functions });
    // SAFETY: `out` is non-null and writable; the Box is handed to the caller.
    unsafe { *out = Box::into_raw(handle) };
    NV_OK
}

/// Drops the `nv_mtl_air_metallib` handle.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_air_metallib_destroy(lib: *mut NvMtlAirMetallib) -> i32 {
    if lib.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `lib` came from `nv_mtl_air_metallib_create` and is consumed once.
    unsafe { drop(Box::from_raw(lib)) };
    NV_OK
}

/// `Metallib::functions().len()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_air_metallib_count(
    lib: *const NvMtlAirMetallib,
    out_count: *mut u32,
) -> i32 {
    if lib.is_null() || out_count.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `lib` is non-null and live for the call.
    let lib = unsafe { &*lib };
    // SAFETY: `out_count` is non-null and writable.
    unsafe { *out_count = lib.functions.len() as u32 };
    NV_OK
}

/// `Metallib::functions()[index]`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_air_metallib_function(
    lib: *const NvMtlAirMetallib,
    index: u32,
    out: *mut NvMtlAirFunction,
) -> i32 {
    if lib.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `lib` is non-null and live for the call.
    let lib = unsafe { &*lib };
    let Some(function) = lib.functions.get(index as usize) else {
        return NV_ERR_NOT_FOUND;
    };
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvMtlAirFunction>()) {
        return NV_ERR_ABI;
    }
    *out = *function;
    NV_OK
}

/// `find_linked_module()` with the caller's `defines` predicate.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_air_find_linked(
    container: NvCbuf,
    name: *const core::ffi::c_char,
    defines: NvMtlAirDefinesFn,
    ctx: *mut c_void,
    out_module: *mut NvRange,
) -> i32 {
    if out_module.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `container` is the caller's read-only input for this call.
    let container = match unsafe { cbuf(container) } {
        Ok(container) => container,
        Err(status) => return status,
    };
    // SAFETY: `name` is a NUL-terminated string per the header.
    let name = match unsafe { cstr_bytes(name) } {
        Ok(name) => name,
        Err(status) => return status,
    };
    // The crate compares `str` bytes; a non-UTF-8 name is not a symbol it can
    // represent, so it is refused instead of lossily converted.
    let Ok(name) = core::str::from_utf8(name) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    let Some(defines) = defines else {
        return NV_ERR_BAD_ARGUMENT;
    };
    let module = nvmtl_air::find_linked_module(container, name, |module| {
        // SAFETY: the callback and its `ctx` are the caller's; the module slice
        // is inside the container and lives for the call.
        unsafe { defines(ctx, module.as_ptr(), module.len()) != 0 }
    });
    let Some(module) = module else {
        return NV_ERR_NOT_FOUND;
    };
    let range = match relative_range(container, module) {
        Ok(range) => range,
        Err(status) => return status,
    };
    // SAFETY: `out_module` is non-null and writable.
    unsafe { *out_module = range };
    NV_OK
}
