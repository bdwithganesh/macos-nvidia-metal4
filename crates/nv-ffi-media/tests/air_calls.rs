//! Calls every `nv_mtl_air_*` export through the C ABI with the real
//! `gfx.metallib` fixture and synthetic plain/universal containers.

mod support;

use core::ffi::{c_char, c_void};
use core::mem::size_of;

use std::ffi::CString;

use nvmtl_air::{Metallib, find_linked_module};

use nv_ffi_media::air::{NvMtlAirFunction, NvMtlAirKind, NvMtlAirMetallib};
use nv_ffi_media::common::{
    NV_ERR_BAD_ARGUMENT, NV_ERR_CHECKSUM, NV_ERR_NOT_FOUND, NV_ERR_RANGE, NV_ERR_TRUNCATED, NV_OK,
    NvAbi, NvRange,
};

use support::ffi;

fn fresh_abi<T>(value: &mut T) {
    // SAFETY: every output struct begins with `nv_abi`.
    unsafe {
        let abi = value as *mut T as *mut NvAbi;
        (*abi).size = size_of::<T>() as u32;
        (*abi).abi_version = 0;
        (*abi).flags = 0;
        (*abi).crate_id = 0;
        (*abi).crate_version = 0;
    }
}

fn name_array(name: &str) -> [u8; 256] {
    let mut out = [0u8; 256];
    let bytes = name.as_bytes();
    let count = bytes.len().min(255);
    out[..count].copy_from_slice(&bytes[..count]);
    out
}

#[test]
fn abi_and_function_count() {
    let mut abi = NvAbi {
        size: 16,
        ..NvAbi::default()
    };
    // SAFETY: `abi` is writable.
    assert_eq!(unsafe { ffi::nv_mtl_air_abi_info(&mut abi) }, NV_OK);
    assert_eq!(abi.crate_id, 8);
    assert_eq!(abi.abi_version, 1);
    // SAFETY: null is the documented invalid argument.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_abi_info(core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: no pointer arguments.
    assert_eq!(unsafe { ffi::nv_mtl_air_function_count() }, 10);
}

#[test]
fn bitcode_identity_and_unwrap() {
    let plain = [0x42u8, 0x43, 0xc0, 0xde, 1, 2, 3, 4];
    let mut is = 7u32;
    // SAFETY: `is` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_is_bitcode(support::cbuf(&plain), &mut is) },
        NV_OK
    );
    assert_eq!(is, 1);

    let wrapper_magic = [0xdeu8, 0xc0, 0x17, 0x0b];
    // SAFETY: `is` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_is_bitcode(support::cbuf(&wrapper_magic), &mut is) },
        NV_OK
    );
    assert_eq!(is, 1, "the four-byte wrapper magic is bitcode identity");

    for bytes in [&b""[..], &b"BC"[..], &b"MTLB"[..]] {
        // SAFETY: `is` is writable.
        assert_eq!(
            unsafe { ffi::nv_mtl_air_is_bitcode(support::cbuf(bytes), &mut is) },
            NV_OK
        );
        assert_eq!(is, 0);
    }

    // A plain bitcode image maps to the whole buffer.
    let mut range = NvRange::default();
    // SAFETY: `range` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_unwrap_bitcode(support::cbuf(&plain), &mut range) },
        NV_OK
    );
    assert_eq!(
        range,
        NvRange {
            offset: 0,
            bytes: plain.len() as u64
        }
    );

    // A wrapper header is unwrapped; offset+size name the payload. The header
    // is 20 bytes: magic, version, offset, size, then four more bytes.
    let mut wrapped = Vec::new();
    wrapped.extend_from_slice(&[0xde, 0xc0, 0x17, 0x0b]);
    wrapped.extend_from_slice(&[0u8; 4]);
    wrapped.extend_from_slice(&20u32.to_le_bytes());
    wrapped.extend_from_slice(&(plain.len() as u32).to_le_bytes());
    wrapped.extend_from_slice(&[0u8; 4]);
    wrapped.extend_from_slice(&plain);
    // SAFETY: `range` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_unwrap_bitcode(support::cbuf(&wrapped), &mut range) },
        NV_OK
    );
    assert_eq!(
        range,
        NvRange {
            offset: 20,
            bytes: plain.len() as u64
        }
    );

    // offset + size past the image is a range error.
    let mut broken = wrapped.clone();
    support::put32(&mut broken, 12, 0xffff_ffff);
    // SAFETY: `range` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_unwrap_bitcode(support::cbuf(&broken), &mut range) },
        NV_ERR_RANGE
    );

    // Not bitcode at all.
    // SAFETY: `range` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_unwrap_bitcode(support::cbuf(b"not bitcode"), &mut range) },
        NV_ERR_CHECKSUM
    );
    // SAFETY: null output is refused.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_unwrap_bitcode(support::cbuf(&plain), core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn cache_gates() {
    let gfx = support::read_gfx_metallib();
    let mut kind = NvMtlAirKind::default();
    fresh_abi(&mut kind);
    // SAFETY: `kind` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_cacheable(support::cbuf(&gfx), &mut kind) },
        NV_OK
    );
    assert_eq!(kind.hdr.crate_id, 8);
    assert_eq!(kind.metallib, 1);
    assert_eq!(kind.air, 1);
    assert_eq!(kind.function_bitcode, 1);

    // Eight bytes is cacheable AIR but not a function bitcode (strict >8).
    let eight = [0u8; 8];
    // SAFETY: `kind` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_cacheable(support::cbuf(&eight), &mut kind) },
        NV_OK
    );
    assert_eq!(kind.metallib, 0);
    assert_eq!(kind.air, 1);
    assert_eq!(kind.function_bitcode, 0);

    // A 16-byte MTLB prefix passes the metallib gate without parsing.
    let mut mtlb = [0u8; 16];
    mtlb[..4].copy_from_slice(b"MTLB");
    // SAFETY: `kind` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_cacheable(support::cbuf(&mtlb), &mut kind) },
        NV_OK
    );
    assert_eq!(kind.metallib, 1);

    // SAFETY: null output is refused.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_cacheable(support::cbuf(&gfx), core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn metallib_handle_matches_the_crate() {
    let gfx = support::read_gfx_metallib();
    let expected = Metallib::parse(&gfx).expect("gfx.metallib parses");

    let mut lib: *mut NvMtlAirMetallib = core::ptr::null_mut();
    // SAFETY: `lib` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_create(support::cbuf(&gfx), &mut lib) },
        NV_OK
    );
    assert!(!lib.is_null());

    let mut count = 0u32;
    // SAFETY: handle and output are valid.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_count(lib, &mut count) },
        NV_OK
    );
    assert_eq!(count as usize, expected.len());

    for (index, function) in expected.functions().iter().enumerate() {
        let mut out = NvMtlAirFunction::default();
        fresh_abi(&mut out);
        // SAFETY: handle, index and output are valid.
        assert_eq!(
            unsafe { ffi::nv_mtl_air_metallib_function(lib, index as u32, &mut out) },
            NV_OK
        );
        assert_eq!(out.hdr.crate_id, 8);
        assert_eq!(&out.name, &name_array(function.name()));
        assert_eq!(out.function_type, function.function_type());
        assert_eq!(&out.hash, function.hash());
        assert_eq!(out.module_offset, function.module_offset());
        assert_eq!(out.module_size, function.module_size());
        let start = out.module.offset as usize;
        let end = start + out.module.bytes as usize;
        assert!(end <= gfx.len());
        assert_eq!(&gfx[start..end], function.module());
    }

    // Out-of-range index.
    let mut out = NvMtlAirFunction::default();
    // SAFETY: handle and output are valid; index is past the end.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_function(lib, count, &mut out) },
        NV_ERR_NOT_FOUND
    );

    // Destroy, then the null cases.
    // SAFETY: `lib` is a live handle.
    assert_eq!(unsafe { ffi::nv_mtl_air_metallib_destroy(lib) }, NV_OK);
    // SAFETY: null handle is refused.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_count(core::ptr::null(), &mut count) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle is refused.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_destroy(core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: `lib` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_create(support::cbuf(&gfx), core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn metallib_create_rejections_and_synthetic() {
    // Too short: fewer than the 0x58-byte header. A non-null sentinel proves
    // that a failed create clears the handle.
    let mut lib = core::ptr::NonNull::<NvMtlAirMetallib>::dangling().as_ptr();
    // SAFETY: `lib` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_create(support::cbuf(b"MTL"), &mut lib) },
        NV_ERR_TRUNCATED
    );
    assert!(lib.is_null(), "failure clears the handle");

    // Wrong magic.
    let mut not_mtlb = vec![0u8; 0x58];
    not_mtlb[0] = 0x42;
    // SAFETY: `lib` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_create(support::cbuf(&not_mtlb), &mut lib) },
        NV_ERR_CHECKSUM
    );

    // Synthetic container: one function, one module.
    let synthetic = support::synthetic_metallib("synthetic_fn", 2);
    let expected = Metallib::parse(&synthetic).expect("synthetic parses");
    assert_eq!(expected.len(), 1);
    // SAFETY: `lib` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_create(support::cbuf(&synthetic), &mut lib) },
        NV_OK
    );
    let mut out = NvMtlAirFunction::default();
    fresh_abi(&mut out);
    // SAFETY: handle and output are valid.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_function(lib, 0, &mut out) },
        NV_OK
    );
    assert_eq!(&out.name, &name_array("synthetic_fn"));
    assert_eq!(out.function_type, 2);
    assert_eq!(out.module_size, expected.functions()[0].module_size());
    assert_eq!(out.module_offset, 0);
    let start = out.module.offset as usize;
    let end = start + out.module.bytes as usize;
    assert_eq!(&synthetic[start..end], expected.functions()[0].module());
    assert!(synthetic[start..].starts_with(b"BC\xc0\xde"));
    // SAFETY: handle is live.
    assert_eq!(unsafe { ffi::nv_mtl_air_metallib_destroy(lib) }, NV_OK);

    // Universal wrapper around the same slice: offsets are container-relative.
    let mut universal = vec![0u8; 28];
    universal[0..4].copy_from_slice(&[0xca, 0xfe, 0xba, 0xbe]);
    universal[4..8].copy_from_slice(&1u32.to_be_bytes());
    universal[8..12].copy_from_slice(&0x0100_000cu32.to_be_bytes()); // x86_64
    universal[12..16].copy_from_slice(&0u32.to_be_bytes());
    universal[16..20].copy_from_slice(&28u32.to_be_bytes());
    universal[20..24].copy_from_slice(&(synthetic.len() as u32).to_be_bytes());
    universal[24..28].copy_from_slice(&0u32.to_be_bytes());
    universal.extend_from_slice(&synthetic);
    // SAFETY: `lib` is writable.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_create(support::cbuf(&universal), &mut lib) },
        NV_OK
    );
    // SAFETY: handle and output are valid.
    assert_eq!(
        unsafe { ffi::nv_mtl_air_metallib_function(lib, 0, &mut out) },
        NV_OK
    );
    let start = out.module.offset as usize;
    let end = start + out.module.bytes as usize;
    assert_eq!(&universal[start..end], expected.functions()[0].module());
    // SAFETY: handle is live.
    assert_eq!(unsafe { ffi::nv_mtl_air_metallib_destroy(lib) }, NV_OK);
}

unsafe extern "C" fn defines_always(_ctx: *mut c_void, _module: *const u8, _len: usize) -> i32 {
    1
}

struct Counting {
    calls: u32,
    first_len: usize,
}

unsafe extern "C" fn defines_count(ctx: *mut c_void, _module: *const u8, len: usize) -> i32 {
    // SAFETY: the test passes a live `Counting` for `ctx`.
    let ctx = unsafe { &mut *(ctx as *mut Counting) };
    if ctx.calls == 0 {
        ctx.first_len = len;
    }
    ctx.calls += 1;
    1
}

#[test]
fn linked_module_lookup() {
    let gfx = support::read_gfx_metallib();
    let parsed = Metallib::parse(&gfx).expect("gfx parses");
    let function = &parsed.functions()[0];
    let name = CString::new(function.name()).expect("name is NUL-free");

    // The crate's answer for the same predicate.
    let expected = find_linked_module(&gfx, function.name(), |_| true).expect("module");
    let mut range = NvRange::default();
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe {
            ffi::nv_mtl_air_find_linked(
                support::cbuf(&gfx),
                name.as_ptr() as *const c_char,
                Some(defines_always),
                core::ptr::null_mut(),
                &mut range,
            )
        },
        NV_OK
    );
    let start = range.offset as usize;
    let end = start + range.bytes as usize;
    assert_eq!(&gfx[start..end], expected);

    // The predicate is called in declaration order and stops at the first hit.
    let mut counting = Counting {
        calls: 0,
        first_len: 0,
    };
    // SAFETY: all pointers are valid; `counting` lives for the call.
    assert_eq!(
        unsafe {
            ffi::nv_mtl_air_find_linked(
                support::cbuf(&gfx),
                name.as_ptr() as *const c_char,
                Some(defines_count),
                &mut counting as *mut Counting as *mut c_void,
                &mut range,
            )
        },
        NV_OK
    );
    assert_eq!(counting.calls, 1);
    assert_eq!(counting.first_len, expected.len());

    // A name that does not occur anywhere is the fast reject.
    let missing = CString::new("no-such-symbol-anywhere").expect("name");
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe {
            ffi::nv_mtl_air_find_linked(
                support::cbuf(&gfx),
                missing.as_ptr(),
                Some(defines_always),
                core::ptr::null_mut(),
                &mut range,
            )
        },
        NV_ERR_NOT_FOUND
    );

    // Null name / null predicate / null output / non-UTF-8 name.
    // SAFETY: all pointer arguments are valid; the name is null.
    assert_eq!(
        unsafe {
            ffi::nv_mtl_air_find_linked(
                support::cbuf(&gfx),
                core::ptr::null(),
                Some(defines_always),
                core::ptr::null_mut(),
                &mut range,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null predicate is refused.
    assert_eq!(
        unsafe {
            ffi::nv_mtl_air_find_linked(
                support::cbuf(&gfx),
                name.as_ptr(),
                None,
                core::ptr::null_mut(),
                &mut range,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output is refused.
    assert_eq!(
        unsafe {
            ffi::nv_mtl_air_find_linked(
                support::cbuf(&gfx),
                name.as_ptr(),
                Some(defines_always),
                core::ptr::null_mut(),
                core::ptr::null_mut(),
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    let invalid = [0xffu8, 0xfe, 0];
    // SAFETY: the name is NUL-terminated but not UTF-8; refused before use.
    assert_eq!(
        unsafe {
            ffi::nv_mtl_air_find_linked(
                support::cbuf(&gfx),
                invalid.as_ptr() as *const c_char,
                Some(defines_always),
                core::ptr::null_mut(),
                &mut range,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );

    // Synthetic container: the module range points at the module inside it.
    let synthetic = support::synthetic_metallib("synthetic_fn", 4);
    let lookup = CString::new("synthetic_fn").expect("name");
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe {
            ffi::nv_mtl_air_find_linked(
                support::cbuf(&synthetic),
                lookup.as_ptr(),
                Some(defines_always),
                core::ptr::null_mut(),
                &mut range,
            )
        },
        NV_OK
    );
    let start = range.offset as usize;
    let end = start + range.bytes as usize;
    assert!(end <= synthetic.len());
    assert!(synthetic[start..].starts_with(b"BC\xc0\xde"));
    assert_eq!(range.bytes as usize, 64);
}
