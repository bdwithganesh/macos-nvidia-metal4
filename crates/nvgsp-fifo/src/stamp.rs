//! CPU-ordered GR stamp queue.
//!
//! Source: `NVGspControl.hpp:1060-1068` (queue fields) and
//! `NVGspControl.cpp:17644-17676` (`stampAdvanceLocked`), plus the submission
//! side at `4756-4845`.
//!
//! One counter is shared by every process ("all work up to N is done"). With
//! several GR channels, the kext writes it from the CPU in submission order,
//! once each submission's own ring fence has landed. A later submission that
//! finished early must wait behind an earlier one: the queue advances strictly
//! oldest-first and stops at the first unfinished entry.

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::fence::fence_reached;

/// `kStampQ`.
pub const STAMP_QUEUE_CAPACITY: u32 = 4096;
/// `% kStampQ`, valid because the capacity is a power of two.
pub const STAMP_QUEUE_MASK: u32 = STAMP_QUEUE_CAPACITY - 1;
/// `kMaxClientChannels`: slots above this are not client channels.
pub const STAMP_MAX_CLIENT_SLOTS: u16 = 32;
/// `q.slot == 0xffff`: the shared GR ring, not a client channel.
pub const STAMP_SHARED_SLOT: u16 = 0xffff;
/// `kStampCtxOff`.
pub const STAMP_CTX_OFFSET: u64 = 0x29F_0000;
/// VRAM base used in the kernel for context blocks.
pub const STAMP_VRAM_BASE: u64 = 0x1_0400_0000;
/// `kStampBytes`: size of the stamp context region.
pub const STAMP_REGION_BYTES: u32 = 0xF000;

/// One queued stamp (`PendingStamp`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PendingStamp {
    pub value: u32,
    /// The ring sequence number this submission released.
    pub seq: u32,
    /// Byte offset inside the stamp context block.
    pub offset: u32,
    /// `ClientChannel::serial`; 0 for the shared ring.
    pub serial: u32,
    /// Channel slot, or [`STAMP_SHARED_SLOT`].
    pub slot: u16,
}

impl PendingStamp {
    #[must_use]
    pub const fn new(value: u32, seq: u32, stamp_va: u64, slot: u16, serial: u32) -> Self {
        Self {
            value,
            seq,
            offset: stamp_offset(stamp_va),
            slot,
            serial,
        }
    }
}

/// `static_cast<UInt32>(stampVa - (0x104000000 + kStampCtxOff))`.
#[must_use]
pub const fn stamp_offset(stamp_va: u64) -> u32 {
    stamp_va.wrapping_sub(STAMP_VRAM_BASE + STAMP_CTX_OFFSET) as u32
}

/// The source's `stampVa` range check for selector 21 (`2297`).
#[must_use]
pub fn stamp_va_in_region(stamp_va: u64) -> bool {
    let base = STAMP_VRAM_BASE + STAMP_CTX_OFFSET;
    stamp_va >= base && stamp_va + 4 <= base + u64::from(STAMP_REGION_BYTES)
}

/// `kStampQ` reached: the submission must fail with `NoResources` rather than
/// fall back to a GPU stamp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StampQueueFull;

impl fmt::Display for StampQueueFull {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("stamp queue is full")
    }
}

#[cfg(feature = "std")]
impl std::error::Error for StampQueueFull {}

/// Which fence state a queued stamp's channel currently exposes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampFenceState {
    /// The channel ring exists and its semaphore reads `v`.
    Sem(u32),
    /// The submission can advance without a semaphore read: the slot was
    /// reused (serial mismatch) or the channel is gone.
    Complete,
    /// The ring exists but the semaphore read failed; the queue must stop.
    Unreadable,
    /// The shared ring is not handed out (`grRing()` false); stop.
    NoRing,
}

/// Fence lookup for [`StampQueue::advance`].
pub trait StampFence {
    fn state_for(&mut self, stamp: &PendingStamp) -> StampFenceState;
}

/// Destination for an ordered stamp write.
pub trait StampSink {
    /// Write one dword at `offset` inside the stamp context block.
    fn write_stamp(&mut self, offset: u32, value: u32) -> bool;
}

/// Result of one `stampAdvanceLocked` pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvanceReport {
    pub moved: bool,
    pub advanced: u32,
    /// `stampWritten_` after the pass.
    pub written: u32,
    /// `stampDeliverMask_ |= 1` would have been set.
    pub delivered: bool,
}

/// The 4096-entry queue.
#[derive(Clone, Debug)]
pub struct StampQueue {
    entries: Vec<PendingStamp>,
    head: u32,
    tail: u32,
    written: u32,
    queued: u32,
}

impl Default for StampQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl StampQueue {
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: vec![PendingStamp::default(); STAMP_QUEUE_CAPACITY as usize],
            head: 0,
            tail: 0,
            written: 0,
            queued: 0,
        }
    }

    #[must_use]
    pub fn len(&self) -> u32 {
        self.tail.wrapping_sub(self.head)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.head == self.tail
    }

    #[must_use]
    pub fn is_full(&self) -> bool {
        self.len() >= STAMP_QUEUE_CAPACITY
    }

    #[must_use]
    pub fn head(&self) -> u32 {
        self.head
    }

    #[must_use]
    pub fn tail(&self) -> u32 {
        self.tail
    }

    #[must_use]
    pub fn written(&self) -> u32 {
        self.written
    }

    #[must_use]
    pub fn queued(&self) -> u32 {
        self.queued
    }

    /// `stampQ_[stampQTail_++ % kStampQ] = ...; stampQueued_ = value`.
    ///
    /// # Errors
    ///
    /// [`StampQueueFull`] when 4096 entries are outstanding.
    pub fn push(&mut self, stamp: PendingStamp) -> Result<(), StampQueueFull> {
        if self.is_full() {
            return Err(StampQueueFull);
        }
        self.entries[(self.tail & STAMP_QUEUE_MASK) as usize] = stamp;
        self.tail = self.tail.wrapping_add(1);
        self.queued = stamp.value;
        Ok(())
    }

    /// The 0.178.12 pre-submit gate: advance, then reject if still full.
    ///
    /// The advance is not optional; a completed entry may free space in the
    /// same call.
    ///
    /// # Errors
    ///
    /// [`StampQueueFull`] after the advance.
    pub fn pre_submit<SS, SF>(
        &mut self,
        enabled: bool,
        sink: &mut SS,
        fence: &mut SF,
    ) -> Result<AdvanceReport, StampQueueFull>
    where
        SS: StampSink,
        SF: StampFence,
    {
        let report = self.advance(enabled, sink, fence);
        if self.is_full() {
            Err(StampQueueFull)
        } else {
            Ok(report)
        }
    }

    /// Port of `stampAdvanceLocked`.
    ///
    /// Writes oldest-first while `grPersistent_ && ctxBackingOffset_`, stopping
    /// at the first stamp whose own fence has not landed. A channel whose slot
    /// was reused or freed no longer holds the queue up.
    pub fn advance<SS, SF>(&mut self, enabled: bool, sink: &mut SS, fence: &mut SF) -> AdvanceReport
    where
        SS: StampSink,
        SF: StampFence,
    {
        let mut advanced = 0u32;
        while enabled && self.head != self.tail {
            let stamp = self.entries[(self.head & STAMP_QUEUE_MASK) as usize];
            let landed = match fence.state_for(&stamp) {
                StampFenceState::Sem(value) => fence_reached(value, stamp.seq),
                StampFenceState::Complete => true,
                StampFenceState::Unreadable | StampFenceState::NoRing => false,
            };
            if !landed {
                break;
            }
            // (SInt32)(q.value - stampWritten_) > 0 ? q.value : stampWritten_
            let value = if (stamp.value.wrapping_sub(self.written) as i32) > 0 {
                stamp.value
            } else {
                self.written
            };
            if !sink.write_stamp(stamp.offset, value) {
                break;
            }
            self.written = value;
            self.head = self.head.wrapping_add(1);
            advanced += 1;
        }
        let moved = advanced > 0;
        AdvanceReport {
            moved,
            advanced,
            written: self.written,
            delivered: moved,
        }
    }

    /// `clientChannelsDropLocked`: stamps restart with the new GSP/VAS.
    pub fn reset(&mut self) {
        self.head = 0;
        self.tail = 0;
        self.written = 0;
        self.queued = 0;
    }

    /// Position counters for wrap testing. Monotonic in production.
    #[doc(hidden)]
    pub fn set_positions(&mut self, head: u32, tail: u32) {
        self.head = head;
        self.tail = tail;
    }

    /// Test/inspection access to a queued entry.
    #[must_use]
    pub fn entry(&self, index: u32) -> PendingStamp {
        self.entries[(index & STAMP_QUEUE_MASK) as usize]
    }
}

/// Whether a submission's stamp is written by the GPU or by the CPU queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampMode {
    /// No stamp requested.
    None,
    /// `stampVa && !cpuStamp`: six-word GPU release in the tail.
    Gpu,
    /// Ordered CPU queue; the GPU tail has no stamp release.
    Cpu,
}

/// `cpuStamp = stampVa && engine == 0 && anyClientChannel &&
/// tail - head < kStampQ`.
#[must_use]
pub fn select_stamp_mode(
    stamp_present: bool,
    engine_is_gr: bool,
    any_client_channel: bool,
    queue_len: u32,
) -> StampMode {
    if !stamp_present {
        StampMode::None
    } else if engine_is_gr && any_client_channel && queue_len < STAMP_QUEUE_CAPACITY {
        StampMode::Cpu
    } else {
        StampMode::Gpu
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::{MockStampFence, MockStampRing, MockStampRingState, RecordingStampSink};

    const BASE: u64 = STAMP_VRAM_BASE + STAMP_CTX_OFFSET;

    fn stamp(value: u32, seq: u32, slot: u16, serial: u32) -> PendingStamp {
        PendingStamp::new(value, seq, BASE + u64::from(value) * 4, slot, serial)
    }

    #[test]
    fn offset_is_relative_to_the_stamp_region() {
        assert_eq!(stamp_offset(BASE), 0);
        assert_eq!(stamp_offset(BASE + 0x40), 0x40);
        assert_eq!(stamp_offset(BASE + 0xEFFC), 0xEFFC);
        // The kernel truncates the 64-bit subtraction to 32 bits.
        assert_eq!(stamp_offset(BASE - 4), 0xFFFF_FFFC);
        assert!(stamp_va_in_region(BASE));
        assert!(stamp_va_in_region(BASE + 0xEFFC));
        assert!(!stamp_va_in_region(BASE + 0xF000));
        assert!(!stamp_va_in_region(BASE - 4));
    }

    #[test]
    fn push_fills_4096_and_rejects_the_next() {
        let mut q = StampQueue::new();
        for i in 0..STAMP_QUEUE_CAPACITY {
            q.push(stamp(i, i, STAMP_SHARED_SLOT, 0)).unwrap();
        }
        assert_eq!(q.len(), 4096);
        assert!(q.is_full());
        assert_eq!(q.queued(), 4095);
        assert_eq!(q.push(stamp(1, 1, 0, 0)), Err(StampQueueFull));
    }

    #[test]
    fn advance_writes_oldest_first_and_stops_at_unfinished_head() {
        let mut q = StampQueue::new();
        q.push(stamp(10, 5, 0, 1)).unwrap();
        q.push(stamp(11, 9, 1, 1)).unwrap();
        // Channel 0 has landed; channel 1 has not. Nothing may move.
        let mut fence = MockStampFence::default()
            .with_ring(MockStampRing::live(0, 1, 5))
            .with_ring(MockStampRing::live(1, 1, 8));
        let mut sink = RecordingStampSink::default();
        let report = q.advance(true, &mut sink, &mut fence);
        assert!(report.moved, "entry 0 is landed and may advance");
        assert_eq!(report.advanced, 1);
        assert_eq!(sink.writes, vec![(10 * 4, 10)]);
        assert_eq!(q.head(), 1, "entry 1 still holds the queue");

        // Channel 1 lands later; the remaining entry advances.
        fence = MockStampFence::default()
            .with_ring(MockStampRing::live(0, 1, 5))
            .with_ring(MockStampRing::live(1, 1, 9));
        let report = q.advance(true, &mut sink, &mut fence);
        assert!(report.moved);
        assert_eq!(report.advanced, 1);
        assert_eq!(sink.writes, vec![(10 * 4, 10), (11 * 4, 11)]);
        assert_eq!(report.written, 11);
        assert!(q.is_empty());
    }

    #[test]
    fn later_completion_never_overtakes_an_earlier_stamp() {
        let mut q = StampQueue::new();
        q.push(stamp(100, 4, 0, 7)).unwrap();
        q.push(stamp(101, 50, 1, 7)).unwrap();
        let mut fence = MockStampFence::default()
            .with_ring(MockStampRing::live(0, 7, 3)) // not landed
            .with_ring(MockStampRing::live(1, 7, 60));
        let mut sink = RecordingStampSink::default();
        let report = q.advance(true, &mut sink, &mut fence);
        assert!(!report.moved);
        assert_eq!(q.written(), 0);
        assert!(sink.writes.is_empty());
    }

    #[test]
    fn serial_mismatch_completes_without_a_sem_read() {
        let mut q = StampQueue::new();
        q.push(stamp(7, 5, 2, 1)).unwrap();
        let mut fence = MockStampFence::default().with_ring(MockStampRing::live(2, 2, 0)); // slot reused
        let mut sink = RecordingStampSink::default();
        let report = q.advance(true, &mut sink, &mut fence);
        assert_eq!(report.advanced, 1);
        assert_eq!(report.written, 7);
    }

    #[test]
    fn dead_and_closing_channels() {
        // Gone: clientRingLocked fails -> have=false -> complete.
        let mut q = StampQueue::new();
        q.push(stamp(7, 5, 3, 1)).unwrap();
        let mut fence = MockStampFence::default().with_ring(MockStampRing::gone(3, 1));
        let mut sink = RecordingStampSink::default();
        assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 1);

        // Closing with a readable ring: still waits for the fence.
        let mut q = StampQueue::new();
        q.push(stamp(7, 5, 4, 1)).unwrap();
        let mut fence = MockStampFence::default().with_ring(MockStampRing::closing(4, 1, 4));
        let mut sink = RecordingStampSink::default();
        assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 0);
    }

    #[test]
    fn unreadable_and_missing_shared_ring_stop_the_queue() {
        let mut q = StampQueue::new();
        q.push(stamp(7, 5, STAMP_SHARED_SLOT, 0)).unwrap();
        let mut fence = MockStampFence::default(); // shared: None
        let mut sink = RecordingStampSink::default();
        assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 0);

        let mut fence = MockStampFence {
            shared: Some(5),
            ..MockStampFence::default()
        }
        .with_ring(MockStampRing::unreadable(0, 1));
        // The shared entry advances; the unreadable one is not in this queue.
        assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 1);

        let mut q = StampQueue::new();
        q.push(stamp(7, 5, 0, 1)).unwrap();
        let mut fence = MockStampFence::default().with_ring(MockStampRing::unreadable(0, 1));
        assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 0);
        assert_eq!(q.head(), 0);
    }

    #[test]
    fn write_failure_leaves_the_entry_queued() {
        let mut q = StampQueue::new();
        q.push(stamp(7, 5, 0, 1)).unwrap();
        let mut fence = MockStampFence::default().with_ring(MockStampRing::live(0, 1, 5));
        let mut sink = RecordingStampSink {
            fail_after: Some(0),
            ..RecordingStampSink::default()
        };
        let report = q.advance(true, &mut sink, &mut fence);
        assert!(!report.moved);
        assert_eq!(q.head(), 0);
        assert_eq!(q.written(), 0);
    }

    #[test]
    fn value_never_goes_backwards() {
        let mut q = StampQueue::new();
        q.push(stamp(90, 1, 0, 1)).unwrap();
        q.push(stamp(110, 2, 0, 1)).unwrap();
        let mut fence = MockStampFence::default().with_ring(MockStampRing::live(0, 1, 2));
        let mut sink = RecordingStampSink::default();
        let report = q.advance(true, &mut sink, &mut fence);
        assert_eq!(report.written, 110);
        assert_eq!(sink.writes[0].1, 90);
        assert_eq!(sink.writes[1].1, 110);

        // A stale smaller value writes the last written value instead.
        let mut q = StampQueue::new();
        q.push(stamp(90, 1, 0, 1)).unwrap();
        q.push(stamp(80, 2, 0, 1)).unwrap();
        let mut sink = RecordingStampSink::default();
        let report = q.advance(true, &mut sink, &mut fence);
        assert_eq!(report.written, 90);
        assert_eq!(sink.writes, vec![(90 * 4, 90), (80 * 4, 90)]);
    }

    #[test]
    fn signed_compare_handles_stamp_wraparound() {
        let mut q = StampQueue::new();
        // Seed written_ = u32::MAX - 1 by advancing an entry with that value.
        q.push(stamp(u32::MAX - 1, 1, 0, 1)).unwrap();
        q.push(stamp(1, 2, 0, 1)).unwrap();
        let mut fence = MockStampFence::default().with_ring(MockStampRing::live(0, 1, 2));
        let mut sink = RecordingStampSink::default();
        let report = q.advance(true, &mut sink, &mut fence);
        // (1 - (u32::MAX - 1)) as i32 == 3 > 0, so the wrapped stamp applies.
        assert_eq!(report.written, 1);
        assert_eq!(sink.writes[1].1, 1);
    }

    #[test]
    fn queue_positions_wrap_safely() {
        let mut q = StampQueue::new();
        q.set_positions(u32::MAX, u32::MAX);
        q.push(stamp(1, 1, 0, 1)).unwrap();
        q.push(stamp(2, 2, 0, 1)).unwrap();
        assert_eq!(q.len(), 2);
        assert_eq!(q.tail(), 1);
        assert!(!q.is_full());
        let mut fence = MockStampFence::default().with_ring(MockStampRing::live(0, 1, 2));
        let mut sink = RecordingStampSink::default();
        assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 2);
        assert_eq!(q.head(), 1);
        assert!(q.is_empty());
    }

    #[test]
    fn pre_submit_advances_before_rejecting() {
        let mut q = StampQueue::new();
        for i in 0..STAMP_QUEUE_CAPACITY - 1 {
            q.push(stamp(i, i, 0, 1)).unwrap();
        }
        // One slot spare; the gate would pass after advancing the landed head.
        let mut fence = MockStampFence::default().with_ring(MockStampRing::live(0, 1, 0x7fff_ffff));
        let mut sink = RecordingStampSink::default();
        let report = q.pre_submit(true, &mut sink, &mut fence).unwrap();
        assert_eq!(report.advanced, STAMP_QUEUE_CAPACITY - 1);
        assert!(!q.is_full());
        assert!(q.is_empty());
    }

    #[test]
    fn pre_submit_rejects_when_nothing_can_advance() {
        let mut q = StampQueue::new();
        for i in 0..STAMP_QUEUE_CAPACITY {
            q.push(stamp(i, i + 1, 0, 1)).unwrap();
        }
        let mut fence = MockStampFence::default().with_ring(MockStampRing::live(0, 1, 0));
        let mut sink = RecordingStampSink::default();
        assert_eq!(
            q.pre_submit(true, &mut sink, &mut fence),
            Err(StampQueueFull)
        );
    }

    #[test]
    fn disabled_queue_does_not_move() {
        let mut q = StampQueue::new();
        q.push(stamp(7, 1, 0, 1)).unwrap();
        let mut fence = MockStampFence::default().with_ring(MockStampRing::live(0, 1, 1));
        let mut sink = RecordingStampSink::default();
        let report = q.advance(false, &mut sink, &mut fence);
        assert!(!report.moved);
        assert_eq!(q.head(), 0);
    }

    #[test]
    fn reset_clears_everything() {
        let mut q = StampQueue::new();
        q.push(stamp(7, 1, 0, 1)).unwrap();
        q.push(stamp(8, 2, 0, 1)).unwrap();
        q.reset();
        assert!(q.is_empty());
        assert_eq!(q.written(), 0);
        assert_eq!(q.queued(), 0);
    }

    #[test]
    fn stamp_mode_selection() {
        assert_eq!(select_stamp_mode(false, true, true, 0), StampMode::None);
        assert_eq!(select_stamp_mode(true, true, true, 0), StampMode::Cpu);
        assert_eq!(
            select_stamp_mode(true, true, true, STAMP_QUEUE_CAPACITY),
            StampMode::Gpu
        );
        assert_eq!(select_stamp_mode(true, true, false, 0), StampMode::Gpu);
        assert_eq!(select_stamp_mode(true, false, true, 0), StampMode::Gpu);
    }

    #[test]
    fn closing_state_uses_the_ring_fence() {
        let mut q = StampQueue::new();
        q.push(stamp(7, 5, 0, 3)).unwrap();
        let mut fence = MockStampFence::default().with_ring(MockStampRing::closing(0, 3, 4));
        let mut sink = RecordingStampSink::default();
        assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 0);
        let mut fence = MockStampFence::default().with_ring(MockStampRing::closing(0, 3, 5));
        assert_eq!(q.advance(true, &mut sink, &mut fence).advanced, 1);
    }

    #[test]
    fn mock_ring_state_enum_is_used() {
        assert_eq!(MockStampRingState::Live(1), MockStampRingState::Live(1));
        assert_ne!(MockStampRingState::Gone, MockStampRingState::Unreadable);
    }
}
