//! Adversarial completion interleavings, driven single-threaded.
//!
//! The GPU model is the mock fence/ring state a test moves by hand; the crate
//! never sees concurrency here, only the worst orderings the kernel can feed
//! it: reverse completion, duplicate completion, future sequence numbers,
//! stale serials after slot reuse, queue saturation and cancellation after a
//! submission already retired.

use nvgsp_fifo::mock::{MockStampFence, MockStampRing, RecordingStampSink};
use nvgsp_fifo::{
    Engine, MockFenceRing, PendingStamp, Ring, RingRole, RingScheduler, STAMP_QUEUE_CAPACITY,
    STAMP_SHARED_SLOT, StampFence, StampFenceState, StampQueue, StampQueueFull, VirtualClock,
};

const PB_VA: u64 = 0x1_0699_0000;
const SEM_VA: u64 = 0x1_069f_f000;
const BASE: u64 = 0x1_0400_0000 + 0x29F_0000;

fn gr_ring(seq: u32) -> Ring {
    let mut ring = Ring::new(RingRole::SharedGr, 0x60000, PB_VA, SEM_VA).unwrap();
    ring.seq = seq;
    ring
}

fn stamp(value: u32, seq: u32, slot: u16, serial: u32) -> PendingStamp {
    PendingStamp::new(value, seq, BASE + u64::from(value) * 4, slot, serial)
}

#[test]
fn completions_in_reverse_order_never_advance_the_queue() {
    let mut queue = StampQueue::new();
    queue.push(stamp(10, 10, 0, 1)).unwrap();
    queue.push(stamp(20, 20, 1, 1)).unwrap();
    queue.push(stamp(30, 30, 2, 1)).unwrap();

    let mut fence = MockStampFence::default()
        .with_ring(MockStampRing::live(0, 1, 0))
        .with_ring(MockStampRing::live(1, 1, 0))
        .with_ring(MockStampRing::live(2, 1, 0));
    let mut sink = RecordingStampSink::default();

    // Newest submission lands first: nothing may move.
    fence.set_sem(2, 30);
    assert_eq!(queue.advance(true, &mut sink, &mut fence).advanced, 0);
    // Middle next: still blocked behind the oldest.
    fence.set_sem(1, 20);
    assert_eq!(queue.advance(true, &mut sink, &mut fence).advanced, 0);
    assert!(sink.writes.is_empty());
    assert_eq!(queue.head(), 0);

    // Oldest lands: the whole prefix retires in submission order.
    fence.set_sem(0, 10);
    let report = queue.advance(true, &mut sink, &mut fence);
    assert_eq!(report.advanced, 3);
    assert_eq!(sink.writes, vec![(40, 10), (80, 20), (120, 30)]);
    assert_eq!(report.written, 30);
}

#[test]
fn duplicate_completion_and_repeat_advance_are_idempotent() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM_VA, 1);
    let mut ring = gr_ring(1);
    ring.outstanding = 2;
    let mut sched = RingScheduler::new(Some(ring), None);

    let first = sched
        .wait_fence(Engine::Gr, 1, 10_000, &mut probe, &mut clock)
        .unwrap();
    assert!(first.reached);
    assert!(first.outstanding_cleared);
    assert_eq!(sched.gr.as_ref().unwrap().outstanding, 0);

    // The same completion delivered again must not double-clear or panic.
    let second = sched
        .wait_fence(Engine::Gr, 1, 10_000, &mut probe, &mut clock)
        .unwrap();
    assert!(second.reached);
    assert_eq!(sched.gr.as_ref().unwrap().outstanding, 0);

    let mut queue = StampQueue::new();
    queue.push(stamp(7, 1, 0, 1)).unwrap();
    let mut fence = MockStampFence::default().with_ring(MockStampRing::live(0, 1, 1));
    let mut sink = RecordingStampSink::default();
    assert_eq!(queue.advance(true, &mut sink, &mut fence).advanced, 1);
    let again = queue.advance(true, &mut sink, &mut fence);
    assert!(!again.moved);
    assert_eq!(again.advanced, 0);
    assert_eq!(sink.writes, vec![(28, 7)]);
    assert_eq!(queue.written(), 7);
    assert_eq!(queue.head(), 1);
}

#[test]
fn future_sequence_on_a_later_channel_does_not_jump_the_blocked_head() {
    // The head submission is still running; a later channel's semaphore is
    // already far past its own queued sequence. The queue must stay put.
    let mut queue = StampQueue::new();
    // Stamp values rise in submission order; only the sequence numbers are
    // out of order relative to the completions below.
    queue.push(stamp(10, 60, 0, 1)).unwrap();
    queue.push(stamp(20, 20, 1, 1)).unwrap();
    queue.push(stamp(30, 30, 2, 1)).unwrap();

    let mut fence = MockStampFence::default()
        .with_ring(MockStampRing::live(0, 1, 50))
        .with_ring(MockStampRing::live(1, 1, 20))
        .with_ring(MockStampRing::live(2, 1, 1000));
    let mut sink = RecordingStampSink::default();

    let report = queue.advance(true, &mut sink, &mut fence);
    assert!(!report.moved);
    assert!(sink.writes.is_empty());
    assert_eq!(queue.head(), 0);

    fence.set_sem(0, 60);
    assert_eq!(queue.advance(true, &mut sink, &mut fence).advanced, 3);
    assert_eq!(sink.writes, vec![(40, 10), (80, 20), (120, 30)]);
}

#[test]
fn a_future_semaphore_does_not_clear_outstanding() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM_VA, 6);
    let mut ring = gr_ring(5);
    ring.outstanding = 7;
    let mut sched = RingScheduler::new(Some(ring), None);

    let out = sched
        .wait_fence(Engine::Gr, 5, 10_000, &mut probe, &mut clock)
        .unwrap();
    assert!(out.reached, "signed compare: sem 6 is at or past seq 5");
    assert_eq!(out.completed, 6);
    assert!(
        !out.outstanding_cleared,
        "the source clears only when v == *ring.seq"
    );
    assert_eq!(sched.gr.as_ref().unwrap().outstanding, 7);

    // Once the ring's own counter catches up, the same value clears it.
    sched.gr.as_mut().unwrap().seq = 6;
    let out = sched
        .wait_fence(Engine::Gr, 6, 10_000, &mut probe, &mut clock)
        .unwrap();
    assert!(out.reached);
    assert!(out.outstanding_cleared);
    assert_eq!(sched.gr.as_ref().unwrap().outstanding, 0);
}

#[test]
fn full_queue_drains_exactly_the_landed_prefix_then_accepts() {
    let mut queue = StampQueue::new();
    for i in 1..=STAMP_QUEUE_CAPACITY {
        queue.push(stamp(i, i, STAMP_SHARED_SLOT, 0)).unwrap();
    }
    let mut fence = MockStampFence::default().with_shared(0);
    let mut sink = RecordingStampSink::default();

    assert_eq!(
        queue.pre_submit(true, &mut sink, &mut fence),
        Err(StampQueueFull)
    );
    assert!(sink.writes.is_empty());
    assert_eq!(queue.len(), STAMP_QUEUE_CAPACITY);

    // Half the queue landed: exactly that prefix retires.
    fence.shared = Some(2048);
    let report = queue.pre_submit(true, &mut sink, &mut fence).unwrap();
    assert_eq!(report.advanced, 2048);
    assert_eq!(queue.len(), 2048);
    assert_eq!(sink.writes.len(), 2048);
    assert_eq!(sink.writes[0], (4, 1));
    assert_eq!(sink.writes[2047], (8192, 2048));

    // Room for one more submission, which then retires in order.
    queue.push(stamp(4097, 4097, STAMP_SHARED_SLOT, 0)).unwrap();
    fence.shared = Some(4097);
    let report = queue.advance(true, &mut sink, &mut fence);
    assert_eq!(report.advanced, 2049);
    assert!(queue.is_empty());
    assert_eq!(report.written, 4097);
    assert_eq!(sink.writes.len(), 4097);
    assert!(
        sink.writes.windows(2).all(|pair| pair[0].1 < pair[1].1),
        "stamp values must be written in queue order"
    );
}

#[test]
fn full_queue_without_a_handed_out_ring_stays_rejected() {
    let mut queue = StampQueue::new();
    for i in 0..STAMP_QUEUE_CAPACITY {
        queue.push(stamp(i, i + 1, STAMP_SHARED_SLOT, 0)).unwrap();
    }
    // grRing() is false: nothing can advance, so no submission may slip in
    // (and it must not fall back to a GPU stamp).
    let mut fence = MockStampFence::default();
    let mut sink = RecordingStampSink::default();
    assert_eq!(
        queue.pre_submit(true, &mut sink, &mut fence),
        Err(StampQueueFull)
    );
    assert_eq!(
        queue.pre_submit(false, &mut sink, &mut fence),
        Err(StampQueueFull)
    );
    assert!(sink.writes.is_empty());
    assert_eq!(queue.len(), STAMP_QUEUE_CAPACITY);
    assert_eq!(queue.head(), 0);
}

#[test]
fn stale_serial_completes_while_the_reused_slot_waits_for_its_own_seq() {
    let mut queue = StampQueue::new();
    let old = stamp(7, 5, 2, 1);
    queue.push(old).unwrap();

    // The slot now belongs to serial 2 and its fence is at zero.
    let mut fence = MockStampFence::default().with_ring(MockStampRing::live(2, 2, 0));
    assert_eq!(fence.state_for(&old), StampFenceState::Complete);
    let mut sink = RecordingStampSink::default();
    assert_eq!(queue.advance(true, &mut sink, &mut fence).advanced, 1);
    assert_eq!(sink.writes, vec![(28, 7)]);

    // A stamp from the new serial must still wait for its own sequence.
    let new = stamp(9, 9, 2, 2);
    assert_eq!(fence.state_for(&new), StampFenceState::Sem(0));
    queue.push(new).unwrap();
    assert_eq!(queue.advance(true, &mut sink, &mut fence).advanced, 0);
    fence.set_sem(2, 9);
    assert_eq!(queue.advance(true, &mut sink, &mut fence).advanced, 1);
    assert_eq!(sink.writes, vec![(28, 7), (36, 9)]);
}

#[test]
fn cancel_after_retire_does_not_rewrite_or_lose_a_stamp() {
    let mut queue = StampQueue::new();
    queue.push(stamp(9, 9, 0, 1)).unwrap();
    let mut fence = MockStampFence::default().with_ring(MockStampRing::live(0, 1, 9));
    let mut sink = RecordingStampSink::default();
    assert_eq!(queue.advance(true, &mut sink, &mut fence).advanced, 1);
    assert_eq!(sink.writes, vec![(36, 9)]);

    // The channel is cancelled after its work retired: no second write.
    let mut cancelled = MockStampFence::default().with_ring(MockStampRing::gone(0, 1));
    let again = queue.advance(true, &mut sink, &mut cancelled);
    assert!(!again.moved);
    assert_eq!(sink.writes, vec![(36, 9)]);
    assert_eq!(queue.head(), 1);

    // A stamp queued for the now-cancelled channel still retires exactly
    // once: a freed slot can no longer hold the queue up.
    queue.push(stamp(10, 10, 0, 1)).unwrap();
    assert_eq!(queue.advance(true, &mut sink, &mut cancelled).advanced, 1);
    assert_eq!(sink.writes, vec![(36, 9), (40, 10)]);
    assert_eq!(queue.written(), 10);
    assert!(queue.is_empty());
}

#[test]
fn a_rewound_completion_never_rewinds_the_written_stamp() {
    let mut queue = StampQueue::new();
    queue.push(stamp(5, 5, STAMP_SHARED_SLOT, 0)).unwrap();
    let mut fence = MockStampFence::default().with_shared(5);
    let mut sink = RecordingStampSink::default();
    assert_eq!(queue.advance(true, &mut sink, &mut fence).advanced, 1);
    assert_eq!(queue.written(), 5);

    // A stale read restores an older semaphore value, then a submission with
    // an even older stamp value is queued. Neither may move stampWritten_
    // backwards.
    queue.push(stamp(3, 5, STAMP_SHARED_SLOT, 0)).unwrap();
    fence.shared = Some(4);
    assert_eq!(queue.advance(true, &mut sink, &mut fence).advanced, 0);
    fence.shared = Some(5);
    let report = queue.advance(true, &mut sink, &mut fence);
    assert_eq!(report.advanced, 1);
    assert_eq!(report.written, 5);
    assert_eq!(sink.writes, vec![(20, 5), (12, 5)]);
}

#[test]
fn out_of_order_host_completions_keep_outstanding_until_the_ring_seq() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM_VA, 0);
    let mut sched = RingScheduler::new(Some(gr_ring(0)), None);
    for _ in 0..3 {
        sched
            .submit_host(Engine::Gr, 1, true, &mut clock, &mut probe)
            .unwrap();
    }
    assert_eq!(sched.gr.as_ref().unwrap().seq, 3);
    assert_eq!(sched.gr.as_ref().unwrap().outstanding, 3);
    assert_eq!(sched.gr.as_ref().unwrap().gpfifo.put(), 3);

    // Submission 1 finished, 3 did not: the counter must stay.
    probe.mmio.set(SEM_VA, 2);
    let out = sched
        .wait_fence(Engine::Gr, 1, 10_000, &mut probe, &mut clock)
        .unwrap();
    assert!(out.reached);
    assert_eq!(out.completed, 2);
    assert!(!out.outstanding_cleared);
    assert_eq!(sched.gr.as_ref().unwrap().outstanding, 3);

    probe.mmio.set(SEM_VA, 3);
    let out = sched
        .wait_fence(Engine::Gr, 3, 10_000, &mut probe, &mut clock)
        .unwrap();
    assert!(out.reached);
    assert!(out.outstanding_cleared);
    assert_eq!(sched.gr.as_ref().unwrap().outstanding, 0);
}

#[test]
fn a_semaphore_ahead_of_the_ring_is_not_credited_to_future_submissions() {
    let mut clock = VirtualClock::new(0);
    let mut probe = MockFenceRing::new(SEM_VA, 5);
    let mut sched = RingScheduler::new(Some(gr_ring(0)), None);

    let out = sched
        .submit_host(Engine::Gr, 1, true, &mut clock, &mut probe)
        .unwrap();
    assert_eq!(out.seq, 1);
    assert!(out.pending);
    assert_eq!(
        sched.gr.as_ref().unwrap().outstanding,
        1,
        "the async submission still owes a completion"
    );

    let waited = sched
        .wait_fence(Engine::Gr, 1, 10_000, &mut probe, &mut clock)
        .unwrap();
    assert!(waited.reached);
    assert_eq!(waited.completed, 5);
    assert!(!waited.outstanding_cleared);
    assert_eq!(sched.gr.as_ref().unwrap().outstanding, 1);
}
