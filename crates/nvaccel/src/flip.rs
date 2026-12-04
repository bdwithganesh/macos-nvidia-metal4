//! Flip/present bookkeeping: pacing rings, classification, waiting and retry
//! policy.
//!
//! Source: `NVAccelDisplayPipe` in `NVAccelerator.cpp` - `statsReset`,
//! `statsSubmit`, `statsCopy`, `statsPublish` (551-643), `flipCallout`
//! (647-685), `ringsPassed` (694-699), `isTransactionComplete` (392-398),
//! `waitVblank` (766-785), `flipOnCopyEngine` (787-834), `copySurface`
//! (1010-1039), `surfaceMap` (498-519) and `submitTransaction` (941-1006).
//!
//! The numbers are the source's: 256-entry rings, `> 20 ms` / `> 33 ms`
//! lateness, a 100 ms "the family must not wait forever" rule and a 4 ms
//! backstop callout. The counters are kept apart exactly as the source keeps
//! them: `copies_` (the pipe's own copy count, which drives the copy-engine
//! backoff) and `stCopies_` (what the pacing ring publishes).

use crate::clock::{ms_to_ns, us_to_ns};
use crate::ports::{AcceleratorPort, FlipCopy, IoReturn, Property, RingProgress};
use crate::props;

/// Entries in the interval and latency rings (`stIntervalRing_[256]`).
pub const RING_LEN: usize = 256;
/// `stLate20_` threshold: strictly greater than 20 ms.
pub const LATE20_NS: u64 = 20_000_000;
/// `stLate33_` threshold: strictly greater than 33 ms.
pub const LATE33_NS: u64 = 33_000_000;
/// A pending transaction reads complete after this age (0.5.8 backstop).
pub const PENDING_COMPLETE_NS: u64 = 100_000_000;
/// `waitVblank` gives up after 20 ms so a lost interrupt cannot stall
/// WindowServer.
pub const VBLANK_WAIT_NS: u64 = 20_000_000;
/// Timeouts before vsync is switched off (`vblTimeouts_ > 64`).
pub const VBLANK_DISABLE_TIMEOUTS: u64 = 64;
/// First failures that are logged (`++ceFails_ <= 8`).
pub const CE_LOGGED_FAILS: u32 = 8;
/// Consecutive failures before the copy engine is retried later
/// (`ceFails_ > 32 && ceFlips_ == 0`).
pub const CE_FAILS_BEFORE_BACKOFF: u32 = 32;
/// Presented frames to wait before retrying the copy engine (`copies_ + 256`).
pub const CE_BACKOFF_COPIES: u64 = 256;
/// Async flip backstop (`clock_interval_to_deadline(4, kMillisecondScale)`).
pub const BACKSTOP_MS: u64 = 4;
/// Delay before looking again when the GPU has not finished drawing.
pub const RENDER_RETRY_MS: u64 = 2;
/// Mapped surfaces kept wired (`SurfMap surf_[6]`).
pub const SURFACE_SLOTS: usize = 6;

/// Lateness bucket for one presented frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Lateness {
    /// `gap <= 20 ms`.
    #[default]
    OnTime,
    /// `20 ms < gap <= 33 ms`.
    Late20,
    /// `gap > 33 ms`.
    Late33,
}

/// Classify a copy-to-copy interval.
#[must_use]
pub const fn classify(interval_ns: u64) -> Lateness {
    if interval_ns > LATE33_NS {
        Lateness::Late33
    } else if interval_ns > LATE20_NS {
        Lateness::Late20
    } else {
        Lateness::OnTime
    }
}

/// One presented frame as `statsCopy` sees it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CopySample {
    /// submit → copy latency (0 when no submit was pending).
    pub latency_ns: u64,
    /// previous copy → this copy (0 for the first copy after a reset).
    pub interval_ns: u64,
    /// Classification of `interval_ns`.
    pub lateness: Lateness,
}

/// `statsSubmit`/`statsCopy`/`statsReset`.
#[derive(Clone, Debug)]
pub struct PacingStats {
    /// `stSubmits_`
    pub submits: u64,
    /// `stCopies_`
    pub copies: u64,
    /// `stNoCopy_` (reset and never published)
    pub no_copy: u64,
    /// `stLastSubmit_`
    pub last_submit: u64,
    /// `stLastCopy_`
    pub last_copy: u64,
    /// `stSubmitAt_` (0 when no submit is waiting for its copy)
    pub submit_at: u64,
    /// `stSumSubmitGap_`
    pub sum_submit_gap: u64,
    /// `stMaxSubmitGap_`
    pub max_submit_gap: u64,
    /// `stSubmitGaps_`
    pub submit_gaps: u64,
    /// `stSumCopyGap_`
    pub sum_copy_gap: u64,
    /// `stMaxCopyGap_`
    pub max_copy_gap: u64,
    /// `stCopyGaps_`
    pub copy_gaps: u64,
    /// `stLate20_`
    pub late20: u64,
    /// `stLate33_`
    pub late33: u64,
    /// `stSumLat_`
    pub sum_latency: u64,
    /// `stMaxLat_`
    pub max_latency: u64,
    /// `stLatCount_`
    pub latency_count: u64,
    /// `stRingHead_`
    pub ring_head: u32,
    /// `stIntervalRing_`
    pub interval_ring: [u32; RING_LEN],
    /// `stLatencyRing_`
    pub latency_ring: [u32; RING_LEN],
}

impl Default for PacingStats {
    fn default() -> Self {
        Self::new()
    }
}

impl PacingStats {
    /// All zero, rings cleared.
    #[must_use]
    pub fn new() -> Self {
        Self {
            submits: 0,
            copies: 0,
            no_copy: 0,
            last_submit: 0,
            last_copy: 0,
            submit_at: 0,
            sum_submit_gap: 0,
            max_submit_gap: 0,
            submit_gaps: 0,
            sum_copy_gap: 0,
            max_copy_gap: 0,
            copy_gaps: 0,
            late20: 0,
            late33: 0,
            sum_latency: 0,
            max_latency: 0,
            latency_count: 0,
            ring_head: 0,
            interval_ring: [0; RING_LEN],
            latency_ring: [0; RING_LEN],
        }
    }

    /// `statsReset`.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// `statsSubmit`.
    pub fn note_submit(&mut self, now_ns: u64) {
        if self.last_submit != 0 {
            let gap = now_ns.saturating_sub(self.last_submit);
            self.sum_submit_gap = self.sum_submit_gap.saturating_add(gap);
            if gap > self.max_submit_gap {
                self.max_submit_gap = gap;
            }
            self.submit_gaps += 1;
        }
        self.last_submit = now_ns;
        self.submit_at = now_ns;
        self.submits += 1;
    }

    /// `statsCopy`.
    ///
    /// Note the source's guards: `lat` needs `stSubmitAt_ != 0` **and**
    /// `now > stSubmitAt_`; `gap` needs `stLastCopy_ != 0` and `now > stLastCopy_`.
    pub fn note_copy(&mut self, now_ns: u64) -> CopySample {
        let mut latency = 0;
        let mut interval = 0;
        if self.submit_at != 0 && now_ns > self.submit_at {
            latency = now_ns - self.submit_at;
        }
        if self.last_copy != 0 && now_ns > self.last_copy {
            interval = now_ns - self.last_copy;
        }
        if latency != 0 {
            self.sum_latency = self.sum_latency.saturating_add(latency);
            self.latency_count += 1;
            if latency > self.max_latency {
                self.max_latency = latency;
            }
        }
        let lateness = classify(interval);
        if interval != 0 {
            self.sum_copy_gap = self.sum_copy_gap.saturating_add(interval);
            self.copy_gaps += 1;
            if interval > self.max_copy_gap {
                self.max_copy_gap = interval;
            }
            if interval > LATE20_NS {
                self.late20 += 1;
            }
            if interval > LATE33_NS {
                self.late33 += 1;
            }
        }
        self.last_copy = now_ns;
        self.submit_at = 0;
        self.copies += 1;
        let index = (self.ring_head & (RING_LEN as u32 - 1)) as usize;
        self.ring_head = self.ring_head.wrapping_add(1);
        self.interval_ring[index] = clamp_u32(interval);
        self.latency_ring[index] = clamp_u32(latency);
        CopySample {
            latency_ns: latency,
            interval_ns: interval,
            lateness,
        }
    }

    /// `stSubmitGaps_ ? stSumSubmitGap_ / stSubmitGaps_ : 0`.
    #[must_use]
    pub const fn submit_avg(&self) -> u64 {
        self.sum_submit_gap
            / if self.submit_gaps == 0 {
                1
            } else {
                self.submit_gaps
            }
    }

    /// `stCopyGaps_ ? stSumCopyGap_ / stCopyGaps_ : 0`.
    #[must_use]
    pub const fn interval_avg(&self) -> u64 {
        self.sum_copy_gap
            / if self.copy_gaps == 0 {
                1
            } else {
                self.copy_gaps
            }
    }

    /// `stLatCount_ ? stSumLat_ / stLatCount_ : 0`.
    #[must_use]
    pub const fn latency_avg(&self) -> u64 {
        self.sum_latency
            / if self.latency_count == 0 {
                1
            } else {
                self.latency_count
            }
    }

    /// Ring contents as little-endian bytes (`OSData::withBytes`).
    #[must_use]
    pub fn interval_bytes(&self) -> [u8; RING_LEN * 4] {
        ring_bytes(&self.interval_ring)
    }

    /// Ring contents as little-endian bytes.
    #[must_use]
    pub fn latency_bytes(&self) -> [u8; RING_LEN * 4] {
        ring_bytes(&self.latency_ring)
    }
}

fn clamp_u32(value: u64) -> u32 {
    if value > u64::from(u32::MAX) {
        u32::MAX
    } else {
        value as u32
    }
}

fn ring_bytes(ring: &[u32; RING_LEN]) -> [u8; RING_LEN * 4] {
    let mut out = [0u8; RING_LEN * 4];
    for (i, v) in ring.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
    }
    out
}

/// A queued flip (`PendingFlip`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PendingFlip {
    /// Transaction handle (`IOAccelDisplayPipeTransaction2 *`).
    pub transaction: u64,
    /// Source descriptor handle (`IOMemoryDescriptor *`).
    pub descriptor: u64,
    /// Source row pitch.
    pub row_bytes: u64,
    /// Source allocation size.
    pub size: u64,
    /// Source pixel format.
    pub format: u32,
    /// Whether the head had GPU work queued when this flip was submitted.
    pub ring_wait: bool,
    /// GR fence target captured at submit.
    pub gr_target: u32,
    /// CE fence target captured at submit.
    pub ce_target: u32,
}

/// Result of queueing a flip.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct QueueResult {
    /// The flip that was replaced and will never be presented.
    pub dropped: Option<PendingFlip>,
    /// True when this submit started a new pending interval.
    pub started_interval: bool,
}

/// `pending_`, `pendingSince_` and the skip/empty/render-wait counters.
#[derive(Clone, Debug, Default)]
pub struct FlipQueue {
    pending: Option<PendingFlip>,
    pending_since: u64,
    /// `skippedFlips_`
    pub skipped: u64,
    /// `empty_`
    pub empty: u64,
    /// `renderWaits_`
    pub render_waits: u64,
    /// `asyncFlips_`
    pub async_flips: u64,
}

impl FlipQueue {
    /// Empty queue.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The queued flip, if any.
    #[must_use]
    pub const fn pending(&self) -> Option<&PendingFlip> {
        self.pending.as_ref()
    }

    /// `pendingSince_` (0 when nothing is pending).
    #[must_use]
    pub const fn pending_since(&self) -> u64 {
        self.pending_since
    }

    /// Queue a flip, replacing an uncopied one (a skipped frame).
    pub fn submit(&mut self, now_ns: u64, flip: PendingFlip) -> QueueResult {
        let dropped = self.pending;
        if dropped.is_some() {
            self.skipped += 1;
        }
        self.pending = Some(flip);
        let started_interval = dropped.is_none();
        if started_interval {
            self.pending_since = now_ns;
        }
        QueueResult {
            dropped,
            started_interval,
        }
    }

    /// Take the queued flip for the copy (clears `pendingSince_`).
    pub fn take(&mut self) -> Option<PendingFlip> {
        let flip = self.pending.take();
        self.pending_since = 0;
        flip
    }

    /// A copy happened (called after the copy returned).
    pub fn note_presented(&mut self) {
        self.async_flips += 1;
    }

    /// `++empty_`: the surface already is the scan-out memory.
    pub fn note_empty(&mut self) {
        self.empty += 1;
    }

    /// `++renderWaits_`: the GPU had not finished the surface yet.
    pub fn note_render_wait(&mut self) {
        self.render_waits += 1;
    }

    /// `isTransactionComplete` for the pending transaction: the family must not
    /// wait forever, so a transaction older than 100 ms reads complete.
    #[must_use]
    pub fn pending_complete(&self, now_ns: u64) -> bool {
        self.pending_since != 0 && now_ns.saturating_sub(self.pending_since) > PENDING_COMPLETE_NS
    }
}

/// Copy-engine flip policy (`ceFlip_`, `ceFails_`, `ceFlips_`, `ceRetryAt_`).
#[derive(Clone, Debug)]
pub struct CopyEnginePolicy {
    /// `ceFlip_ == 1`.
    pub enabled: bool,
    /// `ceFlips_`
    pub flips: u64,
    /// `ceFails_`
    pub fails: u32,
    /// `ceRetryAt_` (0 = no backoff)
    pub retry_at: u64,
    /// `ceLastErr_`
    pub last_error: IoReturn,
    /// Numeric code the shim reported for `last_error`, when it knows one.
    pub last_error_raw: Option<u32>,
}

impl Default for CopyEnginePolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            flips: 0,
            fails: 0,
            retry_at: 0,
            last_error: IoReturn::Success,
            last_error_raw: Some(0),
        }
    }
}

/// What `on_failure` decided.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CeFailure {
    /// Log this failure (`++ceFails_ <= 8`).
    pub logged: bool,
    /// A backoff was armed for this presented-frame count.
    pub retry_at: Option<u64>,
}

impl CopyEnginePolicy {
    /// `ceFlip_` starts at 1 and is only cleared by `nvaccel-ceflip=0`.
    #[must_use]
    pub fn latest(nvram: Option<bool>) -> Self {
        Self {
            enabled: nvram.unwrap_or(true),
            ..Self::default()
        }
    }

    /// The backoff gate: `if (ceRetryAt_ && copies_ < ceRetryAt_) return false;`
    #[must_use]
    pub const fn attempt_allowed(&self, copies: u64) -> bool {
        !(self.retry_at != 0 && copies < self.retry_at)
    }

    /// A successful `nvgsp-flip-copy`: clears the failure state.
    pub fn on_success(&mut self) {
        self.flips += 1;
        self.retry_at = 0;
        self.fails = 0;
        self.last_error = IoReturn::Success;
        self.last_error_raw = Some(0);
    }

    /// A failed `nvgsp-flip-copy`.
    pub fn on_failure(&mut self, copies: u64, error: IoReturn) -> CeFailure {
        self.last_error = error;
        self.last_error_raw = error.raw();
        self.fails += 1;
        let logged = self.fails <= CE_LOGGED_FAILS;
        let mut retry_at = None;
        if self.fails > CE_FAILS_BEFORE_BACKOFF && self.flips == 0 {
            self.retry_at = copies.saturating_add(CE_BACKOFF_COPIES);
            self.fails = 0;
            retry_at = Some(self.retry_at);
        }
        CeFailure { logged, retry_at }
    }

    /// Let the shim supply the numeric `IOReturn` it actually saw
    /// (`NVAccelerator-flip-ce-last-err`).
    pub fn set_last_error_raw(&mut self, code: u32) {
        self.last_error_raw = Some(code);
    }

    /// The code that will be published.
    #[must_use]
    pub fn last_error_code(&self) -> u32 {
        self.last_error_raw
            .unwrap_or(crate::ports::UNKNOWN_IORETURN)
    }
}

/// Vblank wait accounting (`vblWaits_`, `vblTimeouts_`, `vsync_`).
#[derive(Clone, Debug, Default)]
pub struct VblankAccount {
    /// `vsync_ == 1`.
    pub enabled: bool,
    /// `setupVsync()` already ran.
    pub setup_done: bool,
    /// `vblWaits_`
    pub waits: u64,
    /// `vblTimeouts_`
    pub timeouts: u64,
}

impl VblankAccount {
    /// Nothing set up yet (`vsync_ == -1`).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `setupVsync`: false turns vsync off for the session.
    pub fn setup(&mut self, registered: bool) {
        self.setup_done = true;
        self.enabled = registered;
    }

    /// `waitVblank` entry: false means "do not wait at all".
    #[must_use]
    pub const fn begin_wait(&self) -> bool {
        self.enabled
    }

    /// One wait finished. Returns true when the source has just switched vsync
    /// off because the vblank source never fires.
    pub fn finish_wait(&mut self, timed_out: bool) -> bool {
        if timed_out {
            self.timeouts += 1;
        }
        self.waits += 1;
        if self.timeouts > VBLANK_DISABLE_TIMEOUTS && self.timeouts * 2 > self.waits {
            self.enabled = false;
            return true;
        }
        false
    }
}

/// Signed sequence comparison, as `(SInt32)(done - target) >= 0`.
#[must_use]
pub const fn seq_reached(done: u32, target: u32) -> bool {
    done.wrapping_sub(target) as i32 >= 0
}

/// `ringsPassed`: has everything queued when the flip was queued finished?
///
/// A missing `nvgsp-ring-progress` means "no GPU state (reset)", which must not
/// hold the screen.
#[must_use]
pub fn rings_passed(
    ring_wait: bool,
    progress: Option<RingProgress>,
    gr_target: u32,
    ce_target: u32,
) -> bool {
    if !ring_wait {
        return true;
    }
    match progress {
        None => true,
        Some(p) => seq_reached(p.gr_done, gr_target) && seq_reached(p.ce_done, ce_target),
    }
}

/// Surface mapping cache decision.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CacheAction {
    /// Already mapped; `used` was refreshed.
    Hit {
        /// Slot index.
        slot: usize,
    },
    /// Map into this slot, dropping the previous occupant if any.
    Map {
        /// Slot index.
        slot: usize,
        /// Descriptor that was evicted from the slot.
        evicted: Option<u64>,
    },
}

/// The `SurfMap surf_[6]` least-recently-used cache.
///
/// The source picks the slot with the smallest `used` counter and only evicts it
/// when it is occupied; the first candidate is slot 0 because the comparison is
/// strict (`e.used < slot->used`).
#[derive(Clone, Debug)]
pub struct SurfaceLru<const N: usize = SURFACE_SLOTS> {
    slots: [(u64, u64); N],
    tick: u64,
}

impl<const N: usize> Default for SurfaceLru<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> SurfaceLru<N> {
    /// All slots empty, `used == 0`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: [(0, 0); N],
            tick: 0,
        }
    }

    /// `surfaceMap`'s search: refresh a hit, otherwise choose the LRU slot.
    pub fn touch(&mut self, descriptor: u64) -> CacheAction {
        let mut slot = 0;
        for (i, (id, used)) in self.slots.iter().enumerate() {
            if *id == descriptor && descriptor != 0 {
                self.tick += 1;
                let refreshed = self.tick;
                self.slots[i].1 = refreshed;
                return CacheAction::Hit { slot: i };
            }
            if *used < self.slots[slot].1 {
                slot = i;
            }
        }
        self.tick += 1;
        let evicted = if self.slots[slot].0 != 0 {
            Some(self.slots[slot].0)
        } else {
            None
        };
        self.slots[slot] = (descriptor, self.tick);
        CacheAction::Map { slot, evicted }
    }

    /// Slot contents (descriptor, last-use tick).
    #[must_use]
    pub const fn slot(&self, index: usize) -> (u64, u64) {
        self.slots[index]
    }

    /// How many slots hold a descriptor.
    #[must_use]
    pub fn resident(&self) -> usize {
        self.slots.iter().filter(|(id, _)| *id != 0).count()
    }
}

/// Row/width counts for one CPU copy.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CopyPlan {
    /// Rows to copy.
    pub rows: u32,
    /// Bytes per row.
    pub width_bytes: u32,
}

/// `copySurface`'s clamping chain.
///
/// `surface_len` is the mapped surface length; `None` means the source is the
/// framebuffer resource itself, where the source uses `size`.
#[must_use]
pub fn plan_copy(
    row_bytes: u64,
    size: u64,
    fb_row_bytes: u32,
    fb_height: u32,
    fb_width_bytes: u32,
    map_len: u64,
    surface_len: Option<u64>,
) -> Option<CopyPlan> {
    if row_bytes == 0 || fb_row_bytes == 0 || map_len == 0 {
        return None;
    }
    let mut rows = fb_height;
    if row_bytes.saturating_mul(u64::from(rows)) > size {
        rows = (size / row_bytes) as u32;
    }
    let width_bytes = if row_bytes < u64::from(fb_width_bytes) {
        row_bytes as u32
    } else {
        fb_width_bytes
    };
    if u64::from(fb_row_bytes) * u64::from(rows) > map_len {
        rows = (map_len / u64::from(fb_row_bytes)) as u32;
    }
    let have = surface_len.unwrap_or(size);
    if row_bytes * u64::from(rows) > have {
        rows = (have / row_bytes) as u32;
    }
    Some(CopyPlan { rows, width_bytes })
}

/// Build the `NVGspFlipCopy` the pipe hands to `nvgsp-flip-copy`.
#[must_use]
pub fn flip_copy(
    descriptor: u64,
    row_bytes: u64,
    rows: u32,
    width_bytes: u32,
    destination_bus: u64,
    destination_row_bytes: u32,
) -> FlipCopy {
    FlipCopy {
        version: 1,
        rows,
        src: descriptor,
        src_offset: 0,
        src_row_bytes: row_bytes as u32,
        width_bytes,
        dst_bus: destination_bus,
        dst_row_bytes: destination_row_bytes,
    }
}

/// The pipe's published state and counters.
///
/// This is `NVAccelDisplayPipe`'s statistics half: everything `statsPublish`
/// reads, plus the copy engine and the vblank accounting that feed it.
#[derive(Clone, Debug)]
pub struct Presenter {
    /// Pacing rings and aggregates.
    pub stats: PacingStats,
    /// Queued/skipped/empty bookkeeping.
    pub queue: FlipQueue,
    /// Copy-engine policy.
    pub ce: CopyEnginePolicy,
    /// Vblank accounting.
    pub vblank: VblankAccount,
    /// `copies_` (the pipe's own count, not `stCopies_`).
    pub copies: u64,
    /// Accumulated copy time (`copyTicks_`).
    pub copy_ns: u64,
    /// `lastFormat_`
    pub last_format: u32,
    /// `foreign_`: the pipe does not own the flip statistics.
    pub foreign: bool,
    /// `apBus_`: the scan-out aperture's physical address.
    pub ap_bus: u64,
    /// `fbRowBytes_`
    pub fb_row_bytes: u32,
    /// `fbWidthBytes_`
    pub fb_width_bytes: u32,
    /// `fbHeight_`
    pub fb_height: u32,
    /// `gammaSets_`
    pub gamma_sets: u64,
    /// `gammaFails_`
    pub gamma_fails: u64,
    /// `gammaLast_`
    pub gamma_last: IoReturn,
    /// Numeric code for `gamma_last`, when the shim knows one.
    pub gamma_last_raw: Option<u32>,
    /// `colorOther_`
    pub color_other: u64,
    /// Surface mapping cache.
    pub surfaces: SurfaceLru,
}

impl Default for Presenter {
    fn default() -> Self {
        Self::new()
    }
}

impl Presenter {
    /// Fresh pipe state (`init`).
    #[must_use]
    pub fn new() -> Self {
        Self {
            stats: PacingStats::new(),
            queue: FlipQueue::new(),
            ce: CopyEnginePolicy::default(),
            vblank: VblankAccount::new(),
            copies: 0,
            copy_ns: 0,
            last_format: 0,
            foreign: false,
            ap_bus: 0,
            fb_row_bytes: 0,
            fb_width_bytes: 0,
            fb_height: 0,
            gamma_sets: 0,
            gamma_fails: 0,
            gamma_last: IoReturn::Success,
            gamma_last_raw: Some(0),
            color_other: 0,
            surfaces: SurfaceLru::<SURFACE_SLOTS>::new(),
        }
    }

    /// `statsSubmit`.
    pub fn note_submit(&mut self, now_ns: u64) {
        self.stats.note_submit(now_ns);
    }

    /// Let the shim supply the numeric `IOReturn` of `nvgsp-gamma-set`.
    pub fn set_gamma_last_raw(&mut self, code: u32) {
        self.gamma_last_raw = Some(code);
    }

    /// Record a `nvgsp-gamma-set` result.
    pub fn note_gamma(&mut self, result: IoReturn) {
        self.gamma_last = result;
        self.gamma_last_raw = result.raw();
        if result.is_success() {
            self.gamma_sets += 1;
        } else {
            self.gamma_fails += 1;
        }
    }

    /// `copySurface`'s tail (`++copies_`, format log gate) followed by
    /// `statsCopy`.
    pub fn note_presented(&mut self, now_ns: u64, format: u32) -> CopySample {
        self.copies += 1;
        if format != self.last_format || (self.copies & 1023) == 0 {
            self.last_format = format;
        }
        self.stats.note_copy(now_ns)
    }

    /// `statsPublish`, in the source's order and with its types.
    pub fn publish(&self, port: &mut impl AcceleratorPort) {
        if self.foreign {
            port.publish(Property::u64(props::FLIP_COPIES_FOREIGN, self.stats.copies));
            return;
        }
        port.publish(Property::u64(props::FLIP_SUBMITS, self.stats.submits));
        port.publish(Property::u64(props::FLIP_COPIES, self.stats.copies));
        port.publish(Property::u64(props::FLIP_SKIPPED, self.queue.skipped));
        port.publish(Property::u64(
            props::FLIP_RENDER_WAITS,
            self.queue.render_waits,
        ));
        port.publish(Property::u64(props::FLIP_ASYNC, self.queue.async_flips));
        port.publish(Property::u64(props::FLIP_CE, self.ce.flips));
        port.publish(Property::u64(
            props::FLIP_CE_FAILS,
            u64::from(self.ce.fails),
        ));
        port.publish(Property::u64(props::FLIP_CE_RETRY_AT, self.ce.retry_at));
        port.publish(Property::u32(
            props::FLIP_CE_LAST_ERR,
            self.ce.last_error_code(),
        ));
        port.publish(Property::u64(props::FLIP_APBUS, self.ap_bus));
        port.publish(Property::u32(props::FLIP_FB_ROWBYTES, self.fb_row_bytes));
        port.publish(Property::u32(
            props::FLIP_FB_WIDTHBYTES,
            self.fb_width_bytes,
        ));
        port.publish(Property::u32(props::FLIP_FB_HEIGHT, self.fb_height));
        port.publish(Property::u64(props::FLIP_EMPTY, self.queue.empty));
        port.publish(Property::u64(props::GAMMA_SETS, self.gamma_sets));
        port.publish(Property::u64(props::GAMMA_FAILS, self.gamma_fails));
        port.publish(Property::u32(
            props::GAMMA_LAST,
            self.gamma_last_raw
                .unwrap_or(crate::ports::UNKNOWN_IORETURN),
        ));
        port.publish(Property::u64(props::COLOR_OTHER, self.color_other));
        port.publish(Property::u64(
            props::FLIP_SUBMIT_AVG_NS,
            self.stats.submit_avg(),
        ));
        port.publish(Property::u64(
            props::FLIP_SUBMIT_MAX_NS,
            self.stats.max_submit_gap,
        ));
        port.publish(Property::u64(
            props::FLIP_INTERVAL_AVG_NS,
            self.stats.interval_avg(),
        ));
        port.publish(Property::u64(
            props::FLIP_INTERVAL_MAX_NS,
            self.stats.max_copy_gap,
        ));
        port.publish(Property::u64(props::FLIP_LATE20, self.stats.late20));
        port.publish(Property::u64(props::FLIP_LATE33, self.stats.late33));
        port.publish(Property::u64(
            props::FLIP_LATENCY_AVG_NS,
            self.stats.latency_avg(),
        ));
        port.publish(Property::u64(
            props::FLIP_LATENCY_MAX_NS,
            self.stats.max_latency,
        ));
        port.publish(Property::u64(props::FLIP_VBL_WAITS, self.vblank.waits));
        port.publish(Property::u64(
            props::FLIP_VBL_TIMEOUTS,
            self.vblank.timeouts,
        ));
        let intervals = self.stats.interval_bytes();
        port.publish(Property::data(props::FLIP_INTERVALS, &intervals));
        let latencies = self.stats.latency_bytes();
        port.publish(Property::data(props::FLIP_LATENCIES, &latencies));
    }

    /// Async-flip backstop delay.
    #[must_use]
    pub const fn backstop_ns() -> u64 {
        ms_to_ns(BACKSTOP_MS)
    }

    /// Render-retry delay, used when the GPU has not finished the surface.
    #[must_use]
    pub const fn render_retry_ns() -> u64 {
        ms_to_ns(RENDER_RETRY_MS)
    }

    /// Vblank wait budget.
    #[must_use]
    pub const fn vblank_wait_ns() -> u64 {
        us_to_ns(20_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockPort;

    fn ms(v: u64) -> u64 {
        ms_to_ns(v)
    }

    #[test]
    fn classification_boundaries_are_strict() {
        assert_eq!(classify(0), Lateness::OnTime);
        assert_eq!(classify(LATE20_NS), Lateness::OnTime);
        assert_eq!(classify(LATE20_NS + 1), Lateness::Late20);
        assert_eq!(classify(LATE33_NS), Lateness::Late20);
        assert_eq!(classify(LATE33_NS + 1), Lateness::Late33);
        assert_eq!(classify(u64::MAX), Lateness::Late33);
    }

    #[test]
    fn golden_pacing_sequence() {
        let mut s = PacingStats::new();
        // First submit: no gap, no previous.
        s.note_submit(ms(1_000));
        assert_eq!(s.submits, 1);
        assert_eq!(s.submit_gaps, 0);
        assert_eq!(s.submit_at, ms(1_000));

        // Copy 5 ms later: latency 5 ms, no interval (first copy).
        let c = s.note_copy(ms(1_005));
        assert_eq!(c.latency_ns, ms(5));
        assert_eq!(c.interval_ns, 0);
        assert_eq!(c.lateness, Lateness::OnTime);
        assert_eq!(s.copies, 1);
        assert_eq!(s.latency_count, 1);
        assert_eq!(s.copy_gaps, 0);
        assert_eq!(s.submit_at, 0);

        // Submit at 1016, copy at 1020: latency 4 ms, interval 15 ms.
        s.note_submit(ms(1_016));
        let c = s.note_copy(ms(1_020));
        assert_eq!(c.latency_ns, ms(4));
        assert_eq!(c.interval_ns, ms(15));
        assert_eq!(s.submit_gaps, 1);
        assert_eq!(s.sum_submit_gap, ms(16));
        assert_eq!(s.max_submit_gap, ms(16));

        // 25 ms interval: late20 but not late33.
        s.note_submit(ms(1_030));
        let c = s.note_copy(ms(1_045));
        assert_eq!(c.interval_ns, ms(25));
        assert_eq!(c.lateness, Lateness::Late20);
        assert_eq!(s.late20, 1);
        assert_eq!(s.late33, 0);
        assert_eq!(s.max_copy_gap, ms(25));

        // 40 ms interval: late33 as well.
        s.note_submit(ms(1_050));
        let c = s.note_copy(ms(1_085));
        assert_eq!(c.interval_ns, ms(40));
        assert_eq!(c.lateness, Lateness::Late33);
        assert_eq!(s.late20, 2);
        assert_eq!(s.late33, 1);
        assert_eq!(s.max_copy_gap, ms(40));

        assert_eq!(s.submits, 4);
        assert_eq!(s.copies, 4);
        assert_eq!(s.sum_latency, ms(5) + ms(4) + ms(15) + ms(35));
        assert_eq!(s.latency_avg(), s.sum_latency / 4);
        // Submit gaps: 1016-1000 = 16, 1030-1016 = 14, 1050-1030 = 20.
        assert_eq!(s.sum_submit_gap, ms(16) + ms(14) + ms(20));
        assert_eq!(s.submit_avg(), (ms(16) + ms(14) + ms(20)) / 3);
        assert_eq!(s.interval_avg(), (ms(15) + ms(25) + ms(40)) / 3);
    }

    #[test]
    fn zero_gap_and_zero_latency_are_not_counted() {
        let mut s = PacingStats::new();
        s.note_submit(ms(10));
        // Same timestamp: `now > stSubmitAt_` is false, so no latency sample.
        let c = s.note_copy(ms(10));
        assert_eq!(c.latency_ns, 0);
        assert_eq!(s.latency_count, 0);
        assert_eq!(s.sum_latency, 0);
        // A copy without a submit has no latency at all.
        let c = s.note_copy(ms(20));
        assert_eq!(c.latency_ns, 0);
        assert_eq!(c.interval_ns, ms(10));
        assert_eq!(s.latency_count, 0);
        // A second copy at the same time has no interval.
        let c = s.note_copy(ms(20));
        assert_eq!(c.interval_ns, 0);
        assert_eq!(s.copy_gaps, 1);
    }

    #[test]
    fn ring_wraps_after_256_entries() {
        let mut s = PacingStats::new();
        let mut now = 0u64;
        for i in 0..(RING_LEN as u64 + 3) {
            now += ms(10);
            s.note_submit(now);
            now += ms(i + 1); // 1..259 ms intervals
            s.note_copy(now);
        }
        assert_eq!(s.ring_head as usize, RING_LEN + 3);
        // Index 0..2 were overwritten by entries 256..258.
        for (k, index) in [0usize, 1, 2].iter().enumerate() {
            let entry = RING_LEN + k;
            // Entry i submits at T, then copies (i + 1) ms later, so the
            // interval is 10 ms + (i + 1) ms.
            assert_eq!(s.interval_ring[*index], (entry as u32 + 11) * 1_000_000);
        }
        // Index 3 still holds entry 3.
        assert_eq!(s.interval_ring[3], 14_000_000);
        assert_eq!(s.latency_ring[0], 257_000_000);
    }

    #[test]
    fn ring_values_are_clamped_to_u32() {
        let mut s = PacingStats::new();
        s.note_copy(1);
        s.note_copy(u64::MAX);
        // index 1 holds the huge interval
        assert_eq!(s.interval_ring[1], u32::MAX);
        assert_eq!(s.late20, 1);
        assert_eq!(s.late33, 1);
        assert_eq!(s.interval_bytes()[4..8], u32::MAX.to_le_bytes());
    }

    #[test]
    fn reset_clears_everything() {
        let mut s = PacingStats::new();
        s.note_submit(5);
        s.note_copy(6);
        s.note_submit(7);
        s.note_copy(8);
        s.reset();
        assert_eq!(s.submits, 0);
        assert_eq!(s.copies, 0);
        assert_eq!(s.ring_head, 0);
        assert_eq!(s.interval_ring, [0u32; RING_LEN]);
        assert!(s.interval_bytes().iter().all(|b| *b == 0));
    }

    #[test]
    fn averages_are_zero_without_samples() {
        let s = PacingStats::new();
        assert_eq!(s.submit_avg(), 0);
        assert_eq!(s.interval_avg(), 0);
        assert_eq!(s.latency_avg(), 0);
    }

    #[test]
    fn queue_replaces_and_counts_a_skip() {
        let mut q = FlipQueue::new();
        let f1 = PendingFlip {
            transaction: 1,
            descriptor: 0x100,
            row_bytes: 15360,
            size: 33_177_600,
            format: 0x4247_5241,
            ring_wait: true,
            gr_target: 10,
            ce_target: 20,
        };
        let r = q.submit(ms(1), f1);
        assert!(r.started_interval);
        assert!(r.dropped.is_none());
        assert_eq!(q.pending_since(), ms(1));

        let f2 = PendingFlip {
            transaction: 2,
            descriptor: 0x200,
            ..f1
        };
        let r = q.submit(ms(2), f2);
        assert!(!r.started_interval, "the interval keeps running");
        assert_eq!(r.dropped.map(|d| d.transaction), Some(1));
        assert_eq!(q.skipped, 1);
        assert_eq!(q.pending_since(), ms(1));

        assert_eq!(q.take().map(|f| f.transaction), Some(2));
        assert_eq!(q.pending_since(), 0);
        assert!(!q.pending_complete(u64::MAX));
    }

    #[test]
    fn pending_transaction_reads_complete_after_100ms() {
        let mut q = FlipQueue::new();
        assert!(!q.pending_complete(ms(1_000)), "nothing pending");
        let _ = q.submit(
            ms(1_000),
            PendingFlip {
                transaction: 1,
                descriptor: 1,
                row_bytes: 4,
                size: 4,
                format: 0,
                ring_wait: false,
                gr_target: 0,
                ce_target: 0,
            },
        );
        assert!(!q.pending_complete(ms(1_100)), "not strictly older");
        assert!(q.pending_complete(ms(1_100) + 1));
    }

    #[test]
    fn empty_and_render_waits_are_counted() {
        let mut q = FlipQueue::new();
        q.note_empty();
        q.note_empty();
        q.note_render_wait();
        q.note_presented();
        assert_eq!(q.empty, 2);
        assert_eq!(q.render_waits, 1);
        assert_eq!(q.async_flips, 1);
    }

    #[test]
    fn copy_engine_backoff_after_33_failures() {
        let mut ce = CopyEnginePolicy::latest(None);
        assert!(ce.enabled);
        assert!(ce.attempt_allowed(0));
        let mut logged = 0;
        for i in 0..CE_FAILS_BEFORE_BACKOFF {
            let f = ce.on_failure(100, IoReturn::IoError);
            if f.logged {
                logged += 1;
            }
            assert!(f.retry_at.is_none(), "no backoff at failure {}", i + 1);
        }
        assert_eq!(logged, CE_LOGGED_FAILS);
        assert_eq!(ce.fails, CE_FAILS_BEFORE_BACKOFF);
        // The 33rd consecutive failure arms the backoff.
        let f = ce.on_failure(100, IoReturn::IoError);
        assert_eq!(f.retry_at, Some(100 + CE_BACKOFF_COPIES));
        assert!(!f.logged);
        assert_eq!(ce.fails, 0, "the counter is cleared when the backoff arms");
        assert_eq!(ce.retry_at, 356);
        assert!(!ce.attempt_allowed(355));
        assert!(ce.attempt_allowed(356));
        assert_eq!(ce.last_error, IoReturn::IoError);
    }

    #[test]
    fn backoff_never_arms_once_a_flip_succeeded() {
        let mut ce = CopyEnginePolicy::latest(None);
        ce.on_success();
        for _ in 0..100 {
            assert!(ce.on_failure(0, IoReturn::Timeout).retry_at.is_none());
        }
        assert_eq!(ce.retry_at, 0);
        assert!(ce.attempt_allowed(0));
        // A later success clears the failure streak.
        ce.on_success();
        assert_eq!(ce.fails, 0);
        assert_eq!(ce.flips, 2);
    }

    #[test]
    fn ce_flip_is_disabled_by_nvram() {
        let ce = CopyEnginePolicy::latest(Some(false));
        assert!(!ce.enabled);
        assert!(CopyEnginePolicy::latest(Some(true)).enabled);
    }

    #[test]
    fn vblank_accounting_disables_a_dead_source() {
        let mut v = VblankAccount::new();
        assert!(!v.begin_wait(), "not set up yet");
        v.setup(true);
        assert!(v.begin_wait());

        // 65 timeouts with no successful wait: timeouts * 2 > waits.
        let mut disabled = false;
        for _ in 0..=VBLANK_DISABLE_TIMEOUTS {
            disabled = v.finish_wait(true);
        }
        assert!(disabled, "vsync must switch off");
        assert!(!v.enabled);
        assert_eq!(v.timeouts, 65);
        assert_eq!(v.waits, 65);
    }

    #[test]
    fn vblank_alternating_timeouts_disable_the_source() {
        let mut v = VblankAccount::new();
        v.setup(true);
        // One timeout, one success: at the 65th timeout `timeouts * 2 > waits`
        // becomes true (130 > 129) and vsync switches off.
        let mut disabled_at = None;
        for i in 0..200u64 {
            if v.finish_wait(true) {
                disabled_at = Some(i + 1);
                break;
            }
            assert!(!v.finish_wait(false));
        }
        assert_eq!(disabled_at, Some(65), "disables at the 65th timeout");
        assert!(!v.enabled);
    }

    #[test]
    fn vblank_stays_on_when_twice_as_many_waits_succeed() {
        let mut v = VblankAccount::new();
        v.setup(true);
        // Two successes per timeout keeps `timeouts * 2 <= waits`.
        for _ in 0..200 {
            assert!(!v.finish_wait(true));
            assert!(!v.finish_wait(false));
            assert!(!v.finish_wait(false));
        }
        assert!(v.enabled);
        assert_eq!(v.timeouts, 200);
        assert_eq!(v.waits, 600);
    }

    #[test]
    fn vblank_needs_both_conditions_to_disable() {
        let mut v = VblankAccount::new();
        v.setup(true);
        // 64 timeouts and 64 waits: `> 64` is false.
        for _ in 0..VBLANK_DISABLE_TIMEOUTS {
            assert!(!v.finish_wait(true));
        }
        assert!(v.enabled);
        // One more timeout makes both conditions true.
        assert!(v.finish_wait(true));
        assert!(!v.enabled);
    }

    #[test]
    fn vblank_setup_failure_keeps_vsync_off() {
        let mut v = VblankAccount::new();
        v.setup(false);
        assert!(v.setup_done);
        assert!(!v.begin_wait());
        // No wait is counted, so nothing can re-enable it.
        assert!(!v.finish_wait(true));
        assert_eq!(v.waits, 1);
    }

    #[test]
    fn sequence_comparison_wraps_signed() {
        assert!(seq_reached(10, 10));
        assert!(seq_reached(11, 10));
        assert!(!seq_reached(9, 10));
        // Wrapped 32-bit counter: 5 is "after" 0xfffffff0.
        assert!(seq_reached(5, 0xffff_fff0));
        assert!(!seq_reached(0xffff_fff0, 5));
        // Exactly half the space apart is "behind".
        assert!(!seq_reached(0x8000_0000, 0));
    }

    #[test]
    fn rings_passed_holds_until_both_rings_catch_up() {
        let p = RingProgress {
            gr_submitted: 100,
            gr_done: 90,
            ce_submitted: 50,
            ce_done: 50,
        };
        assert!(rings_passed(false, Some(p), 100, 50));
        assert!(!rings_passed(true, Some(p), 100, 50));
        assert!(!rings_passed(true, Some(p), 91, 50));
        assert!(rings_passed(true, Some(p), 90, 50));
        // No GPU state (reset): do not hold the screen.
        assert!(rings_passed(true, None, 100, 50));
        let p = RingProgress {
            gr_done: 90,
            ce_done: 40,
            ..p
        };
        assert!(!rings_passed(true, Some(p), 90, 50));
    }

    #[test]
    fn surface_cache_hits_and_evicts_least_recently_used() {
        let mut c = SurfaceLru::<SURFACE_SLOTS>::new();
        for i in 1..=SURFACE_SLOTS as u64 {
            match c.touch(i) {
                CacheAction::Map { slot, evicted } => {
                    assert_eq!(slot, (i - 1) as usize);
                    assert_eq!(evicted, None);
                }
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(c.resident(), SURFACE_SLOTS);
        // A hit refreshes the slot.
        assert_eq!(c.touch(1), CacheAction::Hit { slot: 0 });
        // Slot 1 is now the least recently used.
        match c.touch(99) {
            CacheAction::Map { slot, evicted } => {
                assert_eq!(slot, 1);
                assert_eq!(evicted, Some(2));
            }
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(c.slot(1).0, 99);
        assert_eq!(c.touch(99), CacheAction::Hit { slot: 1 });
    }

    #[test]
    fn surface_cache_first_eviction_is_slot_zero() {
        let mut c = SurfaceLru::<SURFACE_SLOTS>::new();
        for i in 1..=SURFACE_SLOTS as u64 {
            let _ = c.touch(i);
        }
        match c.touch(77) {
            CacheAction::Map { slot, evicted } => {
                assert_eq!(slot, 0);
                assert_eq!(evicted, Some(1));
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn copy_plan_clamps_rows_to_the_smaller_dimension() {
        // 4K BGRA: 3840 * 4 = 15360 bytes per row, 2160 rows.
        let plan =
            plan_copy(15360, 33_177_600, 15360, 2160, 15360, 33_177_600, None).expect("plan");
        assert_eq!(plan.rows, 2160);
        assert_eq!(plan.width_bytes, 15360);

        // A surface with a shorter pitch limits the bytes per row.
        let plan = plan_copy(8192, 33_177_600, 15360, 2160, 15360, 33_177_600, None).unwrap();
        assert_eq!(plan.width_bytes, 8192);

        // A smaller surface limits the rows.
        let plan = plan_copy(
            15360,
            33_177_600,
            15360,
            2160,
            15360,
            33_177_600,
            Some(15360 * 100),
        )
        .unwrap();
        assert_eq!(plan.rows, 100);

        // The map length limits the rows before the surface length does.
        let plan = plan_copy(
            15360,
            33_177_600,
            15360,
            2160,
            15360,
            15360 * 10,
            Some(15360 * 100),
        )
        .unwrap();
        assert_eq!(plan.rows, 10);

        // The size limits the rows before either.
        let plan = plan_copy(15360, 15360 * 5, 15360, 2160, 15360, 15360 * 100, None).unwrap();
        assert_eq!(plan.rows, 5);

        // Degenerate inputs return no plan at all.
        assert_eq!(plan_copy(0, 100, 4, 4, 4, 100, None), None);
        assert_eq!(plan_copy(4, 100, 0, 4, 4, 100, None), None);
        assert_eq!(plan_copy(4, 100, 4, 4, 4, 0, None), None);
    }

    #[test]
    fn flip_copy_uses_version_one_and_the_scanout_destination() {
        let f = flip_copy(0xdead, 15360, 2160, 15360, 0x1_0000_0000, 15360);
        assert_eq!(f.version, 1);
        assert_eq!(f.rows, 2160);
        assert_eq!(f.dst_bus, 0x1_0000_0000);
        assert_eq!(f.src_offset, 0);
        assert_eq!(f.dst_row_bytes, 15360);
    }

    #[test]
    fn publish_writes_every_pacing_key_in_order() {
        let mut p = Presenter::new();
        let mut port = MockPort::new();
        p.note_submit(ms(1));
        let _ = p.note_presented(ms(2), 0x4247_5241);
        p.publish(&mut port);
        let keys = port.published_keys();
        assert_eq!(keys.len(), 30);
        assert_eq!(keys[0], props::FLIP_SUBMITS);
        assert_eq!(keys[1], props::FLIP_COPIES);
        assert_eq!(keys[2], props::FLIP_SKIPPED);
        assert_eq!(keys[3], props::FLIP_RENDER_WAITS);
        assert_eq!(keys[4], props::FLIP_ASYNC);
        assert_eq!(keys[5], props::FLIP_CE);
        assert_eq!(keys[8], props::FLIP_CE_LAST_ERR);
        assert_eq!(keys[9], props::FLIP_APBUS);
        assert_eq!(keys[13], props::FLIP_EMPTY);
        assert_eq!(keys[14], props::GAMMA_SETS);
        assert_eq!(keys[17], props::COLOR_OTHER);
        assert_eq!(keys[26], props::FLIP_VBL_WAITS);
        assert_eq!(keys[27], props::FLIP_VBL_TIMEOUTS);
        assert_eq!(keys[28], props::FLIP_INTERVALS);
        assert_eq!(keys[29], props::FLIP_LATENCIES);

        assert_eq!(port.number(props::FLIP_SUBMITS), Some((1, 64)));
        assert_eq!(port.number(props::FLIP_COPIES), Some((1, 64)));
        assert_eq!(port.number(props::FLIP_FB_ROWBYTES), Some((0, 32)));
        assert_eq!(port.number(props::FLIP_CE_LAST_ERR), Some((0, 32)));
        match port.property(props::FLIP_INTERVALS).unwrap().value {
            crate::mock::Recorded::Data(ref bytes) => {
                assert_eq!(bytes.len(), RING_LEN * 4);
                assert_eq!(
                    &bytes[0..4],
                    &0u32.to_le_bytes(),
                    "first copy has no interval"
                );
            }
            ref other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn publish_uses_the_pipe_copy_count_for_the_backoff_keys() {
        let mut p = Presenter::new();
        p.ce.retry_at = 300;
        p.ce.fails = 4;
        p.ce.on_failure(44, IoReturn::Unsupported);
        p.copies = 44;
        let mut port = MockPort::new();
        p.publish(&mut port);
        assert_eq!(port.number(props::FLIP_CE_RETRY_AT), Some((300, 64)));
        assert_eq!(port.number(props::FLIP_CE_FAILS), Some((5, 64)));
        assert_eq!(
            port.number(props::FLIP_CE_LAST_ERR),
            Some((u64::from(0xe000_02c7u32), 32))
        );
    }

    #[test]
    fn unknown_return_codes_publish_the_documented_sentinel() {
        let mut p = Presenter::new();
        p.ce.on_failure(0, IoReturn::BadArgument);
        let mut port = MockPort::new();
        p.publish(&mut port);
        assert_eq!(
            port.number(props::FLIP_CE_LAST_ERR),
            Some((u64::from(crate::ports::UNKNOWN_IORETURN), 32))
        );
        // A shim that knows the numeric code overrides it.
        p.ce.set_last_error_raw(0xe000_02c2);
        let mut port = MockPort::new();
        p.publish(&mut port);
        assert_eq!(
            port.number(props::FLIP_CE_LAST_ERR),
            Some((0xe000_02c2, 32))
        );
    }

    #[test]
    fn gamma_counters_track_the_set_call() {
        let mut p = Presenter::new();
        p.note_gamma(IoReturn::Success);
        p.note_gamma(IoReturn::NotReady);
        let mut port = MockPort::new();
        p.publish(&mut port);
        assert_eq!(port.number(props::GAMMA_SETS), Some((1, 64)));
        assert_eq!(port.number(props::GAMMA_FAILS), Some((1, 64)));
        assert_eq!(
            port.number(props::GAMMA_LAST),
            Some((u64::from(crate::ports::UNKNOWN_IORETURN), 32))
        );
        p.note_gamma(IoReturn::Unsupported);
        let mut port = MockPort::new();
        p.publish(&mut port);
        assert_eq!(port.number(props::GAMMA_LAST), Some((0xe000_02c7, 32)));
        assert_eq!(port.number(props::GAMMA_FAILS), Some((2, 64)));
    }

    #[test]
    fn foreign_pipe_publishes_only_its_own_counter() {
        let mut p = Presenter::new();
        p.foreign = true;
        p.note_submit(1);
        let _ = p.note_presented(2, 0);
        let mut port = MockPort::new();
        p.publish(&mut port);
        assert_eq!(port.published_keys(), vec![props::FLIP_COPIES_FOREIGN]);
        assert_eq!(port.number(props::FLIP_COPIES_FOREIGN), Some((1, 64)));
    }

    #[test]
    fn copy_format_is_remembered() {
        let mut p = Presenter::new();
        let _ = p.note_presented(1, 0x4247_5241);
        assert_eq!(p.last_format, 0x4247_5241);
        let _ = p.note_presented(2, 0x4247_5241);
        assert_eq!(p.copies, 2);
        let _ = p.note_presented(3, 0x4247_5231);
        assert_eq!(p.last_format, 0x4247_5231);
    }

    #[test]
    fn timing_constants_are_the_sources() {
        assert_eq!(Presenter::backstop_ns(), 4_000_000);
        assert_eq!(Presenter::render_retry_ns(), 2_000_000);
        assert_eq!(Presenter::vblank_wait_ns(), 20_000_000);
        assert_eq!(PENDING_COMPLETE_NS, 100_000_000);
        assert_eq!(CE_BACKOFF_COPIES, 256);
    }
}
