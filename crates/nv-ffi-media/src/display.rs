//! `shims/include/nv_gsp_display.h` — the `nvgsp-display` C ABI.
//!
//! Every function is a thin wrapper over the crate's public API. The only
//! non-trivial mappings are:
//!
//! * `nv_gsp_display_edid_have`: `edid::Info` has private fields, so the
//!   C `nv_gsp_display_edid` value cannot be turned back into an `Info`. The
//!   same comparison as `edid::have_timing` is applied to the C value and the
//!   test suite asserts it agrees with the crate for every parsed timing.
//! * `nv_gsp_display_gamma_bytes`: `GammaLut::write_bytes_le` is a method on a
//!   built LUT, so the identical little-endian dword copy is performed on the
//!   caller's words. See [`crate::inventory`].

use core::mem::size_of;

use nvgsp_display::cursor;
use nvgsp_display::dp;
use nvgsp_display::edid::{self, ParseError, Source, Timing, flags};
use nvgsp_display::gamma::{self, GammaError, GammaLut};
use nvgsp_display::mode::{self, Link, ModeError, ModeRequest};
use nvgsp_display::params::{self, AuxParams, ImpParams, StreamParams};
use nvgsp_display::ramht;

use crate::common::{
    NV_CRATE_GSP_DISPLAY, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_CHECKSUM, NV_ERR_NO_SPACE,
    NV_ERR_NOT_FOUND, NV_ERR_RANGE, NV_ERR_TRUNCATED, NV_ERR_UNSUPPORTED, NV_OK, NvAbi, NvBuf,
    NvCbuf, abi_info, buf, cbuf, hdr_for, input_covers, output_fits, slice,
};

/// `NV_GSP_DISPLAY_MAX_TIMINGS`.
pub const NV_GSP_DISPLAY_MAX_TIMINGS: usize = 32;
/// `NV_GSP_DISPLAY_EDID_MAX_BYTES`.
pub const NV_GSP_DISPLAY_EDID_MAX_BYTES: usize = 384;
/// `NV_GSP_DISPLAY_NAME_BYTES`.
pub const NV_GSP_DISPLAY_NAME_BYTES: usize = 14;
/// `NV_GSP_DISPLAY_GAMMA_ENTRIES`.
pub const NV_GSP_DISPLAY_GAMMA_ENTRIES: usize = 1025;
/// `NV_GSP_DISPLAY_GAMMA_WORDS`.
pub const NV_GSP_DISPLAY_GAMMA_WORDS: usize = 2058;
/// `NV_GSP_DISPLAY_CURSOR_IMAGE`.
pub const NV_GSP_DISPLAY_CURSOR_IMAGE: u32 = 64;
/// `NV_GSP_DISPLAY_CURSOR_PACKED_BYTES`.
pub const NV_GSP_DISPLAY_CURSOR_PACKED_BYTES: usize = 65536;
/// `NV_GSP_DISPLAY_AUX_MAX_READ`.
pub const NV_GSP_DISPLAY_AUX_MAX_READ: u32 = 16;
/// `NV_GSP_DISPLAY_EDID_READ_STEPS`.
pub const NV_GSP_DISPLAY_EDID_READ_STEPS: usize = 17;
/// `NV_GSP_DISPLAY_IMP_BYTES`.
pub const NV_GSP_DISPLAY_IMP_BYTES: usize = 2048;
/// `NV_GSP_DISPLAY_STREAM_BYTES`.
pub const NV_GSP_DISPLAY_STREAM_BYTES: usize = 84;

// ---------------------------------------------------------------------------
// ABI images
// ---------------------------------------------------------------------------

/// `nv_gsp_display_timing` (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspDisplayTiming {
    /// Pixel clock in kHz.
    pub pixel_clock_khz: u32,
    /// Horizontal active.
    pub h_active: u16,
    /// Horizontal blanking.
    pub h_blank: u16,
    /// Horizontal sync offset.
    pub h_sync_offset: u16,
    /// Horizontal sync width.
    pub h_sync_width: u16,
    /// Vertical active.
    pub v_active: u16,
    /// Vertical blanking.
    pub v_blank: u16,
    /// Vertical sync offset.
    pub v_sync_offset: u16,
    /// Vertical sync width.
    pub v_sync_width: u16,
    /// Horizontal image size in millimetres.
    pub h_image_mm: u16,
    /// Vertical image size in millimetres.
    pub v_image_mm: u16,
    /// Refresh in milli-Hz.
    pub refresh_milli_hz: u32,
    /// `edid::Source` as `u8`.
    pub source: u8,
    /// `edid::flags` bits.
    pub flags: u8,
    /// Reserved, zero.
    pub reserved0: [u8; 2],
}

/// `nv_gsp_display_edid` (1080 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspDisplayEdid {
    /// ABI header.
    pub hdr: NvAbi,
    /// Base header and checksum were valid.
    pub valid: u32,
    /// EDID version.
    pub version: u8,
    /// EDID revision.
    pub revision: u8,
    /// Extension count advertised at 0x7E.
    pub extension_count: u8,
    /// CTA extensions parsed with a good checksum.
    pub extensions_parsed: u8,
    /// Extension blocks rejected for a bad checksum.
    pub bad_checksums: u8,
    /// Range descriptor present.
    pub has_range: u8,
    /// Minimum vertical rate in Hz.
    pub min_v_hz: u8,
    /// Maximum vertical rate in Hz.
    pub max_v_hz: u8,
    /// Minimum horizontal rate in kHz.
    pub min_h_khz: u8,
    /// Maximum horizontal rate in kHz.
    pub max_h_khz: u8,
    /// Maximum pixel clock from the range descriptor, in MHz.
    pub max_pixel_clock_mhz: u16,
    /// Monitor name, NUL padded.
    pub name: [u8; NV_GSP_DISPLAY_NAME_BYTES],
    /// Preferred timing index, -1 when none.
    pub preferred: i32,
    /// Number of timings in `timings`.
    pub count: u32,
    /// Parsed timings.
    pub timings: [NvGspDisplayTiming; NV_GSP_DISPLAY_MAX_TIMINGS],
}

impl Default for NvGspDisplayEdid {
    fn default() -> Self {
        Self {
            hdr: NvAbi::default(),
            valid: 0,
            version: 0,
            revision: 0,
            extension_count: 0,
            extensions_parsed: 0,
            bad_checksums: 0,
            has_range: 0,
            min_v_hz: 0,
            max_v_hz: 0,
            min_h_khz: 0,
            max_h_khz: 0,
            max_pixel_clock_mhz: 0,
            name: [0; NV_GSP_DISPLAY_NAME_BYTES],
            preferred: -1,
            count: 0,
            timings: [NvGspDisplayTiming::default(); NV_GSP_DISPLAY_MAX_TIMINGS],
        }
    }
}

/// `nv_gsp_display_link` (4 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspDisplayLink {
    /// `LINK_BW_SET` rate code.
    pub rate_code: u8,
    /// Lane count, 1/2/4.
    pub lane_count: u8,
    /// Reserved, zero.
    pub reserved0: [u8; 2],
}

/// `nv_gsp_display_head_mode` (76 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspDisplayHeadMode {
    /// ABI header.
    pub hdr: NvAbi,
    /// Validated mode.
    pub valid: u32,
    /// Pixel clock in Hz.
    pub pclk_hz: u32,
    /// Horizontal active.
    pub h_active: u32,
    /// Vertical active.
    pub v_active: u32,
    /// `hTotal | (vTotal << 16)`.
    pub raster_size: u32,
    /// `(hSW - 1) | ((vSW - 1) << 16)`.
    pub sync_end: u32,
    /// Blank end.
    pub blank_end: u32,
    /// Blank start.
    pub blank_start: u32,
    /// Minimum frame idle.
    pub min_frame_idle: u32,
    /// Output polarity bits.
    pub polarity: u32,
    /// SST horizontal blank symbols.
    pub h_blank_sym: u32,
    /// SST vertical blank symbols.
    pub v_blank_sym: u32,
    /// 64x64 cursor requested.
    pub cursor64: u32,
    /// Output LUT requested.
    pub olut: u32,
    /// Window 0 composition requested.
    pub composite: u32,
}

/// `nv_gsp_display_vpll` (48 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspDisplayVpll {
    /// ABI header.
    pub hdr: NvAbi,
    /// Post divider P.
    pub p_divider: u32,
    /// Integer part N.
    pub n: u32,
    /// Signed fractional part.
    pub f_n: i32,
    /// Registers programmable.
    pub programmable: u32,
    /// `0xef04` value.
    pub ef04: u32,
    /// Reserved, zero.
    pub reserved: u32,
    /// Resulting VCO in Hz.
    pub vco_hz: u64,
}

/// `nv_gsp_display_aux_params` (56 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspDisplayAuxParams {
    /// ABI header.
    pub hdr: NvAbi,
    /// Display id.
    pub display_id: u32,
    /// Raw AUX command.
    pub command: u32,
    /// AUX address.
    pub address: u32,
    /// AUX size field.
    pub size: u32,
    /// Inline data.
    pub data: [u8; NV_GSP_DISPLAY_AUX_MAX_READ as usize],
    /// Reserved, zero.
    pub reserved0: [u8; 8],
}

impl Default for NvGspDisplayAuxParams {
    fn default() -> Self {
        Self {
            hdr: NvAbi::default(),
            display_id: 0,
            command: 0,
            address: 0,
            size: 0,
            data: [0; NV_GSP_DISPLAY_AUX_MAX_READ as usize],
            reserved0: [0; 8],
        }
    }
}

/// `nv_gsp_display_edid_step` (8 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspDisplayEdidStep {
    /// Destination offset in the EDID buffer.
    pub offset: u32,
    /// Bytes copied by this step.
    pub bytes: u32,
}

// Sizes stated by the headers or implied by their field lists.
const _: () = assert!(size_of::<NvGspDisplayTiming>() == 32);
const _: () = assert!(size_of::<NvGspDisplayEdid>() == 1080);
const _: () = assert!(size_of::<NvGspDisplayLink>() == 4);
const _: () = assert!(size_of::<NvGspDisplayHeadMode>() == 76);
const _: () = assert!(size_of::<NvGspDisplayVpll>() == 48);
const _: () = assert!(size_of::<NvGspDisplayAuxParams>() == 56);
const _: () = assert!(size_of::<NvGspDisplayEdidStep>() == 8);

// ---------------------------------------------------------------------------
// Mappings
// ---------------------------------------------------------------------------

fn timing_out(t: &Timing) -> NvGspDisplayTiming {
    NvGspDisplayTiming {
        pixel_clock_khz: t.pixel_clock_khz,
        h_active: t.h_active,
        h_blank: t.h_blank,
        h_sync_offset: t.h_sync_offset,
        h_sync_width: t.h_sync_width,
        v_active: t.v_active,
        v_blank: t.v_blank,
        v_sync_offset: t.v_sync_offset,
        v_sync_width: t.v_sync_width,
        h_image_mm: t.h_image_mm,
        v_image_mm: t.v_image_mm,
        refresh_milli_hz: t.refresh_milli_hz,
        source: t.source as u8,
        flags: t.flags,
        reserved0: [0; 2],
    }
}

fn source_from(raw: u8) -> Option<Source> {
    match raw {
        0 => Some(Source::BaseDtd),
        1 => Some(Source::Standard),
        2 => Some(Source::CtaDtd),
        3 => Some(Source::CtaVic),
        4 => Some(Source::Established),
        _ => None,
    }
}

fn parse_error(error: ParseError) -> i32 {
    match error {
        ParseError::TooShort => NV_ERR_TRUNCATED,
        ParseError::BadHeader | ParseError::BadBaseChecksum => NV_ERR_CHECKSUM,
    }
}

fn mode_error(error: ModeError) -> i32 {
    match error {
        ModeError::ZeroPixelClock
        | ModeError::ActiveWidthTooSmall
        | ModeError::ZeroActiveHeight
        | ModeError::ZeroHSyncWidth
        | ModeError::ZeroVSyncWidth => NV_ERR_BAD_ARGUMENT,
        ModeError::ActiveWidthTooLarge
        | ModeError::ActiveHeightTooLarge
        | ModeError::BlankTooLarge
        | ModeError::SyncOutsideBlank
        | ModeError::TotalTooLarge
        | ModeError::PixelClockTooLarge
        | ModeError::MinFrameIdle => NV_ERR_RANGE,
        ModeError::LinkBudgetExceeded | ModeError::VpllInfeasible | ModeError::MinBlank => {
            NV_ERR_UNSUPPORTED
        }
    }
}

fn head_mode_out(m: &mode::HeadMode) -> NvGspDisplayHeadMode {
    NvGspDisplayHeadMode {
        hdr: hdr_for::<NvGspDisplayHeadMode>(NV_CRATE_GSP_DISPLAY),
        valid: m.valid as u32,
        pclk_hz: m.pclk_hz,
        h_active: m.h_active,
        v_active: m.v_active,
        raster_size: m.raster_size,
        sync_end: m.sync_end,
        blank_end: m.blank_end,
        blank_start: m.blank_start,
        min_frame_idle: m.min_frame_idle,
        polarity: m.polarity,
        h_blank_sym: m.h_blank_sym,
        v_blank_sym: m.v_blank_sym,
        cursor64: m.cursor64 as u32,
        olut: m.olut as u32,
        composite: m.composite as u32,
    }
}

fn link_from(link: &NvGspDisplayLink) -> Result<Link, i32> {
    if !(1..=4).contains(&link.lane_count) {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    Ok(Link {
        lane_bps: dp::lane_rate_bps(link.rate_code),
        lanes: u32::from(link.lane_count),
    })
}

fn aux_params_out(p: &AuxParams) -> NvGspDisplayAuxParams {
    let mut data = [0u8; NV_GSP_DISPLAY_AUX_MAX_READ as usize];
    for (index, byte) in data.iter_mut().enumerate() {
        *byte = p.data(index).unwrap_or(0);
    }
    NvGspDisplayAuxParams {
        hdr: hdr_for::<NvGspDisplayAuxParams>(NV_CRATE_GSP_DISPLAY),
        display_id: p.display_id(),
        command: p.command(),
        address: p.address(),
        size: p.size(),
        data,
        reserved0: [0; 8],
    }
}

/// Validates and borrows an AUX output block (rule 3 of `nv_common.h`).
///
/// # Safety
///
/// `out` must be NULL or point to a writable `nv_gsp_display_aux_params`.
unsafe fn aux_out<'a>(
    out: *mut NvGspDisplayAuxParams,
) -> Result<&'a mut NvGspDisplayAuxParams, i32> {
    if out.is_null() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: guaranteed by the caller per the `# Safety` contract.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspDisplayAuxParams>()) {
        return Err(NV_ERR_ABI);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

/// `NV_GSP_DISPLAY_ABI_VERSION`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_abi_info(out: *mut NvAbi) -> i32 {
    abi_info(out, NV_CRATE_GSP_DISPLAY)
}

/// Number of declarations in `nv_gsp_display.h` (32).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_function_count() -> i32 {
    crate::inventory::GSP_DISPLAY_DECLARED as i32
}

/// `edid::parse()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_edid_parse(bytes: NvCbuf, out: *mut NvGspDisplayEdid) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `bytes` is the caller's read-only input for this call.
    let bytes = match unsafe { cbuf(bytes) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    // The header's window is 128..=384 bytes; the parser would read further
    // extension blocks if handed a longer buffer.
    if bytes.len() > NV_GSP_DISPLAY_EDID_MAX_BYTES {
        return NV_ERR_RANGE;
    }
    // SAFETY: `out` is non-null and points to a writable `nv_gsp_display_edid`.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspDisplayEdid>()) {
        return NV_ERR_ABI;
    }
    let info = match edid::parse(bytes) {
        Ok(info) => info,
        Err(error) => return parse_error(error),
    };
    let mut timings = [NvGspDisplayTiming::default(); NV_GSP_DISPLAY_MAX_TIMINGS];
    let count = info.timings().len().min(NV_GSP_DISPLAY_MAX_TIMINGS);
    for (slot, timing) in timings.iter_mut().zip(info.timings()).take(count) {
        *slot = timing_out(timing);
    }
    *out = NvGspDisplayEdid {
        hdr: hdr_for::<NvGspDisplayEdid>(NV_CRATE_GSP_DISPLAY),
        valid: info.valid as u32,
        version: info.version,
        revision: info.revision,
        extension_count: info.extension_count,
        extensions_parsed: info.extensions_parsed,
        bad_checksums: info.bad_checksums,
        has_range: info.has_range as u8,
        min_v_hz: info.min_v_hz,
        max_v_hz: info.max_v_hz,
        min_h_khz: info.min_h_khz,
        max_h_khz: info.max_h_khz,
        max_pixel_clock_mhz: info.max_pixel_clock_mhz,
        name: *info.name_bytes(),
        preferred: info.preferred().map_or(-1, |index| index as i32),
        count: count as u32,
        timings,
    };
    NV_OK
}

/// One `Info::timings()[index]` value.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_edid_timing(
    info: *const NvGspDisplayEdid,
    index: u32,
    out: *mut NvGspDisplayTiming,
) -> i32 {
    if info.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null per the check above; the const input is live for the call.
    let info = unsafe { &*info };
    if !input_covers::<NvGspDisplayEdid>(&info.hdr) {
        return NV_ERR_ABI;
    }
    let count = (info.count as usize).min(NV_GSP_DISPLAY_MAX_TIMINGS);
    if index as usize >= count {
        return NV_ERR_NOT_FOUND;
    }
    let timing = info.timings[index as usize];
    // SAFETY: `out` is non-null and writable.
    unsafe { *out = timing };
    NV_OK
}

/// `refresh_fixed16()` / `refresh_milli_hz()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_edid_refresh(
    timing: *const NvGspDisplayTiming,
    out_fixed16: *mut u32,
    out_milli_hz: *mut u32,
) -> i32 {
    if timing.is_null() || out_fixed16.is_null() || out_milli_hz.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null per the check above; the const input is live for the call.
    let t = unsafe { &*timing };
    let crated = Timing {
        pixel_clock_khz: t.pixel_clock_khz,
        h_active: t.h_active,
        h_blank: t.h_blank,
        h_sync_offset: t.h_sync_offset,
        h_sync_width: t.h_sync_width,
        v_active: t.v_active,
        v_blank: t.v_blank,
        v_sync_offset: t.v_sync_offset,
        v_sync_width: t.v_sync_width,
        h_image_mm: t.h_image_mm,
        v_image_mm: t.v_image_mm,
        refresh_milli_hz: t.refresh_milli_hz,
        source: source_from(t.source).unwrap_or(Source::BaseDtd),
        flags: t.flags,
    };
    let fixed = edid::refresh_fixed16(&crated);
    let milli = edid::refresh_milli_hz(t.pixel_clock_khz, crated.h_total(), crated.v_total());
    // SAFETY: both out pointers are non-null and writable.
    unsafe {
        *out_fixed16 = fixed;
        *out_milli_hz = milli;
    }
    NV_OK
}

/// `parse_dtd()`: one 18-byte descriptor.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_edid_dtd(
    descriptor: NvCbuf,
    source: u8,
    out: *mut NvGspDisplayTiming,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `descriptor` is the caller's read-only input for this call.
    let bytes = match unsafe { cbuf(descriptor) } {
        Ok(bytes) => bytes,
        Err(status) => return status,
    };
    let Some(source) = source_from(source) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    match edid::parse_dtd(bytes, source) {
        // SAFETY: `out` is non-null and writable.
        Some(timing) => {
            unsafe { *out = timing_out(&timing) };
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}

/// `vic_timing()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_edid_vic(vic: u8, out: *mut NvGspDisplayTiming) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match edid::vic_timing(vic) {
        // SAFETY: `out` is non-null and writable.
        Some(timing) => {
            unsafe { *out = timing_out(&timing) };
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}

/// `have_timing()` over the C value.
///
/// The comparison is the crate's: a detailed timing with the same active size
/// and a refresh within 500 milli-Hz. `Info` has no public constructor, so the
/// C value is walked directly.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_edid_have(
    info: *const NvGspDisplayEdid,
    timing: *const NvGspDisplayTiming,
    out_present: *mut u32,
) -> i32 {
    if info.is_null() || timing.is_null() || out_present.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null per the check above; both inputs are live for the call.
    let info = unsafe { &*info };
    let timing = unsafe { &*timing };
    if !input_covers::<NvGspDisplayEdid>(&info.hdr) {
        return NV_ERR_ABI;
    }
    let count = (info.count as usize).min(NV_GSP_DISPLAY_MAX_TIMINGS);
    let mut present = false;
    for other in &info.timings[..count] {
        let delta = other.refresh_milli_hz.abs_diff(timing.refresh_milli_hz);
        if other.flags & flags::DETAILED != 0
            && other.h_active == timing.h_active
            && other.v_active == timing.v_active
            && delta < 500
        {
            present = true;
            break;
        }
    }
    // SAFETY: `out_present` is non-null and writable.
    unsafe { *out_present = present as u32 };
    NV_OK
}

/// `mode::validate()` from the ten-word request.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_mode_validate(
    words: *const u32,
    link: *const NvGspDisplayLink,
    out: *mut NvGspDisplayHeadMode,
) -> i32 {
    if words.is_null() || link.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `words` points to the ten dwords the header declares.
    let words = match unsafe { slice(words, 10) } {
        Ok(words) => words,
        Err(status) => return status,
    };
    let mut request = [0u32; 10];
    request.copy_from_slice(words);
    // SAFETY: non-null per the check above; the const input is live.
    let link = match link_from(unsafe { &*link }) {
        Ok(link) => link,
        Err(status) => return status,
    };
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspDisplayHeadMode>()) {
        return NV_ERR_ABI;
    }
    match mode::validate(&ModeRequest::from_words(request), link) {
        Ok(mode) => {
            *out = head_mode_out(&mode);
            NV_OK
        }
        Err(error) => mode_error(error),
    }
}

/// `ModeRequest::from_edid()` + `mode::validate()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_mode_from_edid(
    timing: *const NvGspDisplayTiming,
    link: *const NvGspDisplayLink,
    out: *mut NvGspDisplayHeadMode,
) -> i32 {
    if timing.is_null() || link.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null per the check above; both inputs are live.
    let t = unsafe { &*timing };
    let link = match link_from(unsafe { &*link }) {
        Ok(link) => link,
        Err(status) => return status,
    };
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspDisplayHeadMode>()) {
        return NV_ERR_ABI;
    }
    let crated = Timing {
        pixel_clock_khz: t.pixel_clock_khz,
        h_active: t.h_active,
        h_blank: t.h_blank,
        h_sync_offset: t.h_sync_offset,
        h_sync_width: t.h_sync_width,
        v_active: t.v_active,
        v_blank: t.v_blank,
        v_sync_offset: t.v_sync_offset,
        v_sync_width: t.v_sync_width,
        h_image_mm: t.h_image_mm,
        v_image_mm: t.v_image_mm,
        refresh_milli_hz: t.refresh_milli_hz,
        source: source_from(t.source).unwrap_or(Source::BaseDtd),
        flags: t.flags,
    };
    match mode::validate(&ModeRequest::from_edid(&crated), link) {
        Ok(mode) => {
            *out = head_mode_out(&mode);
            NV_OK
        }
        Err(error) => mode_error(error),
    }
}

/// `mode::vpll()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_mode_vpll(pclk_hz: u64, out: *mut NvGspDisplayVpll) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspDisplayVpll>()) {
        return NV_ERR_ABI;
    }
    let vpll = mode::vpll(pclk_hz);
    *out = NvGspDisplayVpll {
        hdr: hdr_for::<NvGspDisplayVpll>(NV_CRATE_GSP_DISPLAY),
        p_divider: vpll.p_divider,
        n: vpll.n,
        f_n: vpll.f_n,
        programmable: vpll.programmable as u32,
        ef04: vpll.ef04,
        reserved: 0,
        vco_hz: vpll.vco_hz,
    };
    NV_OK
}

/// `mode::window_surface_valid()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_surface_valid(
    pitch: u32,
    width: u32,
    height: u32,
    format: u32,
    max_width: u32,
    max_height: u32,
    out_valid: *mut u32,
) -> i32 {
    if out_valid.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let valid = mode::window_surface_valid(pitch, width, height, format, max_width, max_height);
    // SAFETY: `out_valid` is non-null and writable.
    unsafe { *out_valid = valid as u32 };
    NV_OK
}

/// `big_surface_fits()` / `needs_private_surface()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_surface_fits(
    h_active: u32,
    v_active: u32,
    out_fits: *mut u32,
    out_private: *mut u32,
) -> i32 {
    if out_fits.is_null() || out_private.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both out pointers are non-null and writable.
    unsafe {
        *out_fits = mode::big_surface_fits(h_active, v_active) as u32;
        *out_private = mode::needs_private_surface(h_active, v_active) as u32;
    }
    NV_OK
}

/// `GammaLut::identity()` serialised with `write_bytes_le()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_gamma_identity(out: NvBuf, out_words: *mut u32) -> i32 {
    if out_words.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` is the caller's writable output for this call.
    let out = match unsafe { buf(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    let lut = GammaLut::identity();
    if !lut.write_bytes_le(out) {
        return NV_ERR_NO_SPACE;
    }
    // SAFETY: `out_words` is non-null and writable.
    unsafe { *out_words = gamma::OLUT_WORDS as u32 };
    NV_OK
}

/// `GammaLut::from_rgb_planes()` serialised with `write_bytes_le()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_gamma_from_planes(
    rgb: *const u16,
    count: u32,
    out: NvBuf,
    out_words: *mut u32,
) -> i32 {
    if out_words.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let count = count as usize;
    if count < gamma::GAMMA_COUNT_MIN {
        return NV_ERR_BAD_ARGUMENT;
    }
    if count > gamma::GAMMA_COUNT_MAX {
        return NV_ERR_RANGE;
    }
    // Checked before the slice is created so an absurd count cannot be turned
    // into a read the caller did not provide.
    let Some(entries) = count.checked_mul(3) else {
        return NV_ERR_RANGE;
    };
    // SAFETY: `rgb` is the caller's read-only input of `entries` u16 values.
    let planes = match unsafe { slice(rgb, entries) } {
        Ok(planes) => planes,
        Err(status) => return status,
    };
    // SAFETY: `out` is the caller's writable output for this call.
    let out = match unsafe { buf(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    let lut = match GammaLut::from_rgb_planes(planes, count) {
        Ok(lut) => lut,
        Err(GammaError::CountTooSmall) => return NV_ERR_BAD_ARGUMENT,
        Err(GammaError::CountTooLarge) => return NV_ERR_RANGE,
        Err(GammaError::PlaneSize) => return NV_ERR_BAD_ARGUMENT,
    };
    if !lut.write_bytes_le(out) {
        return NV_ERR_NO_SPACE;
    }
    // SAFETY: `out_words` is non-null and writable.
    unsafe { *out_words = gamma::OLUT_WORDS as u32 };
    NV_OK
}

/// Little-endian dword image of a raw LUT word block.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_gamma_bytes(
    words: *const u32,
    word_count: u32,
    out: NvBuf,
) -> i32 {
    let word_count = word_count as usize;
    // SAFETY: `words` is the caller's read-only input of `word_count` dwords.
    let words = match unsafe { slice(words, word_count) } {
        Ok(words) => words,
        Err(status) => return status,
    };
    // SAFETY: `out` is the caller's writable output for this call.
    let out = match unsafe { buf(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    let Some(need) = word_count.checked_mul(4) else {
        return NV_ERR_RANGE;
    };
    if out.len() < need {
        return NV_ERR_NO_SPACE;
    }
    for (index, word) in words.iter().enumerate() {
        out[index * 4..index * 4 + 4].copy_from_slice(&word.to_le_bytes());
    }
    NV_OK
}

/// `gamma::lut_surface()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_gamma_surface(
    native: i32,
    scratch_offset: u64,
    out_surface: *mut u64,
) -> i32 {
    if out_surface.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match gamma::lut_surface(native != 0, scratch_offset) {
        // SAFETY: `out_surface` is non-null and writable.
        Some(surface) => {
            unsafe { *out_surface = surface };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `cursor::pack_into()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_cursor_pack(argb: *const u32, pixels: u32, out: NvBuf) -> i32 {
    // SAFETY: `argb` is the caller's read-only input of `pixels` ARGB words.
    let argb = match unsafe { slice(argb, pixels as usize) } {
        Ok(argb) => argb,
        Err(status) => return status,
    };
    // SAFETY: `out` is the caller's writable staging block.
    let out = match unsafe { buf(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    match cursor::pack_into(argb, out) {
        Ok(()) => NV_OK,
        Err(cursor::CursorError::ImageSize) => NV_ERR_BAD_ARGUMENT,
        Err(cursor::CursorError::PackedSize) => NV_ERR_NO_SPACE,
    }
}

/// `cursor::control_word()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_cursor_control(
    hot_x: u32,
    hot_y: u32,
    out_control: *mut u32,
) -> i32 {
    if out_control.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_control` is non-null and writable.
    unsafe { *out_control = cursor::control_word(hot_x, hot_y) };
    NV_OK
}

/// `cursor::move_word()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_cursor_move(x: i32, y: i32, out_word: *mut u32) -> i32 {
    if out_word.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_word` is non-null and writable.
    unsafe { *out_word = cursor::move_word(x, y) };
    NV_OK
}

/// `dp::decode_lane_status()` / `dp::lanes_trained()`.
///
/// `out_lane0`/`out_lane1` are the decoded status of the two lanes in the
/// first DPCD byte, packed back to bits 0/1/2 (see the inventory note).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_dp_lanes(
    status: *const u8,
    out_trained: *mut u32,
    out_lane0: *mut u8,
    out_lane1: *mut u8,
) -> i32 {
    if status.is_null() || out_trained.is_null() || out_lane0.is_null() || out_lane1.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `status` points to the two DPCD status bytes the header declares.
    let status = unsafe { core::slice::from_raw_parts(status, 2) };
    let lanes = dp::decode_lane_status(status[0]);
    let packed = |lane: &dp::LaneStatus| -> u8 {
        (lane.clock_recovery_done as u8)
            | ((lane.channel_eq_done as u8) << 1)
            | ((lane.symbol_locked as u8) << 2)
    };
    // SAFETY: all three out pointers are non-null and writable.
    unsafe {
        *out_trained = dp::lanes_trained([status[0], status[1]]) as u32;
        *out_lane0 = packed(&lanes[0]);
        *out_lane1 = packed(&lanes[1]);
    }
    NV_OK
}

/// `dp::edid_read_plan()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_dp_edid_plan(
    out: *mut NvGspDisplayEdidStep,
    cap: u32,
    out_count: *mut u32,
) -> i32 {
    if out_count.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let plan = dp::edid_read_plan();
    // SAFETY: `out_count` is non-null and writable.
    unsafe { *out_count = plan.len() as u32 };
    let cap = cap as usize;
    if cap < plan.len() {
        return NV_ERR_NO_SPACE;
    }
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` points to `cap >= 17` writable steps.
    let out = unsafe { core::slice::from_raw_parts_mut(out, cap) };
    for (slot, step) in out.iter_mut().zip(plan) {
        *slot = NvGspDisplayEdidStep {
            offset: step.destination.unwrap_or(0) as u32,
            bytes: if step.destination.is_some() {
                dp::EDID_CHUNK_BYTES as u32
            } else {
                0
            },
        };
    }
    NV_OK
}

/// `AuxParams::dpcd_read()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_aux_dpcd_read(
    display_id: u32,
    address: u32,
    bytes: u32,
    out: *mut NvGspDisplayAuxParams,
) -> i32 {
    // SAFETY: `out` is NULL or the caller's writable AUX block.
    let out = match unsafe { aux_out(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    match AuxParams::dpcd_read(display_id, address, bytes as usize) {
        Ok(params) => {
            *out = aux_params_out(&params);
            NV_OK
        }
        Err(params::ParamError::BadAuxSize) => NV_ERR_BAD_ARGUMENT,
        Err(params::ParamError::AuxDataTooLarge) => NV_ERR_RANGE,
    }
}

/// `AuxParams::dpcd_write_u8()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_aux_dpcd_write(
    display_id: u32,
    address: u32,
    value: u8,
    out: *mut NvGspDisplayAuxParams,
) -> i32 {
    // SAFETY: `out` is NULL or the caller's writable AUX block.
    let out = match unsafe { aux_out(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    let params = AuxParams::dpcd_write_u8(display_id, address, value);
    *out = aux_params_out(&params);
    NV_OK
}

/// `AuxParams::edid_offset_write()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_aux_edid_offset(
    display_id: u32,
    out: *mut NvGspDisplayAuxParams,
) -> i32 {
    // SAFETY: `out` is NULL or the caller's writable AUX block.
    let out = match unsafe { aux_out(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    let params = AuxParams::edid_offset_write(display_id);
    *out = aux_params_out(&params);
    NV_OK
}

/// `AuxParams::edid_read()` / `edid_stop()` (`stop != 0`).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_aux_edid_read(
    display_id: u32,
    stop: i32,
    out: *mut NvGspDisplayAuxParams,
) -> i32 {
    // SAFETY: `out` is NULL or the caller's writable AUX block.
    let out = match unsafe { aux_out(out) } {
        Ok(out) => out,
        Err(status) => return status,
    };
    let params = if stop != 0 {
        AuxParams::edid_stop(display_id)
    } else {
        AuxParams::edid_read(display_id)
    };
    *out = aux_params_out(&params);
    NV_OK
}

/// Inline `data[16]` copy with `AuxParams::set_data`'s 16-byte bound.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_aux_set_data(
    params: *mut NvGspDisplayAuxParams,
    data: NvCbuf,
) -> i32 {
    if params.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `data` is the caller's read-only input for this call.
    let data = match unsafe { cbuf(data) } {
        Ok(data) => data,
        Err(status) => return status,
    };
    if data.len() > NV_GSP_DISPLAY_AUX_MAX_READ as usize {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `params` is non-null and writable.
    let params = unsafe { &mut *params };
    if !input_covers::<NvGspDisplayAuxParams>(&params.hdr) {
        return NV_ERR_ABI;
    }
    params.data[..data.len()].copy_from_slice(data);
    NV_OK
}

/// `params::mode_method()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_mode_method(
    offset: u32,
    snapshot: u32,
    mode: *const NvGspDisplayHeadMode,
    olut_enabled: i32,
    olut_csc_enabled: i32,
    out_value: *mut u32,
) -> i32 {
    if mode.is_null() || out_value.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null per the check above; the const input is live.
    let mode = unsafe { &*mode };
    if !input_covers::<NvGspDisplayHeadMode>(&mode.hdr) {
        return NV_ERR_ABI;
    }
    let head = mode::HeadMode {
        valid: mode.valid != 0,
        pclk_hz: mode.pclk_hz,
        h_active: mode.h_active,
        v_active: mode.v_active,
        raster_size: mode.raster_size,
        sync_end: mode.sync_end,
        blank_end: mode.blank_end,
        blank_start: mode.blank_start,
        min_frame_idle: mode.min_frame_idle,
        polarity: mode.polarity,
        h_blank_sym: mode.h_blank_sym,
        v_blank_sym: mode.v_blank_sym,
        cursor64: mode.cursor64 != 0,
        olut: mode.olut != 0,
        composite: mode.composite != 0,
    };
    match params::mode_method(
        offset,
        snapshot,
        &head,
        olut_enabled != 0,
        olut_csc_enabled != 0,
    ) {
        // SAFETY: `out_value` is non-null and writable.
        Some(value) => {
            unsafe { *out_value = value };
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}

/// `StreamParams::new()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_stream(
    mode: *const NvGspDisplayHeadMode,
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
    let head = if mode.is_null() {
        None
    } else {
        // SAFETY: non-null per the branch; the const input is live.
        let mode = unsafe { &*mode };
        if !input_covers::<NvGspDisplayHeadMode>(&mode.hdr) {
            return NV_ERR_ABI;
        }
        Some(mode::HeadMode {
            valid: mode.valid != 0,
            pclk_hz: mode.pclk_hz,
            h_active: mode.h_active,
            v_active: mode.v_active,
            raster_size: mode.raster_size,
            sync_end: mode.sync_end,
            blank_end: mode.blank_end,
            blank_start: mode.blank_start,
            min_frame_idle: mode.min_frame_idle,
            polarity: mode.polarity,
            h_blank_sym: mode.h_blank_sym,
            v_blank_sym: mode.v_blank_sym,
            cursor64: mode.cursor64 != 0,
            olut: mode.olut != 0,
            composite: mode.composite != 0,
        })
    };
    if out.len() < NV_GSP_DISPLAY_STREAM_BYTES {
        return NV_ERR_NO_SPACE;
    }
    let params = StreamParams::new(head.as_ref());
    out[..NV_GSP_DISPLAY_STREAM_BYTES].copy_from_slice(params.bytes());
    // SAFETY: `out_written` is non-null and writable.
    unsafe { *out_written = NV_GSP_DISPLAY_STREAM_BYTES as u64 };
    NV_OK
}

/// `ImpParams::new()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_imp(
    mode: *const NvGspDisplayHeadMode,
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
    let head = if mode.is_null() {
        None
    } else {
        // SAFETY: non-null per the branch; the const input is live.
        let mode = unsafe { &*mode };
        if !input_covers::<NvGspDisplayHeadMode>(&mode.hdr) {
            return NV_ERR_ABI;
        }
        Some(mode::HeadMode {
            valid: mode.valid != 0,
            pclk_hz: mode.pclk_hz,
            h_active: mode.h_active,
            v_active: mode.v_active,
            raster_size: mode.raster_size,
            sync_end: mode.sync_end,
            blank_end: mode.blank_end,
            blank_start: mode.blank_start,
            min_frame_idle: mode.min_frame_idle,
            polarity: mode.polarity,
            h_blank_sym: mode.h_blank_sym,
            v_blank_sym: mode.v_blank_sym,
            cursor64: mode.cursor64 != 0,
            olut: mode.olut != 0,
            composite: mode.composite != 0,
        })
    };
    if out.len() < NV_GSP_DISPLAY_IMP_BYTES {
        return NV_ERR_NO_SPACE;
    }
    let params = ImpParams::new(head.as_ref());
    out[..NV_GSP_DISPLAY_IMP_BYTES].copy_from_slice(params.bytes());
    // SAFETY: `out_written` is non-null and writable.
    unsafe { *out_written = NV_GSP_DISPLAY_IMP_BYTES as u64 };
    NV_OK
}

/// `ramht::hash10()` / `ramht::slot()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_ramht_hash(
    handle: u32,
    out_hash: *mut u32,
    out_slot: *mut u32,
) -> i32 {
    if out_hash.is_null() || out_slot.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let hash = ramht::hash10(handle);
    // SAFETY: both out pointers are non-null and writable.
    unsafe {
        *out_hash = hash;
        *out_slot = ramht::slot(hash);
    }
    NV_OK
}

/// `ramht::ctxdma_words()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_display_ramht_ctxdma(
    start: u64,
    end_bias: u64,
    out_words: *mut u32,
) -> i32 {
    if out_words.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let words = ramht::ctxdma_words(start, end_bias);
    // SAFETY: `out_words` points to the four dwords the header declares.
    unsafe { core::ptr::copy_nonoverlapping(words.as_ptr(), out_words, words.len()) };
    NV_OK
}
