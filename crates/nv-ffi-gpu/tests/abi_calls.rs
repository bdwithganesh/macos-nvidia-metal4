//! Calls every export through the C signatures in `tests/support`, exercises
//! the callbacks in both directions (Rust exports called from a C-style test;
//! `extern "C"` test callbacks called by Rust), and checks that invalid
//! handles/nulls are refused instead of succeeding.

mod support;

use std::ffi::CString;
use std::ptr;

use nv_ffi_gpu::accel::*;
use nv_ffi_gpu::common::*;
use nv_ffi_gpu::display::ret;
use nv_ffi_gpu::display::*;

use support::{buf, cbuf, empty_cbuf, get32, init_hdr};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn abi() -> NvAbi {
    NvAbi {
        size: core::mem::size_of::<NvAbi>() as u32,
        ..NvAbi::default()
    }
}

fn observation(phase: u32, ready: bool, gr_persistent: bool) -> NvAccelObservation {
    let mut value = NvAccelObservation {
        hdr: NvAbi::default(),
        phase,
        ready: u32::from(ready),
        gr_persistent: u32::from(gr_persistent),
        reserved: 0,
    };
    init_hdr(&mut value);
    value
}

fn start_inputs(version: &CString) -> NvAccelStartInputs {
    let mut value = NvAccelStartInputs {
        hdr: NvAbi::default(),
        provider: 0xabc,
        version: version.as_ptr().cast(),
        native_allowed: 1,
        agdc_allowed: 1,
        display_machine_started: 1,
        has_stamp_region: 1,
        stamp_region: NvAccelStampRegion {
            bar1_offset: 0x1000,
            gpu_va: 0x1_0400_0000,
            bytes: 0xf000,
        },
    };
    init_hdr(&mut value);
    value
}

fn pending_flip(transaction: u64) -> NvAccelPendingFlip {
    NvAccelPendingFlip {
        transaction,
        descriptor: 0x2000,
        row_bytes: 15_360,
        size: 33_177_600,
        format: 0xcf,
        ring_wait: 1,
        gr_target: 4,
        ce_target: 5,
    }
}

fn boot(width: u32, height: u32, row_bytes: u32) -> NvDisplayBoot {
    NvDisplayBoot {
        width,
        height,
        row_bytes,
        reserved: 0,
    }
}

fn os_timing(id: u32, width: u32, height: u32) -> NvDisplayOsTiming {
    let mut value = NvDisplayOsTiming {
        hdr: NvAbi::default(),
        id,
        pixel_clock_khz: 533_250,
        h_active: width,
        h_blank: 160,
        h_sync_offset: 48,
        h_sync_width: 32,
        v_active: height,
        v_blank: 62,
        v_sync_offset: 3,
        v_sync_width: 5,
        flags: 0,
    };
    init_hdr(&mut value);
    value
}

fn sample(present: bool, locked: bool, edid_ok: bool, blocks: u32) -> NvDisplayLinkSample {
    let mut value = NvDisplayLinkSample {
        hdr: NvAbi::default(),
        present: u32::from(present),
        lanes_locked: u32::from(locked),
        edid_read_ok: u32::from(edid_ok),
        edid_blocks: blocks,
    };
    init_hdr(&mut value);
    value
}

// ---------------------------------------------------------------------------
// ABI info and counts
// ---------------------------------------------------------------------------

#[test]
fn abi_info_and_function_counts() {
    let mut accel = abi();
    // SAFETY: valid writable header.
    assert_eq!(
        unsafe { support::ffi::nv_accel_abi_info(&mut accel) },
        NV_OK
    );
    assert_eq!(accel.size, 16);
    assert_eq!(accel.abi_version, NV_ABI_VERSION);
    assert_eq!(accel.flags, 0);
    assert_eq!(accel.crate_id, NV_CRATE_ACCEL);
    assert_eq!(accel.crate_version, 256);

    let mut display = abi();
    // SAFETY: valid writable header.
    assert_eq!(
        unsafe { support::ffi::nv_display_abi_info(&mut display) },
        NV_OK
    );
    assert_eq!(display.crate_id, NV_CRATE_DISPLAY_NATIVE);

    // A short header is refused without being written.
    let mut short = NvAbi {
        size: 4,
        ..NvAbi::default()
    };
    // SAFETY: the function only reads `size` before refusing.
    assert_eq!(
        unsafe { support::ffi::nv_accel_abi_info(&mut short) },
        NV_ERR_ABI
    );
    assert_eq!(short.size, 4);

    // SAFETY: no pointers.
    assert_eq!(unsafe { support::ffi::nv_accel_function_count() }, 42);
    // SAFETY: no pointers.
    assert_eq!(unsafe { support::ffi::nv_display_function_count() }, 32);
}

// ---------------------------------------------------------------------------
// nv_accel_start
// ---------------------------------------------------------------------------

#[test]
fn accel_start_runs_the_port_and_publishes() {
    let mut recorder = support::Recorder::default();
    let port = support::accel_port(&mut recorder);
    let version = CString::new("1.2.3").unwrap();
    let inputs = start_inputs(&version);
    let mut out = NvAccelStartResult::default();
    init_hdr(&mut out);

    // SAFETY: every pointer is a live local with the declared layout.
    let rc = unsafe { support::ffi::nv_accel_start(&port, &inputs, 1, 1, &mut out) };
    assert_eq!(rc, NV_OK);
    assert_eq!(out.outcome, 0, "started");
    assert_eq!(recorder.starts, 1);
    assert_eq!(recorder.provider, 0xabc);
    assert_eq!(out.hdr.crate_id, NV_CRATE_ACCEL);

    assert_eq!(recorder.removed, vec!["IOCFPlugInTypes".to_string()]);
    assert_eq!(recorder.published.len(), 3, "text + bool + dict");
    assert_eq!(recorder.published[0].key, "NVAccelerator-version");
    assert_eq!(recorder.published[0].kind, NV_ACCEL_PROP_STRING);
    assert_eq!(recorder.published[0].bytes, b"1.2.3");
    assert_eq!(recorder.published[1].key, "NVAccelerator-enabled-at-start");
    assert_eq!(recorder.published[1].kind, NV_ACCEL_PROP_BOOL);
    assert_eq!(recorder.published[1].number, 1);

    let mut expected = Vec::new();
    expected.extend_from_slice(b"DisplayPipeSupported\0\x01");
    expected.extend_from_slice(b"TransactionsSupported\0\x01");
    assert_eq!(recorder.published[2].key, "IOAccelDisplayPipeCapabilities");
    assert_eq!(recorder.published[2].kind, NV_ACCEL_PROP_DICT_BOOLS);
    assert_eq!(recorder.published[2].number, 2);
    assert_eq!(recorder.published[2].bytes, expected);
}

#[test]
fn accel_start_failure_paths_are_not_successes() {
    // Port start reports no memory.
    let mut recorder = support::Recorder {
        start_result: 8,
        ..support::Recorder::default()
    };
    let port = support::accel_port(&mut recorder);
    let version = CString::new("1.2.3").unwrap();
    let inputs = start_inputs(&version);
    let mut out = NvAccelStartResult::default();
    init_hdr(&mut out);
    // SAFETY: live locals.
    assert_eq!(
        unsafe { support::ffi::nv_accel_start(&port, &inputs, 1, 1, &mut out) },
        NV_OK
    );
    assert_eq!(out.outcome, 2);
    assert_eq!(recorder.starts, 1);
    assert!(recorder.published.is_empty());

    // Port start reports a family failure.
    let mut recorder = support::Recorder {
        start_result: 1,
        ..support::Recorder::default()
    };
    let port = support::accel_port(&mut recorder);
    // SAFETY: live locals.
    unsafe { support::ffi::nv_accel_start(&port, &inputs, 1, 1, &mut out) };
    assert_eq!(out.outcome, 3);

    // No locks: the port is never called.
    let mut recorder = support::Recorder::default();
    let port = support::accel_port(&mut recorder);
    // SAFETY: live locals.
    unsafe { support::ffi::nv_accel_start(&port, &inputs, 0, 1, &mut out) };
    assert_eq!(out.outcome, 1);
    assert_eq!(recorder.starts, 0);

    // No native region and no stamp buffer: no port call.
    let mut inputs = inputs;
    inputs.native_allowed = 0;
    // SAFETY: live locals.
    unsafe { support::ffi::nv_accel_start(&port, &inputs, 1, 0, &mut out) };
    assert_eq!(out.outcome, 2);
    assert_eq!(recorder.starts, 0);

    // A null start callback is a family failure, never a success.
    let mut recorder = support::Recorder::default();
    let mut port = support::accel_port(&mut recorder);
    port.start = None;
    // SAFETY: live locals.
    unsafe { support::ffi::nv_accel_start(&port, &inputs, 1, 1, &mut out) };
    assert_eq!(out.outcome, 3);

    // A too-small output header is refused before any callback.
    let mut recorder = support::Recorder::default();
    let port = support::accel_port(&mut recorder);
    let inputs = start_inputs(&version);
    let mut short = NvAccelStartResult::default();
    short.hdr.size = 8;
    // SAFETY: the function validates the declared size.
    assert_eq!(
        unsafe { support::ffi::nv_accel_start(&port, &inputs, 1, 1, &mut short) },
        NV_ERR_ABI
    );
    assert_eq!(recorder.starts, 0);

    // A too-small input header is refused before any callback too.
    let mut short_inputs = inputs;
    short_inputs.hdr.size = 8;
    let mut out = NvAccelStartResult::default();
    init_hdr(&mut out);
    // SAFETY: the function validates the declared size.
    assert_eq!(
        unsafe { support::ffi::nv_accel_start(&port, &short_inputs, 1, 1, &mut out) },
        NV_ERR_ABI
    );
    assert_eq!(recorder.starts, 0);
    assert_eq!(recorder.published.len(), 0);
}

// ---------------------------------------------------------------------------
// Launch sequence and crash guard
// ---------------------------------------------------------------------------

#[test]
fn launch_sequence_matches_the_gate() {
    let mut handle: *mut NvAccelLaunch = ptr::null_mut();
    // SAFETY: valid out slot.
    assert_eq!(
        unsafe { support::ffi::nv_accel_launch_create(0, &mut handle) },
        NV_OK
    );
    assert!(!handle.is_null());
    let mut action = NvAccelAction::default();
    init_hdr(&mut action);
    let obs = observation(0, false, false);

    // Disabled: the ported sequence reports GiveUp(Disabled).
    // SAFETY: live handle and output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_launch_step(handle, 0, &obs, &mut action) },
        NV_OK
    );
    assert_eq!(action.kind, NV_ACCEL_ACTION_GIVE_UP);
    assert_eq!(action.failure, NV_ACCEL_FAILURE_DISABLED);

    let mut failure = 0u32;
    let mut started = 0u32;
    // SAFETY: live handle and output slots.
    assert_eq!(
        unsafe { support::ffi::nv_accel_launch_failure(handle, &mut failure, &mut started) },
        NV_OK
    );
    assert_eq!(failure, NV_ACCEL_FAILURE_DISABLED);
    assert_eq!(started, 0);
    // SAFETY: handle from create, destroyed once.
    assert_eq!(
        unsafe { support::ffi::nv_accel_launch_destroy(handle) },
        NV_OK
    );

    // Enabled path.
    let mut handle: *mut NvAccelLaunch = ptr::null_mut();
    // SAFETY: valid out slot.
    unsafe { support::ffi::nv_accel_launch_create(1, &mut handle) };
    let mut action = NvAccelAction::default();
    init_hdr(&mut action);

    // First observation: wait 2 s for the chain.
    // SAFETY: live handle and output.
    unsafe {
        support::ffi::nv_accel_launch_step(handle, 0, &observation(0, false, false), &mut action)
    };
    assert_eq!(action.kind, NV_ACCEL_ACTION_SLEEP_UNTIL);
    assert_eq!(action.deadline_ns, 2_000_000_000);

    // Phase 33 ready: poll again immediately.
    // SAFETY: live handle and output.
    unsafe {
        support::ffi::nv_accel_launch_step(
            handle,
            2_000_000_000,
            &observation(33, true, true),
            &mut action,
        )
    };
    assert_eq!(action.kind, NV_ACCEL_ACTION_POLL_NOW);

    // Persistent GR: send go.
    // SAFETY: live handle and output.
    unsafe {
        support::ffi::nv_accel_launch_step(
            handle,
            2_000_000_000,
            &observation(33, true, true),
            &mut action,
        )
    };
    assert_eq!(action.kind, NV_ACCEL_ACTION_SEND_GO);
    assert_eq!(action.attempt, 1);

    // Past the 20 s alarm: the go call timed out.
    // SAFETY: live handle and output.
    unsafe {
        support::ffi::nv_accel_launch_step(
            handle,
            22_000_000_000,
            &observation(33, true, true),
            &mut action,
        )
    };
    assert_eq!(action.kind, NV_ACCEL_ACTION_GO_TIMED_OUT);
    assert_eq!(action.attempt, 1);

    // Report the failed invocation: 5 s backoff, then attempt 2.
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_accel_launch_on_go(handle, 22_000_000_000, 0, &mut action) };
    assert_eq!(action.kind, NV_ACCEL_ACTION_SLEEP_UNTIL);
    assert_eq!(action.deadline_ns, 27_000_000_000);
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_accel_launch_on_go(handle, 27_000_000_000, 0, &mut action) };
    // on_go outside an in-flight invocation is ignored and reports the current
    // action (still the backoff).
    assert_eq!(action.kind, NV_ACCEL_ACTION_SLEEP_UNTIL);

    // SAFETY: live handle and output.
    unsafe {
        support::ffi::nv_accel_launch_step(
            handle,
            27_000_000_000,
            &observation(33, true, true),
            &mut action,
        )
    };
    assert_eq!(action.kind, NV_ACCEL_ACTION_SEND_GO);
    assert_eq!(action.attempt, 2);
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_accel_launch_on_go(handle, 27_000_000_000, 1, &mut action) };
    assert_eq!(action.kind, NV_ACCEL_ACTION_STARTED);

    let mut failure = 0u32;
    let mut started = 0u32;
    // SAFETY: live handle and output slots.
    unsafe { support::ffi::nv_accel_launch_failure(handle, &mut failure, &mut started) };
    assert_eq!(failure, NV_ACCEL_FAILURE_NONE);
    assert_eq!(started, 1);
    // SAFETY: handle from create, destroyed once.
    unsafe { support::ffi::nv_accel_launch_destroy(handle) };
}

#[test]
fn crash_guard_round_trip() {
    let mut guard: *mut NvAccelCrashGuard = ptr::null_mut();
    // SAFETY: valid out slot.
    assert_eq!(
        unsafe { support::ffi::nv_accel_crash_create(1, &mut guard) },
        NV_OK
    );
    let mut value = 0u32;
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_accel_crash_boot(guard, &mut value) };
    assert_eq!(value, 1, "stale marker");
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_accel_crash_armed(guard, &mut value) };
    assert_eq!(value, 0);
    // SAFETY: live handle.
    assert_eq!(unsafe { support::ffi::nv_accel_crash_arm(guard) }, NV_OK);
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_accel_crash_armed(guard, &mut value) };
    assert_eq!(value, 1);
    // SAFETY: live handle.
    assert_eq!(unsafe { support::ffi::nv_accel_crash_disarm(guard) }, NV_OK);
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_accel_crash_armed(guard, &mut value) };
    assert_eq!(value, 0);
    // SAFETY: handle from create, destroyed once.
    assert_eq!(
        unsafe { support::ffi::nv_accel_crash_destroy(guard) },
        NV_OK
    );
}

// ---------------------------------------------------------------------------
// AGDC
// ---------------------------------------------------------------------------

#[test]
fn agdc_sizes_and_replies() {
    // Sizes.
    for (attribute, expected) in [
        (0x1u32, 0x2cu32),
        (0x3, 4),
        (0x711, 0x196c),
        (0x921, 0xb0),
        (0x925, 0xc),
        (0x980, 0xdc),
        (0x2001, 0),
    ] {
        let mut size = 0u32;
        // SAFETY: valid out slot.
        assert_eq!(
            unsafe { support::ffi::nv_accel_agdc_size(attribute, &mut size) },
            NV_OK
        );
        assert_eq!(size, expected, "attribute {attribute:#x}");
    }
    let mut size = 0u32;
    // SAFETY: valid out slot.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_size(0x999, &mut size) },
        NV_ERR_UNSUPPORTED
    );

    // 0x1 vendor info.
    let ids = NvAccelGpuIds {
        vendor: 0x10de,
        device: 0x2704,
    };
    let mut vendor = [0u8; 0x2c];
    // SAFETY: live input and exact-size output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_vendor_info(&ids, buf(&mut vendor)) },
        NV_OK
    );
    assert_eq!(get32(&vendor, 0), 0x1_0000);
    assert_eq!(&vendor[4..10], b"NVIDIA");
    assert_eq!(get32(&vendor, 0x24), (0x10de << 16) | 0x2704);
    assert_eq!(get32(&vendor, 0x28), 1);

    let mut short = [0u8; 0x2b];
    // SAFETY: the buffer is shorter than the reply.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_vendor_info(&ids, buf(&mut short)) },
        NV_ERR_NO_SPACE
    );
    let mut long = [0u8; 0x2d];
    // SAFETY: the buffer is longer than the fixed reply.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_vendor_info(&ids, buf(&mut long)) },
        NV_ERR_BAD_ARGUMENT
    );

    // 0x921 GPU capability.
    let mut capability = [0u8; 0xb0];
    // SAFETY: exact-size output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_gpu_capability(buf(&mut capability)) },
        NV_OK
    );
    assert_eq!(get32(&capability, 0x1c), 0x500);
    assert_eq!(get32(&capability, 0x20), 4);
    assert_eq!(get32(&capability, 0x44), 0x500);
    assert_eq!(get32(&capability, 0x84), 1);

    // 0x3 flag word.
    let mut flags = [0xffu8; 4];
    // SAFETY: exact-size output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_flag_word(buf(&mut flags)) },
        NV_OK
    );
    assert_eq!(flags, [0, 0, 0, 0]);

    // 0x980 framebuffers, two entries.
    let set = NvAccelFramebuffers {
        count: 2,
        provider: 0x1234,
        fbs: [0xaa, 0xbb],
    };
    let mut fbs = [0u8; 0xdc];
    // SAFETY: live input and exact-size output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_framebuffers(&set, buf(&mut fbs)) },
        NV_OK
    );
    assert_eq!(get32(&fbs, 0), 6, "mask for two displays");
    assert_eq!(get32(&fbs, 8), 6);
    assert_eq!(get32(&fbs, 0x20), 2);
    assert_eq!(get32(&fbs, 0x30), 2);
    assert_eq!(get32(&fbs, 0x34), 0x1234);
    assert_eq!(get32(&fbs, 0x3c), 0xaa);
    assert_eq!(get32(&fbs, 0x44), 0xbb);

    // The preserved 0x980 quirk: no framebuffer means mask 2 but 0x30 == 0.
    let empty = NvAccelFramebuffers {
        count: 0,
        provider: 0,
        fbs: [0, 0],
    };
    let mut fbs = [0u8; 0xdc];
    // SAFETY: live input and exact-size output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_framebuffers(&empty, buf(&mut fbs)) },
        NV_OK
    );
    assert_eq!(get32(&fbs, 0), 2);
    assert_eq!(get32(&fbs, 0x20), 1);
    assert_eq!(get32(&fbs, 0x30), 0);

    // More than two framebuffers is refused before the crate's shift.
    let too_many = NvAccelFramebuffers { count: 3, ..empty };
    // SAFETY: live input and exact-size output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_framebuffers(&too_many, buf(&mut fbs)) },
        NV_ERR_BAD_ARGUMENT
    );

    // 0x925 frame-buffer flag.
    let mut input = [0u8; 0xc];
    input[0..4].copy_from_slice(&1u32.to_le_bytes());
    let mut reply = [0xaau8; 0xc];
    // SAFETY: exact-size input/output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_fb_flag(cbuf(&input), &set, buf(&mut reply)) },
        NV_OK
    );
    assert_eq!(get32(&reply, 8), 1);
    // Out of range: refused, and offset 8 is untouched.
    input[0..4].copy_from_slice(&3u32.to_le_bytes());
    let mut reply = [0xaau8; 0xc];
    // SAFETY: exact-size input/output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_fb_flag(cbuf(&input), &set, buf(&mut reply)) },
        NV_ERR_UNSUPPORTED
    );
    assert_eq!(get32(&reply, 8), 0xaaaa_aaaa);
    // Short input.
    let mut short = [0u8; 8];
    // SAFETY: short input is refused.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_fb_flag(cbuf(&short), &set, buf(&mut reply)) },
        NV_ERR_TRUNCATED
    );
    let _ = &mut short;

    // 0x711 sub 0x2.
    let pipe = NvAccelPipe711 {
        framebuffers: 1,
        mode_width: 3840,
        mode_height: 2160,
        reserved: 0,
    };
    let mut reply = [0u8; 0x196c];
    let mut written = 0u64;
    // SAFETY: live input, exact-size output and out slot.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_agdc_711(2, &pipe, empty_cbuf(), buf(&mut reply), &mut written)
        },
        NV_OK
    );
    assert_eq!(written, 0x196c);
    assert_eq!(get32(&reply, 0x08), 1);
    assert_eq!(get32(&reply, 0x0c), 5);
    assert_eq!(get32(&reply, 0x10), 1);
    assert_eq!(get32(&reply, 0x1c), 0x80);
    assert_eq!(get32(&reply, 0x2c), 0);
    assert_eq!(get32(&reply, 0x30), 0x3f80_0000);
    assert_eq!(get32(&reply, 0x34), 1024);

    // An override replaces bytes 8.. and zeroes the rest of the window.
    let mut reply = [0xaau8; 0x196c];
    let mut written = 0u64;
    // SAFETY: live input, exact-size output and out slot.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_agdc_711(
                7,
                &pipe,
                cbuf(&[1, 2, 3]),
                buf(&mut reply),
                &mut written,
            )
        },
        NV_OK
    );
    assert_eq!(written, 0x196c);
    assert_eq!(&reply[8..12], &[1, 2, 3, 0]);
    assert_eq!(reply[0x196b], 0, "rest of the override window is zeroed");

    // Unknown sub with no override is not a success.
    let mut reply = [0u8; 0x196c];
    let mut written = 7u64;
    // SAFETY: live input, exact-size output and out slot.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_agdc_711(
                0x999,
                &pipe,
                empty_cbuf(),
                buf(&mut reply),
                &mut written,
            )
        },
        NV_ERR_UNSUPPORTED
    );
    assert_eq!(written, 0);

    // An override larger than the window is refused.
    let oversized = vec![0u8; 0x1965];
    // SAFETY: live input and exact-size output; the override is rejected first.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_agdc_711(
                7,
                &pipe,
                cbuf(&oversized),
                buf(&mut reply),
                &mut written,
            )
        },
        NV_ERR_NO_SPACE
    );
}

#[test]
fn property_lookup_and_start_publication() {
    let key = CString::new("NVAccelerator-version").unwrap();
    let (mut ty, mut disposition) = (99u32, 99u32);
    // SAFETY: live key and output slots.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_prop_lookup(key.as_ptr().cast(), &mut ty, &mut disposition)
        },
        1
    );
    assert_eq!((ty, disposition), (4, 0), "Text, Published");

    let key = CString::new("VRAM,totalMB").unwrap();
    // SAFETY: live key and output slots.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_prop_lookup(key.as_ptr().cast(), &mut ty, &mut disposition)
        },
        1
    );
    assert_eq!((ty, disposition), (2, 1), "U64, Consumed");

    let key = CString::new("PerformanceStatistics").unwrap();
    // SAFETY: live key and output slots.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_prop_lookup(key.as_ptr().cast(), &mut ty, &mut disposition)
        },
        1
    );
    assert_eq!((ty, disposition), (5, 2), "Dict, Deferred");

    // Unknown key: 0 and the outputs are untouched.
    let key = CString::new("NoSuchKey").unwrap();
    let (mut ty, mut disposition) = (77u32, 88u32);
    // SAFETY: live key and output slots.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_prop_lookup(key.as_ptr().cast(), &mut ty, &mut disposition)
        },
        0
    );
    assert_eq!((ty, disposition), (77, 88));

    // publish_start uses the same path as start.
    let mut recorder = support::Recorder::default();
    let port = support::accel_port(&mut recorder);
    let version = CString::new("0.9.36").unwrap();
    // SAFETY: live table and version string.
    assert_eq!(
        unsafe { support::ffi::nv_accel_publish_start(&port, version.as_ptr().cast()) },
        NV_OK
    );
    assert_eq!(recorder.removed, vec!["IOCFPlugInTypes".to_string()]);
    assert_eq!(recorder.published.len(), 3);
    assert_eq!(recorder.published[0].bytes, b"0.9.36");

    // A table with no publish callback would make NV_OK a lie.
    let mut no_publish = support::accel_port(&mut recorder);
    no_publish.publish = None;
    // SAFETY: live table and version string.
    assert_eq!(
        unsafe { support::ffi::nv_accel_publish_start(&no_publish, version.as_ptr().cast()) },
        NV_ERR_BAD_ARGUMENT
    );
}

// ---------------------------------------------------------------------------
// Flip queue and presenter
// ---------------------------------------------------------------------------

#[test]
fn flip_queue_submit_take_pending() {
    let mut queue: *mut NvAccelFlipQueue = ptr::null_mut();
    // SAFETY: valid out slot.
    assert_eq!(
        unsafe { support::ffi::nv_accel_queue_create(&mut queue) },
        NV_OK
    );
    let mut result = NvAccelQueueResult::default();
    init_hdr(&mut result);
    let first = pending_flip(1);
    // SAFETY: live handle, input and output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_queue_submit(queue, 1_000, &first, &mut result) },
        NV_OK
    );
    assert_eq!(result.dropped, 0);
    assert_eq!(result.started_interval, 1);

    let mut complete = 0u32;
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_accel_queue_pending(queue, 1_000 + 100_000_002, &mut complete) };
    assert_eq!(complete, 1, "older than the 100 ms backstop");

    let mut taken = NvAccelPendingFlip::default();
    let mut present = 0u32;
    // SAFETY: live handle and output slots.
    unsafe { support::ffi::nv_accel_queue_take(queue, &mut taken, &mut present) };
    assert_eq!(present, 1);
    assert_eq!(taken.transaction, 1);
    assert_eq!(taken.ring_wait, 1);
    // SAFETY: live handle and output slots.
    unsafe { support::ffi::nv_accel_queue_take(queue, &mut taken, &mut present) };
    assert_eq!(present, 0);
    assert_eq!(taken.transaction, 0, "cleared output");

    // Submitting while one is pending drops the previous flip.
    let first = pending_flip(10);
    let second = pending_flip(11);
    // SAFETY: live handle, inputs and output.
    unsafe { support::ffi::nv_accel_queue_submit(queue, 2_000, &first, &mut result) };
    // SAFETY: live handle, inputs and output.
    unsafe { support::ffi::nv_accel_queue_submit(queue, 3_000, &second, &mut result) };
    assert_eq!(result.dropped, 1);
    assert_eq!(result.dropped_flip.transaction, 10);
    assert_eq!(result.started_interval, 0);
    // SAFETY: handle from create, destroyed once.
    assert_eq!(
        unsafe { support::ffi::nv_accel_queue_destroy(queue) },
        NV_OK
    );
}

#[test]
fn presenter_notes_report_rings_and_publish() {
    let mut presenter: *mut NvAccelPresenter = ptr::null_mut();
    // SAFETY: valid out slot.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_create(&mut presenter) },
        NV_OK
    );

    // Two submits, one 10 ms apart.
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_presenter_note(presenter, 0, 1_000_000, 0, 0) };
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_presenter_note(presenter, 0, 11_000_000, 0, 0) };
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_presenter_note(presenter, 1, 11_000_000, 1, 0) };
    // Third submit then a 25 ms interval and 16 ms latency.
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_presenter_note(presenter, 0, 20_000_000, 0, 0) };
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_presenter_note(presenter, 1, 36_000_000, 1, 0) };
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_presenter_note(presenter, 2, 0, 0, 0) };
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_presenter_note(presenter, 3, 0, 0, 0) };
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_presenter_note(presenter, 4, 0, 0, 0) };
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_presenter_note(presenter, 4, 0, 0, 9) };
    // Unknown kind is refused.
    // SAFETY: live handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_note(presenter, 9, 0, 0, 0) },
        NV_ERR_BAD_ARGUMENT
    );

    let mut stats = NvAccelPresenterStats::default();
    init_hdr(&mut stats);
    // SAFETY: live handle and output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_report(presenter, &mut stats) },
        NV_OK
    );
    assert_eq!(stats.submits, 3);
    assert_eq!(stats.copies, 2);
    assert_eq!(stats.pipe_copies, 2);
    assert_eq!(stats.empty, 1);
    assert_eq!(stats.render_waits, 1);
    assert_eq!(stats.submit_avg_ns, 9_500_000);
    assert_eq!(stats.submit_max_ns, 10_000_000);
    assert_eq!(stats.interval_avg_ns, 25_000_000);
    assert_eq!(stats.interval_max_ns, 25_000_000);
    assert_eq!(stats.late20, 1);
    assert_eq!(stats.late33, 0);
    assert_eq!(stats.latency_avg_ns, 16_000_000);
    assert_eq!(stats.latency_max_ns, 16_000_000);
    assert_eq!(stats.gamma_sets, 1);
    assert_eq!(stats.gamma_fails, 1);
    // Fields with no trigger in this ABI stay at their initial values.
    assert_eq!(stats.copy_ns, 0);
    assert_eq!(stats.async_flips, 0);
    assert_eq!(stats.ce_flips, 0);
    assert_eq!(stats.ce_fails, 0);
    assert_eq!(stats.vblank_waits, 0);
    assert_eq!(stats.vblank_timeouts, 0);

    let mut intervals = [0u8; 1024];
    let mut latencies = [0u8; 1024];
    // SAFETY: both buffers are exactly the ring size.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_presenter_rings(
                presenter,
                buf(&mut intervals),
                buf(&mut latencies),
            )
        },
        NV_OK
    );
    assert_eq!(get32(&intervals, 0), 0, "first copy has no interval");
    assert_eq!(get32(&intervals, 4), 25_000_000);
    assert_eq!(get32(&latencies, 4), 16_000_000);

    // A short ring buffer is refused.
    let mut short = [0u8; 100];
    // SAFETY: short buffer.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_presenter_rings(presenter, buf(&mut short), buf(&mut latencies))
        },
        NV_ERR_NO_SPACE
    );

    // statsPublish: 30 keys in source order.
    let mut recorder = support::Recorder::default();
    let port = support::accel_port(&mut recorder);
    // SAFETY: live handle and table.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_publish(presenter, &port) },
        NV_OK
    );
    assert_eq!(recorder.published.len(), 30);
    assert_eq!(recorder.published[0].key, "NVAccelerator-flip-submits");
    assert_eq!(recorder.published[0].number, 3);
    let intervals_property = recorder
        .published
        .iter()
        .find(|property| property.key == "NVAccelerator-flip-intervals")
        .expect("intervals property");
    assert_eq!(intervals_property.kind, NV_ACCEL_PROP_BYTES);
    assert_eq!(intervals_property.bytes.len(), 1024);

    let mut complete = 0u32;
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_accel_presenter_pending(presenter, 0, &mut complete) };
    assert_eq!(complete, 0);

    // No publish callback: refuse instead of claiming the stats were published.
    let mut no_publish = support::accel_port(&mut recorder);
    no_publish.publish = None;
    // SAFETY: live handle and table.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_publish(presenter, &no_publish) },
        NV_ERR_BAD_ARGUMENT
    );

    // SAFETY: handle from create, destroyed once.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_destroy(presenter) },
        NV_OK
    );
}

// ---------------------------------------------------------------------------
// Stamp book
// ---------------------------------------------------------------------------

#[test]
fn stamp_book_observe_retire_and_watchdog() {
    // Retire with a CPU write.
    let mut book: *mut NvAccelStampBook = ptr::null_mut();
    // SAFETY: valid out slot.
    assert_eq!(
        unsafe { support::ffi::nv_accel_stamp_create(&mut book) },
        NV_OK
    );
    // SAFETY: live handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_stamp_begin(book, 0) },
        NV_OK
    );
    // SAFETY: live handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_stamp_begin(book, 2) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_stamp_record(book, 0, 0, 3, 1) };
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_stamp_record(book, 0, 0, 5, 0) };
    // SAFETY: live handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_stamp_record(book, 0, 2, 5, 0) },
        NV_ERR_BAD_ARGUMENT
    );
    let done = [4u32, 0u32];
    let mut retire = NvAccelRetireReport::default();
    init_hdr(&mut retire);
    // SAFETY: live handle, two-word input and output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_stamp_retire(book, done.as_ptr(), &mut retire) },
        NV_OK
    );
    assert_eq!(retire.resolved_by_gpu, [0, 0]);
    assert_eq!(retire.has_write, [1, 0]);
    assert_eq!(retire.writes, [5, 0]);
    assert_eq!(retire.canceled_completions, 1);
    // SAFETY: handle from create, destroyed once.
    assert_eq!(unsafe { support::ffi::nv_accel_stamp_destroy(book) }, NV_OK);

    // The GPU already passed the cancelled value: no write.
    let mut book: *mut NvAccelStampBook = ptr::null_mut();
    // SAFETY: valid out slot.
    unsafe { support::ffi::nv_accel_stamp_create(&mut book) };
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_stamp_record(book, 0, 0, 3, 1) };
    // SAFETY: live handle.
    unsafe { support::ffi::nv_accel_stamp_record(book, 0, 0, 5, 0) };
    let done = [7u32, 0u32];
    let mut retire = NvAccelRetireReport::default();
    init_hdr(&mut retire);
    // SAFETY: live handle, input and output.
    unsafe { support::ffi::nv_accel_stamp_retire(book, done.as_ptr(), &mut retire) };
    assert_eq!(retire.resolved_by_gpu, [1, 0]);
    assert_eq!(retire.has_write, [0, 0]);

    // Observe the mapped page.
    let base = [5u32, 0u32];
    let mut observe = NvAccelObserveReport::default();
    init_hdr(&mut observe);
    // SAFETY: live handle, two-word input and output.
    unsafe { support::ffi::nv_accel_stamp_observe(book, base.as_ptr(), &mut observe) };
    assert_eq!(observe.moved, [1, 0]);
    assert_eq!(observe.busy_done, 1, "all submitted stamps are signalled");
    // SAFETY: handle from create, destroyed once.
    unsafe { support::ffi::nv_accel_stamp_destroy(book) };

    // Watchdog: not due -> delayed -> forced.
    let mut book: *mut NvAccelStampBook = ptr::null_mut();
    // SAFETY: valid out slot.
    unsafe { support::ffi::nv_accel_stamp_create(&mut book) };
    // SAFETY: live handle. `progress_ns = 0` is the crate's "unset" sentinel,
    // so a non-zero first timestamp keeps the 3 s clock meaningful.
    unsafe { support::ffi::nv_accel_stamp_record(book, 1, 0, 10, 1) };
    let mut result = NvAccelWatchdogResult::default();
    init_hdr(&mut result);
    let mut floor = [1u32, 1u32];
    // At the record timestamp: not due, and the progress stamp is kept.
    // SAFETY: live handle, base and output.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_stamp_watchdog(
                book,
                1,
                1,
                floor.as_mut_ptr(),
                0,
                ptr::null(),
                0,
                &mut result,
            )
        },
        NV_OK
    );
    assert_eq!(result.kind, 0);
    // Just over 3 s later with the GPU available: delayed, never forced.
    // SAFETY: live handle, base and output.
    unsafe {
        support::ffi::nv_accel_stamp_watchdog(
            book,
            3_000_000_002,
            1,
            floor.as_mut_ptr(),
            0,
            ptr::null(),
            0,
            &mut result,
        )
    };
    assert_eq!(result.kind, 1);
    // Another 3 s, GPU unavailable with an assigned floor of 12: forced.
    let assigned = [12u32, 0u32];
    // SAFETY: live handle, base, assigned and output.
    unsafe {
        support::ffi::nv_accel_stamp_watchdog(
            book,
            6_000_000_003,
            1,
            floor.as_mut_ptr(),
            1,
            assigned.as_ptr(),
            1,
            &mut result,
        )
    };
    assert_eq!(result.kind, 2);
    assert_eq!(result.values, [12, 0]);
    assert_eq!(floor, [12, 0]);
    // SAFETY: handle from create, destroyed once.
    unsafe { support::ffi::nv_accel_stamp_destroy(book) };
}

// ---------------------------------------------------------------------------
// EDID
// ---------------------------------------------------------------------------

#[test]
fn edid_parse_golden_and_errors() {
    let mut edid = NvDisplayEdid::default();
    init_hdr(&mut edid);
    // SAFETY: fixture bytes and an exact output.
    assert_eq!(
        unsafe { support::ffi::nv_display_edid_parse(cbuf(support::BENQ_EDID), &mut edid) },
        NV_OK
    );
    assert_eq!(edid.valid, 1);
    assert_eq!(edid.count, 31);
    assert_eq!(edid.preferred, 0);
    assert_eq!(edid.timings[0].h_active, 3840);
    assert_eq!(edid.timings[0].v_active, 2160);
    assert_eq!(edid.timings[0].pixel_clock_khz, 533_250);
    assert_eq!(edid.timings[0].source, 0, "base DTD");
    assert!(edid.name_len > 0);
    assert_eq!(&edid.name[..4], b"BenQ");

    let mut short = NvDisplayEdid::default();
    init_hdr(&mut short);
    // SAFETY: short input is refused.
    assert_eq!(
        unsafe { support::ffi::nv_display_edid_parse(cbuf(&[0u8; 10]), &mut short) },
        NV_ERR_TRUNCATED
    );

    let mut bad = [0u8; 128];
    bad[0] = 0x12;
    // SAFETY: bad header is refused.
    assert_eq!(
        unsafe { support::ffi::nv_display_edid_parse(cbuf(&bad), &mut short) },
        NV_ERR_CHECKSUM
    );

    let mut checksum = *support::BENQ_EDID;
    checksum[5] ^= 0xff;
    // SAFETY: bad checksum is refused.
    assert_eq!(
        unsafe { support::ffi::nv_display_edid_parse(cbuf(&checksum), &mut short) },
        NV_ERR_CHECKSUM
    );
}

// ---------------------------------------------------------------------------
// Head: native615 and GOP paths
// ---------------------------------------------------------------------------

fn create_head(path: u32) -> *mut NvDisplayHead {
    let mut head: *mut NvDisplayHead = ptr::null_mut();
    let raster = boot(3840, 2160, 15_360);
    // SAFETY: live fixture, raster and out slot.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_head_create(
                cbuf(support::BENQ_EDID),
                path,
                &raster,
                80 << 20,
                &mut head,
            )
        },
        NV_OK
    );
    assert!(!head.is_null());
    head
}

#[test]
fn head_native615_modes_and_plan() {
    let head = create_head(NV_DISPLAY_PATH_NATIVE615);

    let mut count = 0u32;
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_mode_count(head, &mut count) },
        NV_OK
    );
    assert_eq!(count, 4, "mode 1 plus three built-in scaled modes");

    let mut modes = [0u32; 8];
    let mut written = 0u32;
    // SAFETY: live head, buffer and output.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_head_fill_modes(head, 8, modes.as_mut_ptr(), 8, &mut written)
        },
        NV_OK
    );
    assert_eq!(written, 4);
    assert_eq!(&modes[..4], &[1, 0x200, 0x201, 0x202]);

    let mut info = NvDisplayModeInfo::default();
    init_hdr(&mut info);
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_mode_info(head, 0, &mut info) },
        NV_OK
    );
    assert_eq!(info.nominal_width, 3840);
    assert_eq!(info.nominal_height, 2160);
    assert_eq!(info.valid, 1);
    assert_eq!(info.safe, 1);
    assert_eq!(info.native, 1);
    assert_eq!(info.default_mode, 1);

    let mut timing = NvDisplayTimingInfo::default();
    init_hdr(&mut timing);
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_timing_info(head, 1, &mut timing) },
        NV_OK
    );
    assert_eq!(timing.detailed, 1);
    assert_eq!(timing.horizontal_active, 3840);
    assert_eq!(timing.horizontal_blanking, 160);
    assert_eq!(timing.vertical_active, 2160);
    assert_eq!(timing.vertical_blanking, 62);
    assert_eq!(timing.pixel_clock_hz, 533_250_000);
    assert_eq!(timing.h_sync_positive, 1);
    assert_eq!(timing.v_sync_positive, 0);
    assert_eq!(timing.has_scaled, 0);

    let mut scaled_timing = NvDisplayTimingInfo::default();
    init_hdr(&mut scaled_timing);
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_timing_info(head, 0x200, &mut scaled_timing) },
        NV_OK
    );
    assert_eq!(scaled_timing.has_scaled, 1);
    assert_eq!(scaled_timing.scaled_width, 5120);
    assert_eq!(scaled_timing.scaled_height, 2880);

    let mut pixel = NvDisplayPixelInfo::default();
    init_hdr(&mut pixel);
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_pixel_info(head, 1, 0, &mut pixel) },
        NV_OK
    );
    assert_eq!(pixel.bytes_per_row, 15_360);
    assert_eq!(pixel.active_width, 3840);
    assert_eq!(pixel.active_height, 2160);
    // Depth other than 0 is refused.
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_pixel_info(head, 1, 1, &mut pixel) },
        NV_ERR_BAD_ARGUMENT
    );

    let mut mode = 0u32;
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_default(head, 0, 0, 0, &mut mode) },
        NV_OK
    );
    assert_eq!(mode, 0);
    // SAFETY: live head and output.
    unsafe { support::ffi::nv_display_head_default(head, 1, 3840, 2160, &mut mode) };
    assert_eq!(mode, 0x111, "first eligible 4K extra timing");

    let mut plan = NvDisplaySetMode::default();
    init_hdr(&mut plan);
    // Native615 always asks the platform for the scan-out size.
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_set_mode(head, 1, 0, 1, &mut plan) },
        NV_OK
    );
    assert_eq!(plan.kind, 1);
    assert_eq!((plan.width, plan.height), (3840, 2160));
    // SAFETY: live head and output.
    unsafe { support::ffi::nv_display_head_set_mode(head, 0x200, 0, 1, &mut plan) };
    assert_eq!((plan.width, plan.height), (5120, 2880));
    // Depth 1 has no plan.
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_set_mode(head, 1, 1, 1, &mut plan) },
        NV_ERR_BAD_ARGUMENT
    );

    // SAFETY: handle from create, destroyed once.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_destroy(head) },
        NV_OK
    );
}

#[test]
fn head_gop_program_plan_and_scaled_timings() {
    let head = create_head(NV_DISPLAY_PATH_GOP_CONSOLE);

    let mut count = 0u32;
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_mode_count(head, &mut count) },
        NV_OK
    );
    assert_eq!(count, 9, "mode 1 plus eight eligible EDID timings");

    let mut modes = [0u32; 49];
    let mut written = 0u32;
    // SAFETY: live head, buffer and output.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_head_fill_modes(head, 9, modes.as_mut_ptr(), 49, &mut written)
        },
        NV_OK
    );
    assert_eq!(written, 9);
    assert_eq!(
        &modes[..9],
        &[1, 0x111, 0x112, 0x113, 0x114, 0x115, 0x116, 0x11d, 0x11e]
    );

    let mut plan = NvDisplaySetMode::default();
    init_hdr(&mut plan);
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_set_mode(head, 0x111, 0, 1, &mut plan) },
        NV_OK
    );
    assert_eq!(plan.kind, 2);
    // 0x111 is the first eligible extra timing, the 4K24 VIC (the preferred
    // 533.25 MHz detailed timing is the native one and is excluded).
    assert_eq!(
        plan.timing,
        [297_000, 3840, 1660, 1276, 88, 2160, 90, 8, 10, 3]
    );
    // Unknown mode.
    // SAFETY: live head and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_set_mode(head, 0x999, 0, 1, &mut plan) },
        NV_ERR_BAD_ARGUMENT
    );

    // Scaled timing validation and install.
    let timing = os_timing(0x300, 5120, 2880);
    let mut ok = 0u32;
    // SAFETY: live head, timing and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_validate_timing(head, &timing, &mut ok) },
        NV_OK
    );
    assert_eq!(ok, 1);
    // SAFETY: live head and timing.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_add_scaled(head, &timing) },
        NV_OK
    );
    // A timing the table refuses is reported, not silently ignored: 5001 is
    // not a multiple of 16, so scaled_ok rejects it.
    let mut invalid = timing;
    invalid.id = 0x301;
    invalid.h_active = 5001;
    // SAFETY: live head and timing.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_add_scaled(head, &invalid) },
        NV_ERR_UNSUPPORTED
    );
    let mut needed = 0u32;
    // SAFETY: live head and output.
    unsafe { support::ffi::nv_display_head_scaled_needed(head, 5120, 2880, &mut needed) };
    assert_eq!(needed, 1);
    // SAFETY: live head and output.
    unsafe { support::ffi::nv_display_head_scaled_needed(head, 5000, 2880, &mut needed) };
    assert_eq!(needed, 0);

    // The reserved flags word is refused.
    let mut flagged = timing;
    flagged.flags = 1;
    // SAFETY: live head, timing and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_validate_timing(head, &flagged, &mut ok) },
        NV_ERR_BAD_ARGUMENT
    );

    // Replacing the EDID with garbage keeps the old table.
    // SAFETY: live head; short input is refused.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_replace_edid(head, cbuf(&[0u8; 4])) },
        NV_ERR_TRUNCATED
    );
    // SAFETY: live head and output.
    unsafe { support::ffi::nv_display_head_mode_count(head, &mut count) };
    assert_eq!(count, 9, "the GOP mode list does not include scaled modes");

    // A valid replacement keeps working.
    // SAFETY: live head and fixture.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_replace_edid(head, cbuf(support::BENQ_EDID)) },
        NV_OK
    );
    // SAFETY: handle from create, destroyed once.
    unsafe { support::ffi::nv_display_head_destroy(head) };
}

#[test]
fn head_create_accepts_invalid_edid_with_an_empty_table() {
    let mut head: *mut NvDisplayHead = ptr::null_mut();
    let raster = boot(3840, 2160, 15_360);
    let mut bad = [0u8; 128];
    bad[0] = 0x12;
    // SAFETY: live raster, bad bytes and out slot.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_head_create(cbuf(&bad), 1, &raster, 64 << 20, &mut head)
        },
        NV_OK
    );
    let mut count = 0u32;
    // SAFETY: live head and output.
    unsafe { support::ffi::nv_display_head_mode_count(head, &mut count) };
    assert_eq!(count, 1, "no EDID timings, one boot mode");
    let mut info = NvDisplayModeInfo::default();
    init_hdr(&mut info);
    // SAFETY: live head and output.
    unsafe { support::ffi::nv_display_head_mode_info(head, 0, &mut info) };
    assert_eq!(info.nominal_width, 3840);
    assert_eq!(info.nominal_height, 2160);
    // SAFETY: handle from create, destroyed once.
    unsafe { support::ffi::nv_display_head_destroy(head) };
}

// ---------------------------------------------------------------------------
// Probe decision
// ---------------------------------------------------------------------------

#[test]
fn probe_decide_native_console_and_not_ours() {
    let mut facts = NvDisplayProbeFacts::default();
    init_hdr(&mut facts);
    facts.vendor = 0x10de;
    facts.device = 0x2704;
    facts.gate_present = 1;
    facts.gate_persist = 0;
    facts.has_native615 = 1;
    facts.native615_phys = 0x1_0000_0000;
    facts.native615_width = 3840;
    facts.native615_height = 2160;
    facts.native615_row_bytes = 15_360;
    facts.native615_valid = 1;

    let mut decision = NvDisplayDecision::default();
    init_hdr(&mut decision);
    // SAFETY: live facts and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_probe_decide(&facts, &mut decision) },
        NV_OK
    );
    assert_eq!(decision.owner, NV_DISPLAY_OWNER_NVDISPLAY);
    assert_eq!(decision.has_path, 1);
    assert_eq!(decision.path, NV_DISPLAY_PATH_NATIVE615);
    assert_eq!(decision.gate_consumed, 1);
    assert_eq!(decision.aperture_start, 0x1_0000_0000);
    assert_eq!(decision.aperture_bytes, 33_177_600);
    assert_eq!(decision.width, 3840);
    assert_eq!(decision.row_bytes, 15_360);
    assert!(decision.reason.starts_with(b"native615-framebuffer"));

    // The shim's own validation flag wins: an invalid native615 falls through
    // (no console here, so the decision declines and consumes the one-shot gate).
    facts.native615_valid = 0;
    let mut decision = NvDisplayDecision::default();
    init_hdr(&mut decision);
    // SAFETY: live facts and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_probe_decide(&facts, &mut decision) },
        NV_OK
    );
    assert_eq!(decision.owner, NV_DISPLAY_OWNER_IONDRV);
    assert_eq!(decision.has_path, 0);
    assert_eq!(decision.gate_consumed, 1);

    // No gate: the GOP fallback owns the console.
    let mut facts = NvDisplayProbeFacts::default();
    init_hdr(&mut facts);
    facts.vendor = 0x10de;
    facts.device = 0x2704;
    facts.has_console = 1;
    facts.console_width = 3840;
    facts.console_height = 2160;
    facts.console_row_bytes = 15_360;
    facts.has_bar1 = 1;
    facts.bar1_start = 0x1_0000_0000;
    facts.bar1_bytes = 64 << 20;
    let mut decision = NvDisplayDecision::default();
    init_hdr(&mut decision);
    // SAFETY: live facts and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_probe_decide(&facts, &mut decision) },
        NV_OK
    );
    assert_eq!(decision.owner, NV_DISPLAY_OWNER_NVFRAMEBUFFER);
    assert_eq!(decision.path, NV_DISPLAY_PATH_GOP_CONSOLE);
    assert_eq!(decision.gate_consumed, 0);
    assert_eq!(decision.aperture_start, 0x1_0000_0000);
    assert!(decision.reason.starts_with(b"nvdisplay-gate-absent"));

    // Another vendor is not ours.
    let mut facts = NvDisplayProbeFacts::default();
    init_hdr(&mut facts);
    facts.vendor = 0x1234;
    facts.device = 0x5678;
    // SAFETY: live facts and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_probe_decide(&facts, &mut decision) },
        NV_OK
    );
    assert_eq!(decision.owner, NV_DISPLAY_OWNER_IONDRV);
    assert_eq!(decision.has_path, 0);
    assert!(decision.reason.starts_with(b"not-ours"));

    let mut nvdisplay = 0i32;
    let mut nvframebuffer = 0i32;
    // SAFETY: live output slots.
    assert_eq!(
        unsafe { support::ffi::nv_display_probe_scores(&mut nvdisplay, &mut nvframebuffer) },
        NV_OK
    );
    assert_eq!((nvdisplay, nvframebuffer), (110_000, 100_000));

    let mut valid = 0u32;
    for (hz, expected) in [(24u32, 1u32), (240, 1), (23, 0), (241, 0)] {
        // SAFETY: live output slot.
        assert_eq!(
            unsafe { support::ffi::nv_display_refresh_override(hz, &mut valid) },
            NV_OK
        );
        assert_eq!(valid, expected, "hz {hz}");
    }
}

// ---------------------------------------------------------------------------
// Gamma
// ---------------------------------------------------------------------------

#[test]
fn gamma_os_identity_and_program() {
    let ramp: Vec<u8> = (0..=255u8).collect();
    let mut table = NvDisplayGammaTable::default();
    init_hdr(&mut table);
    // SAFETY: live ramp and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_os(1, 256, 8, cbuf(&ramp), &mut table) },
        NV_OK
    );
    assert_eq!(table.planes[0][0], 0);
    assert_eq!(table.planes[0][1023], 65_535);
    assert_eq!(
        table.planes[1], table.planes[0],
        "single channel replicated"
    );
    assert_eq!(table.identity, 0, "an 8-bit ramp is non-identity (quirk)");
    assert_eq!(table.planes[2], table.planes[0]);

    // Invalid inputs.
    // SAFETY: invalid channel count is refused.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_os(2, 256, 8, cbuf(&ramp), &mut table) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: empty data is refused.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_os(1, 256, 8, empty_cbuf(), &mut table) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: short buffer is refused.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_os(3, 256, 8, cbuf(&ramp), &mut table) },
        NV_ERR_TRUNCATED
    );

    // Identity table.
    let mut identity = NvDisplayGammaTable::default();
    init_hdr(&mut identity);
    // SAFETY: live output.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_identity(&mut identity) },
        NV_OK
    );
    assert_eq!(identity.identity, 1);
    assert_eq!(identity.planes[0][1023], 65_535);

    // Program through the C gamma store (both directions).
    let mut store = support::StoreRecorder::default();
    let store_table = support::gamma_store(&mut store);
    let mut status = NvDisplayGammaStatus::default();
    init_hdr(&mut status);
    // SAFETY: live store, table and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_program(&store_table, &identity, &mut status) },
        NV_OK
    );
    assert_eq!(status.verified, 1);
    assert_eq!(status.mismatch_words, 0);
    assert_eq!(store.writes, 1);
    assert_eq!(store.reads, 2, "read before, read back after");

    // Same table again: read equal, upload skipped.
    // SAFETY: live store, table and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_program(&store_table, &identity, &mut status) },
        NV_OK
    );
    assert_eq!(store.writes, 1, "no second upload");
    assert_eq!(store.reads, 3);

    // A failed write is reported, not hidden.
    let mut failing = support::StoreRecorder {
        write_result: 9,
        ..support::StoreRecorder::default()
    };
    let failing_table = support::gamma_store(&mut failing);
    // SAFETY: live store, table and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_program(&failing_table, &identity, &mut status) },
        NV_ERR_IO
    );
    assert_eq!(status.verified, 0);

    // A store without a read callback is refused before any call.
    let incomplete = NvDisplayGammaStore {
        ctx: ptr::null_mut(),
        read_lut: None,
        write_lut: None,
    };
    // SAFETY: the wrapper checks both callbacks.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_program(&incomplete, &identity, &mut status) },
        NV_ERR_BAD_ARGUMENT
    );
}

// ---------------------------------------------------------------------------
// Hotplug
// ---------------------------------------------------------------------------

#[test]
fn hotplug_debounce_retry_and_replug() {
    let mut machine: *mut NvDisplayHotplug = ptr::null_mut();
    // SAFETY: valid out slot.
    assert_eq!(
        unsafe { support::ffi::nv_display_hotplug_create(&mut machine) },
        NV_OK
    );
    let mut effects = NvDisplayHotplugEffects::default();
    init_hdr(&mut effects);

    // Baseline: present and locked.
    // SAFETY: live machine, sample and output.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_hotplug_step(
                machine,
                &sample(true, true, false, 0),
                &mut effects,
            )
        },
        NV_OK
    );
    assert_eq!(effects.action, NV_DISPLAY_HOTPLUG_NONE);
    assert_eq!(effects.raise_connect_interrupt, 0);

    // The poll path asks for a 20 ms AUX retry once per sample, and the retry
    // is the sample that counts toward the three-sample debounce. Six absent
    // steps are therefore three (poll, retry) pairs.
    // SAFETY: live machine, sample and output.
    unsafe {
        support::ffi::nv_display_hotplug_step(
            machine,
            &sample(false, false, false, 0),
            &mut effects,
        )
    };
    assert_eq!(effects.repoll_after_ms, 20);
    assert_eq!(effects.action, NV_DISPLAY_HOTPLUG_NONE);
    // SAFETY: live machine, sample and output.
    unsafe {
        support::ffi::nv_display_hotplug_step(
            machine,
            &sample(false, false, false, 0),
            &mut effects,
        )
    };
    assert_eq!(effects.repoll_after_ms, 0);
    assert_eq!(effects.action, NV_DISPLAY_HOTPLUG_NONE);

    // SAFETY: live machine, sample and output.
    unsafe {
        support::ffi::nv_display_hotplug_step(
            machine,
            &sample(false, false, false, 0),
            &mut effects,
        )
    };
    assert_eq!(effects.repoll_after_ms, 20);
    // SAFETY: live machine, sample and output.
    unsafe {
        support::ffi::nv_display_hotplug_step(
            machine,
            &sample(false, false, false, 0),
            &mut effects,
        )
    };
    assert_eq!(effects.action, NV_DISPLAY_HOTPLUG_NONE);

    // SAFETY: live machine, sample and output.
    unsafe {
        support::ffi::nv_display_hotplug_step(
            machine,
            &sample(false, false, false, 0),
            &mut effects,
        )
    };
    assert_eq!(effects.repoll_after_ms, 20);
    // SAFETY: live machine, sample and output.
    unsafe {
        support::ffi::nv_display_hotplug_step(
            machine,
            &sample(false, false, false, 0),
            &mut effects,
        )
    };
    assert_eq!(effects.action, NV_DISPLAY_HOTPLUG_UNPLUG);
    assert_eq!(effects.raise_connect_interrupt, 1);

    // Replug with a good EDID read: re-read and notify.
    // SAFETY: live machine, sample and output.
    unsafe {
        support::ffi::nv_display_hotplug_step(machine, &sample(true, true, true, 2), &mut effects)
    };
    assert_eq!(effects.action, NV_DISPLAY_HOTPLUG_REPLUG);
    assert_eq!(effects.raise_connect_interrupt, 1);

    // Steady state: nothing to do.
    // SAFETY: live machine, sample and output.
    unsafe {
        support::ffi::nv_display_hotplug_step(machine, &sample(true, true, false, 0), &mut effects)
    };
    assert_eq!(effects.action, NV_DISPLAY_HOTPLUG_NONE);
    assert_eq!(effects.raise_connect_interrupt, 0);

    // SAFETY: handle from create, destroyed once.
    assert_eq!(
        unsafe { support::ffi::nv_display_hotplug_destroy(machine) },
        NV_OK
    );
}

// ---------------------------------------------------------------------------
// Cursor
// ---------------------------------------------------------------------------

#[test]
fn cursor_policy_uses_the_platform_table() {
    let mut recorder = support::GspRecorder::default();
    // The table copy means the caller's table need not outlive the handle.
    let mut cursor: *mut NvDisplayCursor = ptr::null_mut();
    {
        let table = support::gsp_table(&mut recorder);
        // SAFETY: live table and out slot.
        assert_eq!(
            unsafe { support::ffi::nv_display_cursor_create(&table, &mut cursor) },
            NV_OK
        );
    }

    let mut allowed = 0u32;
    // SAFETY: live handle and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_cursor_probe(cursor, &mut allowed) },
        NV_OK
    );
    assert_eq!(allowed, 1);
    assert_eq!(recorder.probe_calls, 1);
    assert!(
        recorder
            .props
            .iter()
            .any(|property| property.key == "NVDisplay-hwcursor"
                && property.kind == 0
                && property.number == 1)
    );

    let mut returned = 0u32;
    // SAFETY: live handle and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_cursor_image(cursor, 64, 64, 1, 0, 0, &mut returned) },
        NV_OK
    );
    assert_eq!(returned, ret::SUCCESS);
    assert!(
        recorder.images.is_empty(),
        "the policy receives the shim's submit result; it never calls the image callback"
    );

    // SAFETY: live handle and output.
    assert_eq!(
        unsafe { support::ffi::nv_display_cursor_state(cursor, 10, 20, 1, &mut returned) },
        NV_OK
    );
    assert_eq!(returned, ret::SUCCESS);
    assert_eq!(recorder.moves, vec![(10, 20)]);
    assert_eq!(recorder.shows, vec![1]);

    // No converted image: unsupported, and the cursor is hidden.
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_display_cursor_image(cursor, 0, 0, 0, 0, 0, &mut returned) };
    assert_eq!(returned, ret::UNSUPPORTED);
    assert_eq!(recorder.shows, vec![1, 0]);

    // A core exception falls back to software and reports IoError.
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_display_cursor_image(cursor, 64, 64, 1, 0, 1, &mut returned) };
    assert_eq!(returned, ret::IO_ERROR);
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_display_cursor_probe(cursor, &mut allowed) };
    assert_eq!(allowed, 0, "software fallback is cached");

    // SAFETY: handle from create, destroyed once.
    assert_eq!(
        unsafe { support::ffi::nv_display_cursor_destroy(cursor) },
        NV_OK
    );

    // A probe failure is transient: allowed 0, but not cached as software.
    let mut recorder = support::GspRecorder {
        probe_result: 5,
        ..support::GspRecorder::default()
    };
    let table = support::gsp_table(&mut recorder);
    let mut cursor: *mut NvDisplayCursor = ptr::null_mut();
    // SAFETY: live table and out slot.
    unsafe { support::ffi::nv_display_cursor_create(&table, &mut cursor) };
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_display_cursor_probe(cursor, &mut allowed) };
    assert_eq!(allowed, 0);
    recorder.probe_result = 0;
    // SAFETY: live handle and output.
    unsafe { support::ffi::nv_display_cursor_probe(cursor, &mut allowed) };
    assert_eq!(allowed, 1, "a transient failure is retried");
    // SAFETY: handle from create, destroyed once.
    unsafe { support::ffi::nv_display_cursor_destroy(cursor) };
}

// ---------------------------------------------------------------------------
// Surface
// ---------------------------------------------------------------------------

#[test]
fn surface_fits_and_bytes() {
    let mut fits = 0u32;
    // SAFETY: live output.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_surface_fits(0x1_0000_0000, 64 << 20, 15_360, 2160, &mut fits)
        },
        NV_OK
    );
    assert_eq!(fits, 1);
    // SAFETY: live output.
    unsafe {
        support::ffi::nv_display_surface_fits(0x1_0000_0000, 64 << 20, 15_360, 5000, &mut fits)
    };
    assert_eq!(fits, 0);

    let mut bytes = 0u64;
    // SAFETY: live output.
    assert_eq!(
        unsafe { support::ffi::nv_display_surface_bytes(15_360, 2160, &mut bytes) },
        NV_OK
    );
    assert_eq!(bytes, 33_177_600);
    // SAFETY: live output.
    unsafe { support::ffi::nv_display_surface_bytes(u32::MAX, u32::MAX, &mut bytes) };
    assert_eq!(bytes, (u32::MAX as u64) * (u32::MAX as u64));
}

// ---------------------------------------------------------------------------
// Invalid handles and null arguments
// ---------------------------------------------------------------------------

#[test]
fn null_handles_and_pointers_are_refused() {
    let mut abi_out = abi();
    // SAFETY: null pointer is the case under test.
    assert_eq!(
        unsafe { support::ffi::nv_accel_abi_info(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null pointer is the case under test.
    assert_eq!(
        unsafe { support::ffi::nv_accel_start(ptr::null(), ptr::null(), 1, 1, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );

    // Launch.
    // SAFETY: null pointer is the case under test.
    assert_eq!(
        unsafe { support::ffi::nv_accel_launch_create(1, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_launch_destroy(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    let mut seq: *mut NvAccelLaunch = ptr::null_mut();
    // SAFETY: valid out slot.
    unsafe { support::ffi::nv_accel_launch_create(1, &mut seq) };
    let mut action = NvAccelAction::default();
    init_hdr(&mut action);
    // SAFETY: null observation.
    assert_eq!(
        unsafe { support::ffi::nv_accel_launch_step(seq, 0, ptr::null(), &mut action) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_launch_step(
                seq,
                0,
                &observation(0, false, false),
                ptr::null_mut(),
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_launch_on_go(seq, 0, 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_launch_on_go(ptr::null_mut(), 0, 0, &mut action) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output slots.
    assert_eq!(
        unsafe { support::ffi::nv_accel_launch_failure(seq, ptr::null_mut(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_launch_failure(ptr::null(), ptr::null_mut(), ptr::null_mut())
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: destroy once.
    unsafe { support::ffi::nv_accel_launch_destroy(seq) };

    // Crash.
    // SAFETY: null pointer is the case under test.
    assert_eq!(
        unsafe { support::ffi::nv_accel_crash_create(0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_crash_destroy(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_crash_boot(ptr::null_mut(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_crash_arm(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_crash_disarm(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_crash_armed(ptr::null(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    let mut guard: *mut NvAccelCrashGuard = ptr::null_mut();
    // SAFETY: valid out slot.
    unsafe { support::ffi::nv_accel_crash_create(0, &mut guard) };
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_crash_boot(guard, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_crash_armed(guard, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: destroy once.
    unsafe { support::ffi::nv_accel_crash_destroy(guard) };

    // AGDC.
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_size(1, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    let mut bytes = [0u8; 0x2c];
    // SAFETY: null input.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_vendor_info(ptr::null(), buf(&mut bytes)) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: empty output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_gpu_capability(buf(&mut [])) },
        NV_ERR_NO_SPACE
    );
    // SAFETY: empty output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_flag_word(buf(&mut [])) },
        NV_ERR_NO_SPACE
    );
    // SAFETY: null set.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_framebuffers(ptr::null(), buf(&mut bytes)) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null input/set/output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_agdc_fb_flag(empty_cbuf(), ptr::null(), buf(&mut bytes),) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null pipe.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_agdc_711(
                1,
                ptr::null(),
                empty_cbuf(),
                buf(&mut bytes),
                ptr::null_mut(),
            )
        },
        NV_ERR_BAD_ARGUMENT
    );

    // Property lookup and publication.
    let mut ty = 0u32;
    // SAFETY: null key.
    assert_eq!(
        unsafe { support::ffi::nv_accel_prop_lookup(ptr::null(), &mut ty, &mut ty) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_publish_start(ptr::null(), ptr::null()) },
        NV_ERR_BAD_ARGUMENT
    );

    // Queue.
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_queue_create(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_queue_destroy(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_queue_submit(ptr::null_mut(), 0, ptr::null(), ptr::null_mut())
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_queue_take(ptr::null_mut(), ptr::null_mut(), ptr::null_mut())
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_queue_pending(ptr::null(), 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );

    // Presenter.
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_create(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_destroy(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_note(ptr::null_mut(), 0, 0, 0, 0) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_pending(ptr::null(), 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_report(ptr::null(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_rings(ptr::null(), buf(&mut []), buf(&mut [])) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_presenter_publish(ptr::null(), ptr::null()) },
        NV_ERR_BAD_ARGUMENT
    );

    // Stamp.
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_accel_stamp_create(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_stamp_destroy(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_stamp_begin(ptr::null_mut(), 0) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_accel_stamp_record(ptr::null_mut(), 0, 0, 0, 0) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_stamp_observe(ptr::null_mut(), ptr::null(), ptr::null_mut())
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_stamp_retire(ptr::null_mut(), ptr::null(), ptr::null_mut())
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_accel_stamp_watchdog(
                ptr::null_mut(),
                0,
                0,
                ptr::null_mut(),
                0,
                ptr::null(),
                0,
                ptr::null_mut(),
            )
        },
        NV_ERR_BAD_ARGUMENT
    );

    // Display: everything with a pointer refuses a null.
    let mut display_abi = abi();
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_display_abi_info(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_display_edid_parse(empty_cbuf(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    let raster = boot(3840, 2160, 15_360);
    // SAFETY: null raster.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_head_create(
                cbuf(support::BENQ_EDID),
                0,
                ptr::null(),
                0,
                ptr::null_mut(),
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_destroy(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_replace_edid(ptr::null_mut(), empty_cbuf()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_mode_count(ptr::null(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_head_fill_modes(
                ptr::null(),
                0,
                ptr::null_mut(),
                0,
                ptr::null_mut(),
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_mode_info(ptr::null(), 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_timing_info(ptr::null(), 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_pixel_info(ptr::null(), 0, 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_default(ptr::null(), 0, 0, 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_head_set_mode(ptr::null_mut(), 0, 0, 0, ptr::null_mut())
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_head_validate_timing(ptr::null(), ptr::null(), ptr::null_mut())
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_add_scaled(ptr::null_mut(), ptr::null()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_head_scaled_needed(ptr::null(), 0, 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null facts.
    assert_eq!(
        unsafe { support::ffi::nv_display_probe_decide(ptr::null(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null outputs.
    assert_eq!(
        unsafe { support::ffi::nv_display_probe_scores(ptr::null_mut(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_display_refresh_override(0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_os(1, 1, 8, empty_cbuf(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_identity(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    let mut gamma = NvDisplayGammaTable::default();
    init_hdr(&mut gamma);
    // SAFETY: null store.
    assert_eq!(
        unsafe { support::ffi::nv_display_gamma_program(ptr::null(), &gamma, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_display_hotplug_create(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_hotplug_destroy(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_hotplug_step(ptr::null_mut(), ptr::null(), ptr::null_mut())
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null gsp.
    assert_eq!(
        unsafe { support::ffi::nv_display_cursor_create(ptr::null(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_cursor_destroy(ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_cursor_probe(ptr::null_mut(), ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe {
            support::ffi::nv_display_cursor_image(ptr::null_mut(), 0, 0, 0, 0, 0, ptr::null_mut())
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle.
    assert_eq!(
        unsafe { support::ffi::nv_display_cursor_state(ptr::null_mut(), 0, 0, 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_display_surface_fits(0, 0, 0, 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null output.
    assert_eq!(
        unsafe { support::ffi::nv_display_surface_bytes(0, 0, ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );

    let _ = &mut display_abi;
    let _ = &raster;
    let _ = &mut abi_out;
}
