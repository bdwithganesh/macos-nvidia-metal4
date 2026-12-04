//! Auto-reset policy: the gate table, the streak/window plan, and the callout.

mod support;

use nvgsp_reset::autoreset::{
    AUTO_RESET_DELAY_NS, AUTO_RESET_QUIET_NS, AUTO_RESET_STREAK_LIMIT, AUTO_RESET_WINDOW_NS,
    AutoResetSkip, auto_reset_callout, auto_reset_gate, plan_auto_reset, schedule_auto_reset,
};
use nvgsp_reset::state::Nvram;
use nvgsp_reset::{CallId, Event, IoReturn};
use support::*;

const NOW: u64 = 1_000_000_000_000;

fn s(secs: u64) -> u64 {
    secs * 1_000_000_000
}

#[test]
fn first_fault_schedules_one_second_out() {
    let plan = plan_auto_reset(NOW, 0, 0, 0).unwrap();
    assert_eq!(plan.delay_ns, AUTO_RESET_DELAY_NS);
    assert_eq!(plan.last_ns, NOW + AUTO_RESET_DELAY_NS);
    assert_eq!(plan.streak, 1);
    assert!(!plan.skipped_branch);
    assert_eq!(plan.skipped, 0);
}

#[test]
fn a_fault_inside_the_window_waits_for_its_end() {
    // 10 s since the last automatic reset: 20 s remain of the 30 s window.
    let plan = plan_auto_reset(NOW, NOW - s(10), 1, 0).unwrap();
    assert_eq!(plan.delay_ns, AUTO_RESET_WINDOW_NS - s(10));
    assert_eq!(plan.streak, 2);

    // Exactly 30 s is outside the window.
    let plan = plan_auto_reset(NOW, NOW - s(30), 1, 0).unwrap();
    assert_eq!(plan.delay_ns, AUTO_RESET_DELAY_NS);
    assert_eq!(plan.streak, 2);

    // A zero timestamp is "never", not "now - 0".
    let plan = plan_auto_reset(NOW, NOW, 0, 0).unwrap();
    assert_eq!(plan.delay_ns, AUTO_RESET_WINDOW_NS);
}

#[test]
fn two_quiet_minutes_restart_the_streak() {
    let plan = plan_auto_reset(NOW, NOW - s(121), 5, 2).unwrap();
    assert_eq!(plan.delay_ns, AUTO_RESET_DELAY_NS);
    assert_eq!(plan.streak, 1, "the quiet window resets the streak first");
    assert!(!plan.skipped_branch);
    assert_eq!(plan.skipped, 2);
}

#[test]
fn three_in_a_row_skip_and_wait_two_quiet_minutes() {
    for streak in [AUTO_RESET_STREAK_LIMIT, 4, 9] {
        let plan = plan_auto_reset(NOW, NOW - s(10), streak, 7).unwrap();
        assert!(plan.skipped_branch);
        assert_eq!(plan.skipped, 8);
        assert_eq!(plan.delay_ns, AUTO_RESET_QUIET_NS);
        assert_eq!(plan.last_ns, NOW + AUTO_RESET_QUIET_NS);
        assert_eq!(plan.streak, 1, "the streak restarts after the skip");
    }
}

#[test]
fn a_pending_callout_suppresses_scheduling() {
    assert!(plan_auto_reset(NOW, NOW + 1, 0, 0).is_none());
    assert!(plan_auto_reset(NOW, NOW + AUTO_RESET_DELAY_NS, 1, 0).is_none());
    // Wrapping is the C++'s `UInt64` behaviour, not a panic.
    let plan = plan_auto_reset(u64::MAX - 10, 0, 0, 0).unwrap();
    assert_eq!(
        plan.last_ns,
        (u64::MAX - 10).wrapping_add(AUTO_RESET_DELAY_NS)
    );
}

#[test]
fn gate_table_and_order() {
    assert_eq!(
        auto_reset_gate(false, false, true),
        Err(AutoResetSkip::NoCallout)
    );
    // The callout check wins even when everything else is also wrong.
    assert_eq!(
        auto_reset_gate(false, true, false),
        Err(AutoResetSkip::NoCallout)
    );
    assert_eq!(
        auto_reset_gate(true, true, true),
        Err(AutoResetSkip::ResumeActive)
    );
    assert_eq!(
        auto_reset_gate(true, true, false),
        Err(AutoResetSkip::ResumeActive)
    );
    assert_eq!(
        auto_reset_gate(true, false, false),
        Err(AutoResetSkip::Disabled)
    );
    assert_eq!(auto_reset_gate(true, false, true), Ok(()));
}

#[test]
fn nvgsp_autoreset_accepts_only_the_exact_value_one() {
    assert!(Nvram::autoreset_from_byte(Some(b'1')));
    for byte in [None, Some(b'0'), Some(b'2'), Some(b'o'), Some(0)] {
        assert!(!Nvram::autoreset_from_byte(byte), "{byte:?}");
    }
    assert!(!Nvram::default().autoreset, "off by default");
}

#[test]
fn schedule_publishes_streak_then_delays_the_callout() {
    let mut rig = std_rig();
    rig.nvram.autoreset = true;
    rig.clock.now_ns = NOW;
    let plan = schedule_auto_reset(&mut rig.machine(), true, false).expect("scheduled");
    assert_eq!(plan.streak, 1);
    assert_events_eq(
        &rig.events(),
        &[
            Event::UptimeNs { ns: NOW },
            pu32("NVGspControl-autoreset-streak", 1),
            Event::EnterDelayed {
                call: CallId::AutoReset,
                delay_ns: AUTO_RESET_DELAY_NS,
            },
        ],
    );
    assert_eq!(rig.state.last_auto_reset_ns, NOW + AUTO_RESET_DELAY_NS);
}

#[test]
fn schedule_is_disabled_without_the_nvram_switch() {
    let mut rig = std_rig();
    rig.clock.now_ns = NOW;
    assert_eq!(
        schedule_auto_reset(&mut rig.machine(), true, false),
        Err(AutoResetSkip::Disabled)
    );
    assert!(
        rig.events().is_empty(),
        "the gate returns before reading the clock"
    );
}

#[test]
fn a_second_fault_while_pending_records_only_the_clock_read() {
    let mut rig = std_rig();
    rig.nvram.autoreset = true;
    rig.clock.now_ns = NOW;
    schedule_auto_reset(&mut rig.machine(), true, false).unwrap();
    rig.clear();
    assert_eq!(
        schedule_auto_reset(&mut rig.machine(), true, false),
        Err(AutoResetSkip::AlreadyScheduled)
    );
    assert_events_eq(&rig.events(), &[Event::UptimeNs { ns: NOW }]);
}

#[test]
fn the_skip_branch_publishes_the_skip_counter_first() {
    let mut rig = std_rig();
    rig.nvram.autoreset = true;
    rig.clock.now_ns = NOW;
    rig.state.last_auto_reset_ns = NOW - s(10);
    rig.state.auto_reset_streak = 3;
    rig.state.auto_resets_skipped = 2;
    let plan = schedule_auto_reset(&mut rig.machine(), true, false).unwrap();
    assert!(plan.skipped_branch);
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
    assert_eq!(rig.state.auto_resets_skipped, 3);
}

#[test]
fn resume_active_blocks_scheduling() {
    let mut rig = std_rig();
    rig.nvram.autoreset = true;
    assert_eq!(
        schedule_auto_reset(&mut rig.machine(), true, true),
        Err(AutoResetSkip::ResumeActive)
    );
    assert!(rig.events().is_empty());
}

#[test]
fn callout_counts_the_attempt_even_when_the_reset_is_busy() {
    let mut rig = std_rig();
    rig.state.reset_busy = true;
    assert_eq!(auto_reset_callout(&mut rig.machine()), IoReturn::Busy);
    assert_events_eq(
        &rig.events(),
        &[
            pu32("NVGspControl-autoreset-count", 1),
            pu32("NVGspControl-autoreset-last-result", IoReturn::Busy.raw()),
        ],
    );
    assert_eq!(rig.state.auto_resets, 1);
    assert!(rig.state.reset_busy, "the running reset is untouched");
}

#[test]
fn callout_runs_the_full_reset_and_counts_it() {
    let mut rig = std_rig();
    rig.nvram.autoreset = true;
    assert_eq!(auto_reset_callout(&mut rig.machine()), IoReturn::Success);
    assert_eq!(rig.state.gpu_resets, 1);
    assert!(rig.state.reset_busy);
    assert!(rig.state.reset_driven);
    let events = rig.events();
    assert!(events.contains(&pu32("NVGspControl-autoreset-count", 1)));
    assert!(events.contains(&pu32("NVGspControl-autoreset-last-result", 0)));
    // The counters are published after the reset returns.
    let reset_count = events
        .iter()
        .position(|e| *e == pu32("NVGspControl-gpu-reset-count", 1))
        .unwrap();
    let autoreset_count = events
        .iter()
        .position(|e| *e == pu32("NVGspControl-autoreset-count", 1))
        .unwrap();
    assert!(reset_count < autoreset_count);
}
