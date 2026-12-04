//! Golden ordering for `gpuReset` and `resumeDriveCallout`.

mod support;

use nvgsp_reset::mocks::Rig;
use nvgsp_reset::resume::resume_drive;
use nvgsp_reset::{Event, IoReturn, gpu_reset};
use support::*;

fn expected_soft_head() -> Vec<Event> {
    vec![
        Event::NoteGpuEvent("reset start".into()),
        pb("NVGspControl-reset-busy", true),
        Event::ClientChannelsTeardown { freed: 0 },
        pu32("NVGspControl-gpu-reset-count", 1),
        pb("NVGspControl-ownchannel-reset-diagnostic", false),
        pb("NVGspControl-ownchannel-reset-fallback", true),
        // ownChannelAuto() publishes its cached value on the first call ...
        pb("NVGspControl-ownchannel-auto", false),
        // ... and gpuReset publishes it again.
        pb("NVGspControl-ownchannel-auto", false),
        Event::DrainEngines { ok: true },
        Event::Save {
            need_gr: false,
            client_only: true,
            ok: true,
        },
        pb("NVGspControl-reset-vram-saved", true),
        pu64("NVGspControl-reset-vram-bytes", SAVE_BYTES),
        pu32("NVGspControl-pcie-flr-mode", 0),
        pb("NVGspControl-pcie-flr-enabled", false),
    ]
}

fn expected_soft_tail() -> Vec<Event> {
    let mut tail = vec![
        pu32("NVGspControl-gpu-reset-unload", 0),
        Event::StallReset,
        pb("NVGspControl-gr-hung", false),
        pb("NVGspControl-ce-hung", false),
    ];
    tail.extend(expected_reset_for_resume_keeping_copy());
    tail.push(Event::EnterResumeCall { ok: true });
    tail
}

#[test]
fn gpu_reset_soft_unload_order_is_exact() {
    let mut rig = std_rig();
    rig.booter.fwsec = nvgsp_reset::hw::FwsecOutcome {
        staged: true,
        scratch: 0,
    };
    let result = gpu_reset(&mut rig.machine());
    assert_eq!(result, IoReturn::Success);

    let mut expected = expected_soft_head();
    expected.extend(expected_sr_suspend(true));
    expected.extend(expected_soft_tail());
    assert_events_eq(&rig.events(), &expected);
}

#[test]
fn gpu_reset_function_level_reset_skips_the_soft_unload() {
    let mut rig = std_rig();
    rig.nvram.flr_mode_byte = b'1';
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);

    let reset = nvgsp_reset::hw::HardwareReset {
        applied: true,
        done: true,
        vendor_ok: true,
        bar_ok: true,
    };
    let mut expected = vec![
        Event::NoteGpuEvent("reset start".into()),
        pb("NVGspControl-reset-busy", true),
        Event::ClientChannelsTeardown { freed: 0 },
        pu32("NVGspControl-gpu-reset-count", 1),
        pb("NVGspControl-ownchannel-reset-diagnostic", false),
        pb("NVGspControl-ownchannel-reset-fallback", true),
        pb("NVGspControl-ownchannel-auto", false),
        pb("NVGspControl-ownchannel-auto", false),
        Event::DrainEngines { ok: true },
        Event::Save {
            need_gr: false,
            client_only: true,
            ok: true,
        },
        pb("NVGspControl-reset-vram-saved", true),
        pu64("NVGspControl-reset-vram-bytes", SAVE_BYTES),
        pu32("NVGspControl-pcie-flr-mode", u32::from(b'1')),
        pb("NVGspControl-pcie-flr-enabled", true),
        pb("NVGspControl-gpu-reset-unload-skipped", true),
        pu32("NVGspControl-gpu-reset-unload", 0),
        Event::Flr(reset),
        pb("NVGspControl-gpu-reset-flr", true),
        pb("NVGspControl-gpu-reset-flr-ready", true),
        Event::StallReset,
        pb("NVGspControl-gr-hung", false),
        pb("NVGspControl-ce-hung", false),
    ];
    expected.extend(expected_reset_for_resume_keeping_copy());
    expected.push(Event::EnterResumeCall { ok: true });
    assert_events_eq(&rig.events(), &expected);

    // The forced GSP unload is what wedges SEC2 in PriError, so no SR step may
    // run in a hardware-reset mode.
    assert!(
        !rig.events()
            .iter()
            .any(|e| matches!(e, Event::StageSrBuffers { .. }))
    );
}

#[test]
fn gpu_reset_parent_bus_mode_uses_the_bridge_reset() {
    let mut rig = std_rig();
    rig.nvram.flr_mode_byte = b'2';
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    let events = rig.events();
    assert!(
        events.contains(&Event::BusReset(nvgsp_reset::hw::HardwareReset {
            applied: true,
            done: true,
            vendor_ok: true,
            bar_ok: true,
        }))
    );
    assert!(!events.iter().any(|e| matches!(e, Event::Flr(_))));
    assert!(events.contains(&pb("NVGspControl-gpu-reset-bus-reset", true)));
    assert!(events.contains(&pu32("NVGspControl-pcie-flr-mode", u32::from(b'2'))));
}

#[test]
fn a_hardware_reset_failure_publishes_false_and_no_ready_flag() {
    let mut rig = std_rig();
    rig.nvram.flr_mode_byte = b'1';
    rig.pcie.flr.bar_ok = false;
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-gpu-reset-flr", false)));
    assert!(!events.contains(&pb("NVGspControl-gpu-reset-flr-ready", true)));
}

#[test]
fn a_soft_unload_failure_counts_and_still_drives_the_resume() {
    let mut rig = std_rig();
    // No metadata: srStageBuffers fails, force=true but no srMeta address, so
    // srSuspend returns kIOReturnNoMemory before any step.
    rig.state.gsp_meta = None;
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    let events = rig.events();
    assert!(events.contains(&pu32(
        "NVGspControl-gpu-reset-unload",
        IoReturn::NoMemory.raw()
    )));
    assert!(events.contains(&pu32("NVGspControl-gpu-reset-unload-failures", 1)));
    // The chain is still driven: without it the GPU would stay down.
    assert!(rig.state.reset_busy);
    assert!(rig.state.reset_driven);
}

#[test]
fn a_resume_call_that_cannot_be_queued_releases_the_window() {
    let mut rig = std_rig();
    rig.gpu.resume_call_enters = false;
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::NoResources);
    assert!(!rig.state.reset_busy);
    assert!(
        rig.events()
            .contains(&pb("NVGspControl-gpu-reset-resume-queue-failed", true))
    );
}

#[test]
fn a_retry_keeps_the_first_client_vram_copy() {
    let mut rig = std_rig();
    let plan = plan();
    rig.booter.default_stage_bus = Some(META_BUS);
    let _ = plan;

    // First reset: takes the copy.
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    assert!(rig.state.reset_vram_saved);
    // resume_drive leaves it in place when it decides to retry.
    rig.state.gr_persistent = false;
    rig.state.reset_retries = 0;
    rig.clear();
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(outcome.retry_scheduled);
    assert!(rig.state.reset_vram_saved);

    // Second reset must not take a second copy.
    rig.state.reset_busy = true;
    rig.clear();
    rig.pcie.flr = nvgsp_reset::hw::HardwareReset {
        applied: true,
        done: true,
        vendor_ok: true,
        bar_ok: true,
    };
    // The second reset is rejected while the window is busy; clear it the way
    // the retry callout would.
    rig.state.reset_busy = false;
    rig.nvram.flr_mode_byte = 0;
    rig.state.gsp_meta = Some(meta());
    rig.state.disp_inst_offset = DISP_INST;
    rig.state.sr_buffers_ready = false;
    let events_before = rig.events().len();
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    let events = rig.events();
    assert!(
        events[events_before..]
            .iter()
            .filter(|e| matches!(e, Event::Save { .. }))
            .count()
            == 0,
        "a retry must keep the first copy"
    );
    assert!(rig.state.reset_vram_saved);
}

#[test]
fn resume_drive_full_order() {
    let mut rig = std_rig();
    // State left behind by a successful gpuReset, with the chain having brought
    // GR up and the reset copy still held.
    rig.state.reset_busy = true;
    rig.state.reset_driven = true;
    rig.state.reset_vram_saved = true;
    rig.state.vram_saved = true;
    rig.state.gpu_resets = 1;
    rig.state.gen_seen_at_end = 0;
    rig.state.gr_persistent = true;
    rig.state.reset_done[0] = Some(0xabc);
    rig.state.reset_done[2] = Some(0xdef);
    rig.clear();

    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(outcome.clients_released);
    assert!(!outcome.retry_scheduled);
    assert_eq!(outcome.polls, 0);
    assert!(outcome.vram_restored);

    let expected = vec![
        pb("NVGspControl-resume-drive", true),
        Event::Restage { ok: true },
        pb("NVGspControl-resume-restaged", true),
        pb("NVGspControl-resume-queues", true),
        Event::ExecuteBoot { ok: true },
        Event::PollStatus {
            phase: 33,
            init_done: true,
        },
        pu32("NVGspControl-resume-polls", 0),
        Event::Modeset { code: 0 },
        pu32("NVGspControl-resume-code", 0),
        pb("NVGspControl-resume-drive", false),
        pu32("NVGspControl-reset-retries", 0),
        Event::KceReady { ready: true },
        Event::Restore {
            allow_skipped: true,
            restored: true,
            skipped: 0,
        },
        pu32("NVGspControl-reset-vram-skipped", 0),
        pb("NVGspControl-reset-vram-had-copy", true),
        Event::FreeSaved,
        pb("NVGspControl-reset-vram-restored", true),
        pb("NVGspControl-reset-vram-kce", true),
        pu32("NVGspControl-client-generation", 2),
        Event::NoteGpuEvent("resume end phase 33 gr-persistent 1 retry 0".into()),
        Event::ResetDone { slot: 0, id: 0xabc },
        Event::ResetDone { slot: 2, id: 0xdef },
        pb("NVGspControl-reset-busy", false),
    ];
    assert_events_eq(&rig.events(), &expected);
    assert!(!rig.state.reset_busy);
    assert!(!rig.state.reset_driven);
    assert_eq!(rig.state.gen_end, 1);
    assert_eq!(rig.state.reset_generation(), 2);
}

#[test]
fn resume_drive_restages_and_falls_back_to_the_snapshot() {
    let mut rig = std_rig();
    rig.state.reset_driven = false;
    rig.booter.restage = false;
    rig.clear();
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(outcome.clients_released);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-resume-restaged", false)));
    assert!(events.contains(&Event::RestoreQueues { ok: true }));
    assert!(events.contains(&pb("NVGspControl-resume-queues", true)));
}

#[test]
fn resume_drive_boot_retry_is_one_second_apart() {
    let mut rig = std_rig();
    rig.state.reset_driven = false;
    rig.booter.boot = [false, true].into_iter().collect();
    rig.clear();
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(outcome.clients_released);
    let events = rig.events();
    assert!(events.contains(&Event::SleepMs { ms: 1000 }));
    assert!(events.contains(&pb("NVGspControl-resume-boot-retry", true)));
}

#[test]
fn resume_drive_without_gr_persistent_retries_twice_then_gives_up() {
    let mut rig = std_rig();
    rig.state.reset_busy = true;
    rig.state.reset_driven = true;
    rig.state.reset_vram_saved = true;
    rig.state.gr_persistent = false;
    rig.state.reset_retries = 0;
    rig.clear();

    // First retry.
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(outcome.retry_scheduled);
    assert!(
        rig.state.reset_busy,
        "the window stays closed while retrying"
    );
    assert_eq!(rig.state.reset_retries, 1);
    assert!(rig.events().contains(&Event::EnterDelayed {
        call: nvgsp_reset::CallId::AutoReset,
        delay_ns: 1_000_000_000
    }));
    assert!(
        !rig.events()
            .iter()
            .any(|e| matches!(e, Event::KceReady { .. }))
    );

    // Second retry.
    rig.clear();
    rig.state.reset_busy = true;
    rig.state.reset_driven = true;
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(outcome.retry_scheduled);
    assert_eq!(rig.state.reset_retries, 2);

    // Third resume: the budget is spent, clients come back.
    rig.clear();
    rig.state.reset_busy = true;
    rig.state.reset_driven = true;
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(!outcome.retry_scheduled);
    assert!(!rig.state.reset_busy);
    assert_eq!(rig.state.reset_retries, 2);
    assert!(
        rig.events()
            .contains(&pu32("NVGspControl-reset-retries", 2))
    );
    assert!(rig.events().contains(&pb("NVGspControl-reset-busy", false)));
}

#[test]
fn resume_drive_abort_returns_without_touching_anything() {
    let mut rig = std_rig();
    rig.state.reset_busy = true;
    rig.state.resume_abort = true;
    rig.clear();
    assert!(resume_drive(&mut rig.machine()).is_none());
    assert!(rig.events().is_empty());
    assert!(
        rig.state.reset_busy,
        "the source has no cleanup on this path"
    );
}

#[test]
fn resume_drive_polls_until_the_phase_and_times_out_after_900() {
    let mut rig = std_rig();
    rig.state.reset_driven = false;
    // 899 samples at phase 27 then phase 32: 899 sleeps, then break with
    // polls == 899 (the breaking iteration does not increment).
    for _ in 0..899 {
        rig.gpu.polls.push_back(nvgsp_reset::hw::PollReport {
            phase: 27,
            init_done: true,
        });
    }
    rig.gpu.polls.push_back(nvgsp_reset::hw::PollReport {
        phase: 32,
        init_done: true,
    });
    rig.clear();
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert_eq!(outcome.polls, 899);
    assert_eq!(outcome.phase, 32);
    // phase 32 is "up" but not "ready for a modeset".
    assert!(
        !rig.events()
            .iter()
            .any(|e| matches!(e, Event::Modeset { .. }))
    );

    // The exhausted case: 900 non-breaking samples.
    let mut rig = std_rig();
    rig.state.reset_driven = false;
    rig.gpu.default_poll = nvgsp_reset::hw::PollReport {
        phase: 27,
        init_done: true,
    };
    rig.clear();
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert_eq!(outcome.polls, 900);
    assert_eq!(
        rig.events()
            .iter()
            .filter(|e| matches!(e, Event::SleepMs { ms: 200 }))
            .count(),
        900
    );
}

#[test]
fn reset_busy_blocks_a_second_reset() {
    let mut rig = std_rig();
    rig.state.reset_busy = true;
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Busy);
    assert!(rig.events().is_empty());
}

#[test]
fn native615_and_diagnostic_slots_block_the_reset() {
    for configure in [
        |rig: &mut Rig| rig.state.native615_attempted = true,
        |rig: &mut Rig| rig.state.diagnostic_vram_slots = 1,
    ] {
        let mut rig = std_rig();
        configure(&mut rig);
        assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Busy);
        assert!(rig.events().is_empty());
        assert!(!rig.state.reset_busy);
    }
}

#[test]
fn missing_lock_pci_or_callout_is_busy() {
    for configure in [
        |rig: &mut Rig| rig.state.have_lock = false,
        |rig: &mut Rig| rig.state.have_pci = false,
        |rig: &mut Rig| rig.state.resume_call_allocated = false,
    ] {
        let mut rig = std_rig();
        configure(&mut rig);
        assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Busy);
        assert!(rig.events().is_empty());
    }
}

#[test]
fn the_first_global_reset_can_arm_the_private_channel_diagnostic() {
    let mut rig = std_rig();
    rig.nvram.postreset_private = true;
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);

    assert!(rig.state.reset_private_diagnostic);
    assert_eq!(rig.state.gpu_resets, 1);
    assert!(
        rig.state.private_channel_generation_allowed(),
        "the first reset may use the diagnostic generation"
    );
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-ownchannel-reset-diagnostic", true)));
    assert!(events.contains(&pb("NVGspControl-ownchannel-reset-fallback", false)));
}

#[test]
fn a_later_reset_never_arms_the_diagnostic() {
    let mut rig = std_rig();
    rig.nvram.postreset_private = true;
    rig.state.gpu_resets = 1;
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);

    assert!(!rig.state.reset_private_diagnostic);
    assert!(!rig.state.private_channel_generation_allowed());
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-ownchannel-reset-diagnostic", false)));
    assert!(events.contains(&pb("NVGspControl-ownchannel-reset-fallback", true)));
}

#[test]
fn resume_drive_skips_the_restore_without_a_kernel_copy_channel() {
    let mut rig = std_rig();
    rig.state.reset_driven = false;
    rig.state.reset_vram_saved = true;
    rig.state.vram_saved = true;
    rig.state.gr_persistent = true;
    rig.vram.kce_ready = false;
    rig.clear();
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(!outcome.vram_restored);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-reset-vram-kce", false)));
    assert!(events.contains(&pb("NVGspControl-reset-vram-restored", false)));
    // `grPersistent_ && kce && restoreVramLocked(...)` short-circuits: the
    // restore is never called and `skipped` stays 0.
    assert!(!events.iter().any(|e| matches!(e, Event::Restore { .. })));
    assert!(events.contains(&pu32("NVGspControl-reset-vram-skipped", 0)));
    assert!(events.contains(&Event::FreeSaved));
    assert!(!rig.state.reset_vram_saved);
}

#[test]
fn a_spent_retry_budget_without_gr_frees_the_client_copy_without_restoring() {
    let mut rig = std_rig();
    rig.state.reset_busy = true;
    rig.state.reset_driven = true;
    rig.state.reset_vram_saved = true;
    rig.state.vram_saved = true;
    rig.state.gr_persistent = false;
    rig.state.reset_retries = 2;
    rig.state.reset_done[0] = Some(0xabc);
    rig.clear();
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(!outcome.retry_scheduled);
    assert!(outcome.clients_released);
    assert!(!rig.state.reset_busy);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-reset-vram-restored", false)));
    assert!(events.contains(&Event::FreeSaved));
    // No GR, so no reset-done callback even though clients come back.
    assert!(!events.iter().any(|e| matches!(e, Event::ResetDone { .. })));
    assert!(events.contains(&Event::NoteGpuEvent(
        "resume end phase 33 gr-persistent 0 retry 0".into()
    )));
}
