//! Pure state machines for the NVIDIA GSP GPFIFO scheduling core.
//!
//! This crate is a direct, hardware-free port of the ring/fence/stall logic in
//! `NVGspControl.cpp` (submits, waits, stall caps, hang recovery) and of the
//! GPFIFO entry codec in `NVGspCore/NVGspExec.hpp`. It deliberately contains no
//! IOKit, no `unsafe` and no MMIO of its own: time and registers sit behind the
//! [`clock::TimeSource`], [`mmio::Mmio`] and [`fence::FenceRing`] traits.
//!
//! Ported blocks (source line numbers are from the 2026-11-20 export):
//!
//! * [`exec`] - `nvgsp::execEntryHigh` / `execSegmentValid`
//!   (`NVGspCore/NVGspExec.hpp:12-23`).
//! * [`tail`] - semaphore release tails, stamp release, coherence prologue
//!   (`NVGspControl.cpp:4767-4799` and `7267-7270`).
//! * [`ring`] - PB slot accounting, wrap, outstanding counts, GPFIFO PUT/GET
//!   (`NVGspControl.cpp:7248-7347`, `4756-4845`).
//! * [`fence`] - wait policy, stall tracker, hang recovery, stall capture
//!   (`NVGspControl.cpp:7063-7246`, `7418-7477`, `7126-7140`).
//! * [`stamp`] - CPU-ordered GR stamp queue (`NVGspControl.cpp:17644-17676`,
//!   `NVGspControl.hpp:1060-1068`).
//!
//! Everything that the kernel does with real registers or locks (PRAMIN/BAR0
//! writes, IOLock, interrupt vector counts) is represented as an explicit
//! return value so a caller can perform it. No function reports success for a
//! path that was not modelled; see `docs/PORT-nvgsp-fifo.md`.
#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod clock;
pub mod exec;
pub mod fence;
pub mod mmio;
pub mod mock;
pub mod ring;
pub mod stamp;
pub mod tail;

pub use clock::{TimeSource, VirtualClock};
pub use exec::{EXEC_MAX_SEGMENTS, EXEC_NO_PREFETCH, GpEntry, Segment, exec_segment_valid};
pub use fence::{
    CaptureInput, Engine, FenceOutcome, FenceRead, FenceRing, NoteKind, RingScheduler, RingStall,
    SegmentSubmit, SegmentSubmitOutcome, SemWait, StallSnapshot, SubmitError, SubmitPoll,
    SyncReport, WaitError, fence_reached,
};
pub use mmio::{Mmio, MockMmio};
pub use mock::{
    MockFenceRing, MockStampFence, MockStampRing, MockStampRingState, RecordingStampSink,
};
pub use ring::{
    GPFIFO_ENTRY_COUNT, Gpfifo, HostBatch, HostPlan, MAX_OUTSTANDING, PB_SLOT_BYTES, Ring,
    RingError, RingRole, SegmentBatch, SegmentPlan,
};
pub use stamp::{
    AdvanceReport, PendingStamp, STAMP_QUEUE_CAPACITY, STAMP_SHARED_SLOT, StampFence,
    StampFenceState, StampMode, StampQueue, StampQueueFull, StampSink,
};
pub use tail::{GpuStamp, SemRelease};

/// Compile-time `no_std` smoke check.
///
/// Built only when the `std` feature is off, i.e. by
/// `cargo check -p nvgsp-fifo --no-default-features`. Nothing here is executed;
/// type-checking these bodies against `core` + `alloc` is the assertion that the
/// ring, fence, stamp and mock surfaces have no `std` dependency.
#[cfg(not(feature = "std"))]
mod nostd_smoke {
    use crate::fence::FenceRing;
    use crate::stamp::STAMP_VRAM_BASE;
    use crate::tail::segment_tail;
    use crate::{
        Engine, FenceRead, GpEntry, Gpfifo, Mmio, MockFenceRing, MockMmio, PendingStamp, Ring,
        RingRole, SemRelease, StampQueue, TimeSource, VirtualClock,
    };

    #[allow(dead_code)]
    fn fifo_surface_uses_core_and_alloc() {
        let clock = VirtualClock::new(0);
        let _ = clock.now_us();
        let mut fence = MockFenceRing::new(0x1000, 0).with_clock(&clock);
        let _ = fence.read_fence(Engine::Gr) == FenceRead::Value(0);
        let mut mmio = MockMmio::new();
        let _ = mmio.write32(0x1000, 1);
        let mut fifo = Gpfifo::new();
        let _ = fifo.push(GpEntry::default());
        let mut stamps = StampQueue::new();
        let _ = stamps.push(PendingStamp::new(1, 1, STAMP_VRAM_BASE, 0, 0));
        let ring = Ring::new(RingRole::SharedGr, 4096, 0x1000_0000, 0x1000_1000);
        let tail = segment_tail(false, None, SemRelease::wfi(0x1000_1000, 1));
        let _ = (ring.is_ok(), tail.len(), stamps.len());
    }
}
