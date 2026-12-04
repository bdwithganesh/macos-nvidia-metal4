//! Failure injection across the five state machines.
//!
//! Every test here asserts the exact final `State`, the published error, and
//! the window flags through [`support::assert_window`]; none of them only
//! checks "returns an error". The failure point -> outcome -> recovery table in
//! `docs/PORT-nvgsp-reset.md` names these tests.

mod support;

use nvgsp_reset::autoreset::{
    AUTO_RESET_QUIET_NS, AUTO_RESET_WINDOW_NS, AutoResetSkip, auto_reset_callout,
    schedule_auto_reset,
};
use nvgsp_reset::hw::{HardwareReset, RestoreOutcome};
use nvgsp_reset::mocks::Method;
use nvgsp_reset::resume::resume_drive;
use nvgsp_reset::s3::{WakePath, quiesce_for_sleep, resume_from_sleep};
use nvgsp_reset::sr::{SrStep, sr_suspend};
use nvgsp_reset::{CallId, Event, IoReturn, gpu_reset};
use support::*;

const NOW: u64 = 1_000_000_000_000;

fn s(secs: u64) -> u64 {
    secs * 1_000_000_000
}

/// The `HardwareReset` a faulted FLR/bus reset reports.
fn failed_reset() -> HardwareReset {
    HardwareReset {
        applied: true,
        done: false,
        vendor_ok: false,
        bar_ok: false,
    }
}

// ---------------------------------------------------------------------------
// gpuReset
// ---------------------------------------------------------------------------

#[test]
fn gpu_reset_saves_nothing_when_the_client_copy_fails() {
    let mut rig = std_rig();
    rig.faults.fail_nth(Method::Save, 1, IoReturn::NoMemory);
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    assert_faults(&rig, &[(Method::Save, 1)]);

    assert!(!rig.state.reset_vram_saved);
    assert!(!rig.state.vram_saved);
    assert_eq!(rig.state.vram_saved_bytes, 0);
    assert_eq!(rig.state.unload_failures, 0, "the unload still ran");
    let events = rig.events();
    assert!(events.contains(&Event::Save {
        need_gr: false,
        client_only: true,
        ok: false
    }));
    assert!(events.contains(&pb("NVGspControl-reset-vram-saved", false)));
    assert!(events.contains(&pu64("NVGspControl-reset-vram-bytes", 0)));
    assert_window(&rig, Window::ResetQueued);

    // No copy at resume: the whole restore block is skipped, so there is no
    // kceEnsure, no restore and no free of a copy that was never taken.
    rig.state.gr_persistent = true;
    rig.clear();
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(outcome.clients_released);
    assert!(!outcome.vram_restored);
    let events = rig.events();
    assert!(!events.iter().any(|e| matches!(e, Event::KceReady { .. })));
    assert!(!events.iter().any(|e| matches!(e, Event::Restore { .. })));
    assert!(!events.iter().any(|e| matches!(e, Event::FreeSaved)));
    assert!(
        !events
            .iter()
            .any(|e| e.key() == Some("NVGspControl-reset-vram-restored"))
    );
    assert_window(&rig, Window::Idle);

    // The next reset retries the copy because `resetVramSaved_` stayed false.
    rig.faults.clear();
    rig.clear();
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    assert_eq!(count(&rig.events(), |e| matches!(e, Event::Save { .. })), 1);
    assert!(rig.state.reset_vram_saved);
}

#[test]
fn a_failed_drain_is_fatal_only_when_gr_is_needed() {
    // gpuReset's client-only copy (`needGr = false`): a failed drain is
    // reported but the copy still runs.
    let mut rig = std_rig();
    rig.faults
        .fail_nth(Method::DrainEngines, 1, IoReturn::Timeout);
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    assert_faults(&rig, &[(Method::DrainEngines, 1)]);
    assert!(rig.state.reset_vram_saved);
    assert_eq!(rig.state.vram_saved_bytes, SAVE_BYTES);
    let events = rig.events();
    assert!(events.contains(&Event::DrainEngines { ok: false }));
    assert!(events.contains(&Event::Save {
        need_gr: false,
        client_only: true,
        ok: true
    }));

    // S3's kext-heap copy (`needGr = true`): the same drain failure aborts the
    // copy, but the sleep still suspends the GSP.
    let mut rig = std_rig();
    rig.faults
        .fail_nth(Method::DrainEngines, 1, IoReturn::Timeout);
    quiesce_for_sleep(&mut rig.machine());
    assert_faults(&rig, &[(Method::DrainEngines, 1)]);
    assert!(!rig.state.vram_saved);
    assert!(rig.state.sr_suspended);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-sleep-vram-saved", false)));
    assert_window(&rig, Window::Sleeping);
}

#[test]
fn a_teardown_fault_is_unobservable_because_the_call_has_no_error_channel() {
    // `clientChannelsTeardown()` returns the freed count, not a status. A
    // failed teardown can only mean "freed nothing", and `gpuReset` ignores the
    // count, so the reset must behave exactly as it does without the fault.
    let mut faulted = std_rig();
    faulted
        .faults
        .fail_nth(Method::ClientChannelsTeardown, 1, IoReturn::IoError);
    assert_eq!(gpu_reset(&mut faulted.machine()), IoReturn::Success);
    assert_faults(&faulted, &[(Method::ClientChannelsTeardown, 1)]);

    let mut clean = std_rig();
    assert_eq!(gpu_reset(&mut clean.machine()), IoReturn::Success);

    assert_eq!(faulted.state, clean.state);
    let mut remaining = faulted.events();
    let at = remaining
        .iter()
        .position(|e| {
            matches!(
                e,
                Event::Fault {
                    method: Method::ClientChannelsTeardown,
                    ..
                }
            )
        })
        .expect("the fault is in the log");
    remaining.remove(at);
    assert_eq!(remaining, clean.events());
    assert!(
        faulted
            .events()
            .contains(&Event::ClientChannelsTeardown { freed: 0 })
    );
    assert_window(&faulted, Window::ResetQueued);
}

#[test]
fn a_failed_soft_unload_is_counted_and_the_resume_is_still_driven() {
    let mut rig = std_rig();
    rig.faults
        .fail_nth(Method::ExecuteBooterUnload, 1, IoReturn::IoError)
        .fail_nth(Method::ExecuteBooterUnload, 2, IoReturn::IoError);
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    assert_faults(&rig, &[(Method::ExecuteBooterUnload, 2)]);

    assert_eq!(rig.state.unload_failures, 1);
    assert_eq!(rig.state.sr_step, 0x85);
    assert_eq!(SrStep::decode(rig.state.sr_step), Err((5, 0x85)));
    assert!(!rig.state.sr_suspended);
    assert!(!rig.state.sleeping);
    assert!(
        rig.state.sr_buffers_ready,
        "the staged buffers survive the abort"
    );
    let events = rig.events();
    assert!(events.contains(&pu32(
        "NVGspControl-gpu-reset-unload",
        IoReturn::IoError.raw()
    )));
    assert!(events.contains(&pu32("NVGspControl-gpu-reset-unload-failures", 1)));
    assert!(events.contains(&pu32("NVGspControl-sr-step", 0x85)));
    assert_window(&rig, Window::ResetQueued);

    // The chain is driven anyway; without it the GPU would stay down.
    rig.state.gr_persistent = true;
    rig.clear();
    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(outcome.clients_released);
    assert_window(&rig, Window::Idle);
}

#[test]
fn execute_boot_failing_twice_spends_the_retry_budget() {
    let mut rig = std_rig();
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    rig.faults
        .fail_nth(Method::ExecuteBoot, 1, IoReturn::IoError)
        .fail_nth(Method::ExecuteBoot, 2, IoReturn::Timeout);

    // Attempt 1: both executeBoot calls fail, so the callout neither polls nor
    // restores, and it schedules the first retry.
    rig.clear();
    let first = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(first.retry_scheduled);
    assert!(!first.clients_released);
    assert_eq!(first.polls, 0);
    assert_eq!(first.phase, 0);
    assert_eq!(rig.state.reset_retries, 1);
    assert_faults(&rig, &[(Method::ExecuteBoot, 2)]);
    let events = rig.events();
    assert_eq!(
        count(&events, |e| matches!(e, Event::ExecuteBoot { .. })),
        2
    );
    assert_eq!(
        count(&events, |e| matches!(e, Event::SleepMs { ms: 1000 })),
        1
    );
    assert_eq!(count(&events, |e| matches!(e, Event::PollStatus { .. })), 0);
    assert!(events.contains(&pb("NVGspControl-resume-boot-retry", true)));
    assert!(events.contains(&Event::EnterDelayed {
        call: CallId::AutoReset,
        delay_ns: 1_000_000_000
    }));
    assert_window(&rig, Window::RetryPending);

    // Attempt 2: executeBoot works, the chain reaches phase 33, but GR did not
    // come back, so the second retry is scheduled.
    rig.state.reset_driven = true;
    rig.state.reset_busy = true;
    rig.clear();
    let second = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(second.retry_scheduled);
    assert_eq!(rig.state.reset_retries, 2);
    assert_eq!(
        count(&rig.events(), |e| matches!(e, Event::PollStatus { .. })),
        1
    );
    assert_window(&rig, Window::RetryPending);

    // Attempt 3: the budget is spent, clients come back and the copy is freed
    // without a restore because there is still no GR.
    rig.state.reset_driven = true;
    rig.state.reset_busy = true;
    rig.clear();
    let third = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(!third.retry_scheduled);
    assert!(third.clients_released);
    assert_eq!(rig.state.reset_retries, 2);
    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-reset-busy", false)));
    assert!(events.contains(&pb("NVGspControl-reset-vram-restored", false)));
    assert!(events.contains(&Event::FreeSaved));
    assert!(!rig.state.reset_vram_saved);
    assert_window(&rig, Window::Idle);
}

#[test]
fn a_phase_that_never_reaches_33_stops_at_the_poll_bound() {
    let mut rig = std_rig();
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    // The chain never answers: every poll reports phase 27, no INIT_DONE.
    rig.faults.hang_from(Method::PollStatus, 1);
    // No retry: this test is about the poll bound, not the retry policy.
    rig.state.reset_driven = false;
    rig.state.reset_busy = true;
    rig.state.reset_vram_saved = false;
    rig.state.gr_persistent = false;
    let started = rig.clock.now_ns;
    rig.clear();

    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert_eq!(outcome.polls, 900);
    assert_eq!(outcome.phase, 27);
    assert!(!outcome.retry_scheduled);
    assert!(outcome.clients_released);

    let events = rig.events();
    assert_eq!(
        count(&events, |e| matches!(e, Event::PollStatus { .. })),
        900
    );
    assert_eq!(
        count(&events, |e| matches!(e, Event::SleepMs { ms: 200 })),
        900
    );
    assert_eq!(rig.clock.now_ns - started, 900 * 200_000_000);
    assert!(!events.iter().any(|e| matches!(e, Event::Modeset { .. })));
    assert_eq!(rig.faults.hits(Method::PollStatus), 900);
    assert_window(&rig, Window::Idle);
}

#[test]
fn a_resume_that_cannot_be_queued_leaves_reset_driven_behind() {
    let mut rig = std_rig();
    rig.faults
        .fail_nth(Method::EnterResumeCall, 1, IoReturn::NoResources);
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::NoResources);
    assert_faults(&rig, &[(Method::EnterResumeCall, 1)]);

    assert!(
        !rig.state.reset_busy,
        "the C++ releases the window when the callout cannot be queued"
    );
    assert!(
        rig.state.reset_driven,
        "but resetDriven_ was already set and is never cleared"
    );
    assert!(!rig.state.resume_active);
    assert!(
        rig.events()
            .contains(&pb("NVGspControl-gpu-reset-resume-queue-failed", true))
    );
    // The combination is real, so it gets its own window instead of being
    // forced into `Idle`. See the doc's "invariants the model cannot meet".
    assert_window(&rig, Window::QueueFailed);
}

#[test]
fn a_resume_abort_keeps_the_window_closed() {
    let mut rig = std_rig();
    rig.state.reset_busy = true;
    rig.state.resume_abort = true;
    rig.clear();

    assert!(resume_drive(&mut rig.machine()).is_none());
    assert!(rig.events().is_empty(), "the abort path touches nothing");
    assert_window(&rig, Window::Aborted);
}

#[test]
fn reset_done_callbacks_fire_inside_the_busy_window() {
    // A panic in a `resetDoneFn_` slot is not emulated: the C++ has no unwind
    // protection, so the callback would return straight out of
    // `resumeDriveCallout` and leave `resetBusy_`/`resumeActive_` set. The test
    // pins the ordering that makes that consequence true: every callback runs
    // before the single `reset-busy = false` write.
    let mut rig = std_rig();
    rig.state.reset_busy = true;
    rig.state.reset_driven = true;
    rig.state.gr_persistent = true;
    rig.state.reset_done = [Some(0x10), Some(0x11), Some(0x12), Some(0x13)];
    rig.clear();

    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(outcome.clients_released);
    let events = rig.events();
    let note = events
        .iter()
        .position(|e| {
            *e == Event::NoteGpuEvent("resume end phase 33 gr-persistent 1 retry 0".into())
        })
        .expect("the end note");
    let callbacks: Vec<usize> = (0..4)
        .map(|slot| {
            events
                .iter()
                .position(|e| {
                    *e == Event::ResetDone {
                        slot,
                        id: 0x10 + slot as u64,
                    }
                })
                .expect("callback")
        })
        .collect();
    let released = events
        .iter()
        .position(|e| *e == pb("NVGspControl-reset-busy", false))
        .expect("the release write");
    assert!(note < callbacks[0]);
    assert!(callbacks.windows(2).all(|w| w[0] < w[1]), "slot order");
    assert!(callbacks[3] < released);
    assert_eq!(events.last(), Some(&pb("NVGspControl-reset-busy", false)));
    assert_window(&rig, Window::Idle);
}

// ---------------------------------------------------------------------------
// S3
// ---------------------------------------------------------------------------

#[test]
fn quiesce_memlist_failure_keeps_the_gsp_and_the_sleep_completes() {
    // Failure *before* the WPR teardown: the FBSR memory list cannot be built,
    // so `srSuspend` returns at step 3 and never resets the GSP falcon.
    let mut rig = std_rig();
    rig.faults
        .fail_nth(Method::FbsrPages, 1, IoReturn::NoMemory);
    quiesce_for_sleep(&mut rig.machine());
    assert_faults(&rig, &[(Method::FbsrPages, 1)]);

    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-sr-suspend-kr", IoReturn::IoError.raw())));
    // The page-read failure is laundered into BadArgument by the memlist
    // builder, exactly like the C++ `memlist == nullptr` path.
    assert!(events.contains(&pu32(
        "NVGspControl-sr-memlist-kr",
        IoReturn::BadArgument.raw()
    )));
    assert!(events.contains(&pb("NVGspControl-sr-memlist-forced", false)));
    assert!(
        !events.iter().any(|e| matches!(e, Event::MapBar0 { .. })),
        "the WPR teardown never started"
    );
    assert_eq!(rig.state.sr_step, 3);
    assert!(!rig.state.sr_suspended);
    assert!(rig.state.sr_buffers_ready);
    assert_eq!(rig.state.sr_meta_bus, META_BUS);
    assert_window(&rig, Window::Sleeping);
}

#[test]
fn quiesce_teardown_failure_after_the_wpr_is_a_defined_abort() {
    // Failure *after* the WPR teardown: both booter-unload attempts fail, so
    // the GSP is already declared gone but `srSuspended_` cannot be set.
    let mut rig = std_rig();
    rig.faults
        .fail_nth(Method::ExecuteBooterUnload, 1, IoReturn::IoError)
        .fail_nth(Method::ExecuteBooterUnload, 2, IoReturn::Timeout);
    quiesce_for_sleep(&mut rig.machine());
    assert_faults(&rig, &[(Method::ExecuteBooterUnload, 2)]);

    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-sr-suspend-kr", IoReturn::IoError.raw())));
    assert!(events.contains(&pu32("NVGspControl-sr-step", 0x85)));
    assert_eq!(rig.state.sr_step, 0x85);
    // 0.180.12 re-fences: a failed unload must not leave `sleeping_` set.
    assert!(!rig.state.sr_suspended);
    assert!(
        rig.state.sr_buffers_ready,
        "a later forced suspend reuses the staged buffers"
    );
    // `srSuspend` clears `sleeping_` without a property write; only quiesce
    // publishes the fence.
    assert!(!events.contains(&pb("NVGspControl-sleeping", false)));
    assert_window(&rig, Window::Sleeping);
}

#[test]
fn sr_resume_failure_takes_the_cold_reboot_path() {
    let mut rig = std_rig();
    quiesce_for_sleep(&mut rig.machine());
    assert!(rig.state.sr_suspended);

    // RISC-V never comes up, and the alive probe gets no answer either.
    rig.faults
        .fail_nth(Method::RiscvActive, 1, IoReturn::IoError)
        .fail_nth(Method::UserRpc, 1, IoReturn::Timeout);
    rig.clear();
    let path = resume_from_sleep(&mut rig.machine());
    assert_eq!(path, WakePath::Dead);
    assert_faults(&rig, &[(Method::RiscvActive, 1), (Method::UserRpc, 1)]);

    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-sr-resume-kr", IoReturn::IoError.raw())));
    assert!(events.contains(&pb("NVGspControl-resume-gsp-alive", false)));
    assert!(events.contains(&pb("NVGspControl-resume-fast", false)));
    assert!(events.contains(&Event::ArenaDropAll {
        keep_contexts: true
    }));
    assert!(events.contains(&Event::FreeSaved));
    assert!(events.contains(&Event::Thaw));
    assert!(events.contains(&Event::EnterResumeCall { ok: true }));

    assert_eq!(rig.state.gpu_resets, 1);
    assert_eq!(rig.state.reset_generation(), 1);
    assert!(!rig.state.sr_suspended);
    assert!(!rig.state.sleeping);
    assert!(!rig.state.vram_frozen);
    // The failed SR resume returns before releasing its buffers, so a re-boot
    // that wanted SR again would have to re-stage them (documented open item).
    assert!(rig.state.sr_buffers_ready);
    assert_eq!(rig.state.sr_meta_bus, META_BUS);
    assert_window(&rig, Window::ColdRebootQueued);
}

#[test]
fn sr_vram_restore_failure_bumps_the_generation() {
    let mut rig = std_rig();
    quiesce_for_sleep(&mut rig.machine());
    assert!(rig.state.sr_suspended);

    rig.faults.fail_nth(Method::Restore, 1, IoReturn::NoMemory);
    rig.clear();
    let path = resume_from_sleep(&mut rig.machine());
    assert_eq!(path, WakePath::SrResumeVramLost);
    assert_faults(&rig, &[(Method::Restore, 1)]);

    assert_eq!(rig.state.gpu_resets, 1);
    assert!(!rig.state.sr_suspended);
    assert!(!rig.state.vram_frozen);
    let events = rig.events();
    assert!(events.contains(&Event::Restore {
        // The S3 call is all-or-nothing.
        allow_skipped: false,
        restored: false,
        skipped: 0
    }));
    assert!(events.contains(&pb("NVGspControl-resume-vram-restored", false)));
    assert!(events.contains(&Event::ArenaDropAll {
        keep_contexts: true
    }));
    assert!(events.contains(&pu32("NVGspControl-gpu-reset-count", 1)));
    assert_window(&rig, Window::Idle);
}

#[test]
fn a_partial_restore_reports_the_skip_count_and_keeps_the_generation() {
    // `restoreVramLocked(true)` on the reset path may put back what it has and
    // report the objects it had no copy for. The generation was already bumped
    // by `gpuReset`, so a partial restore must not bump it again.
    let mut rig = std_rig();
    rig.state.reset_busy = true;
    rig.state.reset_driven = false;
    rig.state.reset_vram_saved = true;
    rig.state.vram_saved = true;
    rig.state.gr_persistent = true;
    rig.state.gpu_resets = 2;
    rig.state.gen_seen_at_end = 2;
    rig.vram.restore = RestoreOutcome {
        restored: true,
        skipped: 3,
    };
    rig.clear();

    let outcome = resume_drive(&mut rig.machine()).expect("resume runs");
    assert!(outcome.vram_restored);
    assert!(outcome.clients_released);
    assert_eq!(rig.state.gpu_resets, 2, "no extra generation bump");
    assert_eq!(rig.state.gen_end, 0);
    assert!(!rig.state.reset_vram_saved);
    assert!(!rig.state.vram_saved);

    let events = rig.events();
    assert!(events.contains(&Event::Restore {
        allow_skipped: true,
        restored: true,
        skipped: 3
    }));
    assert!(events.contains(&pu32("NVGspControl-reset-vram-skipped", 3)));
    assert!(events.contains(&pb("NVGspControl-reset-vram-had-copy", true)));
    assert!(events.contains(&pb("NVGspControl-reset-vram-restored", true)));
    assert!(events.contains(&pb("NVGspControl-reset-vram-kce", true)));
    assert!(events.contains(&Event::FreeSaved));
    assert_window(&rig, Window::Idle);
}

// ---------------------------------------------------------------------------
// SR / FBSR
// ---------------------------------------------------------------------------

#[test]
fn unload_attempt_one_fails_and_attempt_two_succeeds() {
    let mut rig = std_rig();
    rig.faults
        .fail_nth(Method::ExecuteBooterUnload, 1, IoReturn::Timeout);
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::Success);
    assert_faults(&rig, &[(Method::ExecuteBooterUnload, 1)]);

    let events = rig.events();
    let unloads: Vec<&Event> = events
        .iter()
        .filter(|e| matches!(e, Event::ExecuteBooterUnload { .. }))
        .collect();
    assert_eq!(unloads.len(), 2);
    assert_eq!(
        *unloads[0],
        Event::ExecuteBooterUnload {
            ok: false,
            mailbox0: IoReturn::Timeout.raw(),
            stage: 4
        }
    );
    assert_eq!(
        *unloads[1],
        Event::ExecuteBooterUnload {
            ok: true,
            mailbox0: 0,
            stage: 7
        }
    );
    assert!(events.contains(&pu32("NVGspControl-sr-unload-booter-stage", 4)));
    assert!(events.contains(&pu32("NVGspControl-sr-unload-booter-stage", 7)));
    assert!(events.contains(&pu32(
        "NVGspControl-sr-unload-booter-mbox0",
        IoReturn::Timeout.raw()
    )));
    assert!(events.contains(&pu32("NVGspControl-sr-unload-attempts", 2)));
    assert!(events.contains(&pb("NVGspControl-sr-unload-gsp-reset-retry", true)));
    assert!(events.contains(&Event::SleepUs { us: 1000 }));
    assert_eq!(rig.state.sr_step, 6);
    assert!(rig.state.sr_suspended);
    assert_window(&rig, Window::SrSuspended);
}

#[test]
fn both_unload_attempts_failing_is_a_defined_abort_state() {
    let mut rig = std_rig();
    rig.faults
        .fail_nth(Method::ExecuteBooterUnload, 1, IoReturn::IoError)
        .fail_nth(Method::ExecuteBooterUnload, 2, IoReturn::Timeout);
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::IoError);
    assert_faults(&rig, &[(Method::ExecuteBooterUnload, 2)]);

    assert_eq!(rig.state.sr_step, 0x85);
    assert_eq!(SrStep::decode(rig.state.sr_step), Err((5, 0x85)));
    assert!(!rig.state.sr_suspended);
    assert!(
        !rig.state.sleeping,
        "a failed unload must not leave the RPC fence up"
    );
    // The staged buffers are kept, so the next forced suspend does not have to
    // allocate again.
    assert!(rig.state.sr_buffers_ready);
    assert_eq!(rig.state.sr_meta_bus, META_BUS);
    assert_eq!(rig.state.sr_fbsr_bytes, 0x09_0000);

    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-sr-step", 0x85)));
    assert!(events.contains(&pu32("NVGspControl-sr-unload-attempts", 2)));
    assert!(events.contains(&pb("NVGspControl-sr-booter-unload-ok", false)));
    assert_window(&rig, Window::Idle);
}

#[test]
fn fbsr_memlist_failure_is_fatal_at_step_three() {
    let mut rig = std_rig();
    rig.faults
        .fail_nth(Method::FbsrPages, 1, IoReturn::NoMemory);
    assert_eq!(sr_suspend(&mut rig.machine(), false), IoReturn::IoError);
    assert_faults(&rig, &[(Method::FbsrPages, 1)]);

    let events = rig.events();
    assert!(events.contains(&pu32(
        "NVGspControl-sr-memlist-kr",
        IoReturn::BadArgument.raw()
    )));
    assert!(events.contains(&pb("NVGspControl-sr-memlist-forced", false)));
    assert!(
        !events.iter().any(|e| matches!(e, Event::MapBar0 { .. })),
        "the GSP falcon is not reset when the memlist fails"
    );
    assert_eq!(rig.state.sr_step, 3);
    assert!(!rig.state.sr_suspended);
    assert!(!rig.state.sleeping);
    assert!(
        rig.state.sr_buffers_ready,
        "the buffers were staged before the memlist"
    );
    assert_window(&rig, Window::Idle);
}

#[test]
fn a_forced_suspend_continues_past_a_failed_memlist() {
    let mut rig = std_rig();
    rig.faults
        .fail_nth(Method::FbsrPages, 1, IoReturn::NoMemory);
    assert_eq!(sr_suspend(&mut rig.machine(), true), IoReturn::Success);
    assert_faults(&rig, &[(Method::FbsrPages, 1)]);

    let events = rig.events();
    assert!(events.contains(&pb("NVGspControl-sr-memlist-forced", true)));
    assert!(events.contains(&pu32("NVGspControl-sr-step", 6)));
    assert!(events.contains(&Event::ExecuteBooterUnload {
        ok: true,
        mailbox0: 0,
        stage: 7
    }));
    assert!(rig.state.sr_suspended);
    assert_window(&rig, Window::SrSuspended);
}

// ---------------------------------------------------------------------------
// FLR / parent-bus reset
// ---------------------------------------------------------------------------

#[test]
fn a_flr_precondition_failure_still_drives_the_resume() {
    let mut rig = std_rig();
    rig.nvram.flr_mode_byte = b'1';
    // `pciFlr()` returns before touching config space.
    rig.faults
        .fail_nth(Method::FlrCapable, 1, IoReturn::NotReady);
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    assert_faults(&rig, &[(Method::FlrCapable, 1)]);

    let events = rig.events();
    assert!(events.contains(&Event::Flr(HardwareReset::default())));
    assert!(events.contains(&pb("NVGspControl-gpu-reset-flr", false)));
    assert!(!events.contains(&pb("NVGspControl-gpu-reset-flr-ready", true)));
    // The unload is skipped for hardware modes even when the reset fails.
    assert!(events.contains(&pb("NVGspControl-gpu-reset-unload-skipped", true)));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::StageSrBuffers { .. }))
    );
    assert_eq!(rig.state.gpu_resets, 1);
    assert_window(&rig, Window::ResetQueued);
}

#[test]
fn a_bus_reset_without_a_bridge_is_not_a_success() {
    let mut rig = std_rig();
    rig.nvram.flr_mode_byte = b'2';
    // `pciBusReset()` found no upstream bridge / a 0xffff bridge control.
    rig.pcie.bus = HardwareReset::default();
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);

    let events = rig.events();
    assert!(events.contains(&Event::BusReset(HardwareReset::default())));
    assert!(!events.iter().any(|e| matches!(e, Event::Flr(_))));
    assert!(events.contains(&pb("NVGspControl-gpu-reset-bus-reset", false)));
    assert!(!events.contains(&pb("NVGspControl-gpu-reset-flr-ready", true)));
    assert_eq!(rig.state.gpu_resets, 1);
    assert_window(&rig, Window::ResetQueued);
}

#[test]
fn a_failed_flr_or_bus_call_publishes_false_and_no_ready_flag() {
    for (mode, method, name) in [
        (b'1', Method::Flr, "NVGspControl-gpu-reset-flr"),
        (b'2', Method::BusReset, "NVGspControl-gpu-reset-bus-reset"),
    ] {
        let mut rig = std_rig();
        rig.nvram.flr_mode_byte = mode;
        rig.faults.fail_nth(method, 1, IoReturn::IoError);
        assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
        assert_faults(&rig, &[(method, 1)]);

        let events = rig.events();
        let expected = if mode == b'1' {
            Event::Flr(failed_reset())
        } else {
            Event::BusReset(failed_reset())
        };
        assert!(events.contains(&expected), "mode {mode}");
        assert!(events.contains(&pb(name, false)));
        assert!(
            !events.contains(&pb("NVGspControl-gpu-reset-flr-ready", true)),
            "mode {mode}"
        );
        assert!(events.contains(&pb("NVGspControl-gpu-reset-unload-skipped", true)));
        assert_eq!(rig.state.gpu_resets, 1);
        assert_window(&rig, Window::ResetQueued);
    }
}

#[test]
fn a_flr_that_ran_but_failed_verification_is_not_a_success() {
    let mut rig = std_rig();
    rig.nvram.flr_mode_byte = b'1';
    // The trigger cleared and the function came back, but the BAR/VENDOR
    // readback did not match.
    rig.pcie.flr = HardwareReset {
        applied: true,
        done: true,
        vendor_ok: true,
        bar_ok: false,
    };
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);

    let events = rig.events();
    assert!(events.contains(&Event::Flr(rig.pcie.flr)));
    assert!(events.contains(&pb("NVGspControl-gpu-reset-flr", false)));
    assert!(!events.contains(&pb("NVGspControl-gpu-reset-flr-ready", true)));
    assert_window(&rig, Window::ResetQueued);

    // Same for the bus reset.
    let mut rig = std_rig();
    rig.nvram.flr_mode_byte = b'2';
    rig.pcie.bus = HardwareReset {
        applied: true,
        done: true,
        vendor_ok: false,
        bar_ok: true,
    };
    assert_eq!(gpu_reset(&mut rig.machine()), IoReturn::Success);
    let events = rig.events();
    assert!(events.contains(&Event::BusReset(rig.pcie.bus)));
    assert!(events.contains(&pb("NVGspControl-gpu-reset-bus-reset", false)));
    assert!(!events.contains(&pb("NVGspControl-gpu-reset-flr-ready", true)));
    assert_window(&rig, Window::ResetQueued);
}

// ---------------------------------------------------------------------------
// Auto reset
// ---------------------------------------------------------------------------

#[test]
fn streak_exhaustion_skips_waits_and_publishes() {
    let mut rig = std_rig();
    rig.nvram.autoreset = true;
    rig.clock.now_ns = NOW;
    rig.state.last_auto_reset_ns = NOW - s(10);
    rig.state.auto_reset_streak = 3;
    rig.state.auto_resets_skipped = 2;

    let plan = schedule_auto_reset(&mut rig.machine(), true, false).expect("scheduled");
    assert!(plan.skipped_branch);
    assert_eq!(plan.delay_ns, AUTO_RESET_QUIET_NS);
    assert_eq!(plan.streak, 1);
    assert_eq!(plan.skipped, 3);
    assert_eq!(rig.state.last_auto_reset_ns, NOW + AUTO_RESET_QUIET_NS);
    assert_eq!(rig.state.auto_reset_streak, 1);
    assert_eq!(rig.state.auto_resets_skipped, 3);
    assert_events_eq(
        &rig.events(),
        &[
            Event::UptimeNs { ns: NOW },
            pu32("NVGspControl-autoreset-skipped", 3),
            pu32("NVGspControl-autoreset-streak", 1),
            Event::EnterDelayed {
                call: CallId::AutoReset,
                delay_ns: AUTO_RESET_QUIET_NS,
            },
        ],
    );
    assert_window(&rig, Window::Idle);

    // A fault inside the quiet window is suppressed, not queued twice, and it
    // does not consume the stored streak.
    rig.clear();
    rig.clock.now_ns = NOW + s(1);
    assert_eq!(
        schedule_auto_reset(&mut rig.machine(), true, false),
        Err(AutoResetSkip::AlreadyScheduled)
    );
    assert_events_eq(&rig.events(), &[Event::UptimeNs { ns: NOW + s(1) }]);
    assert_eq!(rig.state.last_auto_reset_ns, NOW + AUTO_RESET_QUIET_NS);
    assert_eq!(rig.state.auto_reset_streak, 1);
    assert_window(&rig, Window::Idle);

    // After the quiet window the next fault schedules normally and waits out
    // the rest of the 30 s window.
    rig.clear();
    rig.clock.now_ns = NOW + s(121);
    let plan = schedule_auto_reset(&mut rig.machine(), true, false).expect("scheduled");
    assert!(!plan.skipped_branch);
    assert_eq!(plan.streak, 2);
    assert_eq!(plan.delay_ns, AUTO_RESET_WINDOW_NS - s(1));
    assert_window(&rig, Window::Idle);
}

#[test]
fn a_quiet_two_minutes_restarts_the_streak() {
    let mut rig = std_rig();
    rig.nvram.autoreset = true;
    rig.clock.now_ns = NOW;
    rig.state.last_auto_reset_ns = NOW - s(121);
    rig.state.auto_reset_streak = 9;
    rig.state.auto_resets_skipped = 4;

    let plan = schedule_auto_reset(&mut rig.machine(), true, false).expect("scheduled");
    assert!(!plan.skipped_branch);
    assert_eq!(plan.delay_ns, 1_000_000_000);
    assert_eq!(plan.streak, 1);
    assert_eq!(plan.skipped, 4, "the skip counter is untouched");
    assert_eq!(rig.state.auto_reset_streak, 1);
    assert_eq!(rig.state.auto_resets_skipped, 4);
    assert_window(&rig, Window::Idle);
}

#[test]
fn every_skip_reason_leaves_the_window_untouched() {
    let cases = [
        (false, false, true, AutoResetSkip::NoCallout),
        (true, true, true, AutoResetSkip::ResumeActive),
        (true, false, false, AutoResetSkip::Disabled),
    ];
    for (have_callout, resume_active, enabled, expected) in cases {
        let mut rig = std_rig();
        rig.nvram.autoreset = enabled;
        rig.clock.now_ns = NOW;
        rig.state.last_auto_reset_ns = NOW - s(5);
        rig.state.auto_reset_streak = 2;
        let before = rig.state.clone();
        assert_eq!(
            schedule_auto_reset(&mut rig.machine(), have_callout, resume_active),
            Err(expected)
        );
        assert!(rig.events().is_empty(), "{expected:?} reads no clock");
        assert_eq!(rig.state, before, "{expected:?} changes no counter");
        assert_window(&rig, Window::Idle);
    }
}

#[test]
fn the_callout_counts_a_reset_even_when_the_unload_fails() {
    let mut rig = std_rig();
    rig.nvram.autoreset = true;
    rig.faults
        .fail_nth(Method::ExecuteBooterUnload, 1, IoReturn::IoError)
        .fail_nth(Method::ExecuteBooterUnload, 2, IoReturn::IoError);

    assert_eq!(auto_reset_callout(&mut rig.machine()), IoReturn::Success);
    assert_faults(&rig, &[(Method::ExecuteBooterUnload, 2)]);
    assert_eq!(rig.state.auto_resets, 1);
    assert_eq!(rig.state.gpu_resets, 1);
    assert_eq!(rig.state.unload_failures, 1);
    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-autoreset-count", 1)));
    assert!(events.contains(&pu32("NVGspControl-autoreset-last-result", 0)));
    assert!(events.contains(&pu32("NVGspControl-gpu-reset-unload-failures", 1)));
    assert_window(&rig, Window::ResetQueued);
}
