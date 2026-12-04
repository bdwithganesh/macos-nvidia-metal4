//! CPU-ordered stamps under out-of-order fence completion.

use nvgsp_fifo::mock::{MockStampFence, MockStampRing, RecordingStampSink};
use nvgsp_fifo::{
    PendingStamp, STAMP_QUEUE_CAPACITY, STAMP_SHARED_SLOT, StampFence, StampFenceState, StampMode,
    StampQueue, fence_reached,
};

const BASE: u64 = 0x1_0400_0000 + 0x29F_0000;

fn stamp(value: u32, seq: u32, slot: u16, serial: u32) -> PendingStamp {
    PendingStamp::new(value, seq, BASE + u64::from(value) * 4, slot, serial)
}

#[test]
fn out_of_order_completions_do_not_reorder_stamps() {
    let mut q = StampQueue::new();
    q.push(stamp(10, 20, 0, 1)).unwrap();
    q.push(stamp(11, 3, 1, 1)).unwrap();
    q.push(stamp(12, 5, 2, 1)).unwrap();

    // Entries 1 and 2 finished early; the head submission is still running.
    let mut fence = MockStampFence::default()
        .with_ring(MockStampRing::live(0, 1, 12))
        .with_ring(MockStampRing::live(1, 1, 3))
        .with_ring(MockStampRing::live(2, 1, 25));
    let mut sink = RecordingStampSink::default();
    let report = q.advance(true, &mut sink, &mut fence);
    assert!(
        !report.moved,
        "entry 0's own channel has not reached seq 20"
    );
    assert!(sink.writes.is_empty());
    assert_eq!(q.written(), 0);

    // Channel 0 reaches seq 20: the whole prefix may now drain, oldest first.
    fence.set_sem(0, 20);
    let report = q.advance(true, &mut sink, &mut fence);
    assert!(report.moved);
    assert_eq!(report.advanced, 3);
    assert_eq!(
        sink.writes,
        vec![(40, 10), (44, 11), (48, 12)],
        "write order is queue order, not completion order"
    );
    assert_eq!(report.written, 12);
    assert!(q.is_empty());
}

#[test]
fn a_later_landed_stamp_waits_for_the_unfinished_head() {
    let mut q = StampQueue::new();
    q.push(stamp(1, 4, 0, 1)).unwrap();
    q.push(stamp(2, 5, 1, 1)).unwrap();
    let mut fence = MockStampFence::default()
        .with_ring(MockStampRing::live(0, 1, 3))
        .with_ring(MockStampRing::live(1, 1, 99));
    let mut sink = RecordingStampSink::default();
    assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 0);
    assert_eq!(q.head(), 0);
    assert_eq!(q.written(), 0);

    fence.set_sem(0, 4);
    let report = q.advance(true, &mut sink, &mut fence);
    assert_eq!(report.advanced, 2);
    assert_eq!(q.written(), 2);
}

#[test]
fn slot_reuse_completes_the_old_channel_without_reading_the_new_seq() {
    let mut q = StampQueue::new();
    q.push(stamp(7, 5, 3, 1)).unwrap();
    // The slot now belongs to serial 2 with a fence far behind seq 5.
    let mut fence = MockStampFence::default().with_ring(MockStampRing::live(3, 2, 0));
    let mut sink = RecordingStampSink::default();
    let report = q.advance(true, &mut sink, &mut fence);
    assert_eq!(report.advanced, 1);
    assert_eq!(sink.writes, vec![(28, 7)]);
}

#[test]
fn shared_gr_stamp_stops_while_the_ring_is_not_handed_out() {
    let mut q = StampQueue::new();
    q.push(stamp(9, 1, STAMP_SHARED_SLOT, 0)).unwrap();
    let mut fence = MockStampFence::default();
    let mut sink = RecordingStampSink::default();
    assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 0);

    fence.shared = Some(1);
    assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 1);
    assert_eq!(sink.writes, vec![(36, 9)]);
}

#[test]
fn queue_capacity_boundary_is_exact() {
    let mut q = StampQueue::new();
    for i in 0..STAMP_QUEUE_CAPACITY - 1 {
        q.push(stamp(i, u32::MAX, 0, 1)).unwrap();
    }
    assert!(!q.is_full());
    q.push(stamp(0, u32::MAX, 0, 1)).unwrap();
    assert!(q.is_full());
    assert_eq!(q.len(), STAMP_QUEUE_CAPACITY);
    assert!(q.push(stamp(0, u32::MAX, 0, 1)).is_err());
}

#[test]
fn stamp_mode_falls_back_to_gpu_only_without_client_channels() {
    // With client channels and space, the CPU queue owns the stamp.
    assert_eq!(
        nvgsp_fifo::stamp::select_stamp_mode(true, true, true, 0),
        StampMode::Cpu
    );
    // With no client channels the GPU tail carries it.
    assert_eq!(
        nvgsp_fifo::stamp::select_stamp_mode(true, true, false, 0),
        StampMode::Gpu
    );
    // A non-GR engine can never use the CPU GR stamp queue.
    assert_eq!(
        nvgsp_fifo::stamp::select_stamp_mode(true, false, true, 0),
        StampMode::Gpu
    );
}

#[test]
fn wrap_safe_fence_compare_matches_signed_difference() {
    assert!(fence_reached(5, 5));
    assert!(fence_reached(6, 5));
    assert!(!fence_reached(4, 5));

    // Crossing u32::MAX.
    assert!(fence_reached(0, u32::MAX));
    assert!(!fence_reached(u32::MAX, 0));
    assert!(fence_reached(2, u32::MAX - 1));
    assert!(!fence_reached(u32::MAX - 1, 2));

    // Half-range boundary: 0x7fffffff is ahead, 0x80000000 is behind.
    assert!(fence_reached(0x7fff_ffff, 0));
    assert!(!fence_reached(0x8000_0000, 0));
}

#[test]
fn mock_stamp_fence_unknown_slot_is_complete() {
    let mut fence = MockStampFence::default();
    let entry = stamp(1, 1, 9, 1);
    assert_eq!(fence.state_for(&entry), StampFenceState::Complete);
    let high = stamp(1, 1, 40, 1);
    assert_eq!(fence.state_for(&high), StampFenceState::Complete);
}
