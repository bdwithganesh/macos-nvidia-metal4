//! Stall cap, 5 s hang window, recovery outputs and stall capture.

use nvgsp_fifo::fence::{CAPTURE_WHERE_GR_TARGET, CaptureInput};
use nvgsp_fifo::{
    Engine, MockFenceRing, NoteKind, Ring, RingRole, RingScheduler, RingStall, SubmitError,
    VirtualClock,
};

const GR_SEM: u64 = 0x1069_ff000;
const CE_SEM: u64 = 0x108f_f0000;

fn gr_ring() -> Ring {
    Ring::new(RingRole::SharedGr, 0x60000, 0x10699_0000, GR_SEM).unwrap()
}

fn ce_ring() -> Ring {
    Ring::new(RingRole::SharedCe, 0x1E0000, 0x108e_10000, CE_SEM).unwrap()
}

#[test]
fn stall_cap_only_applies_to_stalled_or_hung_rings() {
    let mut st = RingStall::default();
    assert_eq!(st.stall_cap(1_000_000, || Some(5)), 1_000_000);
    st.note(false, Some(5), 1_000);
    assert!(st.stalled);
    assert_eq!(st.sem, 5);
    assert_eq!(st.since_us, 1_000);

    // The semaphore is pinned: cap at 20 ms.
    assert_eq!(st.stall_cap(1_000_000, || Some(5)), 20_000);
    // It moved: the full wait is allowed again.
    assert_eq!(st.stall_cap(1_000_000, || Some(6)), 1_000_000);
    // A read failure is not evidence of progress.
    assert_eq!(st.stall_cap(1_000_000, || None), 1_000_000);
    // Waits at or below 20 ms are never shortened further.
    assert_eq!(st.stall_cap(20_000, || Some(5)), 20_000);
    // Hung short-circuits before the read.
    st.hung = true;
    assert_eq!(st.stall_cap(1_000_000, || Some(6)), 20_000);
}

#[test]
fn five_seconds_without_movement_hangs_the_ring() {
    let mut st = RingStall::default();
    assert_eq!(st.note(false, Some(5), 1_000_000), None);
    assert_eq!(st.note(false, Some(5), 5_999_999), None);
    let tr = st.note(false, Some(5), 6_000_000).unwrap();
    assert!(st.hung);
    assert_eq!(tr.sem, 5);
    assert_eq!(tr.stalled_since_us, 1_000_000);
    // A second call does not emit a second transition.
    assert_eq!(st.note(false, Some(5), 12_000_000), None);
}

#[test]
fn semaphore_movement_restarts_the_hang_window() {
    let mut st = RingStall::default();
    st.note(false, Some(5), 1_000_000);
    // Progress at 4 s moves the stall anchor.
    assert_eq!(st.note(false, Some(6), 5_000_000), None);
    assert_eq!(st.sem, 6);
    assert_eq!(st.since_us, 5_000_000);
    assert_eq!(st.note(false, Some(6), 9_999_999), None);
    assert!(st.note(false, Some(6), 10_000_000).is_some());
}

#[test]
fn successful_wait_clears_the_stall_only_when_the_semaphore_moved() {
    let mut st = RingStall::default();
    st.note(false, Some(5), 1_000_000);
    // Reached at the same value: still stalled (the ring is at the same spot).
    st.note(true, Some(5), 2_000_000);
    assert!(st.stalled);
    // Reached at a new value: healthy.
    st.note(true, Some(6), 2_000_000);
    assert!(!st.stalled);
    assert!(!st.hung);
}

#[test]
fn gr_hang_drops_the_channel_and_leaves_ce_alive() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(GR_SEM, 5);
    let mut sched = RingScheduler::new(Some(gr_ring()), Some(ce_ring()));

    let first = sched.note_wait(Engine::Gr, false, &mut probe, &mut clock);
    assert_eq!(first.applied, NoteKind::Missed);
    assert!(first.recovery.is_none());
    assert!(sched.gr_stall.stalled);

    clock.advance(5_000_000);
    let hung = sched.note_wait(Engine::Gr, false, &mut probe, &mut clock);
    let recovery = hung.recovery.unwrap();
    assert_eq!(hung.applied, NoteKind::Missed);
    assert!(recovery.gr_channel_dropped);
    assert!(!recovery.gr_ring_handed_out);
    assert!(recovery.ce_ring_handed_out);
    assert_eq!(recovery.sem, 5);
    assert!(!sched.gr_ring_available());
    assert!(sched.ce_ring_available());
    assert_eq!(sched.take_recoveries(), vec![recovery]);
    assert!(sched.take_recoveries().is_empty());
}

#[test]
fn ce_hang_stops_handout_and_the_submit_gate() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(CE_SEM, 0);
    let mut sched = RingScheduler::new(None, Some(ce_ring()));

    assert!(sched.submit_gate().is_ok());
    sched.note_wait(Engine::Ce, false, &mut probe, &mut clock);
    clock.advance(5_000_000);
    let hung = sched.note_wait(Engine::Ce, false, &mut probe, &mut clock);
    assert!(!hung.recovery.unwrap().ce_ring_handed_out);
    assert!(!sched.ce_ring_available());
    assert_eq!(sched.submit_gate(), Err(SubmitError::NotReady));
    assert!(!sched.gr_ring_available(), "no GR ring configured");
}

#[test]
fn reset_brings_the_ce_ring_back() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(CE_SEM, 0);
    let mut sched = RingScheduler::new(None, Some(ce_ring()));
    sched.note_wait(Engine::Ce, false, &mut probe, &mut clock);
    clock.advance(5_000_000);
    sched.note_wait(Engine::Ce, false, &mut probe, &mut clock);
    assert!(!sched.ce_ring_available());

    sched.apply_reset(false, true);
    assert!(!sched.ce_stall.hung);
    assert!(sched.ce_ring_available());
    assert!(sched.submit_gate().is_ok());
}

#[test]
fn reset_or_sleep_gate_rejects_without_a_hang() {
    let mut sched = RingScheduler::new(Some(gr_ring()), Some(ce_ring()));
    sched.reset_busy = true;
    assert_eq!(sched.submit_gate(), Err(SubmitError::NotReady));
    sched.reset_busy = false;
    sched.sleeping = true;
    assert_eq!(sched.submit_gate(), Err(SubmitError::NotReady));
    sched.sleeping = false;
    assert!(sched.submit_gate().is_ok());
}

#[test]
fn sync_ring_seq_continues_from_the_restored_semaphores() {
    let mut gr = gr_ring();
    gr.seq = 500;
    let mut ce = ce_ring();
    ce.seq = 900;
    let mut probe = MockFenceRing::new(GR_SEM, 7);
    let mut sched = RingScheduler::new(Some(gr), Some(ce));

    let report = sched.sync_ring_seq(true, false, &mut probe);
    assert_eq!(report.gr, Some((500, 7)));
    assert_eq!(report.ce, None);
    assert_eq!(sched.gr.as_ref().unwrap().seq, 7);
    assert_eq!(sched.ce.as_ref().unwrap().seq, 900);
}

#[test]
fn sync_ring_seq_skips_a_failed_read() {
    let mut gr = gr_ring();
    gr.seq = 500;
    let mut probe = MockFenceRing::new(GR_SEM, 7).error_after(0);
    let mut sched = RingScheduler::new(Some(gr), None);
    let report = sched.sync_ring_seq(true, false, &mut probe);
    assert_eq!(report.gr, None);
    assert_eq!(sched.gr.as_ref().unwrap().seq, 500);
}

#[test]
fn stall_capture_is_rate_limited_to_five_seconds() {
    let mut sched = RingScheduler::new(Some(gr_ring()), None);
    sched.gr.as_mut().unwrap().seq = 12;
    sched.gr.as_mut().unwrap().outstanding = 4;
    let mut probe = MockFenceRing::new(GR_SEM, 7);

    let mut input = CaptureInput {
        where_code: CAPTURE_WHERE_GR_TARGET,
        want: 9,
        gr_diag: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        arena: 0xdead,
        last_gr_owner: 0xbeef,
        arena_switches: 11,
        mmu_fault_events: 2,
    };
    let first = sched
        .capture_stall(1_000_000, Engine::Gr, input.clone(), &mut probe)
        .unwrap();
    assert_eq!(first.where_code, CAPTURE_WHERE_GR_TARGET);
    assert_eq!(first.since_boot_ms, 1_000);
    assert_eq!(first.want, 9);
    assert_eq!(first.sem, 7);
    assert_eq!(first.seq, 12);
    assert_eq!(first.get, 0);
    assert_eq!(first.put, 0);
    assert_eq!(first.gr_diag.len(), 10);
    assert_eq!(first.async_outstanding, 4);
    assert_eq!(sched.captures(), 1);

    assert!(
        sched
            .capture_stall(5_999_999, Engine::Gr, input.clone(), &mut probe)
            .is_none()
    );
    let second = sched
        .capture_stall(6_000_000, Engine::Gr, input.clone(), &mut probe)
        .unwrap();
    assert_eq!(second.since_boot_ms, 6_000);
    assert_eq!(sched.captures(), 2);

    // The first capture of a new wait is never rate-limited by a zero stamp.
    let mut fresh = RingScheduler::new(Some(gr_ring()), None);
    input.want = 3;
    assert!(
        fresh
            .capture_stall(0, Engine::Gr, input, &mut probe)
            .is_some()
    );
    assert_eq!(fresh.captures(), 1);
}

#[test]
fn stall_capture_includes_entries_before_get() {
    use nvgsp_fifo::GpEntry;
    let mut ring = gr_ring();
    ring.gpfifo.push(GpEntry::new(0x100, 1, 0));
    ring.gpfifo.push(GpEntry::new(0x200, 2, 0));
    ring.gpfifo.set_get(2);
    let mut sched = RingScheduler::new(Some(ring), None);
    let mut probe = MockFenceRing::new(GR_SEM, 0);
    let snap = sched
        .capture_stall(
            0,
            Engine::Gr,
            CaptureInput {
                where_code: 1,
                want: 1,
                ..CaptureInput::default()
            },
            &mut probe,
        )
        .unwrap();
    assert_eq!(snap.put, 2);
    assert_eq!(snap.entries_before_get, [0x200, 0x0800, 0x100, 0x0400]);
}
