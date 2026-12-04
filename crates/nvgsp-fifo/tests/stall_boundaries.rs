//! Stall detector boundaries: the exact 5 s hang window, progress re-anchoring,
//! the 20 ms cap, GR/CE recovery outputs and the 5 s capture rate limit.

use nvgsp_fifo::fence::{CAPTURE_WHERE_GR_TARGET, CaptureInput, HUNG_AFTER_US, STALL_CAP_US};
use nvgsp_fifo::{
    Engine, GpEntry, MockFenceRing, NoteKind, Ring, RingRole, RingScheduler, RingStall,
    SubmitError, VirtualClock,
};

const GR_SEM: u64 = 0x1_069f_f000;
const CE_SEM: u64 = 0x108f_f0000;

fn gr_ring() -> Ring {
    Ring::new(RingRole::SharedGr, 0x60000, 0x1_0699_0000, GR_SEM).unwrap()
}

fn ce_ring() -> Ring {
    Ring::new(RingRole::SharedCe, 0x1E0000, 0x108e_10000, CE_SEM).unwrap()
}

fn capture_input(where_code: u32) -> CaptureInput {
    CaptureInput {
        where_code,
        want: 1,
        gr_diag: vec![0; 10],
        arena: 0,
        last_gr_owner: 0,
        arena_switches: 0,
        mmu_fault_events: 0,
    }
}

#[test]
fn five_second_hang_boundary_is_exact() {
    const SINCE: u64 = 1_000_000;

    for now in [SINCE, SINCE + 1, SINCE + HUNG_AFTER_US - 1] {
        let mut stall = RingStall::default();
        assert_eq!(stall.note(false, Some(5), SINCE), None);
        assert_eq!(stall.note(false, Some(5), now), None, "now {now}");
        assert!(!stall.hung);
    }

    let mut stall = RingStall::default();
    assert_eq!(stall.note(false, Some(5), SINCE), None);
    let transition = stall
        .note(false, Some(5), SINCE + HUNG_AFTER_US)
        .expect("exactly 5 s without movement hangs the ring");
    assert!(stall.hung);
    assert_eq!(transition.sem, 5);
    assert_eq!(transition.stalled_since_us, SINCE);
    assert_eq!(
        stall.note(false, Some(5), SINCE + HUNG_AFTER_US * 10),
        None,
        "the hung transition is reported exactly once"
    );
}

#[test]
fn scheduler_hang_boundary_matches_for_gr_and_ce() {
    for engine in [Engine::Gr, Engine::Ce] {
        let mut clock = VirtualClock::new(0);
        let mut probe = MockFenceRing::new(if engine == Engine::Gr { GR_SEM } else { CE_SEM }, 0);
        let mut sched = RingScheduler::new(Some(gr_ring()), Some(ce_ring()));

        assert!(
            sched
                .note_wait(engine, false, &mut probe, &mut clock)
                .recovery
                .is_none()
        );
        clock.advance(HUNG_AFTER_US - 1);
        assert!(
            sched
                .note_wait(engine, false, &mut probe, &mut clock)
                .recovery
                .is_none(),
            "{engine:?}: one microsecond early must not hang"
        );
        clock.advance(1);
        let at_boundary = sched.note_wait(engine, false, &mut probe, &mut clock);
        assert!(
            at_boundary.recovery.is_some(),
            "{engine:?}: exactly 5 s must hang"
        );
    }
}

#[test]
fn progress_reanchors_the_hang_timer() {
    let mut stall = RingStall::default();
    assert_eq!(stall.note(false, Some(0), 0), None);
    assert_eq!(stall.note(false, Some(0), 4_900_000), None);

    // The semaphore moved just before the deadline: the anchor moves with it.
    assert_eq!(stall.note(false, Some(1), 5_000_000), None);
    assert_eq!(stall.sem, 1);
    assert_eq!(stall.since_us, 5_000_000);
    assert!(!stall.hung);

    assert_eq!(stall.note(false, Some(1), 9_999_999), None);
    let transition = stall.note(false, Some(1), 10_000_000).unwrap();
    assert_eq!(transition.stalled_since_us, 5_000_000);
    assert_eq!(transition.sem, 1);
}

#[test]
fn reached_wait_clears_the_stall_only_when_the_semaphore_moved() {
    let mut stall = RingStall::default();
    stall.note(false, Some(5), 1_000);
    stall.note(true, Some(5), 2_000);
    assert!(
        stall.stalled,
        "the same value means the ring did not progress"
    );

    stall.note(true, Some(6), 3_000);
    assert!(!stall.stalled);

    // A fresh failure anchors a fresh window.
    stall.note(false, Some(6), 4_000);
    assert!(stall.stalled);
    assert_eq!(stall.since_us, 4_000);
}

#[test]
fn hung_is_sticky_until_a_reset() {
    let mut stall = RingStall::default();
    stall.note(false, Some(5), 1_000);
    assert!(stall.note(false, Some(5), 1_000 + HUNG_AFTER_US).is_some());

    stall.note(true, Some(6), 9_000_000);
    assert!(stall.hung, "progress does not clear a hung ring");
    assert!(!stall.stalled);

    let mut sched = RingScheduler::new(Some(gr_ring()), Some(ce_ring()));
    sched.gr_stall = stall;
    sched.apply_reset(true, true);
    assert!(!sched.gr_stall.hung);
    assert!(sched.gr_ring_available());
}

#[test]
fn stall_cap_boundary_matrix_never_increases_a_timeout() {
    let mut stall = RingStall::default();

    // Not stalled: identity, and the semaphore is never read.
    for timeout in [
        0u32,
        1,
        STALL_CAP_US - 1,
        STALL_CAP_US,
        STALL_CAP_US + 1,
        u32::MAX,
    ] {
        let mut reads = 0u32;
        assert_eq!(
            stall.stall_cap(timeout, || {
                reads += 1;
                Some(5)
            }),
            timeout
        );
        assert_eq!(reads, 0);
    }

    stall.note(false, Some(5), 0);
    // Waits at or below 20 ms are never changed, and never read the sem.
    for timeout in [0u32, 1, STALL_CAP_US - 1, STALL_CAP_US] {
        assert_eq!(stall.stall_cap(timeout, || Some(5)), timeout);
    }

    for timeout in [STALL_CAP_US + 1, 100_000, 4_000_000, u32::MAX] {
        let mut reads = 0u32;
        assert_eq!(
            stall.stall_cap(timeout, || {
                reads += 1;
                Some(5)
            }),
            STALL_CAP_US
        );
        assert_eq!(reads, 1);
        assert_eq!(
            stall.stall_cap(timeout, || Some(6)),
            timeout,
            "a moved semaphore restores the full budget"
        );
        assert_eq!(
            stall.stall_cap(timeout, || None),
            timeout,
            "a failed read is not evidence of progress"
        );
    }

    stall.hung = true;
    let mut reads = 0u32;
    assert_eq!(
        stall.stall_cap(1_000_000, || {
            reads += 1;
            Some(7)
        }),
        STALL_CAP_US
    );
    assert_eq!(reads, 0, "hung short-circuits before the semaphore read");
}

#[test]
fn a_hung_ring_caps_the_wait_at_twenty_ms() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 0);
    let mut ring = gr_ring();
    ring.seq = 1;
    let mut sched = RingScheduler::new(Some(ring), None);
    sched.gr_stall = RingStall {
        stalled: true,
        hung: true,
        sem: 0,
        since_us: 0,
    };

    let out = sched
        .wait_fence(Engine::Gr, 1, 1_000_000, &mut probe, &mut clock)
        .unwrap();
    assert!(!out.reached);
    assert_eq!(out.used_us, STALL_CAP_US);
    assert_eq!(
        out.elapsed_us, 19_936,
        "20001 reads, 1 us each after the first 65"
    );
    assert_eq!(out.note, NoteKind::Missed);
    assert!(
        out.transition.is_none(),
        "the ring is already hung: no second transition"
    );
    assert!(!out.capture_due, "the effective timeout is only 20 ms");
}

#[test]
fn recovery_outputs_differ_for_gr_and_ce() {
    let mut clock = VirtualClock::new(0);
    let mut gr_probe = MockFenceRing::new(GR_SEM, 0);
    let mut ce_probe = MockFenceRing::new(CE_SEM, 0);
    let mut sched = RingScheduler::new(Some(gr_ring()), Some(ce_ring()));

    sched.note_wait(Engine::Gr, false, &mut gr_probe, &mut clock);
    clock.advance(HUNG_AFTER_US);
    let gr = sched
        .note_wait(Engine::Gr, false, &mut gr_probe, &mut clock)
        .recovery
        .unwrap();
    assert_eq!(gr.engine, Engine::Gr);
    assert!(gr.gr_channel_dropped);
    assert!(!gr.gr_ring_handed_out);
    assert!(gr.ce_ring_handed_out, "the CE ring is untouched");
    assert_eq!(gr.sem, 0);
    assert!(!sched.gr_persistent);
    assert!(sched.ce_persistent);
    assert_eq!(sched.submit_gate(), Err(SubmitError::NotReady));

    // CE hang: persistence stays, handout stops, GR is already gone.
    sched.note_wait(Engine::Ce, false, &mut ce_probe, &mut clock);
    clock.advance(HUNG_AFTER_US);
    let ce = sched
        .note_wait(Engine::Ce, false, &mut ce_probe, &mut clock)
        .recovery
        .unwrap();
    assert_eq!(ce.engine, Engine::Ce);
    assert!(!ce.gr_channel_dropped);
    assert!(!ce.gr_ring_handed_out);
    assert!(!ce.ce_ring_handed_out);
    assert!(
        sched.ce_persistent,
        "ringHungLocked leaves CE persistence alone"
    );

    assert_eq!(sched.take_recoveries(), vec![gr, ce]);
    assert!(sched.take_recoveries().is_empty());
}

#[test]
fn reset_restores_both_rings_after_hangs() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 0);
    let mut sched = RingScheduler::new(Some(gr_ring()), Some(ce_ring()));
    sched.note_wait(Engine::Gr, false, &mut probe, &mut clock);
    clock.advance(HUNG_AFTER_US);
    assert!(
        sched
            .note_wait(Engine::Gr, false, &mut probe, &mut clock)
            .recovery
            .is_some()
    );
    assert!(!sched.gr_ring_available());

    sched.apply_reset(true, true);
    assert!(!sched.gr_stall.hung);
    assert!(!sched.ce_stall.hung);
    assert!(sched.gr_ring_available());
    assert!(sched.ce_ring_available());
    assert!(sched.submit_gate().is_ok());
}

#[test]
fn capture_rate_limit_is_exact_at_five_seconds() {
    let mut sched = RingScheduler::new(Some(gr_ring()), None);
    let mut probe = MockFenceRing::new(GR_SEM, 0);
    let input = capture_input(CAPTURE_WHERE_GR_TARGET);

    assert!(
        sched
            .capture_stall(1_000_000, Engine::Gr, input.clone(), &mut probe)
            .is_some()
    );
    for now in [1_000_001u64, 2_000_000, 5_000_000, 5_999_999] {
        assert!(
            sched
                .capture_stall(now, Engine::Gr, input.clone(), &mut probe)
                .is_none(),
            "now {now} is inside the 5 s window"
        );
    }
    assert!(
        sched
            .capture_stall(6_000_000, Engine::Gr, input.clone(), &mut probe)
            .is_some()
    );
    assert!(
        sched
            .capture_stall(6_000_001, Engine::Gr, input.clone(), &mut probe)
            .is_none()
    );
    assert!(
        sched
            .capture_stall(11_000_000, Engine::Gr, input, &mut probe)
            .is_some()
    );
    assert_eq!(sched.captures(), 3);
}

#[test]
fn capture_rate_limit_is_shared_between_gr_and_ce() {
    let mut sched = RingScheduler::new(Some(gr_ring()), Some(ce_ring()));
    let mut gr_probe = MockFenceRing::new(GR_SEM, 0);
    let mut ce_probe = MockFenceRing::new(CE_SEM, 0);
    let input = capture_input(CAPTURE_WHERE_GR_TARGET);

    assert!(
        sched
            .capture_stall(1_000_000, Engine::Gr, input.clone(), &mut gr_probe)
            .is_some()
    );
    assert!(
        sched
            .capture_stall(2_000_000, Engine::Ce, input.clone(), &mut ce_probe)
            .is_none(),
        "captureStallLocked has one limiter for every ring"
    );
    assert!(
        sched
            .capture_stall(6_000_000, Engine::Ce, input, &mut ce_probe)
            .is_some()
    );
}

#[test]
fn capture_snapshot_records_the_ring_position_exactly() {
    let mut ring = gr_ring();
    ring.seq = 12;
    ring.outstanding = 4;
    ring.pb_off = 768;
    ring.gpfifo.push(GpEntry::new(0x100, 1, 0));
    ring.gpfifo.push(GpEntry::new(0x200, 2, 0));
    ring.gpfifo.set_get(2);

    let mut sched = RingScheduler::new(Some(ring), None);
    let mut probe = MockFenceRing::new(GR_SEM, 7);
    let snapshot = sched
        .capture_stall(
            6_250_000,
            Engine::Gr,
            capture_input(CAPTURE_WHERE_GR_TARGET),
            &mut probe,
        )
        .unwrap();

    assert_eq!(snapshot.where_code, CAPTURE_WHERE_GR_TARGET);
    assert_eq!(snapshot.since_boot_ms, 6_250);
    assert_eq!(snapshot.want, 1);
    assert_eq!(snapshot.sem, 7);
    assert_eq!(snapshot.seq, 12);
    assert_eq!(snapshot.get, 2);
    assert_eq!(snapshot.put, 2);
    assert_eq!(snapshot.entries_before_get, [0x200, 0x0800, 0x100, 0x0400]);
    assert_eq!(snapshot.async_outstanding, 4);
    assert_eq!(snapshot.gr_diag.len(), 10);
}

#[test]
fn hang_window_uses_wrapping_time_arithmetic() {
    let since = u64::MAX - 1_000_000;
    let mut stall = RingStall::default();
    stall.note(false, Some(3), since);

    let wrapped = since.wrapping_add(HUNG_AFTER_US);
    assert!(wrapped < since, "the deadline wraps past u64::MAX");
    assert_eq!(stall.note(false, Some(3), wrapped.wrapping_sub(1)), None);
    assert!(stall.note(false, Some(3), wrapped).is_some());
}

/// Regression: a first capture at t = 0 must still rate-limit the next one.
///
/// The limiter used `last_us != 0` as its "nothing captured yet" sentinel
/// (mirroring the source's `lastStallAbs_ && ns < 5 s`), so a clock whose first
/// capture happened at t = 0 could not distinguish "never captured" from
/// "captured at 0" and accepted the second capture immediately. Fixed with an
/// explicit `captured` flag; this test keeps it from coming back.
#[test]
fn capture_rate_limit_is_lost_when_the_first_capture_is_at_zero() {
    let mut sched = RingScheduler::new(Some(gr_ring()), None);
    let mut probe = MockFenceRing::new(GR_SEM, 0);
    let input = capture_input(CAPTURE_WHERE_GR_TARGET);

    assert!(
        sched
            .capture_stall(0, Engine::Gr, input.clone(), &mut probe)
            .is_some()
    );
    let second = sched.capture_stall(1, Engine::Gr, input, &mut probe);
    assert!(
        second.is_none(),
        "a second capture 1 us later must be rate-limited"
    );
}
