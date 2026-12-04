//! Fence wait timing against a virtual clock.

use nvgsp_fifo::{
    Engine, FenceRead, FenceRing, MockFenceRing, Ring, RingRole, RingScheduler, VirtualClock,
    WaitError,
};

const SEM: u64 = 0x1069_ff000;

fn gr_ring(seq: u32) -> Ring {
    let mut ring = Ring::new(RingRole::SharedGr, 0x60000, 0x10699_0000, SEM).unwrap();
    ring.seq = seq;
    ring
}

#[test]
fn fence_lands_during_poll_window_after_spin() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM, 0).with_clock(&clock).at(600, 3);
    let mut sched = RingScheduler::new(Some(gr_ring(3)), None);
    sched.intr_armed = true;

    let out = sched
        .wait_fence(Engine::Gr, 3, 1_000_000, &mut probe, &mut clock)
        .unwrap();
    assert!(out.reached);
    assert_eq!(out.completed, 3);
    assert_eq!(out.sleeps, 2, "sleeps at 300 and 500, lands at 700");
    assert_eq!(out.wakes, 0);
    assert_eq!(out.elapsed_us, 700);
    assert!(out.outstanding_cleared);
    assert_eq!(sched.gr_ring().unwrap().outstanding, 0);
}

#[test]
fn already_landed_fence_takes_only_the_head_spin() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM, 3);
    let mut sched = RingScheduler::new(Some(gr_ring(3)), None);
    sched.intr_armed = true;

    let out = sched
        .wait_fence(Engine::Gr, 3, 1_000_000, &mut probe, &mut clock)
        .unwrap();
    assert!(out.reached);
    assert_eq!(out.sleeps, 0);
    assert_eq!(out.elapsed_us, 0);
    assert_eq!(clock.sleep_calls(), 0);
}

#[test]
fn timeout_after_poll_window_sleeps_200us_slices() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM, 0);
    let mut sched = RingScheduler::new(Some(gr_ring(1)), None);
    sched.intr_armed = true;

    let out = sched
        .wait_fence(Engine::Gr, 1, 1_000, &mut probe, &mut clock)
        .unwrap();
    assert!(!out.reached);
    assert_eq!(out.sleeps, 4);
    assert_eq!(out.elapsed_us, 1_100, "last sleep overshoots the timeout");
    assert_eq!(clock.slept_us(), 800);
    assert_eq!(out.note, nvgsp_fifo::NoteKind::NotRequested);
}

#[test]
fn short_timeout_does_not_sleep() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM, 0);
    let mut sched = RingScheduler::new(Some(gr_ring(1)), None);
    sched.intr_armed = true;

    let out = sched
        .wait_fence(Engine::Gr, 1, 100, &mut probe, &mut clock)
        .unwrap();
    assert!(!out.reached);
    assert_eq!(out.sleeps, 0);
    assert_eq!(out.elapsed_us, 100);
    assert_eq!(clock.sleep_calls(), 0);
}

#[test]
fn ring_gone_mid_sleep_is_not_ready() {
    let mut clock = VirtualClock::new(0);
    // 51 head reads, 60 poll reads, then the first sleep-loop read is index 111.
    let mut probe = MockFenceRing::new(SEM, 0).unavailable_after(112);
    let mut sched = RingScheduler::new(Some(gr_ring(1)), None);
    sched.intr_armed = true;

    let err = sched
        .wait_fence(Engine::Gr, 1, 1_000, &mut probe, &mut clock)
        .unwrap_err();
    assert_eq!(err, WaitError::RingGone);
}

#[test]
fn spin_wait_notes_a_missed_twenty_ms_wait() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM, 0);
    let mut sched = RingScheduler::new(Some(gr_ring(1)), None);

    let out = sched
        .wait_fence(Engine::Gr, 1, 20_000, &mut probe, &mut clock)
        .unwrap();
    assert!(!out.reached);
    assert_eq!(out.note, nvgsp_fifo::NoteKind::Missed);
    assert!(sched.gr_stall.stalled);
    assert_eq!(sched.gr_stall.sem, 0);
    assert!(!out.capture_due, "20 ms is below the 100 ms capture floor");
}

#[test]
fn spin_wait_capture_floor_is_100ms() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM, 0);
    let mut sched = RingScheduler::new(Some(gr_ring(1)), None);

    let out = sched
        .wait_fence(Engine::Gr, 1, 100_000, &mut probe, &mut clock)
        .unwrap();
    assert!(!out.reached);
    assert!(out.capture_due);
    assert!(sched.take_capture_pending());
    assert!(!sched.take_capture_pending());
}

#[test]
fn read_failure_keeps_spinning_and_reports_zero_completed() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM, 0).error_after(0);
    let mut sched = RingScheduler::new(Some(gr_ring(1)), None);

    let out = sched
        .wait_fence(Engine::Gr, 1, 10, &mut probe, &mut clock)
        .unwrap();
    assert!(!out.reached);
    assert_eq!(out.completed, 0);
    assert!(!out.sem_read_ok);
}

#[test]
fn disarmed_non_stall_vector_falls_back_to_the_spin() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM, 3);
    let mut sched = RingScheduler::new(Some(gr_ring(3)), None);
    sched.intr_armed = true;
    sched.gr_ns_armed = false;

    let out = sched
        .wait_fence(Engine::Gr, 3, 1_000_000, &mut probe, &mut clock)
        .unwrap();
    assert!(out.reached);
    assert_eq!(out.sleeps, 0);
    assert_eq!(clock.sleep_calls(), 0);
    assert_eq!(clock.delay_calls(), 0);
}

#[test]
fn submit_naps_for_100ms_rounds_before_spinning() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM, 0).with_clock(&clock).at(250_000, 1);
    let poll =
        nvgsp_fifo::fence::poll_submit_fence(&mut probe, Engine::Gr, 1, 1_000, 4, &mut clock);
    assert!(poll.reached);
    assert_eq!(poll.naps, 3);
    assert_eq!(poll.spins, 0);
    assert_eq!(poll.elapsed_us, 300_000);
    assert_eq!(clock.slept_us(), 300_000);
}

#[test]
fn probe_reads_map_to_fence_read_variants() {
    let mut ring = MockFenceRing::new(SEM, 4);
    assert_eq!(ring.read_fence(Engine::Gr), FenceRead::Value(4));
}
