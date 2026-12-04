//! Shared test support: the `extern "C"` declarations of every export, a
//! name→address table, and C-style callback recorders.
//!
//! The declarations are written by hand from `shims/include/nv_accel.h` and
//! `nv_display.h`, so every test enters through the real ABI rather than a safe
//! Rust path. `exported_symbols()` references each one, which forces the linker
//! to resolve every `#[unsafe(no_mangle)]` export; a lost export fails to link
//! and `tests/header_agreement.rs` compares the table with the inventory.
//!
//! The recorders are ordinary Rust structs passed as `void *ctx` to
//! `extern "C"` callbacks. That is the same contract a C shim has: the callee
//! dereferences `ctx` only during the call.

#![allow(dead_code)]

use core::ffi::{c_char, c_void};
use core::mem::size_of;

use nv_ffi_gpu::accel::*;
use nv_ffi_gpu::common::*;
use nv_ffi_gpu::display::*;

#[allow(non_snake_case)]
pub mod ffi {
    use super::*;

    unsafe extern "C" {
        // ----- nv_accel.h ---------------------------------------------------
        pub fn nv_accel_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_accel_function_count() -> i32;
        pub fn nv_accel_start(
            port: *const NvAccelPort,
            inputs: *const NvAccelStartInputs,
            locks_ok: u32,
            stamp_buffer_ok: u32,
            out: *mut NvAccelStartResult,
        ) -> i32;
        pub fn nv_accel_launch_create(enabled: u32, out: *mut *mut NvAccelLaunch) -> i32;
        pub fn nv_accel_launch_destroy(seq: *mut NvAccelLaunch) -> i32;
        pub fn nv_accel_launch_step(
            seq: *mut NvAccelLaunch,
            now_ns: u64,
            obs: *const NvAccelObservation,
            out: *mut NvAccelAction,
        ) -> i32;
        pub fn nv_accel_launch_on_go(
            seq: *mut NvAccelLaunch,
            now_ns: u64,
            ok: u32,
            out: *mut NvAccelAction,
        ) -> i32;
        pub fn nv_accel_launch_failure(
            seq: *const NvAccelLaunch,
            out_failure: *mut u32,
            out_started: *mut u32,
        ) -> i32;
        pub fn nv_accel_crash_create(marker_present: u32, out: *mut *mut NvAccelCrashGuard) -> i32;
        pub fn nv_accel_crash_destroy(guard: *mut NvAccelCrashGuard) -> i32;
        pub fn nv_accel_crash_boot(guard: *mut NvAccelCrashGuard, out_stale: *mut u32) -> i32;
        pub fn nv_accel_crash_arm(guard: *mut NvAccelCrashGuard) -> i32;
        pub fn nv_accel_crash_disarm(guard: *mut NvAccelCrashGuard) -> i32;
        pub fn nv_accel_crash_armed(guard: *const NvAccelCrashGuard, out_armed: *mut u32) -> i32;
        pub fn nv_accel_agdc_size(attribute: u32, out_bytes: *mut u32) -> i32;
        pub fn nv_accel_agdc_vendor_info(ids: *const NvAccelGpuIds, out: NvBuf) -> i32;
        pub fn nv_accel_agdc_gpu_capability(out: NvBuf) -> i32;
        pub fn nv_accel_agdc_flag_word(out: NvBuf) -> i32;
        pub fn nv_accel_agdc_framebuffers(set: *const NvAccelFramebuffers, out: NvBuf) -> i32;
        pub fn nv_accel_agdc_fb_flag(
            input: NvCbuf,
            set: *const NvAccelFramebuffers,
            out: NvBuf,
        ) -> i32;
        pub fn nv_accel_agdc_711(
            sub: u32,
            pipe: *const NvAccelPipe711,
            override_bytes: NvCbuf,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_accel_prop_lookup(
            key: *const u8,
            out_type: *mut u32,
            out_disposition: *mut u32,
        ) -> i32;
        pub fn nv_accel_publish_start(port: *const NvAccelPort, version: *const u8) -> i32;
        pub fn nv_accel_queue_create(out: *mut *mut NvAccelFlipQueue) -> i32;
        pub fn nv_accel_queue_destroy(queue: *mut NvAccelFlipQueue) -> i32;
        pub fn nv_accel_queue_submit(
            queue: *mut NvAccelFlipQueue,
            now_ns: u64,
            flip: *const NvAccelPendingFlip,
            out: *mut NvAccelQueueResult,
        ) -> i32;
        pub fn nv_accel_queue_take(
            queue: *mut NvAccelFlipQueue,
            out: *mut NvAccelPendingFlip,
            out_present: *mut u32,
        ) -> i32;
        pub fn nv_accel_queue_pending(
            queue: *const NvAccelFlipQueue,
            now_ns: u64,
            out_complete: *mut u32,
        ) -> i32;
        pub fn nv_accel_presenter_create(out: *mut *mut NvAccelPresenter) -> i32;
        pub fn nv_accel_presenter_destroy(presenter: *mut NvAccelPresenter) -> i32;
        pub fn nv_accel_presenter_note(
            presenter: *mut NvAccelPresenter,
            kind: u32,
            now_ns: u64,
            format: u32,
            gamma_result: u32,
        ) -> i32;
        pub fn nv_accel_presenter_pending(
            presenter: *const NvAccelPresenter,
            now_ns: u64,
            out_complete: *mut u32,
        ) -> i32;
        pub fn nv_accel_presenter_report(
            presenter: *const NvAccelPresenter,
            out: *mut NvAccelPresenterStats,
        ) -> i32;
        pub fn nv_accel_presenter_rings(
            presenter: *const NvAccelPresenter,
            interval_bytes: NvBuf,
            latency_bytes: NvBuf,
        ) -> i32;
        pub fn nv_accel_presenter_publish(
            presenter: *const NvAccelPresenter,
            port: *const NvAccelPort,
        ) -> i32;
        pub fn nv_accel_stamp_create(out: *mut *mut NvAccelStampBook) -> i32;
        pub fn nv_accel_stamp_destroy(book: *mut NvAccelStampBook) -> i32;
        pub fn nv_accel_stamp_begin(book: *mut NvAccelStampBook, index: u32) -> i32;
        pub fn nv_accel_stamp_record(
            book: *mut NvAccelStampBook,
            now_ns: u64,
            index: u32,
            value: u32,
            accepted: u32,
        ) -> i32;
        pub fn nv_accel_stamp_observe(
            book: *mut NvAccelStampBook,
            base: *const u32,
            out: *mut NvAccelObserveReport,
        ) -> i32;
        pub fn nv_accel_stamp_retire(
            book: *mut NvAccelStampBook,
            done: *const u32,
            out: *mut NvAccelRetireReport,
        ) -> i32;
        pub fn nv_accel_stamp_watchdog(
            book: *mut NvAccelStampBook,
            now_ns: u64,
            out_of_work: u32,
            base: *mut u32,
            has_assigned: u32,
            assigned: *const u32,
            gpu_unavailable: u32,
            out: *mut NvAccelWatchdogResult,
        ) -> i32;

        // ----- nv_display.h -------------------------------------------------
        pub fn nv_display_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_display_function_count() -> i32;
        pub fn nv_display_edid_parse(bytes: NvCbuf, out: *mut NvDisplayEdid) -> i32;
        pub fn nv_display_head_create(
            edid: NvCbuf,
            path: u32,
            boot: *const NvDisplayBoot,
            aperture_bytes: u64,
            out: *mut *mut NvDisplayHead,
        ) -> i32;
        pub fn nv_display_head_destroy(head: *mut NvDisplayHead) -> i32;
        pub fn nv_display_head_replace_edid(head: *mut NvDisplayHead, edid: NvCbuf) -> i32;
        pub fn nv_display_head_mode_count(head: *const NvDisplayHead, out_count: *mut u32) -> i32;
        pub fn nv_display_head_fill_modes(
            head: *const NvDisplayHead,
            advertised: u32,
            out: *mut u32,
            cap: u32,
            out_count: *mut u32,
        ) -> i32;
        pub fn nv_display_head_mode_info(
            head: *const NvDisplayHead,
            mode: u32,
            out: *mut NvDisplayModeInfo,
        ) -> i32;
        pub fn nv_display_head_timing_info(
            head: *const NvDisplayHead,
            mode: u32,
            out: *mut NvDisplayTimingInfo,
        ) -> i32;
        pub fn nv_display_head_pixel_info(
            head: *const NvDisplayHead,
            mode: u32,
            depth: u32,
            out: *mut NvDisplayPixelInfo,
        ) -> i32;
        pub fn nv_display_head_default(
            head: *const NvDisplayHead,
            has_requested: u32,
            requested_w: u32,
            requested_h: u32,
            out_mode: *mut u32,
        ) -> i32;
        pub fn nv_display_head_set_mode(
            head: *mut NvDisplayHead,
            mode: u32,
            depth: u32,
            current_mode: u32,
            out: *mut NvDisplaySetMode,
        ) -> i32;
        pub fn nv_display_head_validate_timing(
            head: *const NvDisplayHead,
            timing: *const NvDisplayOsTiming,
            out_ok: *mut u32,
        ) -> i32;
        pub fn nv_display_head_add_scaled(
            head: *mut NvDisplayHead,
            timing: *const NvDisplayOsTiming,
        ) -> i32;
        pub fn nv_display_head_scaled_needed(
            head: *const NvDisplayHead,
            width: u32,
            height: u32,
            out_needed: *mut u32,
        ) -> i32;
        pub fn nv_display_probe_decide(
            facts: *const NvDisplayProbeFacts,
            out: *mut NvDisplayDecision,
        ) -> i32;
        pub fn nv_display_probe_scores(out_nvdisplay: *mut i32, out_nvframebuffer: *mut i32)
        -> i32;
        pub fn nv_display_refresh_override(hz: u32, out_valid: *mut u32) -> i32;
        pub fn nv_display_gamma_os(
            channel_count: u32,
            data_count: u32,
            data_width: u32,
            data: NvCbuf,
            out: *mut NvDisplayGammaTable,
        ) -> i32;
        pub fn nv_display_gamma_identity(out: *mut NvDisplayGammaTable) -> i32;
        pub fn nv_display_gamma_program(
            store: *const NvDisplayGammaStore,
            table: *const NvDisplayGammaTable,
            out: *mut NvDisplayGammaStatus,
        ) -> i32;
        pub fn nv_display_hotplug_create(out: *mut *mut NvDisplayHotplug) -> i32;
        pub fn nv_display_hotplug_destroy(machine: *mut NvDisplayHotplug) -> i32;
        pub fn nv_display_hotplug_step(
            machine: *mut NvDisplayHotplug,
            sample: *const NvDisplayLinkSample,
            out: *mut NvDisplayHotplugEffects,
        ) -> i32;
        pub fn nv_display_cursor_create(
            gsp: *const NvDisplayGsp,
            out: *mut *mut NvDisplayCursor,
        ) -> i32;
        pub fn nv_display_cursor_destroy(cursor: *mut NvDisplayCursor) -> i32;
        pub fn nv_display_cursor_probe(cursor: *mut NvDisplayCursor, out_allowed: *mut u32) -> i32;
        pub fn nv_display_cursor_image(
            cursor: *mut NvDisplayCursor,
            width: u32,
            height: u32,
            converted: u32,
            submit_result: u32,
            submit_exception: u32,
            out_return: *mut u32,
        ) -> i32;
        pub fn nv_display_cursor_state(
            cursor: *mut NvDisplayCursor,
            x: i32,
            y: i32,
            visible: u32,
            out_return: *mut u32,
        ) -> i32;
        pub fn nv_display_surface_fits(
            aperture_start: u64,
            aperture_bytes: u64,
            pitch: u32,
            height: u32,
            out_fits: *mut u32,
        ) -> i32;
        pub fn nv_display_surface_bytes(pitch: u32, height: u32, out_bytes: *mut u64) -> i32;
    }
}

macro_rules! sym {
    ($name:ident) => {
        (stringify!($name), ffi::$name as *const () as usize)
    };
}

/// Every export, by C name and resolved address.
pub fn exported_symbols() -> Vec<(&'static str, usize)> {
    vec![
        sym!(nv_accel_abi_info),
        sym!(nv_accel_function_count),
        sym!(nv_accel_start),
        sym!(nv_accel_launch_create),
        sym!(nv_accel_launch_destroy),
        sym!(nv_accel_launch_step),
        sym!(nv_accel_launch_on_go),
        sym!(nv_accel_launch_failure),
        sym!(nv_accel_crash_create),
        sym!(nv_accel_crash_destroy),
        sym!(nv_accel_crash_boot),
        sym!(nv_accel_crash_arm),
        sym!(nv_accel_crash_disarm),
        sym!(nv_accel_crash_armed),
        sym!(nv_accel_agdc_size),
        sym!(nv_accel_agdc_vendor_info),
        sym!(nv_accel_agdc_gpu_capability),
        sym!(nv_accel_agdc_flag_word),
        sym!(nv_accel_agdc_framebuffers),
        sym!(nv_accel_agdc_fb_flag),
        sym!(nv_accel_agdc_711),
        sym!(nv_accel_prop_lookup),
        sym!(nv_accel_publish_start),
        sym!(nv_accel_queue_create),
        sym!(nv_accel_queue_destroy),
        sym!(nv_accel_queue_submit),
        sym!(nv_accel_queue_take),
        sym!(nv_accel_queue_pending),
        sym!(nv_accel_presenter_create),
        sym!(nv_accel_presenter_destroy),
        sym!(nv_accel_presenter_note),
        sym!(nv_accel_presenter_pending),
        sym!(nv_accel_presenter_report),
        sym!(nv_accel_presenter_rings),
        sym!(nv_accel_presenter_publish),
        sym!(nv_accel_stamp_create),
        sym!(nv_accel_stamp_destroy),
        sym!(nv_accel_stamp_begin),
        sym!(nv_accel_stamp_record),
        sym!(nv_accel_stamp_observe),
        sym!(nv_accel_stamp_retire),
        sym!(nv_accel_stamp_watchdog),
        sym!(nv_display_abi_info),
        sym!(nv_display_function_count),
        sym!(nv_display_edid_parse),
        sym!(nv_display_head_create),
        sym!(nv_display_head_destroy),
        sym!(nv_display_head_replace_edid),
        sym!(nv_display_head_mode_count),
        sym!(nv_display_head_fill_modes),
        sym!(nv_display_head_mode_info),
        sym!(nv_display_head_timing_info),
        sym!(nv_display_head_pixel_info),
        sym!(nv_display_head_default),
        sym!(nv_display_head_set_mode),
        sym!(nv_display_head_validate_timing),
        sym!(nv_display_head_add_scaled),
        sym!(nv_display_head_scaled_needed),
        sym!(nv_display_probe_decide),
        sym!(nv_display_probe_scores),
        sym!(nv_display_refresh_override),
        sym!(nv_display_gamma_os),
        sym!(nv_display_gamma_identity),
        sym!(nv_display_gamma_program),
        sym!(nv_display_hotplug_create),
        sym!(nv_display_hotplug_destroy),
        sym!(nv_display_hotplug_step),
        sym!(nv_display_cursor_create),
        sym!(nv_display_cursor_destroy),
        sym!(nv_display_cursor_probe),
        sym!(nv_display_cursor_image),
        sym!(nv_display_cursor_state),
        sym!(nv_display_surface_fits),
        sym!(nv_display_surface_bytes),
    ]
}

// ---------------------------------------------------------------------------
// Buffer helpers
// ---------------------------------------------------------------------------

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

/// An empty `nv_cbuf` (NULL, 0).
pub fn empty_cbuf() -> NvCbuf {
    NvCbuf {
        data: core::ptr::null(),
        len: 0,
    }
}

/// Initialises the `nv_abi` header of a struct whose first field is `hdr`.
pub fn init_hdr<T>(value: &mut T) {
    // SAFETY: every caller passes a `#[repr(C)]` struct whose first field is
    // `NvAbi`; this is the same contract `NV_ABI_INIT` has in C.
    unsafe {
        let hdr = value as *mut T as *mut NvAbi;
        (*hdr).size = size_of::<T>() as u32;
        (*hdr).abi_version = NV_ABI_VERSION;
        (*hdr).flags = 0;
        (*hdr).crate_id = 0;
        (*hdr).crate_version = 0;
    }
}

/// Reads a little-endian u32 from a byte slice.
pub fn get32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

// ---------------------------------------------------------------------------
// AcceleratorPort recorder
// ---------------------------------------------------------------------------

/// One `setProperty` observed by the C-style callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Published {
    /// Property key.
    pub key: String,
    /// `nv_accel_prop_kind`.
    pub kind: u32,
    /// Numeric value / dictionary member count.
    pub number: u64,
    /// Byte payload copied out of the callback.
    pub bytes: Vec<u8>,
}

/// Recording `nv_accel_port` context.
pub struct Recorder {
    /// `start` calls.
    pub starts: u32,
    /// Result `start` returns.
    pub start_result: i32,
    /// Provider passed to `start`.
    pub provider: u64,
    /// `stop` calls.
    pub stops: u32,
    /// Properties published.
    pub published: Vec<Published>,
    /// Keys removed.
    pub removed: Vec<String>,
    /// `(register, function, reference)` calls.
    pub vblank: Vec<(bool, u64, u64)>,
    /// Result for vblank calls.
    pub vblank_result: i32,
    /// `(function, reference)` stamp registrations.
    pub stamps: Vec<(u64, u64)>,
    /// Result for stamp registration.
    pub stamp_result: i32,
    /// Flips submitted.
    pub flips: Vec<NvAccelFlipCopy>,
    /// Result for flip submission.
    pub flip_result: i32,
    /// `(service, key)` number reads.
    pub read_numbers: Vec<(u32, String)>,
    /// `(service, key)` flag reads.
    pub read_flags: Vec<(u32, String)>,
    /// NVRAM keys read.
    pub read_nvram: Vec<String>,
    /// Ring progress returned.
    pub ring: NvAccelRingProgress,
    /// Region returned.
    pub region: NvAccelStampRegion,
    /// Boot-hold result.
    pub boot_hold_result: i32,
    /// Gamma tables submitted.
    pub gamma: Vec<u16>,
    /// Gamma result.
    pub gamma_result: i32,
    /// Override sub-commands asked for.
    pub override_subs: Vec<u32>,
}

impl Default for Recorder {
    fn default() -> Self {
        Self {
            starts: 0,
            start_result: 0,
            provider: 0,
            stops: 0,
            published: Vec::new(),
            removed: Vec::new(),
            vblank: Vec::new(),
            vblank_result: 0,
            stamps: Vec::new(),
            stamp_result: 0,
            flips: Vec::new(),
            flip_result: 0,
            read_numbers: Vec::new(),
            read_flags: Vec::new(),
            read_nvram: Vec::new(),
            ring: NvAccelRingProgress {
                gr_submitted: 11,
                gr_done: 12,
                ce_submitted: 13,
                ce_done: 14,
            },
            region: NvAccelStampRegion {
                bar1_offset: 0x1000,
                gpu_va: 0x1_0400_0000,
                bytes: 0xf000,
            },
            boot_hold_result: 0,
            gamma: Vec::new(),
            gamma_result: 0,
            override_subs: Vec::new(),
        }
    }
}

unsafe fn rec<'a>(ctx: *mut c_void) -> &'a mut Recorder {
    // SAFETY: `ctx` is the `&mut Recorder` this test passed to the table.
    unsafe { &mut *(ctx as *mut Recorder) }
}

unsafe fn key_string(key: *const c_char) -> String {
    if key.is_null() {
        return String::new();
    }
    // SAFETY: the wrapper builds key strings in a NUL-terminated stack buffer.
    unsafe { std::ffi::CStr::from_ptr(key) }
        .to_string_lossy()
        .into_owned()
}

unsafe extern "C" fn port_start(ctx: *mut c_void, provider: u64) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { rec(ctx) };
    rec.starts += 1;
    rec.provider = provider;
    rec.start_result
}

unsafe extern "C" fn port_stop(ctx: *mut c_void) {
    // SAFETY: the recorder is alive for the call.
    unsafe { rec(ctx) }.stops += 1;
}

unsafe extern "C" fn port_publish(ctx: *mut c_void, property: *const NvAccelProperty) {
    if property.is_null() {
        return;
    }
    // SAFETY: the wrapper passes a live property for this call.
    let property = unsafe { &*property };
    let key = unsafe { key_string(property.key) };
    let bytes = if property.bytes.is_null() || property.bytes_len == 0 {
        Vec::new()
    } else {
        // SAFETY: the wrapper left a live payload of `bytes_len` bytes.
        unsafe { core::slice::from_raw_parts(property.bytes, property.bytes_len) }.to_vec()
    };
    // SAFETY: the recorder is alive for the call.
    unsafe { rec(ctx) }.published.push(Published {
        key,
        kind: property.kind,
        number: property.number,
        bytes,
    });
}

unsafe extern "C" fn port_remove(ctx: *mut c_void, key: *const c_char) {
    let key = unsafe { key_string(key) };
    // SAFETY: the recorder is alive for the call.
    unsafe { rec(ctx) }.removed.push(key);
}

unsafe extern "C" fn port_vblank(ctx: *mut c_void, client: *const NvAccelVblankClient) -> i32 {
    let (function, reference) = if client.is_null() {
        (0, 0)
    } else {
        // SAFETY: the wrapper passes a live client for this call.
        let client = unsafe { &*client };
        (client.function, client.reference)
    };
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { rec(ctx) };
    rec.vblank.push((true, function, reference));
    rec.vblank_result
}

unsafe extern "C" fn port_vblank_off(ctx: *mut c_void, client: *const NvAccelVblankClient) -> i32 {
    let (function, reference) = if client.is_null() {
        (0, 0)
    } else {
        // SAFETY: the wrapper passes a live client for this call.
        let client = unsafe { &*client };
        (client.function, client.reference)
    };
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { rec(ctx) };
    rec.vblank.push((false, function, reference));
    rec.vblank_result
}

unsafe extern "C" fn port_stamp(ctx: *mut c_void, client: *const NvAccelStampClient) -> i32 {
    let (function, reference) = if client.is_null() {
        (0, 0)
    } else {
        // SAFETY: the wrapper passes a live client for this call.
        let client = unsafe { &*client };
        (client.function, client.reference)
    };
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { rec(ctx) };
    rec.stamps.push((function, reference));
    rec.stamp_result
}

unsafe extern "C" fn port_flip(ctx: *mut c_void, flip: *const NvAccelFlipCopy) -> i32 {
    // SAFETY: the wrapper passes a live flip for this call.
    let flip = if flip.is_null() {
        NvAccelFlipCopy::default()
    } else {
        unsafe { *flip }
    };
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { rec(ctx) };
    rec.flips.push(flip);
    rec.flip_result
}

unsafe extern "C" fn port_read_number(
    ctx: *mut c_void,
    service: u32,
    key: *const c_char,
    out: *mut u64,
) -> i32 {
    let key = unsafe { key_string(key) };
    // SAFETY: the recorder is alive and `out` is the wrapper's live local.
    let rec = unsafe { rec(ctx) };
    rec.read_numbers.push((service, key));
    if !out.is_null() {
        // SAFETY: the wrapper passes a writable u64.
        unsafe { *out = 0x1122_3344_5566_7788 };
        1
    } else {
        0
    }
}

unsafe extern "C" fn port_read_flag(
    ctx: *mut c_void,
    service: u32,
    key: *const c_char,
    out: *mut u32,
) -> i32 {
    let key = unsafe { key_string(key) };
    // SAFETY: the recorder is alive and `out` is the wrapper's live local.
    let rec = unsafe { rec(ctx) };
    rec.read_flags.push((service, key));
    if !out.is_null() {
        // SAFETY: the wrapper passes a writable u32.
        unsafe { *out = 1 };
        1
    } else {
        0
    }
}

unsafe extern "C" fn port_read_nvram(ctx: *mut c_void, key: *const c_char, out: *mut u32) -> i32 {
    let key = unsafe { key_string(key) };
    // SAFETY: the recorder is alive and `out` is the wrapper's live local.
    let rec = unsafe { rec(ctx) };
    rec.read_nvram.push(key);
    if !out.is_null() {
        // SAFETY: the wrapper passes a writable u32.
        unsafe { *out = 1 };
        1
    } else {
        0
    }
}

unsafe extern "C" fn port_ring(ctx: *mut c_void, out: *mut NvAccelRingProgress) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { rec(ctx) };
    if out.is_null() {
        return 0;
    }
    // SAFETY: the wrapper passes a writable struct.
    unsafe { *out = rec.ring };
    1
}

unsafe extern "C" fn port_region(ctx: *mut c_void, out: *mut NvAccelStampRegion) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { rec(ctx) };
    if out.is_null() {
        return 0;
    }
    // SAFETY: the wrapper passes a writable struct.
    unsafe { *out = rec.region };
    1
}

unsafe extern "C" fn port_boot_hold(ctx: *mut c_void) -> i32 {
    // SAFETY: the recorder is alive for the call.
    unsafe { rec(ctx) }.boot_hold_result
}

unsafe extern "C" fn port_gamma(ctx: *mut c_void, rgb: *const u16, count: u32) -> i32 {
    let mut values = Vec::new();
    if !rgb.is_null() {
        // SAFETY: the wrapper passes `count` readable u16 entries.
        values.extend_from_slice(unsafe { core::slice::from_raw_parts(rgb, count as usize) });
    }
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { rec(ctx) };
    rec.gamma = values;
    rec.gamma_result
}

unsafe extern "C" fn port_override(
    ctx: *mut c_void,
    sub: u32,
    out: NvBuf,
    out_len: *mut u64,
) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { rec(ctx) };
    rec.override_subs.push(sub);
    if out_len.is_null() {
        return 5;
    }
    if sub == 7 && !out.data.is_null() && out.len >= 3 {
        // SAFETY: the wrapper offers `out.len` writable bytes.
        unsafe {
            *out.data = 0xaa;
            *out.data.add(1) = 0xbb;
            *out.data.add(2) = 0xcc;
            *out_len = 3;
        }
        0
    } else {
        // SAFETY: checked non-null above.
        unsafe { *out_len = 0 };
        1
    }
}

/// Builds the C callback table over `rec`.
pub fn accel_port(rec: *mut Recorder) -> NvAccelPort {
    NvAccelPort {
        ctx: rec.cast(),
        start: Some(port_start),
        stop: Some(port_stop),
        publish: Some(port_publish),
        remove: Some(port_remove),
        register_vblank: Some(port_vblank),
        unregister_vblank: Some(port_vblank_off),
        register_stamp: Some(port_stamp),
        submit_flip: Some(port_flip),
        read_number: Some(port_read_number),
        read_flag: Some(port_read_flag),
        read_nvram_flag: Some(port_read_nvram),
        ring_progress: Some(port_ring),
        stamp_region: Some(port_region),
        boot_hold_release: Some(port_boot_hold),
        gamma_set: Some(port_gamma),
        agdc_override: Some(port_override),
    }
}

// ---------------------------------------------------------------------------
// GspPlatform recorder
// ---------------------------------------------------------------------------

/// One `set_property` observed by the C-style callback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GspProp {
    /// Key.
    pub key: String,
    /// 0 bool, 1 u32, 2 u64, 3 bytes, 4 string.
    pub kind: u32,
    /// Numeric value.
    pub number: u64,
    /// Byte payload copied out.
    pub bytes: Vec<u8>,
}

/// Recording `nv_display_gsp` context.
pub struct GspRecorder {
    /// Probe result.
    pub probe_result: i32,
    /// Probe calls.
    pub probe_calls: u32,
    /// Image result.
    pub image_result: i32,
    /// Image core exception.
    pub image_exception: u32,
    /// Images submitted: `(width, height, pixel count)`.
    pub images: Vec<(u32, u32, usize)>,
    /// Move calls.
    pub moves: Vec<(i32, i32)>,
    /// Show calls.
    pub shows: Vec<u32>,
    /// DPMS calls.
    pub dpms: Vec<u32>,
    /// Gamma calls.
    pub gamma_calls: u32,
    /// First few gamma entries recorded.
    pub gamma: Vec<u16>,
    /// Gamma status reply.
    pub status: (u32, u32),
    /// Gamma status result.
    pub status_result: i32,
    /// Set-mode timings.
    pub set_modes: Vec<[u32; 10]>,
    /// Set-mode result.
    pub set_mode_result: i32,
    /// Scaled-mode requests.
    pub scaled: Vec<(u32, u32)>,
    /// Properties written.
    pub props: Vec<GspProp>,
}

impl Default for GspRecorder {
    fn default() -> Self {
        Self {
            probe_result: 0,
            probe_calls: 0,
            image_result: 0,
            image_exception: 0,
            images: Vec::new(),
            moves: Vec::new(),
            shows: Vec::new(),
            dpms: Vec::new(),
            gamma_calls: 0,
            gamma: Vec::new(),
            status: (1, 0),
            status_result: 0,
            set_modes: Vec::new(),
            set_mode_result: 0,
            scaled: Vec::new(),
            props: Vec::new(),
        }
    }
}

unsafe fn gsp<'a>(ctx: *mut c_void) -> &'a mut GspRecorder {
    // SAFETY: `ctx` is the `&mut GspRecorder` this test passed.
    unsafe { &mut *(ctx as *mut GspRecorder) }
}

unsafe extern "C" fn gsp_hotplug(ctx: *mut c_void) -> i32 {
    // SAFETY: the recorder is alive for the call.
    unsafe { gsp(ctx) }.probe_result
}

unsafe extern "C" fn gsp_probe(ctx: *mut c_void) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { gsp(ctx) };
    rec.probe_calls += 1;
    rec.probe_result
}

unsafe extern "C" fn gsp_image(
    ctx: *mut c_void,
    argb: *const u32,
    width: u32,
    height: u32,
    out_submit: *mut u32,
    out_exception: *mut u32,
) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { gsp(ctx) };
    let count = if argb.is_null() {
        0
    } else {
        (width as usize).saturating_mul(height as usize)
    };
    rec.images.push((width, height, count));
    if !out_submit.is_null() {
        // SAFETY: the wrapper passes a writable u32.
        unsafe { *out_submit = 1 };
    }
    if !out_exception.is_null() {
        // SAFETY: the wrapper passes a writable u32.
        unsafe { *out_exception = rec.image_exception };
    }
    rec.image_result
}

unsafe extern "C" fn gsp_move(ctx: *mut c_void, x: i32, y: i32) -> i32 {
    // SAFETY: the recorder is alive for the call.
    unsafe { gsp(ctx) }.moves.push((x, y));
    0
}

unsafe extern "C" fn gsp_show(ctx: *mut c_void, visible: u32) -> i32 {
    // SAFETY: the recorder is alive for the call.
    unsafe { gsp(ctx) }.shows.push(visible);
    0
}

unsafe extern "C" fn gsp_dpms(ctx: *mut c_void, on: u32) -> i32 {
    // SAFETY: the recorder is alive for the call.
    unsafe { gsp(ctx) }.dpms.push(on);
    0
}

unsafe extern "C" fn gsp_gamma(ctx: *mut c_void, rgb: *const u16, count: u32) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { gsp(ctx) };
    rec.gamma_calls += 1;
    rec.gamma.clear();
    if !rgb.is_null() {
        let take = (count as usize).min(8);
        // SAFETY: the wrapper passes `count` readable u16 entries.
        rec.gamma
            .extend_from_slice(unsafe { core::slice::from_raw_parts(rgb, take) });
    }
    0
}

unsafe extern "C" fn gsp_status(ctx: *mut c_void, verified: *mut u32, mismatch: *mut u32) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { gsp(ctx) };
    if !verified.is_null() {
        // SAFETY: the wrapper passes a writable u32.
        unsafe { *verified = rec.status.0 };
    }
    if !mismatch.is_null() {
        // SAFETY: the wrapper passes a writable u32.
        unsafe { *mismatch = rec.status.1 };
    }
    rec.status_result
}

unsafe extern "C" fn gsp_set_mode(ctx: *mut c_void, words: *const u32, out_code: *mut u32) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { gsp(ctx) };
    if words.is_null() {
        return 5;
    }
    // SAFETY: the wrapper passes a live 10-word array.
    let timing = unsafe { *(words as *const [u32; 10]) };
    rec.set_modes.push(timing);
    if !out_code.is_null() {
        // SAFETY: the wrapper passes a writable u32.
        unsafe { *out_code = 42 };
    }
    rec.set_mode_result
}

unsafe extern "C" fn gsp_scaled(ctx: *mut c_void, width: u32, height: u32) -> i32 {
    // SAFETY: the recorder is alive for the call.
    unsafe { gsp(ctx) }.scaled.push((width, height));
    0
}

unsafe extern "C" fn gsp_property(
    ctx: *mut c_void,
    key: *const c_char,
    kind: u32,
    number: u64,
    bytes: *const u8,
    len: usize,
) {
    let key = unsafe { key_string(key) };
    let payload = if bytes.is_null() || len == 0 {
        Vec::new()
    } else {
        // SAFETY: the wrapper left a live payload of `len` bytes.
        unsafe { core::slice::from_raw_parts(bytes, len) }.to_vec()
    };
    // SAFETY: the recorder is alive for the call.
    unsafe { gsp(ctx) }.props.push(GspProp {
        key,
        kind,
        number,
        bytes: payload,
    });
}

/// Builds the C GSP table over `rec`.
pub fn gsp_table(rec: *mut GspRecorder) -> NvDisplayGsp {
    NvDisplayGsp {
        ctx: rec.cast(),
        hotplug_register: Some(gsp_hotplug),
        cursor_probe: Some(gsp_probe),
        cursor_image: Some(gsp_image),
        cursor_move: Some(gsp_move),
        cursor_show: Some(gsp_show),
        dpms: Some(gsp_dpms),
        gamma_set: Some(gsp_gamma),
        gamma_status: Some(gsp_status),
        set_mode: Some(gsp_set_mode),
        scaled_mode: Some(gsp_scaled),
        set_property: Some(gsp_property),
    }
}

// ---------------------------------------------------------------------------
// GammaStore recorder
// ---------------------------------------------------------------------------

/// Recording `nv_display_gamma_store` context.
pub struct StoreRecorder {
    /// The 2058-dword surface.
    pub words: [u32; 2058],
    /// Reads performed.
    pub reads: u32,
    /// Writes performed.
    pub writes: u32,
    /// Read result.
    pub read_result: i32,
    /// Write result.
    pub write_result: i32,
}

impl Default for StoreRecorder {
    fn default() -> Self {
        Self {
            words: [0; 2058],
            reads: 0,
            writes: 0,
            read_result: 0,
            write_result: 0,
        }
    }
}

unsafe fn store<'a>(ctx: *mut c_void) -> &'a mut StoreRecorder {
    // SAFETY: `ctx` is the `&mut StoreRecorder` this test passed.
    unsafe { &mut *(ctx as *mut StoreRecorder) }
}

unsafe extern "C" fn store_read(ctx: *mut c_void, out: *mut u32, count: u32) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { store(ctx) };
    rec.reads += 1;
    if rec.read_result != 0 || out.is_null() {
        return rec.read_result;
    }
    // SAFETY: the wrapper offers `count` writable dwords.
    let slice = unsafe { core::slice::from_raw_parts_mut(out, count as usize) };
    let take = slice.len().min(rec.words.len());
    slice[..take].copy_from_slice(&rec.words[..take]);
    0
}

unsafe extern "C" fn store_write(ctx: *mut c_void, words: *const u32, count: u32) -> i32 {
    // SAFETY: the recorder is alive for the call.
    let rec = unsafe { store(ctx) };
    rec.writes += 1;
    if rec.write_result != 0 || words.is_null() {
        return rec.write_result;
    }
    // SAFETY: the wrapper passes `count` readable dwords.
    let slice = unsafe { core::slice::from_raw_parts(words, count as usize) };
    let take = slice.len().min(rec.words.len());
    rec.words[..take].copy_from_slice(&slice[..take]);
    0
}

/// Builds the C gamma-store table over `rec`.
pub fn gamma_store(rec: *mut StoreRecorder) -> NvDisplayGammaStore {
    NvDisplayGammaStore {
        ctx: rec.cast(),
        read_lut: Some(store_read),
        write_lut: Some(store_write),
    }
}

/// The BenQ PD2705U EDID used by `nvdisplay-native`.
pub const BENQ_EDID: &[u8; 256] =
    include_bytes!("../../../nvdisplay-native/tests/data/benq_pd2705u.edid");
