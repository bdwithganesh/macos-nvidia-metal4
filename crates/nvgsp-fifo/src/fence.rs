//! Fence wait policy, stall tracking and hang recovery.
//!
//! Sources:
//!
//! * `waitRingSem` (`NVGspControl.cpp:7126-7140`): cap, spin with `IODelay(1)`
//!   after 64 reads, note success/failure for waits of 20 ms or more, capture
//!   a stall for failures of 100 ms or more.
//! * `waitFenceSleep` (`7087-7123`): 50 us spin, 300 us poll in 5 us steps,
//!   then 200 us interruptible sleep slices until the timeout.
//! * `stallCapUs` (`7159-7165`): once a ring is stalled, any wait above 20 ms
//!   is cut to 20 ms while the semaphore has not moved (or the ring is hung).
//! * `noteRingWaitLocked` (`7168-7182`): stall bookkeeping and the 5 s
//!   no-progress rule that calls `ringHungLocked`.
//! * `ringHungLocked` (`7186-7202`): GR drops persistence (channel given up),
//!   CE stops handing the ring out; both return with a reset.
//! * `waitFence` (`7442-7477`), `submitRing`'s spin (`7327-7342`) and
//!   `submitSegments`' drain (`4765-4768`).
//! * `captureStallLocked` (`7209-7246`): one snapshot per 5 s.

use alloc::vec::Vec;
use core::fmt;

use crate::clock::TimeSource;
use crate::exec::{EXEC_MAX_SEGMENTS, Segment};
use crate::ring::{HostBatch, Ring, RingError, SegmentBatch};
use crate::stamp::{PendingStamp, STAMP_SHARED_SLOT, StampFence, StampQueue, StampSink};
use crate::tail::GpuStamp;

/// `waitRingSem`: number of free spin iterations before the first `IODelay(1)`.
pub const SEM_SPIN_YIELD_AFTER: u32 = 64;
/// `waitFenceSleep`: first-stage spin.
pub const FENCE_SPIN_HEAD_US: u32 = 50;
/// `waitFenceSleep`: poll window after the spin.
pub const FENCE_POLL_WINDOW_US: u32 = 300;
/// `waitFenceSleep`: poll step.
pub const FENCE_POLL_STEP_US: u32 = 5;
/// `waitFenceSleep`: interruptible sleep slice.
pub const FENCE_SLEEP_SLICE_US: u32 = 200;
/// `stallCapUs`: wait ceiling once a ring is stalled.
pub const STALL_CAP_US: u32 = 20_000;
/// `noteRingWaitLocked`: no progress for this long while stalled means hung.
pub const HUNG_AFTER_US: u64 = 5_000_000;
/// `captureStallLocked`: minimum spacing between snapshots.
pub const CAPTURE_INTERVAL_US: u64 = 5_000_000;
/// `waitRingSem`: a wait at least this long updates stall state.
pub const NOTE_THRESHOLD_US: u32 = 20_000;
/// `waitRingSem`: a failed wait at least this long captures a stall.
pub const CAPTURE_THRESHOLD_US: u32 = 100_000;
/// `submitRing`: fence-tree drain timeout.
pub const DRAIN_TIMEOUT_US: u32 = 2_000_000;
/// `submitRing`: synchronous completion spin ceiling before the stall cap.
pub const SUBMIT_SPIN_TIMEOUT_US: u32 = 4_000_000;
/// `submitRing`: BLOCKING_NAPS / 100 ms deadline rounds.
pub const SUBMIT_NAP_ROUNDS: u32 = 4;
/// `submitRing`: each non-stall interrupt nap deadline.
pub const SUBMIT_NAP_US: u32 = 100_000;

/// `captureStallLocked` call sites.
pub const CAPTURE_WHERE_WAIT_TIMEOUT: u32 = 1;
pub const CAPTURE_WHERE_GR_TARGET: u32 = 2;
pub const CAPTURE_WHERE_CE_TARGET: u32 = 3;

/// Engines with a persistent ring in this port. Video engines use the same
/// `waitRingSem` but have no stall entry and no sleepy wait; they are not
/// modelled here (see `docs/PORT-nvgsp-fifo.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    /// GR (`engine == 0`, `subSeq_`).
    Gr,
    /// CE (`engine == 1`, `ceSeq_`).
    Ce,
}

/// Wrap-safe fence comparison: `(SInt32)(value - seq) >= 0`.
#[must_use]
pub fn fence_reached(value: u32, seq: u32) -> bool {
    (value.wrapping_sub(seq) as i32) >= 0
}

/// One ring probe result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FenceRead {
    /// The semaphore was read.
    Value(u32),
    /// The read itself failed (PRAMIN/BAR1 path gone).
    MmioError,
    /// The ring is no longer handed out (closed, reset while asleep, hung).
    NoRing,
}

impl FenceRead {
    #[must_use]
    pub const fn value(self) -> Option<u32> {
        match self {
            Self::Value(v) => Some(v),
            Self::MmioError | Self::NoRing => None,
        }
    }
}

/// Re-resolve the engine's ring and read its fence semaphore.
///
/// The kernel does this on every round of `waitFenceSleep` because the lock is
/// dropped while sleeping and a reset may tear the ring down.
pub trait FenceRing {
    fn read_fence(&mut self, engine: Engine) -> FenceRead;

    /// Non-stall vector fired during the last sleep slice. Only diagnostics
    /// (`fenceWakes_`); the policy never depends on it.
    fn take_sleep_wake(&mut self, _engine: Engine) -> bool {
        false
    }
}

/// `RingStall`: stall/hang state for one shared ring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RingStall {
    pub stalled: bool,
    pub hung: bool,
    /// Semaphore value observed when the stall began.
    pub sem: u32,
    /// Microseconds since boot when the stall began.
    pub since_us: u64,
}

impl RingStall {
    /// Port of `stallCapUs`.
    ///
    /// The semaphore is read only when the answer depends on it, matching the
    /// C short-circuit (`hung || (read && v == sem)`).
    pub fn stall_cap<F: FnOnce() -> Option<u32>>(&self, timeout_us: u32, read_sem: F) -> u32 {
        if !self.stalled || timeout_us <= STALL_CAP_US {
            return timeout_us;
        }
        if self.hung {
            return STALL_CAP_US;
        }
        match read_sem() {
            Some(v) if v == self.sem => STALL_CAP_US,
            _ => timeout_us,
        }
    }

    /// Port of `noteRingWaitLocked`.
    ///
    /// Returns `Some` exactly on the transition to hung; the caller applies
    /// the recovery (GR persistence drop / CE handout stop).
    pub fn note(
        &mut self,
        reached: bool,
        sem: Option<u32>,
        now_us: u64,
    ) -> Option<StallTransition> {
        // The C code leaves `v` at zero when readRingSem fails.
        let value = sem.unwrap_or(0);
        if reached {
            if !self.stalled || value != self.sem {
                self.stalled = false;
            }
            return None;
        }
        if !self.stalled || value != self.sem {
            self.stalled = true;
            self.sem = value;
            self.since_us = now_us;
            return None;
        }
        if !self.hung && now_us.wrapping_sub(self.since_us) >= HUNG_AFTER_US {
            self.hung = true;
            return Some(StallTransition {
                sem: value,
                stalled_since_us: self.since_us,
            });
        }
        None
    }
}

/// The hung transition produced by [`RingStall::note`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StallTransition {
    pub sem: u32,
    pub stalled_since_us: u64,
}

/// What `noteRingWaitLocked` did, for diagnostics and tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    NotRequested,
    Reached,
    Missed,
}

/// Result of one `waitRingSem` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemWait {
    pub reached: bool,
    /// Last semaphore value read (0 if none).
    pub value: u32,
    /// Timeout as passed by the caller (used for the 20 ms note threshold).
    pub asked_us: u32,
    /// Timeout after `stallCapUs` (the value actually spun on).
    pub used_us: u32,
    pub elapsed_us: u64,
    pub note: NoteKind,
    /// Set when this wait hung the ring.
    pub transition: Option<StallTransition>,
    /// A failure of at least 100 ms asks for a stall capture.
    pub capture_due: bool,
}

/// Port of `waitRingSem`.
///
/// `stall` is the ring's tracker, or `None` for rings without one (client
/// channels). A `NoRing` read inside this function is treated like an MMIO
/// error: the kernel is still polling a captured `Ring`, which cannot
/// disappear while the lock is held. Re-resolution belongs to
/// [`wait_fence_sleep`].
pub fn wait_sem<C, F>(
    probe: &mut F,
    engine: Engine,
    seq: u32,
    timeout_us: u32,
    clock: &mut C,
    mut stall: Option<&mut RingStall>,
) -> SemWait
where
    C: TimeSource,
    F: FenceRing,
{
    let asked = timeout_us;
    let mut used = timeout_us;
    if let Some(tracker) = stall.as_deref_mut() {
        used = tracker.stall_cap(timeout_us, || probe.read_fence(engine).value());
    }
    let start = clock.now_us();
    let mut value = 0u32;
    let mut reached = false;
    for i in 0..=used {
        match probe.read_fence(engine) {
            FenceRead::Value(v) => {
                value = v;
                if fence_reached(v, seq) {
                    reached = true;
                    break;
                }
            }
            FenceRead::MmioError | FenceRead::NoRing => {}
        }
        if i > SEM_SPIN_YIELD_AFTER {
            clock.delay_us(1);
        }
    }
    let elapsed_us = clock.now_us().saturating_sub(start);
    let capture_due = !reached && used >= CAPTURE_THRESHOLD_US;
    let mut note = NoteKind::NotRequested;
    let mut transition = None;
    if asked >= NOTE_THRESHOLD_US {
        if let Some(tracker) = stall.as_deref_mut() {
            let sem = probe.read_fence(engine).value();
            transition = tracker.note(reached, sem, clock.now_us());
            note = if reached {
                NoteKind::Reached
            } else {
                NoteKind::Missed
            };
        }
    }
    SemWait {
        reached,
        value,
        asked_us: asked,
        used_us: used,
        elapsed_us,
        note,
        transition,
        capture_due,
    }
}

/// Result of one `waitFenceSleep` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SleepyWait {
    pub reached: bool,
    pub sleeps: u32,
    pub wakes: u32,
    /// Time spent after the 50 us head (the kernel starts its timer there).
    pub elapsed_us: u64,
}

/// Port of `waitFenceSleep`.
///
/// # Errors
///
/// [`WaitError::RingGone`] when the ring stops being handed out after a sleep
/// (reset or close); the kernel then returns `kIOReturnNotReady`.
pub fn wait_fence_sleep<C, F>(
    probe: &mut F,
    engine: Engine,
    seq: u32,
    timeout_us: u32,
    clock: &mut C,
) -> Result<SleepyWait, WaitError>
where
    C: TimeSource,
    F: FenceRing,
{
    let head = timeout_us.min(FENCE_SPIN_HEAD_US);
    let spin = wait_sem(probe, engine, seq, head, clock, None);
    if spin.reached {
        return Ok(SleepyWait {
            reached: true,
            sleeps: 0,
            wakes: 0,
            elapsed_us: spin.elapsed_us,
        });
    }

    let start = clock.now_us();
    let mut polled = 0u32;
    while polled < FENCE_POLL_WINDOW_US && polled < timeout_us {
        clock.delay_us(FENCE_POLL_STEP_US);
        polled += FENCE_POLL_STEP_US;
        match probe.read_fence(engine) {
            FenceRead::Value(v) if fence_reached(v, seq) => {
                return Ok(SleepyWait {
                    reached: true,
                    sleeps: 0,
                    wakes: 0,
                    elapsed_us: clock.now_us().saturating_sub(start),
                });
            }
            FenceRead::NoRing => return Err(WaitError::RingGone),
            FenceRead::Value(_) | FenceRead::MmioError => {}
        }
    }

    let mut sleeps = 0u32;
    let mut wakes = 0u32;
    loop {
        match probe.read_fence(engine) {
            FenceRead::Value(v) if fence_reached(v, seq) => {
                return Ok(SleepyWait {
                    reached: true,
                    sleeps,
                    wakes,
                    elapsed_us: clock.now_us().saturating_sub(start),
                });
            }
            FenceRead::NoRing => return Err(WaitError::RingGone),
            FenceRead::Value(_) | FenceRead::MmioError => {}
        }
        let elapsed = clock.now_us().saturating_sub(start);
        if elapsed >= u64::from(timeout_us) {
            return Ok(SleepyWait {
                reached: false,
                sleeps,
                wakes,
                elapsed_us: elapsed,
            });
        }
        clock.sleep_us(FENCE_SLEEP_SLICE_US);
        sleeps += 1;
        if probe.take_sleep_wake(engine) {
            wakes += 1;
        }
    }
}

/// Result of the synchronous part of `submitRing` (`7327-7342`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubmitPoll {
    pub reached: bool,
    pub value: u32,
    /// 100 ms nap rounds taken before the spin.
    pub naps: u32,
    /// Spin iterations executed.
    pub spins: u32,
    pub elapsed_us: u64,
}

/// Port of `submitRing`'s non-stall nap plus completion spin.
///
/// `spin_limit_us` is `stallCapUs(ring, 4_000_000)` from the caller. The spin
/// delays 1 us after the first 2000 iterations, exactly like the kernel.
pub fn poll_submit_fence<C, F>(
    probe: &mut F,
    engine: Engine,
    seq: u32,
    spin_limit_us: u32,
    nap_rounds: u32,
    clock: &mut C,
) -> SubmitPoll
where
    C: TimeSource,
    F: FenceRing,
{
    let start = clock.now_us();
    let mut naps = 0u32;
    for _ in 0..nap_rounds {
        if probe.read_fence(engine) == FenceRead::Value(seq) {
            break;
        }
        clock.sleep_us(SUBMIT_NAP_US);
        naps += 1;
    }
    let mut spins = 0u32;
    let mut value = 0u32;
    let mut reached = false;
    for i in 0..spin_limit_us {
        match probe.read_fence(engine) {
            FenceRead::Value(v) => {
                value = v;
                if v == seq {
                    reached = true;
                    break;
                }
            }
            FenceRead::MmioError | FenceRead::NoRing => {}
        }
        spins += 1;
        if i > 2000 {
            clock.delay_us(1);
        }
    }
    SubmitPoll {
        reached,
        value,
        naps,
        spins,
        elapsed_us: clock.now_us().saturating_sub(start),
    }
}

/// Recovery outputs produced by `ringHungLocked`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recovery {
    pub engine: Engine,
    pub sem: u32,
    pub stalled_since_us: u64,
    /// GR: the channel is given up like after an RC (`grPersistent_ = false`).
    pub gr_channel_dropped: bool,
    /// Whether `grRing()` would still hand out the ring.
    pub gr_ring_handed_out: bool,
    /// Whether `ceRing()` would still hand out the ring.
    pub ce_ring_handed_out: bool,
}

/// What one scheduler-level note did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoteOutcome {
    pub applied: NoteKind,
    pub transition: Option<StallTransition>,
    pub recovery: Option<Recovery>,
}

impl NoteOutcome {
    #[must_use]
    pub const fn not_requested() -> Self {
        Self {
            applied: NoteKind::NotRequested,
            transition: None,
            recovery: None,
        }
    }
}

/// Result of `RingScheduler::wait_fence` (`7442-7477`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FenceOutcome {
    pub reached: bool,
    /// Semaphore value reported to `completedOut` (0 when the read failed).
    pub completed: u32,
    pub sem_read_ok: bool,
    /// Timeout after the stall cap.
    pub used_us: u32,
    pub elapsed_us: u64,
    pub sleeps: u32,
    pub wakes: u32,
    pub note: NoteKind,
    pub transition: Option<StallTransition>,
    pub recovery: Option<Recovery>,
    /// Kernel would capture a stall (`timeoutUs >= 100000` path).
    pub capture_due: bool,
    /// `engine == 0`: the caller must run `stampAdvanceLocked`.
    pub advance_stamps: bool,
    /// The fence caught up with the ring sequence and `outstanding` was zeroed.
    pub outstanding_cleared: bool,
}

/// Fence wait errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitError {
    /// No ring is currently handed out for this engine.
    NoRing,
    /// The ring was torn down while a wait was sleeping.
    RingGone,
}

impl fmt::Display for WaitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRing => f.write_str("ring is not available"),
            Self::RingGone => f.write_str("ring disappeared during the wait"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for WaitError {}

/// Submission errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    /// The engine has no ring right now.
    NoRing,
    /// The payload does not fit even in an empty ring.
    NoSpace,
    /// Segment list or count invalid.
    BadArgument,
    /// A hung ring, reset window or sleep window rejects the submission.
    NotReady,
    /// The CPU stamp queue is full; the submit must not fall back to a GPU
    /// stamp (that could complete earlier work out of order).
    NoResources,
    /// The pre-submit drain fence did not land within 2 s.
    Timeout,
    /// Ring bookkeeping rejected the commit.
    Ring(RingError),
}

impl fmt::Display for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRing => f.write_str("no ring for the engine"),
            Self::NoSpace => f.write_str("submission does not fit"),
            Self::BadArgument => f.write_str("invalid submission"),
            Self::NotReady => f.write_str("ring not ready"),
            Self::NoResources => f.write_str("stamp queue full"),
            Self::Timeout => f.write_str("drain fence timed out"),
            Self::Ring(e) => write!(f, "ring error: {e}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for SubmitError {}

/// One `submitRing` state transition result (writes are the caller's job).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostSubmitOutcome {
    pub seq: u32,
    pub batch: HostBatch,
    pub drained: bool,
    pub wrapped: bool,
    /// Async submission returned without waiting (`kIOReturnSuccess`).
    pub pending: bool,
    pub drain_wait: Option<SemWait>,
    pub poll: Option<SubmitPoll>,
    pub note: NoteOutcome,
}

/// One `submitSegments` request.
#[derive(Clone, Copy, Debug)]
pub struct SegmentSubmit<'a> {
    pub engine: Engine,
    pub segments: &'a [Segment],
    pub coherent: bool,
    pub stamp: Option<GpuStamp>,
    /// `Some((slot, serial))` for a client channel, `None` for shared GR.
    pub stamp_slot: Option<(u16, u32)>,
    pub any_client_channel: bool,
    pub trusted: bool,
    pub admin: bool,
    /// `engine & 0x100` as requested (only honoured for admin callers).
    pub requested_no_wfi: bool,
}

/// One `submitSegments` state transition result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentSubmitOutcome {
    pub seq: u32,
    pub batch: SegmentBatch,
    pub no_wfi: bool,
    /// A CPU stamp was queued for this submission. Always
    /// `pending_stamp.is_some()`.
    pub cpu_stamp: bool,
    pub pending_stamp: Option<PendingStamp>,
    pub drained: bool,
    pub wrapped: bool,
    pub drain_wait: Option<SemWait>,
}

/// Stall fields the kernel reads from registers outside this crate.
#[derive(Clone, Debug, Default)]
pub struct CaptureInput {
    pub where_code: u32,
    pub want: u32,
    pub gr_diag: Vec<u32>,
    pub arena: u64,
    pub last_gr_owner: u64,
    pub arena_switches: u32,
    pub mmu_fault_events: u32,
}

/// One `NVGspControl-stall` snapshot, in the kernel's `d[]` order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StallSnapshot {
    pub where_code: u32,
    pub since_boot_ms: u32,
    pub want: u32,
    pub sem: u32,
    pub seq: u32,
    pub get: u32,
    pub put: u32,
    /// Entry at GET-1 (lo, hi) then GET-2 (lo, hi).
    pub entries_before_get: [u32; 4],
    pub gr_diag: Vec<u32>,
    pub arena: u64,
    pub last_gr_owner: u64,
    pub arena_switches: u32,
    pub async_outstanding: u32,
    pub mmu_fault_events: u32,
}

/// Rate limiter for `captureStallLocked`.
#[derive(Clone, Debug, Default)]
pub struct StallCapture {
    last_us: u64,
    captured: bool,
    pub count: u32,
}

impl StallCapture {
    /// First call always captures; later calls are at least 5 s apart.
    pub fn maybe_capture(
        &mut self,
        now_us: u64,
        input: &CaptureInput,
        ring: &Ring,
        sem: Option<u32>,
    ) -> Option<StallSnapshot> {
        if self.captured && now_us.wrapping_sub(self.last_us) < CAPTURE_INTERVAL_US {
            return None;
        }
        self.captured = true;
        self.last_us = now_us;
        self.count = self.count.saturating_add(1);
        Some(StallSnapshot {
            where_code: input.where_code,
            since_boot_ms: (now_us / 1000) as u32,
            want: input.want,
            sem: sem.unwrap_or(0),
            seq: ring.seq,
            get: ring.gpfifo.get(),
            put: ring.gpfifo.put(),
            entries_before_get: ring.gpfifo.capture_before_get(),
            gr_diag: input.gr_diag.clone(),
            arena: input.arena,
            last_gr_owner: input.last_gr_owner,
            arena_switches: input.arena_switches,
            async_outstanding: ring.outstanding,
            mmu_fault_events: input.mmu_fault_events,
        })
    }
}

/// The GR and CE rings plus the stall/hang state that wraps them.
///
/// This is deliberately not a lock: callers own serialization. Every method
/// that the kernel performs while holding `lock_` is a `&mut self` method.
#[derive(Clone, Debug)]
pub struct RingScheduler {
    pub gr: Option<Ring>,
    pub ce: Option<Ring>,
    pub gr_persistent: bool,
    pub ce_persistent: bool,
    pub gr_stall: RingStall,
    pub ce_stall: RingStall,
    /// `intrArmed_`: the non-stall vector is installed.
    pub intr_armed: bool,
    /// `vec_[kVecGrNs] != ~0U`.
    pub gr_ns_armed: bool,
    /// `vec_[kVecCeNs] != ~0U`.
    pub ce_ns_armed: bool,
    /// `inIntr_`: do not sleep inside the interrupt handler.
    pub in_intr: bool,
    pub reset_busy: bool,
    pub sleeping: bool,
    capture: StallCapture,
    recoveries: Vec<Recovery>,
    capture_pending: bool,
}

impl RingScheduler {
    #[must_use]
    pub fn new(gr: Option<Ring>, ce: Option<Ring>) -> Self {
        Self {
            gr_persistent: gr.is_some(),
            ce_persistent: ce.is_some(),
            gr,
            ce,
            gr_stall: RingStall::default(),
            ce_stall: RingStall::default(),
            intr_armed: false,
            gr_ns_armed: true,
            ce_ns_armed: true,
            in_intr: false,
            reset_busy: false,
            sleeping: false,
            capture: StallCapture::default(),
            recoveries: Vec::new(),
            capture_pending: false,
        }
    }

    #[must_use]
    pub fn gr_ring(&self) -> Option<&Ring> {
        self.gr.as_ref().filter(|_| self.gr_persistent)
    }

    #[must_use]
    pub fn ce_ring(&self) -> Option<&Ring> {
        self.ce
            .as_ref()
            .filter(|_| self.ce_persistent && !self.ce_stall.hung)
    }

    #[must_use]
    pub fn gr_ring_available(&self) -> bool {
        self.gr_ring().is_some()
    }

    #[must_use]
    pub fn ce_ring_available(&self) -> bool {
        self.ce_ring().is_some()
    }

    fn ring(&self, engine: Engine) -> Option<&Ring> {
        match engine {
            Engine::Gr => self.gr_ring(),
            Engine::Ce => self.ce_ring(),
        }
    }

    fn ring_mut(&mut self, engine: Engine) -> Option<&mut Ring> {
        match engine {
            Engine::Gr => {
                if self.gr_persistent {
                    self.gr.as_mut()
                } else {
                    None
                }
            }
            Engine::Ce => {
                if self.ce_persistent && !self.ce_stall.hung {
                    self.ce.as_mut()
                } else {
                    None
                }
            }
        }
    }

    fn stall(&self, engine: Engine) -> Option<&RingStall> {
        match engine {
            Engine::Gr => Some(&self.gr_stall),
            Engine::Ce => Some(&self.ce_stall),
        }
    }

    fn stall_mut(&mut self, engine: Engine) -> Option<&mut RingStall> {
        match engine {
            Engine::Gr => Some(&mut self.gr_stall),
            Engine::Ce => Some(&mut self.ce_stall),
        }
    }

    /// Port of `stallCapUs` for the scheduler's own rings.
    pub fn stall_cap<F: FenceRing>(&self, engine: Engine, timeout_us: u32, probe: &mut F) -> u32 {
        match self.stall(engine) {
            Some(tracker) => tracker.stall_cap(timeout_us, || probe.read_fence(engine).value()),
            None => timeout_us,
        }
    }

    /// Port of the submit gate added in 0.180.12: a hung ring, a reset window
    /// or a sleep window rejects stamped/trusted work before it reaches the
    /// ring (stage 7, `kIOReturnNotReady`).
    #[must_use]
    pub fn submit_gate(&self) -> Result<(), SubmitError> {
        if self.gr_stall.hung || self.ce_stall.hung || self.reset_busy || self.sleeping {
            Err(SubmitError::NotReady)
        } else {
            Ok(())
        }
    }

    /// Port of `noteRingWaitLocked` at scheduler level.
    pub fn note_wait<C, F>(
        &mut self,
        engine: Engine,
        reached: bool,
        probe: &mut F,
        clock: &mut C,
    ) -> NoteOutcome
    where
        C: TimeSource,
        F: FenceRing,
    {
        let sem = probe.read_fence(engine).value();
        let now = clock.now_us();
        let transition = match self.stall_mut(engine) {
            Some(tracker) => tracker.note(reached, sem, now),
            None => None,
        };
        let recovery = transition.and_then(|tr| self.apply_hang(engine, tr));
        NoteOutcome {
            applied: if reached {
                NoteKind::Reached
            } else {
                NoteKind::Missed
            },
            transition,
            recovery,
        }
    }

    fn apply_hang(&mut self, engine: Engine, tr: StallTransition) -> Option<Recovery> {
        if engine == Engine::Gr {
            // ringHungLocked: grPersistent_ = false (the channel is given up).
            self.gr_persistent = false;
        }
        let recovery = Recovery {
            engine,
            sem: tr.sem,
            stalled_since_us: tr.stalled_since_us,
            gr_channel_dropped: engine == Engine::Gr,
            gr_ring_handed_out: self.gr_ring_available(),
            ce_ring_handed_out: self.ce_ring_available(),
        };
        self.recoveries.push(recovery);
        Some(recovery)
    }

    fn apply_transition(&mut self, engine: Engine, transition: Option<StallTransition>) {
        if let Some(tr) = transition {
            let _ = self.apply_hang(engine, tr);
        }
    }

    /// Recoveries produced since the last drain, oldest first.
    #[must_use]
    pub fn recoveries(&self) -> &[Recovery] {
        &self.recoveries
    }

    pub fn take_recoveries(&mut self) -> Vec<Recovery> {
        core::mem::take(&mut self.recoveries)
    }

    #[must_use]
    pub fn capture_pending(&self) -> bool {
        self.capture_pending
    }

    pub fn take_capture_pending(&mut self) -> bool {
        core::mem::take(&mut self.capture_pending)
    }

    fn record_capture(&mut self, due: bool) {
        if due {
            self.capture_pending = true;
        }
    }

    /// Port of `waitFence` for the shared GR/CE rings.
    ///
    /// # Errors
    ///
    /// [`WaitError::NoRing`] when the engine ring is not handed out;
    /// [`WaitError::RingGone`] when a sleepy wait lost the ring.
    pub fn wait_fence<C, F>(
        &mut self,
        engine: Engine,
        seq: u32,
        timeout_us: u32,
        probe: &mut F,
        clock: &mut C,
    ) -> Result<FenceOutcome, WaitError>
    where
        C: TimeSource,
        F: FenceRing,
    {
        let ring_seq = self.ring(engine).map(|r| r.seq).ok_or(WaitError::NoRing)?;
        let used_us = self.stall_cap(engine, timeout_us, probe);
        let vector_armed = match engine {
            Engine::Gr => self.gr_ns_armed,
            Engine::Ce => self.ce_ns_armed,
        };
        let sleepy = self.intr_armed && !self.in_intr && vector_armed;

        let reached;
        let elapsed_us;
        let mut sleeps = 0;
        let mut wakes = 0;
        let mut note = NoteKind::NotRequested;
        let mut transition = None;
        let mut recovery = None;
        let mut capture_due = false;

        if sleepy {
            let w = wait_fence_sleep(probe, engine, seq, used_us, clock)?;
            // The kernel re-resolves the ring after sleeping; a reset means
            // kIOReturnNotReady even if the fence seemed to land.
            if self.ring(engine).is_none() {
                return Err(WaitError::RingGone);
            }
            reached = w.reached;
            elapsed_us = w.elapsed_us;
            sleeps = w.sleeps;
            wakes = w.wakes;
            if used_us >= NOTE_THRESHOLD_US {
                let outcome = self.note_wait(engine, reached, probe, clock);
                note = outcome.applied;
                transition = outcome.transition;
                recovery = outcome.recovery;
            }
        } else {
            let w = wait_sem(probe, engine, seq, used_us, clock, self.stall_mut(engine));
            reached = w.reached;
            elapsed_us = w.elapsed_us;
            note = w.note;
            transition = w.transition;
            capture_due = w.capture_due;
            self.record_capture(capture_due);
            if let Some(tr) = transition {
                recovery = self.apply_hang(engine, tr);
            }
        }

        let (completed, sem_read_ok) = match probe.read_fence(engine) {
            FenceRead::Value(v) => (v, true),
            FenceRead::MmioError | FenceRead::NoRing => (0, false),
        };
        let mut outstanding_cleared = false;
        if reached && sem_read_ok && completed == ring_seq {
            if let Some(ring) = self.ring_mut(engine) {
                ring.outstanding = 0;
                outstanding_cleared = true;
            }
        }

        Ok(FenceOutcome {
            reached,
            completed,
            sem_read_ok,
            used_us,
            elapsed_us,
            sleeps,
            wakes,
            note,
            transition,
            recovery,
            capture_due,
            advance_stamps: engine == Engine::Gr,
            outstanding_cleared,
        })
    }

    /// Port of `submitRing`'s scheduling half.
    ///
    /// The caller performs the actual PB/GPFIFO/USERD writes and the doorbell;
    /// this returns the exact tail, entry and sequence to write.
    ///
    /// # Errors
    ///
    /// See [`SubmitError`]. A drain timeout leaves the stall transition applied
    /// (a hung ring is dropped) but advances no PB/GPFIFO state.
    pub fn submit_host<C, F>(
        &mut self,
        engine: Engine,
        count_dwords: u32,
        async_: bool,
        clock: &mut C,
        probe: &mut F,
    ) -> Result<HostSubmitOutcome, SubmitError>
    where
        C: TimeSource,
        F: FenceRing,
    {
        let plan = self
            .ring(engine)
            .ok_or(SubmitError::NoRing)?
            .plan_host_submit(count_dwords)
            .map_err(|e| match e {
                RingError::NoSpace => SubmitError::NoSpace,
                other => SubmitError::Ring(other),
            })?;

        let mut drain_wait = None;
        if plan.drain {
            let seq = self.ring(engine).ok_or(SubmitError::NoRing)?.seq;
            let w = wait_sem(
                probe,
                engine,
                seq,
                DRAIN_TIMEOUT_US,
                clock,
                self.stall_mut(engine),
            );
            self.record_capture(w.capture_due);
            self.apply_transition(engine, w.transition);
            if !w.reached {
                return Err(SubmitError::Timeout);
            }
            drain_wait = Some(w);
        }

        let (seq, batch) = {
            let ring = self.ring_mut(engine).ok_or(SubmitError::NoRing)?;
            if plan.drain && engine == Engine::Gr {
                // submitRing resets asyncOutstanding_ only for the GR ring.
                ring.outstanding = 0;
            }
            if plan.wrap {
                ring.pb_off = 0;
            }
            let seq = ring.begin_host_submit();
            (seq, ring.build_host_batch(count_dwords, seq))
        };

        {
            let ring = self.ring_mut(engine).ok_or(SubmitError::NoRing)?;
            ring.gpfifo.push(batch.entry);
            ring.commit_host_submit(plan.bytes, async_)
                .map_err(SubmitError::Ring)?;
        }

        if async_ {
            return Ok(HostSubmitOutcome {
                seq,
                batch,
                drained: plan.drain,
                wrapped: plan.wrap,
                pending: true,
                drain_wait,
                poll: None,
                note: NoteOutcome::not_requested(),
            });
        }

        let spin_limit = self.stall_cap(engine, SUBMIT_SPIN_TIMEOUT_US, probe);
        let nap_rounds =
            if self.intr_armed && self.gr_ns_armed && !self.in_intr && engine == Engine::Gr {
                SUBMIT_NAP_ROUNDS
            } else {
                0
            };
        let poll = poll_submit_fence(probe, engine, seq, spin_limit, nap_rounds, clock);
        let note = self.note_wait(engine, poll.reached, probe, clock);

        Ok(HostSubmitOutcome {
            seq,
            batch,
            drained: plan.drain,
            wrapped: plan.wrap,
            pending: false,
            drain_wait,
            poll: Some(poll),
            note,
        })
    }

    /// Port of `submitSegments`' scheduling half, including the CPU stamp gate.
    ///
    /// # Errors
    ///
    /// See [`SubmitError`]. The queue is advanced before the full check, just
    /// like `stampAdvanceLocked(); if (tail - head >= kStampQ) NoResources`.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_segments<C, F, SF, SS>(
        &mut self,
        req: SegmentSubmit<'_>,
        queue: &mut StampQueue,
        clock: &mut C,
        probe: &mut F,
        stamp_fence: &mut SF,
        stamp_sink: &mut SS,
    ) -> Result<SegmentSubmitOutcome, SubmitError>
    where
        C: TimeSource,
        F: FenceRing,
        SF: StampFence,
        SS: StampSink,
    {
        if req.segments.is_empty() || req.segments.len() > EXEC_MAX_SEGMENTS as usize {
            return Err(SubmitError::BadArgument);
        }
        if !req.segments.iter().all(Segment::is_valid) {
            return Err(SubmitError::BadArgument);
        }
        if (req.stamp.is_some() || req.trusted) && self.submit_gate().is_err() {
            return Err(SubmitError::NotReady);
        }
        if self.ring(req.engine).is_none() {
            return Err(SubmitError::NoRing);
        }

        // 0.178.12 stamp gate: advance what has landed, then reject if the
        // CPU queue is still full. The submit must never fall back to a GPU
        // stamp in that case.
        let stamp_gate = req.stamp.is_some() && req.engine == Engine::Gr && req.any_client_channel;
        if stamp_gate {
            let enabled = self.gr_ring_available();
            queue
                .pre_submit(enabled, stamp_sink, stamp_fence)
                .map_err(|_| SubmitError::NoResources)?;
        }

        let n = req.segments.len() as u32;
        let plan = self
            .ring(req.engine)
            .ok_or(SubmitError::NoRing)?
            .plan_segments(n)
            .map_err(|e| match e {
                RingError::BadSegmentCount => SubmitError::BadArgument,
                other => SubmitError::Ring(other),
            })?;

        let mut drain_wait = None;
        if plan.drain {
            let seq = self.ring(req.engine).ok_or(SubmitError::NoRing)?.seq;
            let w = wait_sem(
                probe,
                req.engine,
                seq,
                DRAIN_TIMEOUT_US,
                clock,
                self.stall_mut(req.engine),
            );
            self.record_capture(w.capture_due);
            self.apply_transition(req.engine, w.transition);
            if !w.reached {
                return Err(SubmitError::Timeout);
            }
            drain_wait = Some(w);
        }

        let no_wfi = req.requested_no_wfi && req.admin;
        // Carrying the `GpuStamp` itself (instead of a bool derived from
        // `req.stamp.is_some()` plus a later `expect`) is what makes "a CPU
        // stamp implies a stamp" structural: no `SegmentSubmit` value can turn
        // the submit into an abort. The gated stamp is also the only source for
        // the queued `PendingStamp`, so the two cannot drift apart.
        let (seq, cpu_stamp, batch) = {
            let ring = self.ring_mut(req.engine).ok_or(SubmitError::NoRing)?;
            ring.finish_segment_plan(&plan);
            let seq = ring.begin_segment_submit();
            let cpu_stamp = req
                .stamp
                .filter(|_| req.engine == Engine::Gr && req.any_client_channel && !queue.is_full());
            let gpu_stamp = if req.stamp.is_some() && cpu_stamp.is_none() {
                req.stamp
            } else {
                None
            };
            let batch = ring
                .build_segment_batch(req.segments, req.coherent, gpu_stamp, seq, no_wfi)
                .map_err(SubmitError::Ring)?;
            (seq, cpu_stamp, batch)
        };

        let pending_stamp = cpu_stamp.map(|stamp| {
            let (slot, serial) = req.stamp_slot.unwrap_or((STAMP_SHARED_SLOT, 0));
            PendingStamp::new(stamp.value, seq, stamp.va, slot, serial)
        });

        {
            let ring = self.ring_mut(req.engine).ok_or(SubmitError::NoRing)?;
            for entry in &batch.entries {
                ring.gpfifo.push(*entry);
            }
            ring.commit_segments(n, req.coherent)
                .map_err(SubmitError::Ring)?;
        }

        // The kernel queues the CPU stamp after the ring bookkeeping. The
        // pre-submit gate guarantees room, so this cannot fail there; if a
        // caller skipped the gate, report NoResources with the ring committed.
        if let Some(pending) = pending_stamp {
            queue.push(pending).map_err(|_| SubmitError::NoResources)?;
        }

        Ok(SegmentSubmitOutcome {
            seq,
            batch,
            no_wfi,
            cpu_stamp: pending_stamp.is_some(),
            pending_stamp,
            drained: plan.drain,
            wrapped: plan.wrap,
            drain_wait,
        })
    }

    /// Port of `syncRingSeqLocked`: after a reset the counters continue from
    /// whatever the restored semaphores hold.
    pub fn sync_ring_seq<F: FenceRing>(&mut self, gr: bool, ce: bool, probe: &mut F) -> SyncReport {
        let mut report = SyncReport::default();
        if gr && self.gr_persistent {
            if let Some(v) = probe.read_fence(Engine::Gr).value() {
                if let Some(ring) = self.gr.as_mut() {
                    report.gr = Some((ring.seq, v));
                    ring.seq = v;
                }
            }
        }
        if ce && self.ce_persistent {
            if let Some(v) = probe.read_fence(Engine::Ce).value() {
                if let Some(ring) = self.ce.as_mut() {
                    report.ce = Some((ring.seq, v));
                    ring.seq = v;
                }
            }
        }
        report
    }

    /// Port of `captureStallLocked`, including the 5 s rate limit.
    pub fn capture_stall<F: FenceRing>(
        &mut self,
        now_us: u64,
        engine: Engine,
        input: CaptureInput,
        probe: &mut F,
    ) -> Option<StallSnapshot> {
        let sem = probe.read_fence(engine).value();
        let ring = match engine {
            Engine::Gr => self.gr.as_ref(),
            Engine::Ce => self.ce.as_ref(),
        }?;
        let snapshot = self.capture.maybe_capture(now_us, &input, ring, sem);
        if snapshot.is_some() {
            self.capture_pending = false;
        }
        snapshot
    }

    /// A reset brings the rings back: no stall/hang state and no reset or
    /// sleep gate. Re-establishing persistence is the caller's job, exactly
    /// like `grSetup`/`ceSetup` in the kernel.
    pub fn apply_reset(&mut self, gr_persistent: bool, ce_persistent: bool) {
        self.gr_stall = RingStall::default();
        self.ce_stall = RingStall::default();
        self.gr_persistent = gr_persistent;
        self.ce_persistent = ce_persistent;
        self.reset_busy = false;
        self.sleeping = false;
        self.capture_pending = false;
    }

    /// Number of stall snapshots taken.
    #[must_use]
    pub fn captures(&self) -> u32 {
        self.capture.count
    }
}

/// `syncRingSeqLocked` output: `(old, new)` per ring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub gr: Option<(u32, u32)>,
    pub ce: Option<(u32, u32)>,
}
