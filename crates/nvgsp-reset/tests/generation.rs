//! Reset generation arithmetic, the private-channel gate and the
//! `gpuReset`/S3 precondition tables.

mod support;

use nvgsp_reset::gpu_reset::ResetRejected;
use nvgsp_reset::resume::resume_drive;
use nvgsp_reset::state::{Nvram, State};
use nvgsp_reset::{IoReturn, reset_preconditions};
use support::*;

#[test]
fn reset_generation_is_gpu_resets_plus_the_end_step() {
    let mut state = State::default();
    assert_eq!(state.reset_generation(), 0);
    state.gpu_resets = 1;
    assert_eq!(state.reset_generation(), 1);
    state.gen_end = 1;
    assert_eq!(state.reset_generation(), 2);
    state.gpu_resets = 3;
    assert_eq!(state.reset_generation(), 4);

    // Both counters are `UInt32` and wrap, exactly like the C++ members.
    state.gpu_resets = u32::MAX;
    state.gen_end = 1;
    assert_eq!(state.reset_generation(), 0);
}

#[test]
fn private_channel_gate_table() {
    // `gpuResets_ == 0 || (resetPrivateDiagnostic_ && gpuResets_ == 1)`
    let cases = [
        (0, false, true),
        (0, true, true),
        (1, true, true),
        (1, false, false),
        (2, true, false),
        (2, false, false),
        (u32::MAX, true, false),
    ];
    for (gpu_resets, diagnostic, expected) in cases {
        let state = State {
            gpu_resets,
            reset_private_diagnostic: diagnostic,
            ..State::default()
        };
        assert_eq!(
            state.private_channel_generation_allowed(),
            expected,
            "gpu_resets {gpu_resets} diagnostic {diagnostic}"
        );
    }
}

#[test]
fn the_generation_advances_once_when_the_reset_ends() {
    let mut rig = std_rig();
    rig.state.gpu_resets = 1;
    rig.state.gen_seen_at_end = 0;
    rig.state.gr_persistent = true;
    rig.state.reset_busy = true;

    resume_drive(&mut rig.machine()).expect("resume runs");
    assert_eq!(rig.state.gen_end, 1);
    assert_eq!(rig.state.gen_seen_at_end, 1);
    assert_eq!(rig.state.reset_generation(), 2);

    // A resume with no new generation does not step again.
    rig.clear();
    rig.state.reset_busy = true;
    resume_drive(&mut rig.machine()).expect("resume runs");
    assert_eq!(rig.state.gen_end, 1);
    assert_eq!(rig.state.reset_generation(), 2);
    assert!(
        rig.events()
            .contains(&pu32("NVGspControl-client-generation", 2))
    );
}

#[test]
fn generation_bumps_are_visible_to_clients_through_the_property() {
    let mut rig = std_rig();
    rig.state.gpu_resets = 6;
    rig.state.gr_persistent = true;
    nvgsp_reset::gpu_reset(&mut rig.machine());
    // gpuReset publishes gpuResets_ (7); the end step adds genEnd_ later.
    assert!(
        rig.events()
            .contains(&pu32("NVGspControl-gpu-reset-count", 7))
    );
    assert_eq!(rig.state.reset_generation(), 7);

    rig.clear();
    rig.state.reset_busy = true;
    rig.state.gr_persistent = true;
    resume_drive(&mut rig.machine()).expect("resume runs");
    assert_eq!(rig.state.reset_generation(), 8);
    assert!(
        rig.events()
            .contains(&pu32("NVGspControl-client-generation", 8))
    );
}

#[test]
fn reset_precondition_table() {
    let ok = reset_preconditions(true, true, true, false, false, false, 0);
    assert_eq!(ok, Ok(()));

    assert_eq!(
        reset_preconditions(false, true, true, false, false, false, 0),
        Err(ResetRejected::NotAttached)
    );
    assert_eq!(
        reset_preconditions(true, false, true, false, false, false, 0),
        Err(ResetRejected::NotAttached)
    );
    assert_eq!(
        reset_preconditions(true, true, false, false, false, false, 0),
        Err(ResetRejected::NotAttached)
    );
    assert_eq!(
        reset_preconditions(true, true, true, true, false, false, 0),
        Err(ResetRejected::ResumeActive)
    );
    assert_eq!(
        reset_preconditions(true, true, true, false, true, false, 0),
        Err(ResetRejected::ResetBusy)
    );
    // Both windows set: resetBusy_ is reported.
    assert_eq!(
        reset_preconditions(true, true, true, true, true, false, 0),
        Err(ResetRejected::ResetBusy)
    );
    assert_eq!(
        reset_preconditions(true, true, true, false, false, true, 0),
        Err(ResetRejected::Native615Attempted)
    );
    assert_eq!(
        reset_preconditions(true, true, true, false, false, false, 2),
        Err(ResetRejected::DiagnosticVramSlots)
    );
    // native615 is checked before the diagnostic slot count.
    assert_eq!(
        reset_preconditions(true, true, true, false, false, true, 1),
        Err(ResetRejected::Native615Attempted)
    );

    // Every rejection is kIOReturnBusy.
    for rejection in [
        ResetRejected::NotAttached,
        ResetRejected::ResumeActive,
        ResetRejected::ResetBusy,
        ResetRejected::Native615Attempted,
        ResetRejected::DiagnosticVramSlots,
    ] {
        assert_eq!(rejection.code(), IoReturn::Busy);
        assert_eq!(rejection.code().raw(), 0xe000_02d5);
    }
}

#[test]
fn nvram_defaults_match_the_driver() {
    let nvram = Nvram::default();
    assert!(nvram.sr, "SR is on by default");
    assert!(!nvram.autoreset, "auto reset is off by default");
    assert_eq!(nvram.flr_mode_byte, 0, "no hardware reset by default");
    assert!(!nvram.postreset_private);
    assert!(!nvram.ownchannel);
}

#[test]
fn nvgsp_sr_byte_parsing() {
    assert!(Nvram::sr_from_byte(None));
    for off in [Some(b'0'), Some(b'o'), Some(0)] {
        assert!(!Nvram::sr_from_byte(off), "{off:?}");
    }
    for on in [Some(b'1'), Some(b'y'), Some(b'x'), Some(0xff)] {
        assert!(Nvram::sr_from_byte(on), "{on:?}");
    }
}

#[test]
fn io_return_codes_are_the_iokit_values() {
    let table = [
        (IoReturn::Success, 0, "kIOReturnSuccess"),
        (IoReturn::NoMemory, 0xe000_02bd, "kIOReturnNoMemory"),
        (IoReturn::NoResources, 0xe000_02be, "kIOReturnNoResources"),
        (IoReturn::BadArgument, 0xe000_02c2, "kIOReturnBadArgument"),
        (IoReturn::Unsupported, 0xe000_02c7, "kIOReturnUnsupported"),
        (IoReturn::IoError, 0xe000_02ca, "kIOReturnIOError"),
        (IoReturn::Busy, 0xe000_02d5, "kIOReturnBusy"),
        (IoReturn::Timeout, 0xe000_02d6, "kIOReturnTimeout"),
        (IoReturn::Offline, 0xe000_02d7, "kIOReturnOffline"),
        (IoReturn::NotReady, 0xe000_02d8, "kIOReturnNotReady"),
    ];
    for (value, raw, name) in table {
        assert_eq!(value.raw(), raw, "{name}");
        assert_eq!(value.name(), name);
        assert_eq!(value.is_success(), raw == 0);
    }
}
