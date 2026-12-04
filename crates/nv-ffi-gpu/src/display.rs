//! `shims/include/nv_display.h` - 32 exported functions over
//! `nvdisplay-native`.
//!
//! Every function in the header is implemented here. The three callback shapes
//! the header declares are adapted to the crate's traits:
//!
//! * [`NvDisplayGsp`] -> [`nvdisplay_native::shim::GspPlatform`]
//!   (`nvgsp-hotplug-register`, `nvgsp-cursor-*`, `nvgsp-dpms`,
//!   `nvgsp-gamma-*`, `nvgsp-set-mode`, `nvgsp-scaled-mode`, `setProperty`);
//! * [`NvDisplayGammaStore`] -> [`nvdisplay_native::gamma::GammaStore`]
//!   (the 2058-dword LUT surface);
//! * [`nv_display_probe_decide`] takes the flattened facts a
//!   `FramebufferHost` would have produced. **The header has no
//!   `FramebufferHost` vtable**, so no function needs a fourth adapter; the
//!   host side stays in the shim, exactly as `nv_display_head_config`'s absence
//!   from any declaration shows.
//!
//! # Handle lifetime rules
//!
//! * `nv_display_head`, `nv_display_hotplug` and `nv_display_cursor` are Rust
//!   `Box` owners. NULL is never valid; a handle freed twice is undefined
//!   behaviour (the C++ has the same rule). The caller serialises calls, as the
//!   kext's framebuffer lock does.
//! * `nv_display_cursor_create` **copies** the `nv_display_gsp` table into the
//!   handle, so the caller's table only has to be valid for the create call.
//!   `ctx` and the callbacks it points at must stay valid for the whole
//!   lifetime of the cursor handle. (The header asks for "`gsp` must outlive the
//!   policy"; copying satisfies that by construction and is documented as a
//!   relaxation.)
//! * The gamma store table is borrowed for the duration of
//!   `nv_display_gamma_program` only.
//! * Key strings and property payloads passed to `set_property` are valid only
//!   during that callback.
//!
//! # Documented interpretations (the v1 header cannot express these)
//!
//! * The head has no `fRefresh`, `fRefreshOverride` or `fDefaultMode` input
//!   (`nv_display_head_config` exists but no function takes it). The wrapper
//!   uses 60 Hz, no override, and derives the default mode from the EDID.
//! * `nv_display_os_timing.flags` is reserved and must be 0; the struct also
//!   carries only one active-size pair, read as the requested scan-out size
//!   (see [`nv_display_head_add_scaled`]).
//! * `nv_display_probe_facts` has no GOP console base or depth; the wrapper
//!   uses `bar1.start` and 32 bpp, and derives the native615 byte count from
//!   `row_bytes * height`.
//! * `nv_display_link_sample` has no display id and no transport-error case;
//!   the hotplug step substitutes a non-zero id, and callers must skip the call
//!   when the AUX read itself failed.
//! * `nv_display_cursor_create` has no NVRAM gate fields; `opt_in` is true and
//!   `gsp_gate` is true only when the probe callback is non-null.
//!
//! Nothing here touches IOKit, MMIO, VRAM or AUX hardware.

use core::ffi::{c_char, c_void};
use core::mem::size_of;
use core::ptr;

use nvdisplay_native::cursor::CursorPolicy;
use nvdisplay_native::edid::{self, MAX_TIMINGS, ParseError, Source, Timing};
use nvdisplay_native::fallback::{self, Native615Fb, NvdispGate, ProbeFacts};
use nvdisplay_native::gamma::{self, GammaError, GammaStats, GammaStatus, GammaStore, GammaTable};
use nvdisplay_native::hotplug::{
    self, Action as HotplugAction, Effects, HotplugMachine, LinkSample,
};
use nvdisplay_native::modes::{
    self, BootRaster, ModeEnv, OsTiming, Path, ScaledTable, SetModePlan, SetModeRejection,
};
use nvdisplay_native::shim::{ConsoleInfo, CursorSubmit, GspPlatform};
use nvdisplay_native::surface;
use nvdisplay_native::{PropValue, Range, Return};

use crate::common::{
    NV_CRATE_DISPLAY_NATIVE, NV_ERR_BAD_ARGUMENT, NV_ERR_BUSY, NV_ERR_CHECKSUM, NV_ERR_HW,
    NV_ERR_IO, NV_ERR_NO_MEMORY, NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND, NV_ERR_NOT_READY,
    NV_ERR_PERMISSION, NV_ERR_RANGE, NV_ERR_TRUNCATED, NV_ERR_UNSUPPORTED, NV_OK, NvAbi, NvBuf,
    NvCbuf, abi_info, cbuf, hdr_for, input_ready, output_ready,
};

// ---------------------------------------------------------------------------
// Enumerations and constants from nv_display.h
// ---------------------------------------------------------------------------

/// `NV_DISPLAY_MAX_TIMINGS`.
pub const NV_DISPLAY_MAX_TIMINGS: usize = 32;
/// `NV_DISPLAY_MAX_MODES`.
pub const NV_DISPLAY_MAX_MODES: usize = 49;
/// `NV_DISPLAY_MAX_SCALED`.
pub const NV_DISPLAY_MAX_SCALED: usize = 16;
/// `NV_DISPLAY_GAMMA_ENTRIES`.
pub const NV_DISPLAY_GAMMA_ENTRIES: usize = 1024;
/// `NV_DISPLAY_LUT_ENTRIES`.
pub const NV_DISPLAY_LUT_ENTRIES: usize = 1025;
/// `NV_DISPLAY_LUT_WORDS`.
pub const NV_DISPLAY_LUT_WORDS: usize = 2058;
/// `NV_DISPLAY_CURSOR_MAX`.
pub const NV_DISPLAY_CURSOR_MAX: usize = 256;
/// `NV_DISPLAY_NAME_BYTES`.
pub const NV_DISPLAY_NAME_BYTES: usize = 14;

/// `nv_display_return`.
pub mod ret {
    /// `NV_DISPLAY_SUCCESS`.
    pub const SUCCESS: u32 = 0;
    /// `NV_DISPLAY_NOT_READY`.
    pub const NOT_READY: u32 = 1;
    /// `NV_DISPLAY_BUSY`.
    pub const BUSY: u32 = 2;
    /// `NV_DISPLAY_UNSUPPORTED`.
    pub const UNSUPPORTED: u32 = 3;
    /// `NV_DISPLAY_UNSUPPORTED_MODE`.
    pub const UNSUPPORTED_MODE: u32 = 4;
    /// `NV_DISPLAY_BAD_ARGUMENT`.
    pub const BAD_ARGUMENT: u32 = 5;
    /// `NV_DISPLAY_NOT_PERMITTED`.
    pub const NOT_PERMITTED: u32 = 6;
    /// `NV_DISPLAY_NO_DEVICE`.
    pub const NO_DEVICE: u32 = 7;
    /// `NV_DISPLAY_NO_MEMORY`.
    pub const NO_MEMORY: u32 = 8;
    /// `NV_DISPLAY_IO_ERROR`.
    pub const IO_ERROR: u32 = 9;
    /// `NV_DISPLAY_ERROR`.
    pub const ERROR: u32 = 10;
}

/// Hotplug effects action: no action.
pub const NV_DISPLAY_HOTPLUG_NONE: u32 = 0;
/// Hotplug effects action: re-read the EDID.
pub const NV_DISPLAY_HOTPLUG_READ_EDID: u32 = 1;
/// Hotplug effects action: the sink went away.
pub const NV_DISPLAY_HOTPLUG_UNPLUG: u32 = 2;
/// Hotplug effects action: the sink came back.
pub const NV_DISPLAY_HOTPLUG_REPLUG: u32 = 3;

/// Decision owner: NVDisplay.
pub const NV_DISPLAY_OWNER_NVDISPLAY: u32 = 0;
/// Decision owner: NVFramebuffer.
pub const NV_DISPLAY_OWNER_NVFRAMEBUFFER: u32 = 1;
/// Decision owner: IONDRVFramebuffer stays attached.
pub const NV_DISPLAY_OWNER_IONDRV: u32 = 2;

/// Decision path: native615.
pub const NV_DISPLAY_PATH_NATIVE615: u32 = 0;
/// Decision path: GOP console.
pub const NV_DISPLAY_PATH_GOP_CONSOLE: u32 = 1;

/// Longest `set_property` key this wrapper will box into a C string.
const KEY_BYTES: usize = 128;
/// Largest boot raster accepted by `head_create`.
///
/// `ScaledTable::builtin` multiplies the looks-like size by twice the boot
/// dimension in `u32`; 8192 is the crate's own mode-width ceiling and keeps
/// that arithmetic in range. The real boot raster is 3840x2160 here.
const MAX_BOOT_DIMENSION: u32 = modes::MAX_MODE_WIDTH;

/// Display id substituted into `LinkSample` because the v1 sample has none.
///
/// It must be non-zero: the crate uses 0 for "absent" in `present_mask`, so a
/// zero id would make the unplug debounce unreachable.
const HOTPLUG_DISPLAY_ID: u32 = 1;

// ---------------------------------------------------------------------------
// Value types from nv_display.h
// ---------------------------------------------------------------------------

/// `nv_display_timing`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvDisplayTiming {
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
    /// Horizontal image size in mm.
    pub h_image_mm: u16,
    /// Vertical image size in mm.
    pub v_image_mm: u16,
    /// Refresh in milli-Hz.
    pub refresh_milli_hz: u32,
    /// `edid::Source` discriminant.
    pub source: u8,
    /// `edid::flags`.
    pub flags: u8,
    /// Reserved.
    pub reserved0: [u8; 2],
}

/// `nv_display_mode_info`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplayModeInfo {
    /// ABI header.
    pub hdr: NvAbi,
    /// Nominal width.
    pub nominal_width: u32,
    /// Nominal height.
    pub nominal_height: u32,
    /// Refresh in 16.16 fixed point.
    pub refresh_fixed16: u32,
    /// `kDisplayModeValidFlag`.
    pub valid: u32,
    /// `kDisplayModeSafeFlag`.
    pub safe: u32,
    /// `kDisplayModeDefaultFlag`.
    pub default_mode: u32,
    /// `kDisplayModeNativeFlag`.
    pub native: u32,
}

/// `nv_display_timing_info`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplayTimingInfo {
    /// ABI header.
    pub hdr: NvAbi,
    /// `kIODetailedTimingValid`.
    pub detailed: u32,
    /// Positive H sync.
    pub h_sync_positive: u32,
    /// Positive V sync.
    pub v_sync_positive: u32,
    /// Scaling fields are valid.
    pub has_scaled: u32,
    /// Scaled width.
    pub scaled_width: u32,
    /// Scaled height.
    pub scaled_height: u32,
    /// Horizontal active.
    pub horizontal_active: u32,
    /// Horizontal blanking.
    pub horizontal_blanking: u32,
    /// Horizontal sync offset.
    pub horizontal_sync_offset: u32,
    /// Horizontal sync width.
    pub horizontal_sync_pulse_width: u32,
    /// Vertical active.
    pub vertical_active: u32,
    /// Vertical blanking.
    pub vertical_blanking: u32,
    /// Vertical sync offset.
    pub vertical_sync_offset: u32,
    /// Vertical sync width.
    pub vertical_sync_pulse_width: u32,
    /// Pixel clock in Hz.
    pub pixel_clock_hz: u64,
    /// Minimum pixel clock in Hz.
    pub min_pixel_clock_hz: u64,
    /// Maximum pixel clock in Hz.
    pub max_pixel_clock_hz: u64,
}

/// `nv_display_pixel_info`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplayPixelInfo {
    /// ABI header.
    pub hdr: NvAbi,
    /// Bytes per row.
    pub bytes_per_row: u32,
    /// Active width.
    pub active_width: u32,
    /// Active height.
    pub active_height: u32,
}

/// `nv_display_edid`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplayEdid {
    /// ABI header.
    pub hdr: NvAbi,
    /// The EDID parsed.
    pub valid: u32,
    /// EDID version.
    pub version: u8,
    /// EDID revision.
    pub revision: u8,
    /// Extension block count.
    pub extension_count: u8,
    /// Extension blocks parsed.
    pub extensions_parsed: u8,
    /// Blocks whose checksum failed.
    pub bad_checksums: u8,
    /// A range descriptor is present.
    pub has_range: u8,
    /// Minimum vertical rate.
    pub min_v_hz: u8,
    /// Maximum vertical rate.
    pub max_v_hz: u8,
    /// Minimum horizontal rate.
    pub min_h_khz: u8,
    /// Maximum horizontal rate.
    pub max_h_khz: u8,
    /// Maximum pixel clock in MHz.
    pub max_pixel_clock_mhz: u16,
    /// Monitor name.
    pub name: [u8; NV_DISPLAY_NAME_BYTES],
    /// Name length.
    pub name_len: u8,
    /// Reserved.
    pub reserved0: u8,
    /// Preferred timing index, or -1.
    pub preferred: i32,
    /// Timings in the table.
    pub count: u32,
    /// Parsed timings.
    pub timings: [NvDisplayTiming; NV_DISPLAY_MAX_TIMINGS],
}

/// `nv_display_set_mode`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplaySetMode {
    /// ABI header.
    pub hdr: NvAbi,
    /// 0 unchanged, 1 scaled, 2 program.
    pub kind: u32,
    /// Scaled width.
    pub width: u32,
    /// Scaled height.
    pub height: u32,
    /// The 10-word timing for `kind == 2`.
    pub timing: [u32; 10],
}

/// `nv_display_boot`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvDisplayBoot {
    /// Active width.
    pub width: u32,
    /// Active height.
    pub height: u32,
    /// Row stride.
    pub row_bytes: u32,
    /// Reserved.
    pub reserved: u32,
}

/// `nv_display_head_config`.
///
/// Declared by the header but not taken by any function in it; the wrapper
/// mirrors it for completeness and documents the missing inputs on
/// `nv_display_head_create`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplayHeadConfig {
    /// ABI header.
    pub hdr: NvAbi,
    /// 0 native615, 1 gop console.
    pub path: u32,
    /// `fRefresh`.
    pub refresh_hz: u32,
    /// `fRefreshOverride`.
    pub refresh_override: u32,
    /// `fDefaultMode`.
    pub default_mode: u32,
    /// Boot raster.
    pub boot: NvDisplayBoot,
    /// Aperture length.
    pub aperture_bytes: u64,
}

/// `nv_display_os_timing`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplayOsTiming {
    /// ABI header.
    pub hdr: NvAbi,
    /// Mode id.
    pub id: u32,
    /// Pixel clock in kHz.
    pub pixel_clock_khz: u32,
    /// Requested horizontal active (see `nv_display_head_add_scaled`).
    pub h_active: u32,
    /// Horizontal blanking.
    pub h_blank: u32,
    /// Horizontal sync offset.
    pub h_sync_offset: u32,
    /// Horizontal sync width.
    pub h_sync_width: u32,
    /// Requested vertical active.
    pub v_active: u32,
    /// Vertical blanking.
    pub v_blank: u32,
    /// Vertical sync offset.
    pub v_sync_offset: u32,
    /// Vertical sync width.
    pub v_sync_width: u32,
    /// Reserved, must be 0.
    pub flags: u32,
}

/// `nv_display_probe_facts`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplayProbeFacts {
    /// ABI header.
    pub hdr: NvAbi,
    /// PCI vendor id.
    pub vendor: u16,
    /// PCI device id.
    pub device: u16,
    /// `/options:nvdisp` exists.
    pub gate_present: u32,
    /// `nvdisp=persist`.
    pub gate_persist: u32,
    /// NVGspControl's native615 framebuffer is published.
    pub has_native615: u32,
    /// Its physical address.
    pub native615_phys: u64,
    /// Its width.
    pub native615_width: u32,
    /// Its height.
    pub native615_height: u32,
    /// Its row stride.
    pub native615_row_bytes: u32,
    /// Its validation flag.
    pub native615_valid: u32,
    /// A GOP console geometry is present.
    pub has_console: u32,
    /// Console width.
    pub console_width: u32,
    /// Console height.
    pub console_height: u32,
    /// Console row stride.
    pub console_row_bytes: u32,
    /// IOPCIFamily BAR1 is present.
    pub has_bar1: u32,
    /// BAR1 start.
    pub bar1_start: u64,
    /// BAR1 length.
    pub bar1_bytes: u64,
    /// NVGspControl's re-pointed BAR1 is present.
    pub has_gsp_bar1: u32,
    /// GSP BAR1 start.
    pub gsp_bar1_start: u64,
    /// GSP BAR1 length.
    pub gsp_bar1_bytes: u64,
}

/// `nv_display_decision`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvDisplayDecision {
    /// ABI header.
    pub hdr: NvAbi,
    /// 0 NVDisplay, 1 NVFramebuffer, 2 IONDRVFramebuffer.
    pub owner: u32,
    /// `path` is valid.
    pub has_path: u32,
    /// 0 native615, 1 gop console.
    pub path: u32,
    /// The one-shot gate was consumed.
    pub gate_consumed: u32,
    /// `aperture_*` are valid.
    pub has_aperture: u32,
    /// Aperture start.
    pub aperture_start: u64,
    /// Aperture length.
    pub aperture_bytes: u64,
    /// `width/height/row_bytes` are valid.
    pub has_geometry: u32,
    /// Active width.
    pub width: u32,
    /// Active height.
    pub height: u32,
    /// Row stride.
    pub row_bytes: u32,
    /// Short reason, NUL-terminated.
    pub reason: [u8; 64],
}

impl Default for NvDisplayDecision {
    fn default() -> Self {
        Self {
            hdr: NvAbi::default(),
            owner: 0,
            has_path: 0,
            path: 0,
            gate_consumed: 0,
            has_aperture: 0,
            aperture_start: 0,
            aperture_bytes: 0,
            has_geometry: 0,
            width: 0,
            height: 0,
            row_bytes: 0,
            reason: [0; 64],
        }
    }
}

/// `nv_display_link_sample`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplayLinkSample {
    /// ABI header.
    pub hdr: NvAbi,
    /// DDC/AUX answered.
    pub present: u32,
    /// DPCD 0x202 is `0x77/0x77`.
    pub lanes_locked: u32,
    /// The EDID read succeeded.
    pub edid_read_ok: u32,
    /// EDID blocks in this sample.
    pub edid_blocks: u32,
}

/// `nv_display_hotplug_effects`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplayHotplugEffects {
    /// ABI header.
    pub hdr: NvAbi,
    /// 0 none, 1 re-read EDID, 2 unplug, 3 replug.
    pub action: u32,
    /// Raise the connect interrupt.
    pub raise_connect_interrupt: u32,
    /// Retry the AUX read after this delay.
    pub repoll_after_ms: u32,
    /// Reserved.
    pub reserved: u32,
}

/// `nv_display_gamma_status`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvDisplayGammaStatus {
    /// ABI header.
    pub hdr: NvAbi,
    /// The readback matched.
    pub verified: u32,
    /// Mismatched dwords.
    pub mismatch_words: u32,
}

/// `nv_display_gamma_table`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvDisplayGammaTable {
    /// ABI header.
    pub hdr: NvAbi,
    /// R, G, B planes.
    pub planes: [[u16; NV_DISPLAY_GAMMA_ENTRIES]; 3],
    /// The table is within the identity tolerance.
    pub identity: u32,
    /// Reserved.
    pub reserved: u32,
}

impl Default for NvDisplayGammaTable {
    fn default() -> Self {
        Self {
            hdr: NvAbi::default(),
            planes: [[0; NV_DISPLAY_GAMMA_ENTRIES]; 3],
            identity: 0,
            reserved: 0,
        }
    }
}

// Callback types for nv_display_gsp.
/// `gsp->hotplug_register`.
pub type NvDisplayHotplugRegisterFn = unsafe extern "C" fn(ctx: *mut c_void) -> i32;
/// `gsp->cursor_probe`.
pub type NvDisplayCursorProbeFn = unsafe extern "C" fn(ctx: *mut c_void) -> i32;
/// `gsp->cursor_image`.
pub type NvDisplayCursorImageFn = unsafe extern "C" fn(
    ctx: *mut c_void,
    argb: *const u32,
    width: u32,
    height: u32,
    out_submit: *mut u32,
    out_exception: *mut u32,
) -> i32;
/// `gsp->cursor_move`.
pub type NvDisplayCursorMoveFn = unsafe extern "C" fn(ctx: *mut c_void, x: i32, y: i32) -> i32;
/// `gsp->cursor_show`.
pub type NvDisplayCursorShowFn = unsafe extern "C" fn(ctx: *mut c_void, visible: u32) -> i32;
/// `gsp->dpms`.
pub type NvDisplayDpmsFn = unsafe extern "C" fn(ctx: *mut c_void, on: u32) -> i32;
/// `gsp->gamma_set`.
pub type NvDisplayGammaSetFn =
    unsafe extern "C" fn(ctx: *mut c_void, rgb: *const u16, count: u32) -> i32;
/// `gsp->gamma_status`.
pub type NvDisplayGammaStatusFn =
    unsafe extern "C" fn(ctx: *mut c_void, verified: *mut u32, mismatch_words: *mut u32) -> i32;
/// `gsp->set_mode`.
pub type NvDisplaySetModeFn =
    unsafe extern "C" fn(ctx: *mut c_void, words: *const u32, out_code: *mut u32) -> i32;
/// `gsp->scaled_mode`.
pub type NvDisplayScaledModeFn =
    unsafe extern "C" fn(ctx: *mut c_void, width: u32, height: u32) -> i32;
/// `gsp->set_property`.
pub type NvDisplaySetPropertyFn = unsafe extern "C" fn(
    ctx: *mut c_void,
    key: *const c_char,
    kind: u32,
    number: u64,
    bytes: *const u8,
    len: usize,
);

/// `nv_display_gsp` (the `GspPlatform` vtable).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NvDisplayGsp {
    /// Caller context.
    pub ctx: *mut c_void,
    /// `nvgsp-hotplug-register`.
    pub hotplug_register: Option<NvDisplayHotplugRegisterFn>,
    /// `nvgsp-cursor-probe`.
    pub cursor_probe: Option<NvDisplayCursorProbeFn>,
    /// `nvgsp-cursor-image`.
    pub cursor_image: Option<NvDisplayCursorImageFn>,
    /// `nvgsp-cursor-move`.
    pub cursor_move: Option<NvDisplayCursorMoveFn>,
    /// `nvgsp-cursor-show`.
    pub cursor_show: Option<NvDisplayCursorShowFn>,
    /// `nvgsp-dpms`.
    pub dpms: Option<NvDisplayDpmsFn>,
    /// `nvgsp-gamma-set`.
    pub gamma_set: Option<NvDisplayGammaSetFn>,
    /// `nvgsp-gamma-status`.
    pub gamma_status: Option<NvDisplayGammaStatusFn>,
    /// `nvgsp-set-mode`.
    pub set_mode: Option<NvDisplaySetModeFn>,
    /// `nvgsp-scaled-mode`.
    pub scaled_mode: Option<NvDisplayScaledModeFn>,
    /// `setProperty` on NVGspControl (diagnostics only).
    pub set_property: Option<NvDisplaySetPropertyFn>,
}

/// `nvgsp-gamma-set` `p1` value: three 1024-entry planes.
const GAMMA_PLANE_ENTRIES: u32 = NV_DISPLAY_GAMMA_ENTRIES as u32;

/// `nv_display_gamma_store` (the `GammaStore` vtable).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NvDisplayGammaStore {
    /// Caller context.
    pub ctx: *mut c_void,
    /// Read the 2058-dword LUT.
    pub read_lut:
        Option<unsafe extern "C" fn(ctx: *mut c_void, out_words: *mut u32, count: u32) -> i32>,
    /// Write the 2058-dword LUT.
    pub write_lut:
        Option<unsafe extern "C" fn(ctx: *mut c_void, words: *const u32, count: u32) -> i32>,
}

// Opaque handles.
/// `nv_display_head` (opaque).
#[repr(C)]
pub struct NvDisplayHead {
    _private: [u8; 0],
}
/// `nv_display_cursor` (opaque).
#[repr(C)]
pub struct NvDisplayCursor {
    _private: [u8; 0],
}
/// `nv_display_hotplug` (opaque).
#[repr(C)]
pub struct NvDisplayHotplug {
    _private: [u8; 0],
}

struct HeadHandle {
    info: edid::Info,
    scaled: ScaledTable,
    path: Path,
    boot: BootRaster,
    aperture_bytes: u64,
}

struct CursorHandle {
    policy: CursorPolicy,
    gsp: NvDisplayGsp,
}

struct HotplugHandle {
    machine: HotplugMachine,
    retry_pending: bool,
}

// Compile-time layout checks. These mirror the field lists in nv_display.h.
const _: () = assert!(size_of::<NvDisplayTiming>() == 32);
const _: () = assert!(size_of::<NvDisplayModeInfo>() == 44);
const _: () = assert!(size_of::<NvDisplayTimingInfo>() == 96);
const _: () = assert!(size_of::<NvDisplayPixelInfo>() == 28);
const _: () = assert!(size_of::<NvDisplayEdid>() == 1080);
const _: () = assert!(size_of::<NvDisplaySetMode>() == 68);
const _: () = assert!(size_of::<NvDisplayBoot>() == 16);
const _: () = assert!(size_of::<NvDisplayHeadConfig>() == 56);
const _: () = assert!(size_of::<NvDisplayOsTiming>() == 60);
const _: () = assert!(size_of::<NvDisplayProbeFacts>() == 120);
const _: () = assert!(size_of::<NvDisplayDecision>() == 136);
const _: () = assert!(size_of::<NvDisplayLinkSample>() == 32);
const _: () = assert!(size_of::<NvDisplayHotplugEffects>() == 32);
const _: () = assert!(size_of::<NvDisplayGammaStatus>() == 24);
const _: () = assert!(size_of::<NvDisplayGammaTable>() == 6168);
const _: () = assert!(size_of::<NvDisplayGsp>() == 96);
const _: () = assert!(size_of::<NvDisplayGammaStore>() == 24);

// ---------------------------------------------------------------------------
// Conversions
// ---------------------------------------------------------------------------

const fn return_from_code(code: i32) -> Return {
    match code {
        0 => Return::Success,
        1 => Return::NotReady,
        2 => Return::Busy,
        3 => Return::Unsupported,
        4 => Return::UnsupportedMode,
        5 => Return::BadArgument,
        6 => Return::NotPermitted,
        7 => Return::NoDevice,
        8 => Return::NoMemory,
        9 => Return::IoError,
        _ => Return::Error,
    }
}

const fn return_code(value: Return) -> u32 {
    match value {
        Return::Success => ret::SUCCESS,
        Return::NotReady => ret::NOT_READY,
        Return::Busy => ret::BUSY,
        Return::Unsupported => ret::UNSUPPORTED,
        Return::UnsupportedMode => ret::UNSUPPORTED_MODE,
        Return::BadArgument => ret::BAD_ARGUMENT,
        Return::NotPermitted => ret::NOT_PERMITTED,
        Return::NoDevice => ret::NO_DEVICE,
        Return::NoMemory => ret::NO_MEMORY,
        Return::IoError => ret::IO_ERROR,
        Return::Error => ret::ERROR,
    }
}

const fn status_from_return(value: Return) -> i32 {
    match value {
        Return::Success => NV_OK,
        Return::NotReady => NV_ERR_NOT_READY,
        Return::Busy => NV_ERR_BUSY,
        Return::Unsupported | Return::UnsupportedMode => NV_ERR_UNSUPPORTED,
        Return::BadArgument => NV_ERR_BAD_ARGUMENT,
        Return::NotPermitted => NV_ERR_PERMISSION,
        Return::NoDevice => NV_ERR_NOT_FOUND,
        Return::NoMemory => NV_ERR_NO_MEMORY,
        Return::IoError => NV_ERR_IO,
        Return::Error => NV_ERR_HW,
    }
}

fn map_edid_error(error: ParseError) -> i32 {
    match error {
        ParseError::TooShort => NV_ERR_TRUNCATED,
        ParseError::BadHeader | ParseError::BadBaseChecksum => NV_ERR_CHECKSUM,
    }
}

fn map_gamma_error(error: GammaError) -> i32 {
    match error {
        GammaError::NoData
        | GammaError::ChannelCount
        | GammaError::DataCount
        | GammaError::DataWidth => NV_ERR_BAD_ARGUMENT,
        GammaError::BufferTooShort => NV_ERR_TRUNCATED,
    }
}

fn map_rejection(rejection: SetModeRejection) -> i32 {
    match rejection {
        SetModeRejection::Depth | SetModeRejection::NoTiming => NV_ERR_BAD_ARGUMENT,
        SetModeRejection::Native615NoModeset => NV_ERR_UNSUPPORTED,
        SetModeRejection::NoTimingToRestore => NV_ERR_NOT_FOUND,
    }
}

fn timing_out(timing: &Timing) -> NvDisplayTiming {
    NvDisplayTiming {
        pixel_clock_khz: timing.pixel_clock_khz,
        h_active: timing.h_active,
        h_blank: timing.h_blank,
        h_sync_offset: timing.h_sync_offset,
        h_sync_width: timing.h_sync_width,
        v_active: timing.v_active,
        v_blank: timing.v_blank,
        v_sync_offset: timing.v_sync_offset,
        v_sync_width: timing.v_sync_width,
        h_image_mm: timing.h_image_mm,
        v_image_mm: timing.v_image_mm,
        refresh_milli_hz: timing.refresh_milli_hz,
        source: timing.source as u8,
        flags: timing.flags,
        reserved0: [0; 2],
    }
}

fn edid_out(info: &edid::Info) -> NvDisplayEdid {
    let mut out = NvDisplayEdid {
        hdr: hdr_for::<NvDisplayEdid>(NV_CRATE_DISPLAY_NATIVE),
        valid: u32::from(info.valid),
        version: info.version,
        revision: info.revision,
        extension_count: info.extension_count,
        extensions_parsed: info.extensions_parsed,
        bad_checksums: info.bad_checksums,
        has_range: u8::from(info.has_range),
        min_v_hz: info.min_v_hz,
        max_v_hz: info.max_v_hz,
        min_h_khz: info.min_h_khz,
        max_h_khz: info.max_h_khz,
        max_pixel_clock_mhz: info.max_pixel_clock_mhz,
        name: info.name,
        name_len: info.name_len,
        reserved0: 0,
        preferred: info.preferred,
        count: info.count,
        timings: [NvDisplayTiming::default(); NV_DISPLAY_MAX_TIMINGS],
    };
    for (index, timing) in info.timings().iter().enumerate() {
        if index < MAX_TIMINGS {
            out.timings[index] = timing_out(timing);
        }
    }
    out
}

fn gamma_out(table: &GammaTable) -> NvDisplayGammaTable {
    NvDisplayGammaTable {
        hdr: hdr_for::<NvDisplayGammaTable>(NV_CRATE_DISPLAY_NATIVE),
        planes: table.planes,
        identity: u32::from(table.identity),
        reserved: 0,
    }
}

const fn source_name(source: Source) -> &'static str {
    source.as_str()
}

/// Converts an `nv_display_os_timing` into the crate's `OsTiming`.
///
/// The header carries one active-size pair and a reserved `flags` word. The
/// pair is read as the **requested scan-out size**: `OsTiming::h_active`/
/// `v_active` must equal the head's boot raster for `scaled_ok`, so the boot
/// raster supplies those and the pair supplies `h_scaled`/`v_scaled`. `flags`
/// must be 0; polarity/inset/rotate are then false, which is also the only
/// shape `scaled_ok` accepts.
fn os_timing(value: &NvDisplayOsTiming, boot: BootRaster) -> Option<OsTiming> {
    if value.flags != 0 {
        return None;
    }
    Some(OsTiming {
        id: value.id,
        pixel_clock_hz: u64::from(value.pixel_clock_khz).checked_mul(1000)?,
        h_active: boot.width,
        v_active: boot.height,
        h_scaled: value.h_active,
        v_scaled: value.v_active,
        h_blank: value.h_blank,
        h_sync_offset: value.h_sync_offset,
        h_sync_width: value.h_sync_width,
        v_blank: value.v_blank,
        v_sync_offset: value.v_sync_offset,
        v_sync_width: value.v_sync_width,
        h_sync_positive: false,
        v_sync_positive: false,
        h_scaled_inset: false,
        v_scaled_inset: false,
        rotate: false,
    })
}

fn head_env(head: &HeadHandle, current_mode: u32) -> ModeEnv<'_> {
    // The v1 ABI has no `fDefaultMode` input; derive it from the EDID (no
    // NVRAM override), which is the only value the head itself knows.
    let default_mode = modes::default_mode(&head.info, None, head.boot);
    ModeEnv {
        info: &head.info,
        path: head.path,
        scaled: &head.scaled,
        boot: head.boot,
        refresh_hz: 60,
        refresh_override: false,
        default_mode,
        current_mode,
        current_width: head.boot.width,
        current_height: head.boot.height,
    }
}

fn boot_ok(boot: &BootRaster) -> bool {
    boot.width <= MAX_BOOT_DIMENSION
        && boot.height <= MAX_BOOT_DIMENSION
        && boot.row_bytes <= u32::MAX - 3
}

/// Copies `key` into a NUL-terminated stack buffer for a C callback.
fn c_string(key: &str, out: &mut [u8; KEY_BYTES]) -> Option<*const c_char> {
    let len = key.len();
    if len >= KEY_BYTES {
        return None;
    }
    out[..len].copy_from_slice(key.as_bytes());
    out[len] = 0;
    Some(out.as_ptr().cast())
}

// ---------------------------------------------------------------------------
// GspPlatform adapter
// ---------------------------------------------------------------------------

/// Turns `nv_display_gsp` into [`GspPlatform`].
///
/// The table is copied into the cursor handle at create time; `ctx` and the
/// callbacks it points at must outlive that handle.
struct GspAdapter {
    table: NvDisplayGsp,
}

impl GspAdapter {
    fn new(table: NvDisplayGsp) -> Self {
        Self { table }
    }
}

impl GspPlatform for GspAdapter {
    fn hotplug_register(&mut self) -> Return {
        let Some(callback) = self.table.hotplug_register else {
            return Return::Unsupported;
        };
        // SAFETY: non-null callback with the declared signature; `ctx` belongs
        // to the caller and is valid for the call.
        return_from_code(unsafe { callback(self.table.ctx) })
    }

    fn cursor_probe(&mut self) -> Return {
        let Some(callback) = self.table.cursor_probe else {
            return Return::Unsupported;
        };
        // SAFETY: see `hotplug_register`.
        return_from_code(unsafe { callback(self.table.ctx) })
    }

    fn cursor_image(&mut self, image: &[u32], size: u32) -> CursorSubmit {
        let Some(callback) = self.table.cursor_image else {
            return CursorSubmit {
                result: Return::Unsupported,
                exception: false,
            };
        };
        let width = size & 0xffff;
        let height = size >> 16;
        let mut submit = 0u32;
        let mut exception = 0u32;
        // SAFETY: `image` is live for the call, both output slots are live
        // locals. `out_submit` is the shim's own submit status and is not used
        // by the policy; `out_exception` becomes `CursorSubmit::exception`.
        let result = unsafe {
            callback(
                self.table.ctx,
                image.as_ptr(),
                width,
                height,
                &mut submit,
                &mut exception,
            )
        };
        CursorSubmit {
            result: return_from_code(result),
            exception: exception != 0,
        }
    }

    fn cursor_move(&mut self, x: i32, y: i32) -> Return {
        let Some(callback) = self.table.cursor_move else {
            return Return::Unsupported;
        };
        // SAFETY: non-null callback with the declared signature.
        return_from_code(unsafe { callback(self.table.ctx, x, y) })
    }

    fn cursor_show(&mut self, visible: bool) -> Return {
        let Some(callback) = self.table.cursor_show else {
            return Return::Unsupported;
        };
        // SAFETY: non-null callback with the declared signature.
        return_from_code(unsafe { callback(self.table.ctx, u32::from(visible)) })
    }

    fn dpms(&mut self, on: bool) -> Return {
        let Some(callback) = self.table.dpms else {
            return Return::Unsupported;
        };
        // SAFETY: non-null callback with the declared signature.
        return_from_code(unsafe { callback(self.table.ctx, u32::from(on)) })
    }

    fn gamma_set(&mut self, planes: &[[u16; NV_DISPLAY_GAMMA_ENTRIES]; 3]) -> Return {
        let Some(callback) = self.table.gamma_set else {
            return Return::Unsupported;
        };
        // SAFETY: the three planes are contiguous; `p2` is the per-plane count
        // the C++ passes (`kGammaCount`).
        return_from_code(unsafe {
            callback(
                self.table.ctx,
                planes.as_ptr().cast::<u16>(),
                GAMMA_PLANE_ENTRIES,
            )
        })
    }

    fn gamma_status(&mut self) -> Option<GammaStatus> {
        let callback = self.table.gamma_status?;
        let mut verified = 0u32;
        let mut mismatch = 0u32;
        // SAFETY: both output slots are live locals.
        let result = unsafe { callback(self.table.ctx, &mut verified, &mut mismatch) };
        if result != ret::SUCCESS as i32 {
            return None;
        }
        Some(GammaStatus {
            verified: verified != 0,
            mismatch,
        })
    }

    fn set_mode(&mut self, timing: [u32; 10]) -> Result<u32, Return> {
        let Some(callback) = self.table.set_mode else {
            return Err(Return::Unsupported);
        };
        let mut code = 0u32;
        // SAFETY: `timing` is a live local and `code` a live output slot.
        let result = unsafe { callback(self.table.ctx, timing.as_ptr(), &mut code) };
        if result == ret::SUCCESS as i32 {
            Ok(code)
        } else {
            Err(return_from_code(result))
        }
    }

    fn scaled_mode(&mut self, width: u32, height: u32) -> Return {
        let Some(callback) = self.table.scaled_mode else {
            return Return::Unsupported;
        };
        // SAFETY: non-null callback with the declared signature.
        return_from_code(unsafe { callback(self.table.ctx, width, height) })
    }

    fn set_property(&mut self, key: &str, value: PropValue<'_>) {
        let Some(callback) = self.table.set_property else {
            return;
        };
        let mut key_buffer = [0u8; KEY_BYTES];
        let Some(key_ptr) = c_string(key, &mut key_buffer) else {
            return;
        };
        let (kind, number, bytes, len) = match value {
            PropValue::Bool(value) => (0u32, u64::from(value), ptr::null(), 0usize),
            PropValue::U32(value) => (1u32, u64::from(value), ptr::null(), 0usize),
            PropValue::U64(value) => (2u32, value, ptr::null(), 0usize),
            PropValue::Bytes(value) => (3u32, 0u64, value.as_ptr(), value.len()),
            PropValue::Str(value) => (4u32, 0u64, value.as_ptr(), value.len()),
        };
        // SAFETY: `key_buffer` and the bytes/string borrow are live for the
        // call; the callee must copy anything it keeps.
        unsafe { callback(self.table.ctx, key_ptr, kind, number, bytes, len) };
    }
}

// ---------------------------------------------------------------------------
// GammaStore adapter
// ---------------------------------------------------------------------------

/// Turns `nv_display_gamma_store` into [`GammaStore`].
struct GammaStoreAdapter {
    table: NvDisplayGammaStore,
}

impl GammaStore for GammaStoreAdapter {
    fn read_lut(&mut self, out: &mut [u32; NV_DISPLAY_LUT_WORDS]) -> Return {
        let Some(callback) = self.table.read_lut else {
            return Return::Unsupported;
        };
        // SAFETY: `out` is a live 2058-dword array; the count matches.
        return_from_code(unsafe {
            callback(
                self.table.ctx,
                out.as_mut_ptr(),
                NV_DISPLAY_LUT_WORDS as u32,
            )
        })
    }

    fn write_lut(&mut self, lut: &[u32; NV_DISPLAY_LUT_WORDS]) -> Return {
        let Some(callback) = self.table.write_lut else {
            return Return::Unsupported;
        };
        // SAFETY: `lut` is a live 2058-dword array; the count matches.
        return_from_code(unsafe {
            callback(self.table.ctx, lut.as_ptr(), NV_DISPLAY_LUT_WORDS as u32)
        })
    }
}

// ---------------------------------------------------------------------------
// Handle access
// ---------------------------------------------------------------------------

unsafe fn head_ref<'a>(handle: *const NvDisplayHead) -> Option<&'a HeadHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: the pointer came from `nv_display_head_create` and the caller
        // keeps it valid and unique while it calls.
        Some(unsafe { &*(handle as *const HeadHandle) })
    }
}

unsafe fn head_mut<'a>(handle: *mut NvDisplayHead) -> Option<&'a mut HeadHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: see `head_ref`; calls are serialised by the caller.
        Some(unsafe { &mut *(handle as *mut HeadHandle) })
    }
}

unsafe fn cursor_mut<'a>(handle: *mut NvDisplayCursor) -> Option<&'a mut CursorHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: handle from `nv_display_cursor_create`.
        Some(unsafe { &mut *(handle as *mut CursorHandle) })
    }
}

unsafe fn hotplug_mut<'a>(handle: *mut NvDisplayHotplug) -> Option<&'a mut HotplugHandle> {
    if handle.is_null() {
        None
    } else {
        // SAFETY: handle from `nv_display_hotplug_create`.
        Some(unsafe { &mut *(handle as *mut HotplugHandle) })
    }
}

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

/// `nv_display_abi_info`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_abi_info(out: *mut NvAbi) -> i32 {
    // SAFETY: forwarded to the shared implementation's contract.
    unsafe { abi_info(out, NV_CRATE_DISPLAY_NATIVE) }
}

/// `nv_display_function_count`: 32 declarations in `nv_display.h`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_display_function_count() -> i32 {
    32
}

/// `nv_display_edid_parse`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_edid_parse(bytes: NvCbuf, out: *mut NvDisplayEdid) -> i32 {
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    // SAFETY: `bytes` follows the nv_cbuf contract.
    let bytes = match unsafe { cbuf(bytes) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    match edid::parse(bytes) {
        Ok(info) => {
            // SAFETY: `out` was validated above.
            unsafe { out.write(edid_out(&info)) };
            NV_OK
        }
        Err(error) => map_edid_error(error),
    }
}

/// `nv_display_head_create`.
///
/// An EDID that does not parse does **not** fail the create: NVDisplay keeps an
/// empty `Info` when its first read fails (`parseEdid` leaves the previous
/// table in place), and the mode table then reports the boot raster only. The
/// returned handle is valid either way; `nv_display_edid_parse` is the call
/// that reports the parse error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_create(
    edid: NvCbuf,
    path: u32,
    boot: *const NvDisplayBoot,
    aperture_bytes: u64,
    out: *mut *mut NvDisplayHead,
) -> i32 {
    if boot.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let path = match path {
        0 => Path::Native615,
        1 => Path::GopConsole,
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    // SAFETY: checked non-null.
    let boot = NvDisplayBoot {
        width: unsafe { (*boot).width },
        height: unsafe { (*boot).height },
        row_bytes: unsafe { (*boot).row_bytes },
        reserved: 0,
    };
    let raster = BootRaster {
        width: boot.width,
        height: boot.height,
        row_bytes: boot.row_bytes,
    };
    if !boot_ok(&raster) {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `edid` follows the nv_cbuf contract.
    let bytes = match unsafe { cbuf(edid) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    let info = edid::parse(bytes).unwrap_or_default();
    let scaled = ScaledTable::builtin(raster, aperture_bytes);
    let handle = Box::new(HeadHandle {
        info,
        scaled,
        path,
        boot: raster,
        aperture_bytes,
    });
    // SAFETY: `out` is a non-null writable pointer slot.
    unsafe { *out = Box::into_raw(handle).cast::<NvDisplayHead>() };
    NV_OK
}

/// `nv_display_head_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_destroy(head: *mut NvDisplayHead) -> i32 {
    if head.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: came from `nv_display_head_create`, destroyed once.
    drop(unsafe { Box::from_raw(head as *mut HeadHandle) });
    NV_OK
}

/// `nv_display_head_replace_edid`.
///
/// A parse failure leaves the current table untouched and returns the parser's
/// error; it never installs a partial EDID.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_replace_edid(
    head: *mut NvDisplayHead,
    edid: NvCbuf,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_mut(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `edid` follows the nv_cbuf contract.
    let bytes = match unsafe { cbuf(edid) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    match edid::parse(bytes) {
        Ok(info) => {
            handle.info = info;
            NV_OK
        }
        Err(error) => map_edid_error(error),
    }
}

/// `nv_display_head_mode_count`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_mode_count(
    head: *const NvDisplayHead,
    out_count: *mut u32,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_ref(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_count.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let count = head_env(handle, 0).mode_count();
    // SAFETY: checked non-null.
    unsafe { *out_count = count };
    NV_OK
}

/// `nv_display_head_fill_modes`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_fill_modes(
    head: *const NvDisplayHead,
    advertised: u32,
    out: *mut u32,
    cap: u32,
    out_count: *mut u32,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_ref(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_count.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let capacity = cap as usize;
    if capacity > isize::MAX as usize / size_of::<u32>() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if out.is_null() {
        if capacity == 0 {
            // SAFETY: checked non-null.
            unsafe { *out_count = 0 };
            return NV_OK;
        }
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the caller declared `cap` writable u32 slots and `out` is
    // non-null; `cap` is bounded above.
    let slice = unsafe { core::slice::from_raw_parts_mut(out, capacity) };
    let written = head_env(handle, 0).fill_modes(advertised, slice);
    // SAFETY: checked non-null.
    unsafe { *out_count = written as u32 };
    NV_OK
}

/// `nv_display_head_mode_info`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_mode_info(
    head: *const NvDisplayHead,
    mode: u32,
    out: *mut NvDisplayModeInfo,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_ref(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    let Some(info) = head_env(handle, 0).information(mode) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` was validated above.
    unsafe {
        out.write(NvDisplayModeInfo {
            hdr: hdr_for::<NvDisplayModeInfo>(NV_CRATE_DISPLAY_NATIVE),
            nominal_width: info.nominal_width,
            nominal_height: info.nominal_height,
            refresh_fixed16: info.refresh_fixed16,
            valid: u32::from(info.flags.valid),
            safe: u32::from(info.flags.safe),
            default_mode: u32::from(info.flags.default),
            native: u32::from(info.flags.native),
        });
    }
    NV_OK
}

/// `nv_display_head_timing_info`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_timing_info(
    head: *const NvDisplayHead,
    mode: u32,
    out: *mut NvDisplayTimingInfo,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_ref(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    let Some(info) = head_env(handle, 0).timing_info(mode) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    let (has_scaled, scaled_width, scaled_height) = match info.scaled {
        Some((width, height)) => (1u32, width, height),
        None => (0u32, 0, 0),
    };
    // SAFETY: `out` was validated above.
    unsafe {
        out.write(NvDisplayTimingInfo {
            hdr: hdr_for::<NvDisplayTimingInfo>(NV_CRATE_DISPLAY_NATIVE),
            detailed: u32::from(info.detailed),
            h_sync_positive: u32::from(info.h_sync_positive),
            v_sync_positive: u32::from(info.v_sync_positive),
            has_scaled,
            scaled_width,
            scaled_height,
            horizontal_active: info.horizontal_active,
            horizontal_blanking: info.horizontal_blanking,
            horizontal_sync_offset: info.horizontal_sync_offset,
            horizontal_sync_pulse_width: info.horizontal_sync_pulse_width,
            vertical_active: info.vertical_active,
            vertical_blanking: info.vertical_blanking,
            vertical_sync_offset: info.vertical_sync_offset,
            vertical_sync_pulse_width: info.vertical_sync_pulse_width,
            pixel_clock_hz: info.pixel_clock_hz,
            min_pixel_clock_hz: info.min_pixel_clock_hz,
            max_pixel_clock_hz: info.max_pixel_clock_hz,
        });
    }
    NV_OK
}

/// `nv_display_head_pixel_info`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_pixel_info(
    head: *const NvDisplayHead,
    mode: u32,
    depth: u32,
    out: *mut NvDisplayPixelInfo,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_ref(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    let Some(info) = head_env(handle, 0).pixel_information(mode, depth) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` was validated above.
    unsafe {
        out.write(NvDisplayPixelInfo {
            hdr: hdr_for::<NvDisplayPixelInfo>(NV_CRATE_DISPLAY_NATIVE),
            bytes_per_row: info.bytes_per_row,
            active_width: info.active_width,
            active_height: info.active_height,
        });
    }
    NV_OK
}

/// `nv_display_head_default`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_default(
    head: *const NvDisplayHead,
    has_requested: u32,
    requested_w: u32,
    requested_h: u32,
    out_mode: *mut u32,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_ref(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_mode.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let requested = if has_requested != 0 {
        Some((requested_w, requested_h))
    } else {
        None
    };
    let mode = modes::default_mode(&handle.info, requested, handle.boot);
    // SAFETY: checked non-null.
    unsafe { *out_mode = mode };
    NV_OK
}

/// `nv_display_head_set_mode`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_set_mode(
    head: *mut NvDisplayHead,
    mode: u32,
    depth: u32,
    current_mode: u32,
    out: *mut NvDisplaySetMode,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_mut(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    let plan = match head_env(handle, current_mode).set_mode_plan(mode, depth) {
        Ok(plan) => plan,
        Err(rejection) => return map_rejection(rejection),
    };
    let mut value = NvDisplaySetMode {
        hdr: hdr_for::<NvDisplaySetMode>(NV_CRATE_DISPLAY_NATIVE),
        kind: 0,
        width: 0,
        height: 0,
        timing: [0; 10],
    };
    match plan {
        SetModePlan::Unchanged => {}
        SetModePlan::Scaled { width, height } => {
            value.kind = 1;
            value.width = width;
            value.height = height;
        }
        SetModePlan::Program { timing } => {
            value.kind = 2;
            value.timing = timing;
        }
    }
    // SAFETY: `out` was validated above.
    unsafe { out.write(value) };
    NV_OK
}

/// `nv_display_head_validate_timing`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_validate_timing(
    head: *const NvDisplayHead,
    timing: *const NvDisplayOsTiming,
    out_ok: *mut u32,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_ref(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if timing.is_null() || out_ok.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null and the caller covers the struct (input_ready).
    if let Err(error) = unsafe { input_ready(timing) } {
        return error;
    }
    // SAFETY: checked non-null.
    let timing = unsafe { &*timing };
    let Some(os) = os_timing(timing, handle.boot) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    let ok = modes::scaled_ok(&os, handle.boot, handle.aperture_bytes);
    // SAFETY: checked non-null.
    unsafe { *out_ok = u32::from(ok) };
    NV_OK
}

/// `nv_display_head_add_scaled`.
///
/// The v1 timing struct has one active-size pair. For a scaled timing the pair
/// is the requested scan-out size: the wrapper sets `OsTiming.h_active`/
/// `v_active` from the head's boot raster (`scaled_ok` requires equality) and
/// `h_scaled`/`v_scaled` from the pair. `flags` must be 0. A timing the table
/// refuses (clash, ratio, alignment, aperture, duplicate of a built-in) returns
/// `NV_ERR_UNSUPPORTED` rather than a silent success.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_add_scaled(
    head: *mut NvDisplayHead,
    timing: *const NvDisplayOsTiming,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_mut(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if timing.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null and the caller covers the struct (input_ready).
    if let Err(error) = unsafe { input_ready(timing) } {
        return error;
    }
    // SAFETY: checked non-null.
    let timing = unsafe { &*timing };
    let Some(os) = os_timing(timing, handle.boot) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    let installed = handle
        .scaled
        .install_os(&[os], handle.aperture_bytes, handle.boot);
    if installed == 0 {
        NV_ERR_UNSUPPORTED
    } else {
        NV_OK
    }
}

/// `nv_display_head_scaled_needed`: is an installed scaled mode the size asked
/// for?
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_head_scaled_needed(
    head: *const NvDisplayHead,
    width: u32,
    height: u32,
    out_needed: *mut u32,
) -> i32 {
    // SAFETY: `head` is null or a live handle.
    let Some(handle) = (unsafe { head_ref(head) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_needed.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let needed = handle.scaled.modes[..handle.scaled.count]
        .iter()
        .any(|mode| mode.timing.h_scaled == width && mode.timing.v_scaled == height);
    // SAFETY: checked non-null.
    unsafe { *out_needed = u32::from(needed) };
    NV_OK
}

/// `nv_display_probe_decide`.
///
/// `nv_display_probe_facts` carries no GOP console base or depth. The wrapper
/// uses `bar1.start` as the base and 32 bpp, which is the geometry
/// `getConsoleInfo` reports for a linear aperture at BAR1; a console at an
/// offset into BAR1 cannot be expressed and is treated as at `bar1.start`.
/// `native615_valid == 0` makes the wrapper pass no native615 facts, so the
/// shim's own validation is honoured before `fallback::decide` re-validates.
/// The native615 byte count is `row_bytes * height` (saturating to 0 on
/// overflow, which makes the second validation refuse it).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_probe_decide(
    facts: *const NvDisplayProbeFacts,
    out: *mut NvDisplayDecision,
) -> i32 {
    if facts.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    // SAFETY: `facts` is null or a readable input struct.
    if let Err(error) = unsafe { input_ready(facts) } {
        return error;
    }
    // SAFETY: checked non-null.
    let facts = unsafe { &*facts };

    let bar1 = if facts.has_bar1 != 0 {
        Some(Range::new(facts.bar1_start, facts.bar1_bytes))
    } else {
        None
    };
    let gsp_bar1 = if facts.has_gsp_bar1 != 0 {
        Some(Range::new(facts.gsp_bar1_start, facts.gsp_bar1_bytes))
    } else {
        None
    };
    let native615 = if facts.has_native615 != 0 && facts.native615_valid != 0 {
        let bytes = u64::from(facts.native615_row_bytes)
            .checked_mul(u64::from(facts.native615_height))
            .unwrap_or(0);
        Some(Native615Fb {
            phys: facts.native615_phys,
            bytes,
            width: u64::from(facts.native615_width),
            height: u64::from(facts.native615_height),
            row_bytes: u64::from(facts.native615_row_bytes),
        })
    } else {
        None
    };
    let console = if facts.has_console != 0 {
        Some(ConsoleInfo {
            base: bar1.map_or(0, |range| range.start),
            width: facts.console_width,
            height: facts.console_height,
            row_bytes: facts.console_row_bytes,
            depth: 32,
        })
    } else {
        None
    };
    let gate = if facts.gate_present != 0 {
        Some(if facts.gate_persist != 0 {
            NvdispGate::Persist
        } else {
            NvdispGate::OneShot
        })
    } else {
        None
    };
    let decision = fallback::decide(&ProbeFacts {
        vendor: facts.vendor,
        device: facts.device,
        gate,
        native615,
        console,
        bar1,
        gsp_bar1,
    });

    let mut reason = [0u8; 64];
    let bytes = decision.reason.as_bytes();
    let copy = bytes.len().min(reason.len() - 1);
    reason[..copy].copy_from_slice(&bytes[..copy]);
    let (has_path, path) = match decision.path {
        Some(Path::Native615) => (1u32, NV_DISPLAY_PATH_NATIVE615),
        Some(Path::GopConsole) => (1u32, NV_DISPLAY_PATH_GOP_CONSOLE),
        None => (0u32, 0),
    };
    let (has_aperture, aperture_start, aperture_bytes) = match decision.aperture {
        Some(range) => (1u32, range.start, range.bytes),
        None => (0u32, 0, 0),
    };
    let (has_geometry, width, height, row_bytes) = match decision.geometry {
        Some(geometry) => (1u32, geometry.width, geometry.height, geometry.row_bytes),
        None => (0u32, 0, 0, 0),
    };
    let owner = match decision.owner {
        fallback::Owner::NvDisplay => NV_DISPLAY_OWNER_NVDISPLAY,
        fallback::Owner::NvFramebuffer => NV_DISPLAY_OWNER_NVFRAMEBUFFER,
        fallback::Owner::IonDrv => NV_DISPLAY_OWNER_IONDRV,
    };
    // SAFETY: `out` was validated above.
    unsafe {
        out.write(NvDisplayDecision {
            hdr: hdr_for::<NvDisplayDecision>(NV_CRATE_DISPLAY_NATIVE),
            owner,
            has_path,
            path,
            gate_consumed: u32::from(decision.gate_consumed),
            has_aperture,
            aperture_start,
            aperture_bytes,
            has_geometry,
            width,
            height,
            row_bytes,
            reason,
        });
    }
    NV_OK
}

/// `nv_display_probe_scores`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_probe_scores(
    out_nvdisplay: *mut i32,
    out_nvframebuffer: *mut i32,
) -> i32 {
    if out_nvdisplay.is_null() || out_nvframebuffer.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let scores = fallback::probe_scores();
    // SAFETY: both output pointers were checked non-null.
    unsafe {
        *out_nvdisplay = scores[0].1;
        *out_nvframebuffer = scores[1].1;
    }
    NV_OK
}

/// `nv_display_refresh_override`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_refresh_override(hz: u32, out_valid: *mut u32) -> i32 {
    if out_valid.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let valid = fallback::refresh_override_valid(hz);
    // SAFETY: checked non-null.
    unsafe { *out_valid = u32::from(valid) };
    NV_OK
}

/// `nv_display_gamma_os`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_gamma_os(
    channel_count: u32,
    data_count: u32,
    data_width: u32,
    data: NvCbuf,
    out: *mut NvDisplayGammaTable,
) -> i32 {
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    // SAFETY: `data` follows the nv_cbuf contract.
    let data = match unsafe { cbuf(data) } {
        Ok(slice) => slice,
        Err(error) => return error,
    };
    match GammaTable::from_os_table(channel_count, data_count, data_width, data) {
        Ok(table) => {
            // SAFETY: `out` was validated above.
            unsafe { out.write(gamma_out(&table)) };
            NV_OK
        }
        Err(error) => map_gamma_error(error),
    }
}

/// `nv_display_gamma_identity`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_gamma_identity(out: *mut NvDisplayGammaTable) -> i32 {
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    let table = GammaTable::identity();
    // SAFETY: `out` was validated above.
    unsafe { out.write(gamma_out(&table)) };
    NV_OK
}

/// `nv_display_gamma_program`.
///
/// `*out` is written with the crate's diagnostics even when the programming
/// fails (the fields are the last verified/mismatch values), and the return
/// code is the `nv_status` mapping of the crate's `Return`. A store with a null
/// `read_lut` or `write_lut` is refused before any call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_gamma_program(
    store: *const NvDisplayGammaStore,
    table: *const NvDisplayGammaTable,
    out: *mut NvDisplayGammaStatus,
) -> i32 {
    if store.is_null() || table.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    // SAFETY: `table` is null or a readable input struct.
    if let Err(error) = unsafe { input_ready(table) } {
        return error;
    }
    // SAFETY: checked non-null.
    let store = unsafe { &*store };
    if store.read_lut.is_none() || store.write_lut.is_none() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null.
    let table = unsafe { &*table };
    let converted = GammaTable {
        planes: table.planes,
        identity: table.identity != 0,
    };
    let mut adapter = GammaStoreAdapter { table: *store };
    let mut stats = GammaStats::default();
    let result = gamma::program(&mut adapter, &converted, &mut stats);
    // SAFETY: `out` was validated above.
    unsafe {
        out.write(NvDisplayGammaStatus {
            hdr: hdr_for::<NvDisplayGammaStatus>(NV_CRATE_DISPLAY_NATIVE),
            verified: u32::from(stats.last_verified),
            mismatch_words: stats.last_mismatch,
        });
    }
    status_from_return(result)
}

/// `nv_display_hotplug_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_hotplug_create(out: *mut *mut NvDisplayHotplug) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let handle = Box::new(HotplugHandle {
        machine: HotplugMachine::default(),
        retry_pending: false,
    });
    // SAFETY: `out` is a non-null writable pointer slot.
    unsafe { *out = Box::into_raw(handle).cast::<NvDisplayHotplug>() };
    NV_OK
}

/// `nv_display_hotplug_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_hotplug_destroy(machine: *mut NvDisplayHotplug) -> i32 {
    if machine.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: came from `nv_display_hotplug_create`, destroyed once.
    drop(unsafe { Box::from_raw(machine as *mut HotplugHandle) });
    NV_OK
}

struct MergedEffects {
    clear: bool,
    read: bool,
    notify: bool,
    retry_after: Option<u32>,
}

fn merge_effects(effects: &Effects, into: &mut MergedEffects) {
    for action in effects.iter() {
        match action {
            HotplugAction::ClearEdid => into.clear = true,
            HotplugAction::ReadEdid(_) => into.read = true,
            HotplugAction::Notify(_) => into.notify = true,
            HotplugAction::RetryAuxAfter(delay) => into.retry_after = Some(delay),
            HotplugAction::RequestRetrain | HotplugAction::ArmPoll => {}
        }
    }
}

/// `nv_display_hotplug_step`.
///
/// The v1 sample has no display id (the wrapper uses 0), no transport-error
/// case (the caller must skip the call when the AUX read itself failed) and
/// combines the link sample with the EDID read result. A `present == 0` sample
/// is `NoDevice`; the first one asks for a 20 ms retry and the wrapper records
/// that, so the next call uses `poll_after_retry` and the three-sample unplug
/// debounce can actually complete. `edid_read_ok`/`edid_blocks` feed
/// `on_edid_result` when either is non-zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_hotplug_step(
    machine: *mut NvDisplayHotplug,
    sample: *const NvDisplayLinkSample,
    out: *mut NvDisplayHotplugEffects,
) -> i32 {
    // SAFETY: `machine` is null or a live handle.
    let Some(handle) = (unsafe { hotplug_mut(machine) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    // SAFETY: `out` is null or a writable output struct.
    if let Err(error) = unsafe { output_ready(out) } {
        return error;
    }
    // SAFETY: `sample` is null or a readable input struct.
    if let Err(error) = unsafe { input_ready(sample) } {
        return error;
    }
    // SAFETY: checked non-null.
    let sample = unsafe { &*sample };
    let link = if sample.present == 0 {
        LinkSample::NoDevice
    } else if sample.lanes_locked != 0 {
        LinkSample::Locked {
            display: HOTPLUG_DISPLAY_ID,
        }
    } else {
        // The raw pair is not in the ABI; a value that is not 0x77/0x77 is
        // enough for the policy's "locked" predicate and its diagnostics.
        LinkSample::Unlocked {
            display: HOTPLUG_DISPLAY_ID,
            lanes: [hotplug::LANE_STATUS_LOCKED, 0x76],
        }
    };
    let plugs_before = handle.machine.plugs;
    let effects = if handle.retry_pending {
        handle.retry_pending = false;
        handle.machine.poll_after_retry(link)
    } else {
        handle.machine.poll(link)
    };
    let mut merged = MergedEffects {
        clear: false,
        read: false,
        notify: false,
        retry_after: None,
    };
    merge_effects(&effects, &mut merged);
    if sample.edid_read_ok != 0 || sample.edid_blocks != 0 {
        let edid = handle.machine.on_edid_result(sample.edid_read_ok != 0);
        merge_effects(&edid, &mut merged);
    }
    handle.retry_pending = merged.retry_after.is_some();
    let action = if merged.clear {
        NV_DISPLAY_HOTPLUG_UNPLUG
    } else if merged.read {
        if handle.machine.plugs > plugs_before {
            NV_DISPLAY_HOTPLUG_REPLUG
        } else {
            NV_DISPLAY_HOTPLUG_READ_EDID
        }
    } else {
        NV_DISPLAY_HOTPLUG_NONE
    };
    // SAFETY: `out` was validated above.
    unsafe {
        out.write(NvDisplayHotplugEffects {
            hdr: hdr_for::<NvDisplayHotplugEffects>(NV_CRATE_DISPLAY_NATIVE),
            action,
            raise_connect_interrupt: u32::from(merged.notify),
            repoll_after_ms: merged.retry_after.unwrap_or(0),
            reserved: 0,
        });
    }
    NV_OK
}

/// `nv_display_cursor_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_cursor_create(
    gsp: *const NvDisplayGsp,
    out: *mut *mut NvDisplayCursor,
) -> i32 {
    if gsp.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: checked non-null.
    let table = unsafe { *gsp };
    // The header has no NVRAM gate inputs. The caller only reaches this ABI
    // when it wants the hardware path (`opt_in`), and the platform gate is
    // "a probe callback exists".
    let policy = CursorPolicy::new(true, table.cursor_probe.is_some());
    let handle = Box::new(CursorHandle { policy, gsp: table });
    // SAFETY: `out` is a non-null writable pointer slot.
    unsafe { *out = Box::into_raw(handle).cast::<NvDisplayCursor>() };
    NV_OK
}

/// `nv_display_cursor_destroy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_cursor_destroy(cursor: *mut NvDisplayCursor) -> i32 {
    if cursor.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: came from `nv_display_cursor_create`, destroyed once.
    drop(unsafe { Box::from_raw(cursor as *mut CursorHandle) });
    NV_OK
}

/// `nv_display_cursor_probe`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_cursor_probe(
    cursor: *mut NvDisplayCursor,
    out_allowed: *mut u32,
) -> i32 {
    // SAFETY: `cursor` is null or a live handle.
    let Some(handle) = (unsafe { cursor_mut(cursor) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_allowed.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let mut gsp = GspAdapter::new(handle.gsp);
    let allowed = handle.policy.probe(&mut gsp);
    // SAFETY: checked non-null.
    unsafe { *out_allowed = u32::from(allowed) };
    NV_OK
}

/// `nv_display_cursor_image`.
///
/// `converted != 0` means the image reached the platform function; `width` and
/// `height` are then its converted size. `submit_result`/`submit_exception` are
/// what `nvgsp-cursor-image` reported (the `nv_display_return` code and the
/// `coreException()` flag). `*out_return` receives the C++ `setCursorImage`
/// return code (`nv_display_return` values); the function result is `nv_status`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_cursor_image(
    cursor: *mut NvDisplayCursor,
    width: u32,
    height: u32,
    converted: u32,
    submit_result: u32,
    submit_exception: u32,
    out_return: *mut u32,
) -> i32 {
    // SAFETY: `cursor` is null or a live handle.
    let Some(handle) = (unsafe { cursor_mut(cursor) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_return.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let converted_size = if converted != 0 {
        Some((width, height))
    } else {
        None
    };
    let submit = converted_size.map(|_| CursorSubmit {
        result: return_from_code(i32::try_from(submit_result).unwrap_or(ret::ERROR as i32)),
        exception: submit_exception != 0,
    });
    let mut gsp = GspAdapter::new(handle.gsp);
    let result = handle.policy.image_result(&mut gsp, converted_size, submit);
    // SAFETY: checked non-null.
    unsafe { *out_return = return_code(result) };
    NV_OK
}

/// `nv_display_cursor_state`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_cursor_state(
    cursor: *mut NvDisplayCursor,
    x: i32,
    y: i32,
    visible: u32,
    out_return: *mut u32,
) -> i32 {
    // SAFETY: `cursor` is null or a live handle.
    let Some(handle) = (unsafe { cursor_mut(cursor) }) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_return.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let mut gsp = GspAdapter::new(handle.gsp);
    let result = handle.policy.cursor_state(&mut gsp, x, y, visible != 0);
    // SAFETY: checked non-null.
    unsafe { *out_return = return_code(result) };
    NV_OK
}

/// `nv_display_surface_fits`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_surface_fits(
    aperture_start: u64,
    aperture_bytes: u64,
    pitch: u32,
    height: u32,
    out_fits: *mut u32,
) -> i32 {
    if out_fits.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let fits = surface::fits_aperture(Range::new(aperture_start, aperture_bytes), pitch, height);
    // SAFETY: checked non-null.
    unsafe { *out_fits = u32::from(fits) };
    NV_OK
}

/// `nv_display_surface_bytes`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nv_display_surface_bytes(
    pitch: u32,
    height: u32,
    out_bytes: *mut u64,
) -> i32 {
    if out_bytes.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let Some(bytes) = surface::scanout_bytes(pitch, height) else {
        return NV_ERR_RANGE;
    };
    // SAFETY: checked non-null.
    unsafe { *out_bytes = bytes };
    NV_OK
}

// Keep the source-name helper referenced: it documents the `Source` mapping
// used by `timing_out` and fails to compile if the enum changes.
const _: fn(Source) -> &'static str = source_name;
const _: usize = NV_DISPLAY_MAX_MODES + NV_DISPLAY_MAX_SCALED + NV_DISPLAY_CURSOR_MAX;
const _: usize = NV_DISPLAY_LUT_ENTRIES + NV_DISPLAY_LUT_WORDS + NV_DISPLAY_NAME_BYTES;
const _: usize = size_of::<NvBuf>() + size_of::<NvCbuf>();
const _: i32 = NV_ERR_NO_SPACE;

#[cfg(test)]
mod adapter_tests {
    //! Direct tests of every `nv_display_gsp` and `nv_display_gamma_store`
    //! callback through [`GspAdapter`] and [`GammaStoreAdapter`].
    //!
    //! `nv_display_cursor_*` exercises probe/move/show/set_property and the
    //! gamma program exercises the store; the hotplug, DPMS, gamma-set/status,
    //! set-mode and scaled-mode callbacks have no exported caller in this
    //! header, so they are covered here.

    use super::*;
    use core::ffi::c_void;

    struct State {
        hotplug_calls: u32,
        probe_calls: u32,
        images: Vec<(u32, u32, usize)>,
        moves: Vec<(i32, i32)>,
        shows: Vec<u32>,
        dpms: Vec<u32>,
        gamma: Vec<u16>,
        set_modes: Vec<[u32; 10]>,
        scaled: Vec<(u32, u32)>,
        props: Vec<(u32, u64, Vec<u8>)>,
        reads: u32,
        writes: u32,
        words: [u32; NV_DISPLAY_LUT_WORDS],
    }

    impl Default for State {
        fn default() -> Self {
            Self {
                hotplug_calls: 0,
                probe_calls: 0,
                images: Vec::new(),
                moves: Vec::new(),
                shows: Vec::new(),
                dpms: Vec::new(),
                gamma: Vec::new(),
                set_modes: Vec::new(),
                scaled: Vec::new(),
                props: Vec::new(),
                reads: 0,
                writes: 0,
                words: [0; NV_DISPLAY_LUT_WORDS],
            }
        }
    }

    unsafe fn state<'a>(ctx: *mut c_void) -> &'a mut State {
        // SAFETY: the test passes a live `&mut State` as `ctx`.
        unsafe { &mut *(ctx as *mut State) }
    }

    unsafe fn key(key: *const c_char) -> String {
        if key.is_null() {
            return String::new();
        }
        // SAFETY: the adapter NUL-terminates its stack key buffer.
        unsafe { std::ffi::CStr::from_ptr(key) }
            .to_string_lossy()
            .into_owned()
    }

    unsafe extern "C" fn g_hotplug(ctx: *mut c_void) -> i32 {
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        state.hotplug_calls += 1;
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn g_probe(ctx: *mut c_void) -> i32 {
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        state.probe_calls += 1;
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn g_image(
        ctx: *mut c_void,
        argb: *const u32,
        width: u32,
        height: u32,
        out_submit: *mut u32,
        out_exception: *mut u32,
    ) -> i32 {
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        let count = if argb.is_null() {
            0
        } else {
            (width as usize).saturating_mul(height as usize)
        };
        state.images.push((width, height, count));
        if !out_submit.is_null() {
            // SAFETY: live output slot.
            unsafe { *out_submit = 1 };
        }
        if !out_exception.is_null() {
            // SAFETY: live output slot.
            unsafe { *out_exception = 1 };
        }
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn g_move(ctx: *mut c_void, x: i32, y: i32) -> i32 {
        // SAFETY: live state.
        unsafe { state(ctx) }.moves.push((x, y));
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn g_show(ctx: *mut c_void, visible: u32) -> i32 {
        // SAFETY: live state.
        unsafe { state(ctx) }.shows.push(visible);
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn g_dpms(ctx: *mut c_void, on: u32) -> i32 {
        // SAFETY: live state.
        unsafe { state(ctx) }.dpms.push(on);
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn g_gamma(ctx: *mut c_void, rgb: *const u16, count: u32) -> i32 {
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        if !rgb.is_null() {
            // SAFETY: live input of `count` entries.
            state.gamma = unsafe { core::slice::from_raw_parts(rgb, count as usize) }.to_vec();
        }
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn g_status(ctx: *mut c_void, verified: *mut u32, mismatch: *mut u32) -> i32 {
        let _ = unsafe { state(ctx) };
        if !verified.is_null() {
            // SAFETY: live output slot.
            unsafe { *verified = 1 };
        }
        if !mismatch.is_null() {
            // SAFETY: live output slot.
            unsafe { *mismatch = 3 };
        }
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn g_set_mode(
        ctx: *mut c_void,
        words: *const u32,
        out_code: *mut u32,
    ) -> i32 {
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        if words.is_null() {
            return ret::BAD_ARGUMENT as i32;
        }
        // SAFETY: live 10-word input.
        state
            .set_modes
            .push(unsafe { *(words as *const [u32; 10]) });
        if !out_code.is_null() {
            // SAFETY: live output slot.
            unsafe { *out_code = 42 };
        }
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn g_scaled(ctx: *mut c_void, width: u32, height: u32) -> i32 {
        // SAFETY: live state.
        unsafe { state(ctx) }.scaled.push((width, height));
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn g_property(
        ctx: *mut c_void,
        key_ptr: *const c_char,
        kind: u32,
        number: u64,
        bytes: *const u8,
        len: usize,
    ) {
        let _key = unsafe { key(key_ptr) };
        let payload = if bytes.is_null() || len == 0 {
            Vec::new()
        } else {
            // SAFETY: live payload of `len` bytes.
            unsafe { core::slice::from_raw_parts(bytes, len) }.to_vec()
        };
        // SAFETY: live state.
        unsafe { state(ctx) }.props.push((kind, number, payload));
    }

    fn gsp_table(state: &mut State) -> NvDisplayGsp {
        NvDisplayGsp {
            ctx: (state as *mut State).cast(),
            hotplug_register: Some(g_hotplug),
            cursor_probe: Some(g_probe),
            cursor_image: Some(g_image),
            cursor_move: Some(g_move),
            cursor_show: Some(g_show),
            dpms: Some(g_dpms),
            gamma_set: Some(g_gamma),
            gamma_status: Some(g_status),
            set_mode: Some(g_set_mode),
            scaled_mode: Some(g_scaled),
            set_property: Some(g_property),
        }
    }

    unsafe extern "C" fn s_read(ctx: *mut c_void, out: *mut u32, count: u32) -> i32 {
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        state.reads += 1;
        if out.is_null() {
            return ret::BAD_ARGUMENT as i32;
        }
        // SAFETY: live output of `count` dwords.
        let slice = unsafe { core::slice::from_raw_parts_mut(out, count as usize) };
        let take = slice.len().min(state.words.len());
        slice[..take].copy_from_slice(&state.words[..take]);
        ret::SUCCESS as i32
    }

    unsafe extern "C" fn s_write(ctx: *mut c_void, words: *const u32, count: u32) -> i32 {
        // SAFETY: live state.
        let state = unsafe { state(ctx) };
        state.writes += 1;
        if words.is_null() {
            return ret::BAD_ARGUMENT as i32;
        }
        // SAFETY: live input of `count` dwords.
        let slice = unsafe { core::slice::from_raw_parts(words, count as usize) };
        let take = slice.len().min(state.words.len());
        state.words[..take].copy_from_slice(&slice[..take]);
        ret::SUCCESS as i32
    }

    #[test]
    fn every_gsp_callback_is_invoked_and_mapped() {
        let mut state = State::default();
        let table = gsp_table(&mut state);
        let mut adapter = GspAdapter::new(table);

        assert_eq!(adapter.hotplug_register(), Return::Success);
        assert_eq!(adapter.cursor_probe(), Return::Success);
        let submit = adapter.cursor_image(&[0u32; 4], 2 | (3 << 16));
        assert_eq!(submit.result, Return::Success);
        assert!(submit.exception);
        assert_eq!(state.images, vec![(2, 3, 6)]);
        assert_eq!(adapter.cursor_move(10, 20), Return::Success);
        assert_eq!(adapter.cursor_show(true), Return::Success);
        assert_eq!(adapter.dpms(false), Return::Success);
        assert_eq!(state.moves, vec![(10, 20)]);
        assert_eq!(state.shows, vec![1]);
        assert_eq!(state.dpms, vec![0]);

        let planes = [[7u16; NV_DISPLAY_GAMMA_ENTRIES]; 3];
        assert_eq!(adapter.gamma_set(&planes), Return::Success);
        assert_eq!(state.gamma.len(), NV_DISPLAY_GAMMA_ENTRIES);
        assert!(state.gamma.iter().all(|value| *value == 7));
        let status = adapter.gamma_status().expect("status");
        assert!(status.verified);
        assert_eq!(status.mismatch, 3);

        let timing = [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 10];
        assert_eq!(adapter.set_mode(timing), Ok(42));
        assert_eq!(state.set_modes, vec![timing]);
        assert_eq!(adapter.scaled_mode(5120, 2880), Return::Success);
        assert_eq!(state.scaled, vec![(5120, 2880)]);

        adapter.set_property("NVDisplay-hwcursor", PropValue::Bool(true));
        adapter.set_property("NVDisplay-hwcursor-reason", PropValue::Str("probe-ok"));
        adapter.set_property("NVDisplay-bytes", PropValue::Bytes(&[1, 2, 3]));
        assert_eq!(state.props.len(), 3);
        assert_eq!(state.props[0], (0, 1, Vec::new()));
        assert_eq!(state.props[1], (4, 0, b"probe-ok".to_vec()));
        assert_eq!(state.props[2], (3, 0, vec![1, 2, 3]));
    }

    #[test]
    fn null_gsp_callbacks_are_absent_not_successful() {
        let mut state = State::default();
        let mut table = gsp_table(&mut state);
        table.hotplug_register = None;
        table.cursor_probe = None;
        table.cursor_image = None;
        table.cursor_move = None;
        table.cursor_show = None;
        table.dpms = None;
        table.gamma_set = None;
        table.gamma_status = None;
        table.set_mode = None;
        table.scaled_mode = None;
        table.set_property = None;
        let mut adapter = GspAdapter::new(table);

        assert_eq!(adapter.hotplug_register(), Return::Unsupported);
        assert_eq!(adapter.cursor_probe(), Return::Unsupported);
        let submit = adapter.cursor_image(&[0], 1 | (1 << 16));
        assert_eq!(submit.result, Return::Unsupported);
        assert!(!submit.exception);
        assert_eq!(adapter.cursor_move(0, 0), Return::Unsupported);
        assert_eq!(adapter.cursor_show(false), Return::Unsupported);
        assert_eq!(adapter.dpms(true), Return::Unsupported);
        assert_eq!(
            adapter.gamma_set(&[[0u16; NV_DISPLAY_GAMMA_ENTRIES]; 3]),
            Return::Unsupported
        );
        assert_eq!(adapter.gamma_status(), None);
        assert_eq!(adapter.set_mode([0; 10]), Err(Return::Unsupported));
        assert_eq!(adapter.scaled_mode(0, 0), Return::Unsupported);
        adapter.set_property("x", PropValue::Bool(false));
    }

    #[test]
    fn gamma_store_adapter_reads_and_writes() {
        let mut state = State::default();
        state.words[0] = 0xdead_beef;
        let table = NvDisplayGammaStore {
            ctx: (&mut state as *mut State).cast(),
            read_lut: Some(s_read),
            write_lut: Some(s_write),
        };
        let mut adapter = GammaStoreAdapter { table };
        let mut out = [0u32; NV_DISPLAY_LUT_WORDS];
        assert_eq!(adapter.read_lut(&mut out), Return::Success);
        assert_eq!(out[0], 0xdead_beef);
        assert_eq!(state.reads, 1);

        let mut lut = [0u32; NV_DISPLAY_LUT_WORDS];
        lut[1] = 0x1234_5678;
        assert_eq!(adapter.write_lut(&lut), Return::Success);
        assert_eq!(state.words[1], 0x1234_5678);
        assert_eq!(state.writes, 1);

        // A missing callback is unsupported, not a silent success.
        let mut empty = GammaStoreAdapter {
            table: NvDisplayGammaStore {
                ctx: ptr::null_mut(),
                read_lut: None,
                write_lut: None,
            },
        };
        assert_eq!(empty.read_lut(&mut out), Return::Unsupported);
        assert_eq!(empty.write_lut(&lut), Return::Unsupported);
    }
}
