//! `shims/include/nv_gsp_video.h` — the `nvgsp-video` C ABI.
//!
//! Handles own the decoder/encoder state plus the address set and the
//! `Layout` the crate derives from the active SPS, exactly as `SHIMS.md` §3.7
//! describes. `*_push_frame` is the composition the C++ also performs:
//! `param_nal` (by the caller) → `begin` → `Stream::begin/slice/end` → `push`.
//! The caller-owned DMA block is the `nv_buf` argument; the method stream is
//! the separate `out_words`/`words_cap` pair.
//!
//! One declaration is deferred: `nv_gsp_video_sem_release` cannot be expressed
//! by the header (no subchannel/object class). See [`crate::inventory`].

use core::mem::size_of;

use nvgsp_video::Error;
use nvgsp_video::engine;
use nvgsp_video::h264::{
    self, Addrs as H264Addrs, H264Decoder, NVDEC_IN_BITSTREAM, PUSH_WORDS as H264_PUSH_WORDS,
    PicSetup as H264Setup, Stream, layout_for as h264_layout_for, parse_slice as h264_parse_slice,
};
use nvgsp_video::hevc::{
    self, HevcDecoder, NVDEC_HEVC_IN_SCALING, NVDEC_HEVC_IN_TILES, PUSH_WORDS as HEVC_PUSH_WORDS,
    PicSetup as HevcSetup, TILES_BYTES, layout_for as hevc_layout_for,
    parse_slice as hevc_parse_slice,
};
use nvgsp_video::nal::Nal;
use nvgsp_video::nvenc::{self, Config as EncoderConfig, Layout as EncoderLayout, PushSkip};

use crate::common::{
    NV_CRATE_GSP_VIDEO, NV_ERR_ABI, NV_ERR_AGAIN, NV_ERR_BAD_ARGUMENT, NV_ERR_NO_MEMORY,
    NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND, NV_ERR_RANGE, NV_ERR_STATE, NV_ERR_TRUNCATED,
    NV_ERR_UNSUPPORTED, NV_OK, NvAbi, NvBuf, NvCbuf, abi_info, buf, cbuf, hdr_for, input_covers,
    output_fits, slice,
};

/// `NV_GSP_VIDEO_H264_SURFACES`.
pub const NV_GSP_VIDEO_H264_SURFACES: usize = 17;
/// `NV_GSP_VIDEO_HEVC_SURFACES`.
pub const NV_GSP_VIDEO_HEVC_SURFACES: usize = 16;
/// `NV_GSP_VIDEO_MAX_SLICES`.
pub const NV_GSP_VIDEO_MAX_SLICES: u32 = 4095;
/// `NV_GSP_VIDEO_H264_PUSH_WORDS`.
pub const NV_GSP_VIDEO_H264_PUSH_WORDS: usize = 78;
/// `NV_GSP_VIDEO_HEVC_PUSH_WORDS`.
pub const NV_GSP_VIDEO_HEVC_PUSH_WORDS: usize = 74;
/// `NV_GSP_VIDEO_NVENC_PUSH_WORDS`.
pub const NV_GSP_VIDEO_NVENC_PUSH_WORDS: usize = 52;
/// `NV_GSP_VIDEO_PROMOTE_BYTES`.
pub const NV_GSP_VIDEO_PROMOTE_BYTES: usize = 560;
/// `NV_GSP_VIDEO_CHANNEL_PARAMS_BYTES`.
pub const NV_GSP_VIDEO_CHANNEL_PARAMS_BYTES: usize = 368;

// ---------------------------------------------------------------------------
// ABI images
// ---------------------------------------------------------------------------

/// `nv_gsp_video_addrs` (192 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspVideoAddrs {
    /// ABI header.
    pub hdr: NvAbi,
    /// Input DMA block.
    pub in_va: u64,
    /// Co-located motion buffer.
    pub coloc_va: u64,
    /// MB histogram buffer.
    pub mbhist_va: u64,
    /// History buffer.
    pub history_va: u64,
    /// Picture surfaces (17; HEVC uses the first 16).
    pub surface_va: [u64; NV_GSP_VIDEO_H264_SURFACES],
    /// Subchannel.
    pub subch: u32,
    /// Object class (`NVC9B0`).
    pub obj_class: u32,
}

impl Default for NvGspVideoAddrs {
    fn default() -> Self {
        Self {
            hdr: NvAbi::default(),
            in_va: 0,
            coloc_va: 0,
            mbhist_va: 0,
            history_va: 0,
            surface_va: [0; NV_GSP_VIDEO_H264_SURFACES],
            subch: 0,
            obj_class: 0,
        }
    }
}

/// `nv_gsp_video_nvenc_addrs` (96 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspVideoNvencAddrs {
    /// ABI header.
    pub hdr: NvAbi,
    /// 512-byte picture setup.
    pub setup: u64,
    /// Status block.
    pub status: u64,
    /// Bitstream output.
    pub bitstream: u64,
    /// Input surface.
    pub input: u64,
    /// Reconstruction surface.
    pub recon: u64,
    /// History buffer.
    pub history: u64,
    /// Co-located buffer.
    pub coloc: u64,
    /// Scratch buffer.
    pub scratch: u64,
    /// ME predictor buffer.
    pub mepred: u64,
    /// Subchannel.
    pub subchannel: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

/// `nv_gsp_video_slice` (16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspVideoSlice {
    /// NAL bytes (the leading start code is tolerated).
    pub data: *const u8,
    /// Byte length.
    pub len: usize,
}

/// `nv_gsp_video_engine` (48 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspVideoEngine {
    /// ABI header.
    pub hdr: NvAbi,
    /// NUL-terminated name.
    pub name: [u8; 8],
    /// `NV2080_ENGINE_TYPE_*`.
    pub engine_type: u32,
    /// `NVC9B0` / `NVC9B7` / `NVC9FA`.
    pub obj_class: u32,
    /// `ENGDESCRIPTOR`.
    pub eng_desc: u32,
    /// RM handle base.
    pub handle_base: u32,
    /// Channel id.
    pub chid: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

/// `nv_gsp_video_push` (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspVideoPush {
    /// ABI header.
    pub hdr: NvAbi,
    /// Method dwords written.
    pub words: u32,
    /// Picture surface index.
    pub surface: i32,
    /// Fence value encoded in the stream.
    pub fence: u32,
    /// Reserved, zero.
    pub reserved: u32,
}

const _: () = assert!(size_of::<NvGspVideoAddrs>() == 192);
const _: () = assert!(size_of::<NvGspVideoNvencAddrs>() == 96);
const _: () = assert!(size_of::<NvGspVideoSlice>() == 16);
const _: () = assert!(size_of::<NvGspVideoEngine>() == 48);
const _: () = assert!(size_of::<NvGspVideoPush>() == 32);

// ---------------------------------------------------------------------------
// Opaque handles
// ---------------------------------------------------------------------------

/// `nv_gsp_video_h264`.
#[repr(C)]
pub struct NvGspVideoH264 {
    dec: H264Decoder,
    addrs: Option<H264Addrs>,
}

/// `nv_gsp_video_hevc`.
#[repr(C)]
pub struct NvGspVideoHevc {
    dec: HevcDecoder,
    addrs: Option<hevc::Addrs>,
}

/// `nv_gsp_video_encoder`.
#[repr(C)]
pub struct NvGspVideoEncoder {
    config: Option<EncoderConfig>,
    layout: Option<EncoderLayout>,
}

// ---------------------------------------------------------------------------
// Mappings
// ---------------------------------------------------------------------------

fn video_error(error: Error) -> i32 {
    match error {
        Error::Truncated => NV_ERR_TRUNCATED,
        Error::OutOfRange | Error::TooLarge => NV_ERR_RANGE,
        Error::Unsupported | Error::Field | Error::Format => NV_ERR_UNSUPPORTED,
        Error::NoSpace => NV_ERR_NO_SPACE,
        Error::NoSurface => NV_ERR_NO_MEMORY,
        Error::Param => NV_ERR_BAD_ARGUMENT,
        // NVDEC_HEVC_SKIP is a status, not a failure: there is no picture in
        // flight to report, so the caller is told to skip and retry.
        Error::Skipped => NV_ERR_AGAIN,
    }
}

/// Removes one Annex B start code, if present.
fn strip_start_code(data: &[u8]) -> &[u8] {
    if data.len() >= 4 && data[..4] == [0, 0, 0, 1] {
        &data[4..]
    } else if data.len() >= 3 && data[..3] == [0, 0, 1] {
        &data[3..]
    } else {
        data
    }
}

fn h264_nal(data: &[u8]) -> Result<Nal<'_>, i32> {
    let data = strip_start_code(data);
    let Some(&header) = data.first() else {
        return Err(NV_ERR_BAD_ARGUMENT);
    };
    Ok(Nal {
        data,
        nal_type: header & 0x1f,
        ref_idc: (header >> 5) & 3,
    })
}

fn hevc_nal_data(data: &[u8]) -> Result<&[u8], i32> {
    let data = strip_start_code(data);
    if data.len() < 2 {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    Ok(data)
}

/// Borrows one `nv_gsp_video_slice` payload.
///
/// # Safety
///
/// The `nv_gsp_video_slice` array has already been borrowed; each element's
/// `data` must point to `len` readable bytes for the call.
unsafe fn slice_payload<'a>(entry: &NvGspVideoSlice) -> Result<&'a [u8], i32> {
    // SAFETY: caller contract, forwarded.
    unsafe { slice(entry.data, entry.len) }
}

fn h264_addrs(a: &NvGspVideoAddrs) -> H264Addrs {
    H264Addrs {
        in_va: a.in_va,
        coloc_va: a.coloc_va,
        mbhist_va: a.mbhist_va,
        history_va: a.history_va,
        surface_va: a.surface_va,
        subch: a.subch,
        obj_class: a.obj_class,
    }
}

/// The header has no HEVC member names: map positionally (see inventory).
fn hevc_addrs(a: &NvGspVideoAddrs) -> hevc::Addrs {
    let mut surface_va = [0u64; NV_GSP_VIDEO_HEVC_SURFACES];
    surface_va.copy_from_slice(&a.surface_va[..NV_GSP_VIDEO_HEVC_SURFACES]);
    hevc::Addrs {
        in_va: a.in_va,
        coloc_va: a.coloc_va,
        filter_va: a.mbhist_va,
        misc_va: a.history_va,
        surface_va,
        subch: a.subch,
        obj_class: a.obj_class,
    }
}

fn nvenc_addrs(a: &NvGspVideoNvencAddrs) -> nvenc::Addresses {
    nvenc::Addresses {
        setup: a.setup,
        status: a.status,
        bitstream: a.bitstream,
        input: a.input,
        recon: a.recon,
        history: a.history,
        coloc: a.coloc,
        scratch: a.scratch,
        mepred: a.mepred,
        subchannel: a.subchannel,
    }
}

fn push_out(push: &NvGspVideoPush) -> NvGspVideoPush {
    NvGspVideoPush {
        hdr: hdr_for::<NvGspVideoPush>(NV_CRATE_GSP_VIDEO),
        ..*push
    }
}

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

/// `NV_GSP_VIDEO_ABI_VERSION`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_abi_info(out: *mut NvAbi) -> i32 {
    abi_info(out, NV_CRATE_GSP_VIDEO)
}

/// Number of declarations in `nv_gsp_video.h` (30).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_function_count() -> i32 {
    crate::inventory::GSP_VIDEO_DECLARED as i32
}

/// `Error::c_code()` reached from an `nv_status` value.
///
/// The direction and the table are documented in [`crate::inventory`]; values
/// with no parser equivalent are returned unchanged.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_error_code(nv_status_value: i32) -> i32 {
    match nv_status_value {
        NV_ERR_BAD_ARGUMENT | NV_ERR_TRUNCATED | NV_ERR_RANGE | NV_ERR_STATE => -1,
        NV_ERR_UNSUPPORTED => -2,
        NV_ERR_NO_MEMORY => -4,
        NV_ERR_NO_SPACE => -5,
        other => other,
    }
}

/// `H264Decoder::new()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_h264_create(out: *mut *mut NvGspVideoH264) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let handle = Box::new(NvGspVideoH264 {
        dec: H264Decoder::new(),
        addrs: None,
    });
    // SAFETY: `out` is non-null and writable; the Box is handed to the caller.
    unsafe { *out = Box::into_raw(handle) };
    NV_OK
}

/// `H264Decoder::drop`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_h264_destroy(dec: *mut NvGspVideoH264) -> i32 {
    if dec.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `dec` came from `nv_gsp_video_h264_create` and is consumed once.
    unsafe { drop(Box::from_raw(dec)) };
    NV_OK
}

/// `H264Decoder::param_nal()`: SPS/PPS in Annex B form.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_h264_param_nal(dec: *mut NvGspVideoH264, nal: NvCbuf) -> i32 {
    if dec.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `nal` is the caller's read-only input for this call.
    let bytes = match unsafe { cbuf(nal) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    let nal = match h264_nal(bytes) {
        Ok(nal) => nal,
        Err(status) => return status,
    };
    // SAFETY: `dec` is non-null and owned by the caller for the call.
    let dec = unsafe { &mut *dec };
    match dec.dec.param_nal(&nal) {
        Ok(()) => NV_OK,
        Err(error) => video_error(error),
    }
}

/// Copies the H.264 address set into the handle.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_h264_set_addrs(
    dec: *mut NvGspVideoH264,
    addrs: *const NvGspVideoAddrs,
) -> i32 {
    if dec.is_null() || addrs.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null per the check above; the const input is live.
    let addrs = unsafe { &*addrs };
    if !input_covers::<NvGspVideoAddrs>(&addrs.hdr) {
        return NV_ERR_ABI;
    }
    // SAFETY: `dec` is non-null and owned by the caller for the call.
    let dec = unsafe { &mut *dec };
    dec.addrs = Some(h264_addrs(addrs));
    NV_OK
}

/// One H.264 frame: `begin` → `Stream` → `push`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_h264_push_frame(
    dec: *mut NvGspVideoH264,
    bitstream: NvBuf,
    slices: *const NvGspVideoSlice,
    slice_count: u32,
    out_words: *mut u32,
    words_cap: u32,
    out: *mut NvGspVideoPush,
) -> i32 {
    if dec.is_null() || out.is_null() || (out_words.is_null() && words_cap != 0) {
        return NV_ERR_BAD_ARGUMENT;
    }
    if slice_count == 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    if slice_count > NV_GSP_VIDEO_MAX_SLICES {
        return NV_ERR_RANGE;
    }
    // SAFETY: `slices` points to `slice_count` entries per the header.
    let slices = match unsafe { slice::<NvGspVideoSlice>(slices, slice_count as usize) } {
        Ok(slices) => slices,
        Err(status) => return status,
    };
    // SAFETY: `bitstream` is the caller's writable DMA block for this call.
    let bitstream = match unsafe { buf(bitstream) } {
        Ok(bitstream) => bitstream,
        Err(status) => return status,
    };
    // Capacity check before any decoder state changes. `words_cap` is a
    // dword count, as the header states.
    if (words_cap as usize) < H264_PUSH_WORDS {
        return NV_ERR_NO_SPACE;
    }
    let words_cap = words_cap as usize;
    // SAFETY: `out_words` is non-null (checked) and holds `words_cap` dwords.
    let out_words = unsafe { core::slice::from_raw_parts_mut(out_words, words_cap) };
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspVideoPush>()) {
        return NV_ERR_ABI;
    }
    // SAFETY: `dec` is non-null and owned by the caller for the call.
    let state = unsafe { &mut *dec };
    let Some(addrs) = state.addrs else {
        return NV_ERR_STATE;
    };

    // The stream writer needs 0x8000 + 3 + len + 16 bytes per slice; check all
    // of it before `begin` so a short buffer cannot leave a picture open.
    let mut total = 0usize;
    for entry in slices {
        // SAFETY: each entry's payload is the caller's readable input.
        let data = match unsafe { slice_payload(entry) } {
            Ok(data) => strip_start_code(data),
            Err(status) => return status,
        };
        let Some(need) = (NVDEC_IN_BITSTREAM as usize)
            .checked_add(total)
            .and_then(|value| value.checked_add(3 + data.len() + 16))
        else {
            return NV_ERR_RANGE;
        };
        if need > bitstream.len() {
            return NV_ERR_NO_SPACE;
        }
        total += 3 + data.len();
    }

    // SAFETY: the first slice's payload is the caller's readable input.
    let first = match unsafe { slice_payload(&slices[0]) } {
        Ok(first) => first,
        Err(status) => return status,
    };
    let first = match h264_nal(first) {
        Ok(first) => first,
        Err(status) => return status,
    };
    let mut sl = h264::Slice::default();
    if let Err(error) = h264_parse_slice(first.data, &state.dec.sps, &state.dec.pps, &mut sl) {
        return video_error(error);
    }
    let mut setup = H264Setup::default();
    let surface = match state.dec.begin(&sl, &mut setup) {
        Ok(surface) => surface,
        Err(error) => return video_error(error),
    };
    let sps_index = state.dec.sps_id;
    if sps_index < 0 || sps_index as usize >= state.dec.sps.len() {
        return NV_ERR_STATE;
    }
    let layout = h264_layout_for(&state.dec.sps[sps_index as usize]);
    let fence = state.dec.pictures.wrapping_add(1);
    let mut stream = Stream::new(bitstream);
    for entry in slices {
        // SAFETY: pre-checked above.
        let data = match unsafe { slice_payload(entry) } {
            Ok(data) => data,
            Err(status) => return status,
        };
        let nal = match h264_nal(data) {
            Ok(nal) => nal,
            Err(status) => return status,
        };
        if let Err(error) = stream.push_slice(&nal) {
            return video_error(error);
        }
    }
    if let Err(error) = stream.end(&mut setup) {
        return video_error(error);
    }
    let words = match h264::push::push(&addrs, &layout, state.dec.pictures, fence, out_words) {
        Ok(words) => words,
        Err(error) => return video_error(error),
    };
    *out = push_out(&NvGspVideoPush {
        hdr: NvAbi::default(),
        words: words as u32,
        surface,
        fence,
        reserved: 0,
    });
    NV_OK
}

/// `H264Decoder::end()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_h264_end(dec: *mut NvGspVideoH264) -> i32 {
    if dec.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `dec` is non-null and owned by the caller for the call.
    let dec = unsafe { &mut *dec };
    dec.dec.end();
    NV_OK
}

/// The SPS depth gate: 8 for an all-4:2:0-8-bit table, 0 when any SPS is not.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_h264_depth(dec: *const NvGspVideoH264, out_depth: *mut u32) -> i32 {
    if dec.is_null() || out_depth.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `dec` is non-null and owned by the caller for the call.
    let dec = unsafe { &*dec };
    let mut any = false;
    let mut supported = true;
    for sps in &dec.dec.sps {
        if !sps.valid {
            continue;
        }
        any = true;
        if sps.chroma_format_idc != 1 || sps.bit_depth_luma != 8 || sps.bit_depth_chroma != 8 {
            supported = false;
        }
    }
    if !any {
        return NV_ERR_STATE;
    }
    // SAFETY: `out_depth` is non-null and writable.
    unsafe { *out_depth = if supported { 8 } else { 0 } };
    NV_OK
}

/// `HevcDecoder::new()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_hevc_create(out: *mut *mut NvGspVideoHevc) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let handle = Box::new(NvGspVideoHevc {
        dec: HevcDecoder::new(),
        addrs: None,
    });
    // SAFETY: `out` is non-null and writable; the Box is handed to the caller.
    unsafe { *out = Box::into_raw(handle) };
    NV_OK
}

/// `HevcDecoder::drop`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_hevc_destroy(dec: *mut NvGspVideoHevc) -> i32 {
    if dec.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `dec` came from `nv_gsp_video_hevc_create` and is consumed once.
    unsafe { drop(Box::from_raw(dec)) };
    NV_OK
}

/// `HevcDecoder::param_nal()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_hevc_param_nal(dec: *mut NvGspVideoHevc, nal: NvCbuf) -> i32 {
    if dec.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `nal` is the caller's read-only input for this call.
    let bytes = match unsafe { cbuf(nal) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    let data = match hevc_nal_data(bytes) {
        Ok(data) => data,
        Err(status) => return status,
    };
    // SAFETY: `dec` is non-null and owned by the caller for the call.
    let dec = unsafe { &mut *dec };
    match dec.dec.param_nal(data) {
        Ok(()) => NV_OK,
        Err(error) => video_error(error),
    }
}

/// Copies the HEVC address set into the handle (positional mapping).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_hevc_set_addrs(
    dec: *mut NvGspVideoHevc,
    addrs: *const NvGspVideoAddrs,
) -> i32 {
    if dec.is_null() || addrs.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null per the check above; the const input is live.
    let addrs = unsafe { &*addrs };
    if !input_covers::<NvGspVideoAddrs>(&addrs.hdr) {
        return NV_ERR_ABI;
    }
    // SAFETY: `dec` is non-null and owned by the caller for the call.
    let dec = unsafe { &mut *dec };
    dec.addrs = Some(hevc_addrs(addrs));
    NV_OK
}

/// One HEVC frame: `begin` → `Stream` → `stream_end` → `push`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_hevc_push_frame(
    dec: *mut NvGspVideoHevc,
    bitstream: NvBuf,
    slices: *const NvGspVideoSlice,
    slice_count: u32,
    out_words: *mut u32,
    words_cap: u32,
    out: *mut NvGspVideoPush,
) -> i32 {
    if dec.is_null() || out.is_null() || (out_words.is_null() && words_cap != 0) {
        return NV_ERR_BAD_ARGUMENT;
    }
    if slice_count == 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    if slice_count > NV_GSP_VIDEO_MAX_SLICES {
        return NV_ERR_RANGE;
    }
    // SAFETY: `slices` points to `slice_count` entries per the header.
    let slices = match unsafe { slice::<NvGspVideoSlice>(slices, slice_count as usize) } {
        Ok(slices) => slices,
        Err(status) => return status,
    };
    // SAFETY: `bitstream` is the caller's writable DMA block for this call.
    let bitstream = match unsafe { buf(bitstream) } {
        Ok(bitstream) => bitstream,
        Err(status) => return status,
    };
    // The crate's push writer needs PUSH_NEED (76) dwords but writes
    // PUSH_WORDS (74); the header advertises 74, so require only that and use
    // the crate's own scratch size.
    if (words_cap as usize) < HEVC_PUSH_WORDS {
        return NV_ERR_NO_SPACE;
    }
    let mut method_words = [0u32; hevc::PUSH_NEED];
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspVideoPush>()) {
        return NV_ERR_ABI;
    }
    // SAFETY: `dec` is non-null and owned by the caller for the call.
    let state = unsafe { &mut *dec };
    let Some(addrs) = state.addrs else {
        return NV_ERR_STATE;
    };

    let mut total = 0usize;
    for entry in slices {
        // SAFETY: each entry's payload is the caller's readable input.
        let data = match unsafe { slice_payload(entry) } {
            Ok(data) => strip_start_code(data),
            Err(status) => return status,
        };
        let Some(need) = (NVDEC_IN_BITSTREAM as usize)
            .checked_add(total)
            .and_then(|value| value.checked_add(16))
        else {
            return NV_ERR_RANGE;
        };
        if need > bitstream.len() {
            return NV_ERR_NO_SPACE;
        }
        total += 3 + data.len();
    }
    // `begin` also writes the scaling and tile tables.
    if bitstream.len() < NVDEC_HEVC_IN_TILES as usize + TILES_BYTES
        || bitstream.len() < NVDEC_HEVC_IN_SCALING as usize + hevc::SCALING_BYTES
    {
        return NV_ERR_NO_SPACE;
    }

    // SAFETY: the first slice's payload is the caller's readable input.
    let first = match unsafe { slice_payload(&slices[0]) } {
        Ok(first) => first,
        Err(status) => return status,
    };
    let first = match hevc_nal_data(first) {
        Ok(first) => first,
        Err(status) => return status,
    };
    let mut sl = hevc::Slice::default();
    if let Err(error) = hevc_parse_slice(first, &state.dec.sps, &state.dec.pps, &mut sl) {
        return video_error(error);
    }
    let mut setup = HevcSetup::default();
    let surface = match state.dec.begin(&sl, bitstream, &mut setup) {
        Ok(surface) => surface,
        Err(error) => return video_error(error),
    };
    let sps_index = state.dec.sps_id;
    if sps_index < 0 || sps_index as usize >= state.dec.sps.len() {
        return NV_ERR_STATE;
    }
    let layout = hevc_layout_for(&state.dec.sps[sps_index as usize]);
    let fence = state.dec.pictures.wrapping_add(1);
    let mut stream = Stream::new(bitstream);
    for entry in slices {
        // SAFETY: pre-checked above.
        let data = match unsafe { slice_payload(entry) } {
            Ok(data) => data,
            Err(status) => return status,
        };
        let data = match hevc_nal_data(data) {
            Ok(data) => data,
            Err(status) => return status,
        };
        let nal = Nal {
            data,
            nal_type: (data[0] >> 1) & 0x3f,
            ref_idc: (data[0] >> 5) & 3,
        };
        if let Err(error) = stream.push_slice(&nal) {
            return video_error(error);
        }
    }
    if let Err(error) = state.dec.stream_end(&mut stream, &mut setup) {
        return video_error(error);
    }
    let words = match hevc::push::push(
        &addrs,
        &layout,
        state.dec.pictures,
        fence,
        &mut method_words,
    ) {
        Ok(words) => words,
        Err(error) => return video_error(error),
    };
    // SAFETY: `out_words` is non-null and holds at least `words_cap` dwords,
    // and `words <= HEVC_PUSH_WORDS <= words_cap`.
    unsafe { core::ptr::copy_nonoverlapping(method_words.as_ptr(), out_words, words) };
    *out = push_out(&NvGspVideoPush {
        hdr: NvAbi::default(),
        words: words as u32,
        surface,
        fence,
        reserved: 0,
    });
    NV_OK
}

/// `HevcDecoder::end()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_hevc_end(dec: *mut NvGspVideoHevc) -> i32 {
    if dec.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `dec` is non-null and owned by the caller for the call.
    let dec = unsafe { &mut *dec };
    dec.dec.end();
    NV_OK
}

/// Active-SPS depth: 8/10 for 4:2:0, 0 when refused.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_hevc_depth(dec: *const NvGspVideoHevc, out_depth: *mut u32) -> i32 {
    if dec.is_null() || out_depth.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `dec` is non-null and owned by the caller for the call.
    let dec = unsafe { &*dec };
    let mut chosen: Option<&hevc::Sps> = None;
    if let Ok(index) = usize::try_from(dec.dec.sps_id) {
        if let Some(sps) = dec.dec.sps.get(index) {
            if sps.valid {
                chosen = Some(sps);
            }
        }
    }
    if chosen.is_none() {
        chosen = dec.dec.sps.iter().find(|sps| sps.valid);
    }
    let Some(sps) = chosen else {
        return NV_ERR_STATE;
    };
    // SAFETY: `out_depth` is non-null and writable.
    unsafe { *out_depth = HevcDecoder::sps_depth(sps) as u32 };
    NV_OK
}

/// `engine::video_engine()` / `VIDEO_ENGINES[]`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_engine_descriptor(index: u32, out: *mut NvGspVideoEngine) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let Some(desc) = engine::video_engine(index as usize) else {
        return NV_ERR_NOT_FOUND;
    };
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspVideoEngine>()) {
        return NV_ERR_ABI;
    }
    let mut name = [0u8; 8];
    let bytes = desc.name.as_bytes();
    let count = bytes.len().min(name.len() - 1);
    name[..count].copy_from_slice(&bytes[..count]);
    *out = NvGspVideoEngine {
        hdr: hdr_for::<NvGspVideoEngine>(NV_CRATE_GSP_VIDEO),
        name,
        engine_type: desc.engine_type,
        obj_class: desc.obj_class,
        eng_desc: desc.eng_desc,
        handle_base: desc.handle_base,
        chid: desc.chid,
        reserved: 0,
    };
    NV_OK
}

/// `engine::build_channel_alloc_params()`: 368-byte payload.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_channel_params(
    vaspace_handle: u32,
    userd_memory_handle: u32,
    gp_fifo_offset: u64,
    gp_fifo_entries: u32,
    engine_type: u32,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` is the caller's writable output for this call.
    let out = match unsafe { buf(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    let Some(params) = engine::build_channel_alloc_params(
        vaspace_handle,
        userd_memory_handle,
        gp_fifo_offset,
        gp_fifo_entries,
        engine_type,
    ) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if !params.write_into(out) {
        return NV_ERR_NO_SPACE;
    }
    // SAFETY: `out_written` is non-null and writable.
    unsafe { *out_written = NV_GSP_VIDEO_CHANNEL_PARAMS_BYTES as u64 };
    NV_OK
}

/// `engine::build_falcon_promote()`: 560-byte PROMOTE_CTX payload.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_falcon_promote(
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
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` is the caller's writable output for this call.
    let out = match unsafe { buf(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    if out.len() < NV_GSP_VIDEO_PROMOTE_BYTES {
        return NV_ERR_NO_SPACE;
    }
    let Some(variant) = engine::PromoteVariant::ALL.get(variant as usize).copied() else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if !engine::build_falcon_promote(
        engine_type,
        h_client,
        chid,
        h_channel,
        phys,
        va,
        size,
        out,
        variant,
    ) {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_written` is non-null and writable.
    unsafe { *out_written = NV_GSP_VIDEO_PROMOTE_BYTES as u64 };
    NV_OK
}

/// `engine::build_video_object_params()`: 12-byte payload.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_object_params(
    engine_instance: u32,
    out: NvBuf,
    out_written: *mut u64,
) -> i32 {
    if out_written.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` is the caller's writable output for this call.
    let out = match unsafe { buf(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    if out.len() < 12 {
        return NV_ERR_NO_SPACE;
    }
    let params = engine::build_video_object_params(engine_instance);
    out[..12].copy_from_slice(&params);
    // SAFETY: `out_written` is non-null and writable.
    unsafe { *out_written = 12 };
    NV_OK
}

/// `engine::find_runlist()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_find_runlist(
    rows: *const u32,
    row_count: u32,
    dev_type: u32,
    inst: u32,
    out_runlist: *mut u32,
) -> i32 {
    if out_runlist.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `rows` points to `row_count` readable dwords per the header.
    let rows = match unsafe { slice(rows, row_count as usize) } {
        Ok(rows) => rows,
        Err(status) => return status,
    };
    match engine::find_runlist(rows, dev_type, inst) {
        // SAFETY: `out_runlist` is non-null and writable.
        Some(runlist) => {
            unsafe { *out_runlist = runlist };
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}

/// `engine::chram_entry()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_chram_entry(chcfg: u32, chid: u32, out_entry: *mut u32) -> i32 {
    if out_entry.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match engine::chram_entry(chcfg, chid) {
        // SAFETY: `out_entry` is non-null and writable.
        Some(entry) => {
            unsafe { *out_entry = entry };
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}

/// `engine::runlist_token()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_runlist_token(dbcfg: u32, chid: u32, out_token: *mut u32) -> i32 {
    if out_token.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_token` is non-null and writable.
    unsafe { *out_token = engine::runlist_token(dbcfg, chid) };
    NV_OK
}

/// `NVC9B7` encoder handle.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_encoder_create(out: *mut *mut NvGspVideoEncoder) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let handle = Box::new(NvGspVideoEncoder {
        config: None,
        layout: None,
    });
    // SAFETY: `out` is non-null and writable; the Box is handed to the caller.
    unsafe { *out = Box::into_raw(handle) };
    NV_OK
}

/// Drops the encoder handle.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_encoder_destroy(enc: *mut NvGspVideoEncoder) -> i32 {
    if enc.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `enc` came from `nv_gsp_video_encoder_create` and is consumed once.
    unsafe { drop(Box::from_raw(enc)) };
    NV_OK
}

/// `nvenc::layout_init()` for a fixed configuration.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_encoder_configure(
    enc: *mut NvGspVideoEncoder,
    width: u32,
    height: u32,
    qp: u32,
    fps: u32,
    ipcm: u32,
    block_height: u32,
) -> i32 {
    if enc.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let config = EncoderConfig {
        width,
        height,
        qp,
        fps,
        ipcm,
        block_height,
    };
    let layout = match nvenc::layout_init(&config) {
        Ok(layout) => layout,
        Err(error) => return video_error(error),
    };
    // SAFETY: `enc` is non-null and owned by the caller for the call.
    let enc = unsafe { &mut *enc };
    enc.config = Some(config);
    enc.layout = Some(layout);
    NV_OK
}

/// `nvenc::push()`: 512-byte picture setup + method stream for one frame.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_encoder_push(
    enc: *mut NvGspVideoEncoder,
    picture: u32,
    fence: u32,
    addrs: *const NvGspVideoNvencAddrs,
    skip: u32,
    out_words: NvBuf,
    words_cap: u32,
    out_count: *mut u32,
) -> i32 {
    if enc.is_null() || addrs.is_null() || out_count.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_words` is the caller's writable output for this call.
    let out_bytes = match unsafe { buf(out_words) } {
        Ok(out_bytes) => out_bytes,
        Err(status) => return status,
    };
    // SAFETY: non-null per the check above; the const input is live.
    let addrs = unsafe { &*addrs };
    if !input_covers::<NvGspVideoNvencAddrs>(&addrs.hdr) {
        return NV_ERR_ABI;
    }
    // SAFETY: `enc` is non-null and owned by the caller for the call.
    let enc = unsafe { &mut *enc };
    let (Some(_config), Some(layout)) = (enc.config, enc.layout) else {
        return NV_ERR_STATE;
    };
    // The crate requires a 64-dword scratch area but writes at most
    // PUSH_MAX_WORDS (52); use the crate's own bound and copy out after.
    let mut words = [0u32; 64];
    let count = match nvenc::push(
        &nvenc_addrs(addrs),
        &layout,
        picture,
        fence,
        PushSkip(skip),
        &mut words,
    ) {
        Ok(count) => count,
        Err(error) => return video_error(error),
    };
    let capacity = (words_cap as usize).min(out_bytes.len() / 4);
    if capacity < count {
        return NV_ERR_NO_SPACE;
    }
    for (index, word) in words[..count].iter().enumerate() {
        out_bytes[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    // SAFETY: `out_count` is non-null and writable.
    unsafe { *out_count = count as u32 };
    NV_OK
}

/// `nvenc::result()`: (bytes written, slices) from the status block.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_video_encoder_result(
    status: *const u8,
    status_len: usize,
    picture: u32,
    bitstream: *const u8,
    bitstream_len: usize,
    out_bytes: *mut u32,
    out_slices: *mut u32,
) -> i32 {
    if out_bytes.is_null() || out_slices.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `status` is the caller's read-only status block.
    let status = match unsafe { slice(status, status_len) } {
        Ok(status) => status,
        Err(error) => return error,
    };
    // SAFETY: `bitstream` is the caller's read-only output block.
    let bitstream = match unsafe { slice(bitstream, bitstream_len) } {
        Ok(bitstream) => bitstream,
        Err(error) => return error,
    };
    match nvenc::result(status, picture, bitstream) {
        Ok((bytes, slices)) => {
            let Ok(bytes) = u32::try_from(bytes) else {
                return NV_ERR_RANGE;
            };
            let Ok(slices) = u32::try_from(slices) else {
                return NV_ERR_RANGE;
            };
            // SAFETY: both out pointers are non-null and writable.
            unsafe {
                *out_bytes = bytes;
                *out_slices = slices;
            }
            NV_OK
        }
        Err(error) => video_error(error),
    }
}
