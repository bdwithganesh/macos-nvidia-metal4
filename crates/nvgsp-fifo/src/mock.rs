//! Mock hardware boundaries used by the policy tests.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};

use crate::clock::VirtualClock;
use crate::fence::{Engine, FenceRead, FenceRing};
use crate::mmio::{Mmio, MockMmio};
use crate::stamp::{
    PendingStamp, STAMP_MAX_CLIENT_SLOTS, STAMP_SHARED_SLOT, StampFence, StampFenceState, StampSink,
};

/// One ring's fence semaphore with an optional time-based landing schedule.
///
/// Reads go through [`MockMmio`] at `sem_addr`. When a clock handle is
/// installed, every scheduled `(at_us, value)` whose time has arrived is
/// written into the register file before the read, which lets a test land the
/// fence in the middle of a wait.
#[derive(Clone, Debug)]
pub struct MockFenceRing {
    pub sem_addr: u64,
    pub clock: Option<Arc<AtomicU64>>,
    /// Must be sorted by time; `with_schedule` and `at` keep it sorted.
    pub schedule: Vec<(u64, u32)>,
    pub reads: u64,
    /// Reads at or after this index return [`FenceRead::NoRing`].
    pub unavailable_after_reads: Option<u64>,
    /// Reads at or after this index return [`FenceRead::MmioError`].
    pub error_after_reads: Option<u64>,
    /// Virtual times at which the engine's non-stall vector fires.
    pub wake_at: Vec<u64>,
    wake_next: usize,
    applied: usize,
    pub mmio: MockMmio,
}

impl MockFenceRing {
    #[must_use]
    pub fn new(sem_addr: u64, sem: u32) -> Self {
        let mut mmio = MockMmio::new();
        mmio.set(sem_addr, sem);
        Self {
            sem_addr,
            clock: None,
            schedule: Vec::new(),
            reads: 0,
            unavailable_after_reads: None,
            error_after_reads: None,
            wake_at: Vec::new(),
            wake_next: 0,
            applied: 0,
            mmio,
        }
    }

    #[must_use]
    pub fn with_clock(mut self, clock: &VirtualClock) -> Self {
        self.clock = Some(clock.handle());
        self
    }

    #[must_use]
    pub fn at(mut self, at_us: u64, sem: u32) -> Self {
        self.schedule.push((at_us, sem));
        self.schedule.sort_by_key(|entry| entry.0);
        self
    }

    #[must_use]
    pub fn unavailable_after(mut self, reads: u64) -> Self {
        self.unavailable_after_reads = Some(reads);
        self
    }

    #[must_use]
    pub fn error_after(mut self, reads: u64) -> Self {
        self.error_after_reads = Some(reads);
        self
    }

    #[must_use]
    pub fn wake_at(mut self, at_us: u64) -> Self {
        self.wake_at.push(at_us);
        self.wake_at.sort_unstable();
        self
    }

    fn apply_due(&mut self) {
        let Some(clock) = &self.clock else {
            return;
        };
        let now = clock.load(Ordering::SeqCst);
        while self.applied < self.schedule.len() && self.schedule[self.applied].0 <= now {
            let value = self.schedule[self.applied].1;
            self.mmio.set(self.sem_addr, value);
            self.applied += 1;
        }
    }

    fn now(&self) -> u64 {
        self.clock
            .as_ref()
            .map_or(0, |clock| clock.load(Ordering::SeqCst))
    }
}

impl FenceRing for MockFenceRing {
    fn read_fence(&mut self, _engine: Engine) -> FenceRead {
        self.apply_due();
        let index = self.reads;
        self.reads += 1;
        if self
            .unavailable_after_reads
            .is_some_and(|limit| index >= limit)
        {
            return FenceRead::NoRing;
        }
        if self.error_after_reads.is_some_and(|limit| index >= limit) {
            return FenceRead::MmioError;
        }
        match self.mmio.read32(self.sem_addr) {
            Some(value) => FenceRead::Value(value),
            None => FenceRead::MmioError,
        }
    }

    fn take_sleep_wake(&mut self, _engine: Engine) -> bool {
        let now = self.now();
        if self.wake_next < self.wake_at.len() && self.wake_at[self.wake_next] <= now {
            self.wake_next += 1;
            true
        } else {
            false
        }
    }
}

/// Client-channel ring state for [`MockStampFence`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MockStampRingState {
    /// Open channel with a readable fence.
    Live(u32),
    /// Closing channel whose ring still tells (`state == 1 && memHandle`).
    Closing(u32),
    /// Slot freed (clientRingLocked fails).
    Gone,
    /// Ring exists but the semaphore read fails.
    Unreadable,
}

/// One client-channel slot as seen by `stampAdvanceLocked`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MockStampRing {
    pub slot: u16,
    pub serial: u32,
    pub state: MockStampRingState,
}

impl MockStampRing {
    #[must_use]
    pub const fn live(slot: u16, serial: u32, sem: u32) -> Self {
        Self {
            slot,
            serial,
            state: MockStampRingState::Live(sem),
        }
    }

    #[must_use]
    pub const fn closing(slot: u16, serial: u32, sem: u32) -> Self {
        Self {
            slot,
            serial,
            state: MockStampRingState::Closing(sem),
        }
    }

    #[must_use]
    pub const fn gone(slot: u16, serial: u32) -> Self {
        Self {
            slot,
            serial,
            state: MockStampRingState::Gone,
        }
    }

    #[must_use]
    pub const fn unreadable(slot: u16, serial: u32) -> Self {
        Self {
            slot,
            serial,
            state: MockStampRingState::Unreadable,
        }
    }
}

/// [`StampFence`] backed by a slot table.
#[derive(Clone, Debug, Default)]
pub struct MockStampFence {
    pub rings: Vec<MockStampRing>,
    /// Shared GR ring semaphore; `None` means `grRing()` returns false.
    pub shared: Option<u32>,
}

impl MockStampFence {
    #[must_use]
    pub fn with_ring(mut self, ring: MockStampRing) -> Self {
        self.rings.push(ring);
        self
    }

    #[must_use]
    pub fn with_shared(mut self, sem: u32) -> Self {
        self.shared = Some(sem);
        self
    }

    /// Update a live channel's fence value.
    pub fn set_sem(&mut self, slot: u16, sem: u32) {
        for ring in &mut self.rings {
            if ring.slot == slot {
                if let MockStampRingState::Live(_) | MockStampRingState::Closing(_) = ring.state {
                    ring.state = MockStampRingState::Live(sem);
                }
            }
        }
    }

    /// Reuse a slot with a new serial, as `cchanSerial_` does on open.
    pub fn reuse_slot(&mut self, slot: u16, serial: u32, sem: u32) {
        if let Some(ring) = self.rings.iter_mut().find(|r| r.slot == slot) {
            ring.serial = serial;
            ring.state = MockStampRingState::Live(sem);
        } else {
            self.rings.push(MockStampRing::live(slot, serial, sem));
        }
    }

    /// Mark the shared GR ring as hung/not handed out.
    pub fn clear_shared(&mut self) {
        self.shared = None;
    }
}

impl StampFence for MockStampFence {
    fn state_for(&mut self, stamp: &PendingStamp) -> StampFenceState {
        if stamp.slot == STAMP_SHARED_SLOT {
            return match self.shared {
                Some(sem) => StampFenceState::Sem(sem),
                None => StampFenceState::NoRing,
            };
        }
        if stamp.slot >= STAMP_MAX_CLIENT_SLOTS {
            // source: slot >= kMaxClientChannels -> have stays false -> complete
            return StampFenceState::Complete;
        }
        let Some(ring) = self.rings.iter().find(|r| r.slot == stamp.slot) else {
            return StampFenceState::Complete;
        };
        if ring.serial != stamp.serial {
            // 0.178.12: the old channel drained before this slot was reused.
            return StampFenceState::Complete;
        }
        match ring.state {
            MockStampRingState::Live(sem) | MockStampRingState::Closing(sem) => {
                StampFenceState::Sem(sem)
            }
            MockStampRingState::Gone => StampFenceState::Complete,
            MockStampRingState::Unreadable => StampFenceState::Unreadable,
        }
    }
}

/// [`StampSink`] that records writes and can fail after N successes.
#[derive(Clone, Debug, Default)]
pub struct RecordingStampSink {
    pub writes: Vec<(u32, u32)>,
    pub fail_after: Option<usize>,
}

impl StampSink for RecordingStampSink {
    fn write_stamp(&mut self, offset: u32, value: u32) -> bool {
        if self
            .fail_after
            .is_some_and(|limit| self.writes.len() >= limit)
        {
            return false;
        }
        self.writes.push((offset, value));
        true
    }
}

/// [`StampSink`] over any [`Mmio`] at a fixed context base.
pub struct MmioStampSink<'a, M: Mmio> {
    pub mmio: &'a mut M,
    pub base: u64,
}

impl<M: Mmio> StampSink for MmioStampSink<'_, M> {
    fn write_stamp(&mut self, offset: u32, value: u32) -> bool {
        self.mmio.write32(self.base + u64::from(offset), value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stamp::STAMP_VRAM_BASE;

    #[test]
    fn fence_ring_lands_on_the_virtual_clock() {
        let clock = VirtualClock::new(0);
        let mut ring = MockFenceRing::new(0x1000, 0).with_clock(&clock).at(500, 3);
        assert_eq!(ring.read_fence(Engine::Gr), FenceRead::Value(0));
        clock.advance(500);
        assert_eq!(ring.read_fence(Engine::Gr), FenceRead::Value(3));
    }

    #[test]
    fn fence_ring_failure_windows() {
        let mut ring = MockFenceRing::new(0x1000, 9).unavailable_after(1);
        assert_eq!(ring.read_fence(Engine::Gr), FenceRead::Value(9));
        assert_eq!(ring.read_fence(Engine::Gr), FenceRead::NoRing);

        let mut ring = MockFenceRing::new(0x1000, 9).error_after(0);
        assert_eq!(ring.read_fence(Engine::Gr), FenceRead::MmioError);
    }

    #[test]
    fn stamp_fence_models_slot_reuse_and_shared_hang() {
        let mut fence = MockStampFence::default()
            .with_ring(MockStampRing::live(0, 3, 7))
            .with_shared(9);
        let live = PendingStamp::new(1, 7, STAMP_VRAM_BASE, 0, 3);
        assert_eq!(fence.state_for(&live), StampFenceState::Sem(7));
        let reused = PendingStamp::new(1, 7, STAMP_VRAM_BASE, 0, 4);
        assert_eq!(fence.state_for(&reused), StampFenceState::Complete);
        let shared = PendingStamp::new(1, 9, STAMP_VRAM_BASE, STAMP_SHARED_SLOT, 0);
        assert_eq!(fence.state_for(&shared), StampFenceState::Sem(9));
        fence.clear_shared();
        assert_eq!(fence.state_for(&shared), StampFenceState::NoRing);
    }

    #[test]
    fn mmio_stamp_sink_writes_absolute_address() {
        let mut mmio = MockMmio::new();
        let mut sink = MmioStampSink {
            mmio: &mut mmio,
            base: 0x2000,
        };
        assert!(sink.write_stamp(0x40, 5));
        assert_eq!(mmio.get(0x2040), Some(5));
    }
}
