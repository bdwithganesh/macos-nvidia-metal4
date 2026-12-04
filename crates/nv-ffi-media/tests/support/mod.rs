//! Shared test support: the `extern "C"` declarations of every export, the
//! generated name→address table, the BenQ EDID capture and a synthetic
//! metallib.
//!
//! The declarations are written by hand from `shims/include/*.h`, so a test
//! goes through the real C ABI rather than the safe Rust path.
//! `exported_symbols()` references every export, which forces the linker to
//! resolve each symbol from the rlib: a declaration that lost its
//! `#[unsafe(no_mangle)]` export fails the link.

#![allow(dead_code)]
// The handles are opaque to C: only pointers cross the ABI, so the layout of
// the decoder state behind them never matters. The lint cannot see that.
#![allow(improper_ctypes)]

use core::ffi::{c_char, c_void};

use nv_ffi_media::air::{NvMtlAirDefinesFn, NvMtlAirFunction, NvMtlAirKind, NvMtlAirMetallib};
use nv_ffi_media::common::{NvAbi, NvBuf, NvCbuf, NvRange};
use nv_ffi_media::display::{
    NvGspDisplayAuxParams, NvGspDisplayEdid, NvGspDisplayEdidStep, NvGspDisplayHeadMode,
    NvGspDisplayLink, NvGspDisplayTiming, NvGspDisplayVpll,
};
use nv_ffi_media::video::{
    NvGspVideoAddrs, NvGspVideoEncoder, NvGspVideoEngine, NvGspVideoH264, NvGspVideoHevc,
    NvGspVideoNvencAddrs, NvGspVideoPush, NvGspVideoSlice,
};

#[allow(non_snake_case)]
pub mod ffi {
    use super::*;

    unsafe extern "C" {
        // ----- nv_gsp_display.h ---------------------------------------------
        pub fn nv_gsp_display_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_gsp_display_function_count() -> i32;
        pub fn nv_gsp_display_edid_parse(bytes: NvCbuf, out: *mut NvGspDisplayEdid) -> i32;
        pub fn nv_gsp_display_edid_timing(
            info: *const NvGspDisplayEdid,
            index: u32,
            out: *mut NvGspDisplayTiming,
        ) -> i32;
        pub fn nv_gsp_display_edid_refresh(
            timing: *const NvGspDisplayTiming,
            out_fixed16: *mut u32,
            out_milli_hz: *mut u32,
        ) -> i32;
        pub fn nv_gsp_display_edid_dtd(
            descriptor: NvCbuf,
            source: u8,
            out: *mut NvGspDisplayTiming,
        ) -> i32;
        pub fn nv_gsp_display_edid_vic(vic: u8, out: *mut NvGspDisplayTiming) -> i32;
        pub fn nv_gsp_display_edid_have(
            info: *const NvGspDisplayEdid,
            timing: *const NvGspDisplayTiming,
            out_present: *mut u32,
        ) -> i32;
        pub fn nv_gsp_display_mode_validate(
            words: *const u32,
            link: *const NvGspDisplayLink,
            out: *mut NvGspDisplayHeadMode,
        ) -> i32;
        pub fn nv_gsp_display_mode_from_edid(
            timing: *const NvGspDisplayTiming,
            link: *const NvGspDisplayLink,
            out: *mut NvGspDisplayHeadMode,
        ) -> i32;
        pub fn nv_gsp_display_mode_vpll(pclk_hz: u64, out: *mut NvGspDisplayVpll) -> i32;
        pub fn nv_gsp_display_surface_valid(
            pitch: u32,
            width: u32,
            height: u32,
            format: u32,
            max_width: u32,
            max_height: u32,
            out_valid: *mut u32,
        ) -> i32;
        pub fn nv_gsp_display_surface_fits(
            h_active: u32,
            v_active: u32,
            out_fits: *mut u32,
            out_private: *mut u32,
        ) -> i32;
        pub fn nv_gsp_display_gamma_identity(out: NvBuf, out_words: *mut u32) -> i32;
        pub fn nv_gsp_display_gamma_from_planes(
            rgb: *const u16,
            count: u32,
            out: NvBuf,
            out_words: *mut u32,
        ) -> i32;
        pub fn nv_gsp_display_gamma_bytes(words: *const u32, word_count: u32, out: NvBuf) -> i32;
        pub fn nv_gsp_display_gamma_surface(
            native: i32,
            scratch_offset: u64,
            out_surface: *mut u64,
        ) -> i32;
        pub fn nv_gsp_display_cursor_pack(argb: *const u32, pixels: u32, out: NvBuf) -> i32;
        pub fn nv_gsp_display_cursor_control(hot_x: u32, hot_y: u32, out_control: *mut u32) -> i32;
        pub fn nv_gsp_display_cursor_move(x: i32, y: i32, out_word: *mut u32) -> i32;
        pub fn nv_gsp_display_dp_lanes(
            status: *const u8,
            out_trained: *mut u32,
            out_lane0: *mut u8,
            out_lane1: *mut u8,
        ) -> i32;
        pub fn nv_gsp_display_dp_edid_plan(
            out: *mut NvGspDisplayEdidStep,
            cap: u32,
            out_count: *mut u32,
        ) -> i32;
        pub fn nv_gsp_display_aux_dpcd_read(
            display_id: u32,
            address: u32,
            bytes: u32,
            out: *mut NvGspDisplayAuxParams,
        ) -> i32;
        pub fn nv_gsp_display_aux_dpcd_write(
            display_id: u32,
            address: u32,
            value: u8,
            out: *mut NvGspDisplayAuxParams,
        ) -> i32;
        pub fn nv_gsp_display_aux_edid_offset(
            display_id: u32,
            out: *mut NvGspDisplayAuxParams,
        ) -> i32;
        pub fn nv_gsp_display_aux_edid_read(
            display_id: u32,
            stop: i32,
            out: *mut NvGspDisplayAuxParams,
        ) -> i32;
        pub fn nv_gsp_display_aux_set_data(params: *mut NvGspDisplayAuxParams, data: NvCbuf)
        -> i32;
        pub fn nv_gsp_display_mode_method(
            offset: u32,
            snapshot: u32,
            mode: *const NvGspDisplayHeadMode,
            olut_enabled: i32,
            olut_csc_enabled: i32,
            out_value: *mut u32,
        ) -> i32;
        pub fn nv_gsp_display_stream(
            mode: *const NvGspDisplayHeadMode,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_display_imp(
            mode: *const NvGspDisplayHeadMode,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_display_ramht_hash(
            handle: u32,
            out_hash: *mut u32,
            out_slot: *mut u32,
        ) -> i32;
        pub fn nv_gsp_display_ramht_ctxdma(start: u64, end_bias: u64, out_words: *mut u32) -> i32;

        // ----- nv_gsp_video.h -----------------------------------------------
        pub fn nv_gsp_video_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_gsp_video_function_count() -> i32;
        pub fn nv_gsp_video_error_code(nv_status_value: i32) -> i32;
        pub fn nv_gsp_video_h264_create(out: *mut *mut NvGspVideoH264) -> i32;
        pub fn nv_gsp_video_h264_destroy(dec: *mut NvGspVideoH264) -> i32;
        pub fn nv_gsp_video_h264_param_nal(dec: *mut NvGspVideoH264, nal: NvCbuf) -> i32;
        pub fn nv_gsp_video_h264_set_addrs(
            dec: *mut NvGspVideoH264,
            addrs: *const NvGspVideoAddrs,
        ) -> i32;
        pub fn nv_gsp_video_h264_push_frame(
            dec: *mut NvGspVideoH264,
            bitstream: NvBuf,
            slices: *const NvGspVideoSlice,
            slice_count: u32,
            out_words: *mut u32,
            words_cap: u32,
            out: *mut NvGspVideoPush,
        ) -> i32;
        pub fn nv_gsp_video_h264_end(dec: *mut NvGspVideoH264) -> i32;
        pub fn nv_gsp_video_h264_depth(dec: *const NvGspVideoH264, out_depth: *mut u32) -> i32;
        pub fn nv_gsp_video_hevc_create(out: *mut *mut NvGspVideoHevc) -> i32;
        pub fn nv_gsp_video_hevc_destroy(dec: *mut NvGspVideoHevc) -> i32;
        pub fn nv_gsp_video_hevc_param_nal(dec: *mut NvGspVideoHevc, nal: NvCbuf) -> i32;
        pub fn nv_gsp_video_hevc_set_addrs(
            dec: *mut NvGspVideoHevc,
            addrs: *const NvGspVideoAddrs,
        ) -> i32;
        pub fn nv_gsp_video_hevc_push_frame(
            dec: *mut NvGspVideoHevc,
            bitstream: NvBuf,
            slices: *const NvGspVideoSlice,
            slice_count: u32,
            out_words: *mut u32,
            words_cap: u32,
            out: *mut NvGspVideoPush,
        ) -> i32;
        pub fn nv_gsp_video_hevc_end(dec: *mut NvGspVideoHevc) -> i32;
        pub fn nv_gsp_video_hevc_depth(dec: *const NvGspVideoHevc, out_depth: *mut u32) -> i32;
        pub fn nv_gsp_video_engine_descriptor(index: u32, out: *mut NvGspVideoEngine) -> i32;
        pub fn nv_gsp_video_channel_params(
            vaspace_handle: u32,
            userd_memory_handle: u32,
            gp_fifo_offset: u64,
            gp_fifo_entries: u32,
            engine_type: u32,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_video_falcon_promote(
            engine_type: u32,
            h_client: u32,
            chid: u32,
            h_channel: u32,
            phys: u64,
            va: u64,
            size: u64,
            variant: u32,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_video_object_params(
            engine_instance: u32,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_video_find_runlist(
            rows: *const u32,
            row_count: u32,
            dev_type: u32,
            inst: u32,
            out_runlist: *mut u32,
        ) -> i32;
        pub fn nv_gsp_video_chram_entry(chcfg: u32, chid: u32, out_entry: *mut u32) -> i32;
        pub fn nv_gsp_video_runlist_token(dbcfg: u32, chid: u32, out_token: *mut u32) -> i32;
        pub fn nv_gsp_video_encoder_create(out: *mut *mut NvGspVideoEncoder) -> i32;
        pub fn nv_gsp_video_encoder_destroy(enc: *mut NvGspVideoEncoder) -> i32;
        pub fn nv_gsp_video_encoder_configure(
            enc: *mut NvGspVideoEncoder,
            width: u32,
            height: u32,
            qp: u32,
            fps: u32,
            ipcm: u32,
            block_height: u32,
        ) -> i32;
        pub fn nv_gsp_video_encoder_push(
            enc: *mut NvGspVideoEncoder,
            picture: u32,
            fence: u32,
            addrs: *const NvGspVideoNvencAddrs,
            skip: u32,
            out_words: NvBuf,
            words_cap: u32,
            out_count: *mut u32,
        ) -> i32;
        pub fn nv_gsp_video_encoder_result(
            status: *const u8,
            status_len: usize,
            picture: u32,
            bitstream: *const u8,
            bitstream_len: usize,
            out_bytes: *mut u32,
            out_slices: *mut u32,
        ) -> i32;

        // ----- nv_mtl_air.h -------------------------------------------------
        pub fn nv_mtl_air_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_mtl_air_function_count() -> i32;
        pub fn nv_mtl_air_is_bitcode(bytes: NvCbuf, out_is: *mut u32) -> i32;
        pub fn nv_mtl_air_unwrap_bitcode(bytes: NvCbuf, out_module: *mut NvRange) -> i32;
        pub fn nv_mtl_air_cacheable(bytes: NvCbuf, out: *mut NvMtlAirKind) -> i32;
        pub fn nv_mtl_air_metallib_create(
            container: NvCbuf,
            out: *mut *mut NvMtlAirMetallib,
        ) -> i32;
        pub fn nv_mtl_air_metallib_destroy(lib: *mut NvMtlAirMetallib) -> i32;
        pub fn nv_mtl_air_metallib_count(lib: *const NvMtlAirMetallib, out_count: *mut u32) -> i32;
        pub fn nv_mtl_air_metallib_function(
            lib: *const NvMtlAirMetallib,
            index: u32,
            out: *mut NvMtlAirFunction,
        ) -> i32;
        pub fn nv_mtl_air_find_linked(
            container: NvCbuf,
            name: *const c_char,
            defines: NvMtlAirDefinesFn,
            ctx: *mut c_void,
            out_module: *mut NvRange,
        ) -> i32;
    }
}

macro_rules! sym {
    ($name:ident) => {
        (stringify!($name), ffi::$name as *const () as usize)
    };
}

/// Every export, by the exact symbol name from the headers. The one deferred
/// declaration (`nv_gsp_video_sem_release`) is deliberately absent.
pub fn exported_symbols() -> Vec<(&'static str, usize)> {
    vec![
        sym!(nv_gsp_display_abi_info),
        sym!(nv_gsp_display_function_count),
        sym!(nv_gsp_display_edid_parse),
        sym!(nv_gsp_display_edid_timing),
        sym!(nv_gsp_display_edid_refresh),
        sym!(nv_gsp_display_edid_dtd),
        sym!(nv_gsp_display_edid_vic),
        sym!(nv_gsp_display_edid_have),
        sym!(nv_gsp_display_mode_validate),
        sym!(nv_gsp_display_mode_from_edid),
        sym!(nv_gsp_display_mode_vpll),
        sym!(nv_gsp_display_surface_valid),
        sym!(nv_gsp_display_surface_fits),
        sym!(nv_gsp_display_gamma_identity),
        sym!(nv_gsp_display_gamma_from_planes),
        sym!(nv_gsp_display_gamma_bytes),
        sym!(nv_gsp_display_gamma_surface),
        sym!(nv_gsp_display_cursor_pack),
        sym!(nv_gsp_display_cursor_control),
        sym!(nv_gsp_display_cursor_move),
        sym!(nv_gsp_display_dp_lanes),
        sym!(nv_gsp_display_dp_edid_plan),
        sym!(nv_gsp_display_aux_dpcd_read),
        sym!(nv_gsp_display_aux_dpcd_write),
        sym!(nv_gsp_display_aux_edid_offset),
        sym!(nv_gsp_display_aux_edid_read),
        sym!(nv_gsp_display_aux_set_data),
        sym!(nv_gsp_display_mode_method),
        sym!(nv_gsp_display_stream),
        sym!(nv_gsp_display_imp),
        sym!(nv_gsp_display_ramht_hash),
        sym!(nv_gsp_display_ramht_ctxdma),
        sym!(nv_gsp_video_abi_info),
        sym!(nv_gsp_video_function_count),
        sym!(nv_gsp_video_error_code),
        sym!(nv_gsp_video_h264_create),
        sym!(nv_gsp_video_h264_destroy),
        sym!(nv_gsp_video_h264_param_nal),
        sym!(nv_gsp_video_h264_set_addrs),
        sym!(nv_gsp_video_h264_push_frame),
        sym!(nv_gsp_video_h264_end),
        sym!(nv_gsp_video_h264_depth),
        sym!(nv_gsp_video_hevc_create),
        sym!(nv_gsp_video_hevc_destroy),
        sym!(nv_gsp_video_hevc_param_nal),
        sym!(nv_gsp_video_hevc_set_addrs),
        sym!(nv_gsp_video_hevc_push_frame),
        sym!(nv_gsp_video_hevc_end),
        sym!(nv_gsp_video_hevc_depth),
        sym!(nv_gsp_video_engine_descriptor),
        sym!(nv_gsp_video_channel_params),
        sym!(nv_gsp_video_falcon_promote),
        sym!(nv_gsp_video_object_params),
        sym!(nv_gsp_video_find_runlist),
        sym!(nv_gsp_video_chram_entry),
        sym!(nv_gsp_video_runlist_token),
        sym!(nv_gsp_video_encoder_create),
        sym!(nv_gsp_video_encoder_destroy),
        sym!(nv_gsp_video_encoder_configure),
        sym!(nv_gsp_video_encoder_push),
        sym!(nv_gsp_video_encoder_result),
        sym!(nv_mtl_air_abi_info),
        sym!(nv_mtl_air_function_count),
        sym!(nv_mtl_air_is_bitcode),
        sym!(nv_mtl_air_unwrap_bitcode),
        sym!(nv_mtl_air_cacheable),
        sym!(nv_mtl_air_metallib_create),
        sym!(nv_mtl_air_metallib_destroy),
        sym!(nv_mtl_air_metallib_count),
        sym!(nv_mtl_air_metallib_function),
        sym!(nv_mtl_air_find_linked),
    ]
}

/// `nv_cbuf` over a byte slice.
pub fn cbuf(bytes: &[u8]) -> NvCbuf {
    NvCbuf {
        data: bytes.as_ptr(),
        len: bytes.len(),
    }
}

/// `nv_buf` over a mutable byte slice.
pub fn buf(bytes: &mut [u8]) -> NvBuf {
    NvBuf {
        data: bytes.as_mut_ptr(),
        len: bytes.len(),
    }
}

/// An empty `nv_cbuf` (NULL, 0), the header's "may be empty" form.
pub fn empty_cbuf() -> NvCbuf {
    NvCbuf {
        data: core::ptr::null(),
        len: 0,
    }
}

/// Writes a little-endian u32.
pub fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

/// Writes a little-endian u16.
pub fn put16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

/// Writes a little-endian u64.
pub fn put64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

/// Reads a little-endian u16.
pub fn get16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

/// Reads a little-endian u32.
pub fn get32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// The BenQ PD2705U 256-byte EDID captured over DP AUX, byte for byte from
/// `nvgsp-display/src/edid.rs` (source: `nvdisplay_edid_check.cpp`).
pub const BENQ_PD2705U: [u8; 256] = [
    0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x09, 0xd1, 0x39, 0x80, 0x45, 0x54, 0x00, 0x00,
    0x0a, 0x20, 0x01, 0x04, 0xb5, 0x3c, 0x22, 0x78, 0x3f, 0x28, 0x95, 0xa7, 0x55, 0x4e, 0xa3, 0x26,
    0x0f, 0x50, 0x54, 0xa5, 0x6b, 0x80, 0xd1, 0xc0, 0xb3, 0x00, 0xa9, 0xc0, 0x81, 0x80, 0x81, 0x00,
    0x81, 0xc0, 0x01, 0x01, 0x01, 0x01, 0x4d, 0xd0, 0x00, 0xa0, 0xf0, 0x70, 0x3e, 0x80, 0x30, 0x20,
    0x35, 0x00, 0x55, 0x50, 0x21, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00, 0xff, 0x00, 0x38, 0x33, 0x4e,
    0x30, 0x33, 0x39, 0x32, 0x30, 0x30, 0x31, 0x39, 0x0a, 0x20, 0x00, 0x00, 0x00, 0xfd, 0x00, 0x32,
    0x4c, 0x87, 0x87, 0x3c, 0x01, 0x0a, 0x20, 0x20, 0x20, 0x20, 0x20, 0x20, 0x00, 0x00, 0x00, 0xfc,
    0x00, 0x42, 0x65, 0x6e, 0x51, 0x20, 0x50, 0x44, 0x32, 0x37, 0x30, 0x35, 0x55, 0x0a, 0x01, 0xcc,
    0x02, 0x03, 0x45, 0xf1, 0x4f, 0x5d, 0x5e, 0x5f, 0x60, 0x61, 0x10, 0x1f, 0x22, 0x21, 0x20, 0x04,
    0x13, 0x12, 0x03, 0x01, 0x23, 0x09, 0x07, 0x07, 0x83, 0x01, 0x00, 0x00, 0xe2, 0x00, 0xcf, 0x6d,
    0x03, 0x0c, 0x00, 0x20, 0x00, 0x38, 0x78, 0x20, 0x00, 0x60, 0x01, 0x02, 0x03, 0x68, 0x1a, 0x00,
    0x00, 0x01, 0x01, 0x28, 0x3c, 0x00, 0xe3, 0x05, 0xc3, 0x01, 0xe3, 0x0f, 0x18, 0x00, 0xe6, 0x06,
    0x05, 0x01, 0x62, 0x62, 0x00, 0x56, 0x5e, 0x00, 0xa0, 0xa0, 0xa0, 0x29, 0x50, 0x30, 0x20, 0x35,
    0x00, 0x55, 0x50, 0x21, 0x00, 0x00, 0x1e, 0x4d, 0x6c, 0x80, 0xa0, 0x70, 0x70, 0x3e, 0x80, 0x30,
    0x20, 0x3a, 0x00, 0x55, 0x50, 0x21, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xf0,
];

fn tag(name: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + payload.len());
    out.extend_from_slice(name);
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Builds a plain `MTLB` container with one function whose module starts with
/// the LLVM bitcode magic. Layout is taken from `nvmtl_air::format`.
pub fn synthetic_metallib(name: &str, function_type: u8) -> Vec<u8> {
    let module = {
        let mut module = Vec::new();
        module.extend_from_slice(b"BC\xc0\xde");
        module.extend((0..60u8).map(|index| index.wrapping_mul(7)));
        module
    };
    let mut entry_tags = Vec::new();
    entry_tags.extend(tag(b"NAME", name.as_bytes()));
    entry_tags.extend(tag(b"TYPE", &[function_type]));
    entry_tags.extend(tag(b"HASH", &[0xab; 32]));
    entry_tags.extend(tag(b"MDSZ", &(module.len() as u64).to_le_bytes()));
    let mut offt = [0u8; 24];
    offt[16..24].copy_from_slice(&0u64.to_le_bytes());
    entry_tags.extend(tag(b"OFFT", &offt));

    let entry_len = 4 + entry_tags.len() + 4;
    let mut entries = Vec::new();
    entries.extend_from_slice(&(entry_len as u32).to_le_bytes());
    entries.extend_from_slice(&entry_tags);
    entries.extend_from_slice(b"ENDT");

    let header_len = 0x58usize;
    let list_offset = header_len;
    let list_len = entries.len();
    let bitcode_offset = list_offset + 4 + list_len;

    let mut data = vec![0u8; header_len];
    data[0..4].copy_from_slice(b"MTLB");
    put64(&mut data, 0x18, list_offset as u64);
    put64(&mut data, 0x20, list_len as u64);
    put64(&mut data, 0x48, bitcode_offset as u64);
    put64(&mut data, 0x50, module.len() as u64);
    data.extend_from_slice(&1u32.to_le_bytes());
    data.extend_from_slice(&entries);
    data.extend_from_slice(&module);
    data
}

/// Reads one of the video vectors the crate already ships.
pub fn read_video_fixture(name: &str) -> Vec<u8> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../nvgsp-video/tests/data")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

/// Reads the real `gfx.metallib` fixture from the AIR crate.
pub fn read_gfx_metallib() -> Vec<u8> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../nvmtl-air/tests/data/gfx.metallib");
    std::fs::read(&path).unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}
