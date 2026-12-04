//! Stamp and vblank client rules.
//!
//! Source: the native-N1 stamp path of `NVAccelerator.cpp` - `NVAccelEventMachine`
//! `writeStamp` (60-68), `NVAccelerator::beginNativeStamp`/`recordNativeStamp`/
//! `retireCanceledStamps` (2401-2445), `checkStamps` (2247-2265), the poll
//! callback (2448-2510), `noteTaskClient`/`clientForTag` (2513-2534), and the
//! NVGspControl side of registration (`NVGspControl.cpp:2141-2165`,
//! `2385-2419`).
//!
//! Three rules from the source shape the types here:
//!
//! 1. **Registration is a slot search.** Vblank clients get four slots
//!    (`kMaxVblankClients`), reset callbacks four (`resetDoneFn_[4]`) and the
//!    stamp callback exactly one (`stampFn_`). A full table answers
//!    `kIOReturnNoResources`, it does not evict.
//! 2. **Clients are called with no lock held and never from the interrupt
//!    itself.** NVGspControl snapshots the callbacks, drops `lock_`, and only
//!    then calls them; the comment records that a client which blocks for
//!    seconds delayed the interrupt to 8.8 s. [`VblankSlots::snapshot`] exists so
//!    the shim can copy the rules out before unlocking.
//! 3. **Masks, not per-stamp callbacks.** The stamp callback receives a mask:
//!    bit 0 = GR, bit 1 = CE, accumulated in the interrupt and cleared before the
//!    call. [`StampDelivery`] is that accumulator.

use crate::ports::{IoReturn, StampClient, VblankClient};

/// Stamp slots: 0 = GR, 1 = CE (`chan_[2]`).
pub const STAMP_SLOTS: usize = 2;
/// `kNVStampRecMagic` = `'NVSR'`.
pub const STAMP_MAGIC: u32 = 0x4E56_5352;
/// `0x104000000` - the GPU VA base of the region (`NVGspControl.cpp:2268`).
pub const STAMP_VA_BASE: u64 = 0x1_0400_0000;
/// `kStampCtxOff`.
pub const STAMP_CTX_OFF: u64 = 0x029F_0000;
/// `kStampBytes` (60 KiB).
pub const STAMP_BYTES: u64 = 0xF000;
/// GPU VA of the first stamp (`0x104000000 + kStampCtxOff`).
pub const STAMP_WINDOW_VA: u64 = STAMP_VA_BASE + STAMP_CTX_OFF;
/// Vblank client slots (`kMaxVblankClients`).
pub const MAX_VBLANK_CLIENTS: usize = 4;
/// Reset-callback slots (`resetDoneFn_[4]`).
pub const MAX_RESET_CLIENTS: usize = 4;
/// Task→client table entries (`TaskClient tasks_[128]`).
pub const MAX_TASK_CLIENTS: usize = 128;
/// `setSubmissionError(10)` for a client whose generation query failed.
pub const SUBMISSION_ERROR_STALE_GENERATION: u32 = 10;
/// Poll step while work is out (`20 * kMicrosecondScale`).
pub const POLL_STEP_US: u64 = 20;
/// Poll step while idle (`1000 * kMicrosecondScale`).
pub const POLL_IDLE_STEP_US: u64 = 1_000;
/// Idle looks before the poller disarms (`pollIdle_++ < 4`).
pub const POLL_IDLE_LOOKS: u32 = 4;
/// Lost-stamp watchdog (`ns > 3000000000ULL`).
pub const STALL_WATCHDOG_NS: u64 = 3_000_000_000;
/// `externalMethod(37)`: the client's generation query.
pub const GENERATION_SELECTOR: u16 = 37;

/// Stamp mask bit for GR (`k == kVecGrNs ? 1 : ...`).
pub const MASK_GR: u32 = 1;
/// Stamp mask bit for CE (`kVecCeNs`).
pub const MASK_CE: u32 = 2;

/// The two command processors that own a stamp.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Engine {
    /// `chan_[0]`, stamp 0.
    Gr,
    /// `chan_[1]`, stamp 1.
    Ce,
}

impl Engine {
    /// Slot index.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Gr => 0,
            Self::Ce => 1,
        }
    }

    /// Delivery mask bit.
    #[must_use]
    pub const fn bit(self) -> u32 {
        match self {
            Self::Gr => MASK_GR,
            Self::Ce => MASK_CE,
        }
    }

    /// From a stamp index, if it is one of the two.
    #[must_use]
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(Self::Gr),
            1 => Some(Self::Ce),
            _ => None,
        }
    }
}

/// `vendevtCommandRec` as the event machine fills it in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StampRec {
    /// `'NVSR'`.
    pub magic: u32,
    /// Stamp index; `-1` means "no stamp".
    pub idx: i32,
    /// Value the family assigned.
    pub value: u32,
}

impl StampRec {
    /// An unassigned record.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            magic: STAMP_MAGIC,
            idx: -1,
            value: 0,
        }
    }
}

impl Default for StampRec {
    fn default() -> Self {
        Self::new()
    }
}

/// `NVAccelEventMachine::writeStamp`: records the assignment only when the
/// record carries the magic, and always returns null.
pub fn write_stamp(rec: &mut StampRec, idx: i32, value: u32) -> bool {
    if rec.magic != STAMP_MAGIC {
        return false;
    }
    rec.idx = idx;
    rec.value = value;
    true
}

/// GPU VA of one stamp word.
#[must_use]
pub const fn stamp_va(index: usize) -> u64 {
    STAMP_WINDOW_VA + (index as u64) * 4
}

/// Is `va` a 4-byte stamp inside the region?
///
/// `nvgsp-submit-stamp` rejects anything else with `kIOReturnBadArgument`.
#[must_use]
pub const fn stamp_va_in_region(va: u64) -> bool {
    va >= STAMP_WINDOW_VA && va.saturating_add(4) <= STAMP_WINDOW_VA + STAMP_BYTES
}

/// Signed "a is after b", as `static_cast<SInt32>(a - b) > 0`.
#[must_use]
pub const fn is_newer(a: u32, b: u32) -> bool {
    a.wrapping_sub(b) as i32 > 0
}

/// Signed "a reached b", as `static_cast<SInt32>(a - b) >= 0`.
#[must_use]
pub const fn reached(a: u32, b: u32) -> bool {
    a.wrapping_sub(b) as i32 >= 0
}

/// Report from `checkStamps`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct ObserveReport {
    /// The GPU moved this stamp since the last look.
    pub moved: [bool; STAMP_SLOTS],
    /// Everything submitted has been signalled.
    pub busy_done: bool,
}

/// Report from `retireCanceledStamps`: which stamp words the caller must write
/// from the CPU, and which cancellations were resolved by the GPU itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct RetireReport {
    /// The GPU's own fence already passed the cancelled value.
    pub resolved_by_gpu: [bool; STAMP_SLOTS],
    /// Values to write into the stamp words (one per slot that needs it).
    pub writes: [Option<u32>; STAMP_SLOTS],
    /// `canceledCompletions_` after this pass.
    pub canceled_completions: u32,
}

/// What the 3 s watchdog decided.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Watchdog {
    /// No work out, or the deadline has not passed.
    NotDue,
    /// The GPU is available: wait for its fences, never forge them.
    Delayed,
    /// The source declared the GPU unavailable and retired the lost stamps.
    Forced {
        /// Values written into the stamp words.
        values: [u32; STAMP_SLOTS],
    },
}

/// Per-workload stamp state (`stampSubmitted_`/`stampSignaled_`/
/// `stampAccepted_`/`stampCanceled_`/`stampCancelAfter_`).
#[derive(Clone, Debug)]
pub struct StampBook {
    /// Values handed to the GPU (`stampSubmitted_`).
    pub submitted: [u32; STAMP_SLOTS],
    /// Values the GPU is known to have reached (`stampSignaled_`).
    pub signaled: [u32; STAMP_SLOTS],
    /// Last accepted value (`stampAccepted_`).
    pub accepted: [u32; STAMP_SLOTS],
    /// Value whose work was refused (`stampCanceled_`).
    pub canceled: [u32; STAMP_SLOTS],
    /// Accepted value that preceded the cancelled one (`stampCancelAfter_`).
    pub cancel_after: [u32; STAMP_SLOTS],
    /// `stampCancelPending_`
    pub cancel_pending: [bool; STAMP_SLOTS],
    /// `stampSubmitting_`: a `nvgsp-submit-stamp` may still kick newer GPU work.
    pub submitting: [bool; STAMP_SLOTS],
    /// Last time a stamp moved (`stampProgressAbs_`).
    pub progress_ns: u64,
    /// `canceledCompletions_`
    pub canceled_completions: u32,
    /// `forcedCompletions_`
    pub forced_completions: u32,
    /// `failedSubmits_`
    pub failed_submits: u32,
}

impl Default for StampBook {
    fn default() -> Self {
        Self::new()
    }
}

impl StampBook {
    /// All zeros: no work, no stamps signalled.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            submitted: [0; STAMP_SLOTS],
            signaled: [0; STAMP_SLOTS],
            accepted: [0; STAMP_SLOTS],
            canceled: [0; STAMP_SLOTS],
            cancel_after: [0; STAMP_SLOTS],
            cancel_pending: [false; STAMP_SLOTS],
            submitting: [false; STAMP_SLOTS],
            progress_ns: 0,
            canceled_completions: 0,
            forced_completions: 0,
            failed_submits: 0,
        }
    }

    /// `beginNativeStamp`: exclude CPU stamp writes while the kick is in flight.
    pub fn begin(&mut self, index: usize) {
        if let Some(slot) = self.submitting.get_mut(index) {
            *slot = true;
        }
    }

    /// `recordNativeStamp`.
    ///
    /// Note the source order: the progress timestamp is refreshed against the
    /// **old** `submitted` value, before `submitted` is advanced.
    pub fn record(&mut self, now_ns: u64, index: usize, value: u32, accepted: bool) {
        if index >= STAMP_SLOTS {
            return;
        }
        self.submitting[index] = false;
        if self.signaled[index] == self.submitted[index] {
            self.progress_ns = now_ns;
        }
        if is_newer(value, self.submitted[index]) {
            self.submitted[index] = value;
        }
        if accepted {
            self.accepted[index] = value;
        } else {
            self.canceled[index] = value;
            self.cancel_after[index] = self.accepted[index];
            self.cancel_pending[index] = true;
        }
    }

    /// `checkStamps`: adopt the GPU's stamp words.
    ///
    /// `base` is the mapped stamp page; only the two accelerator stamps are read.
    pub fn observe(&mut self, base: &[u32; STAMP_SLOTS]) -> ObserveReport {
        let mut report = ObserveReport::default();
        for i in 0..STAMP_SLOTS {
            let now = base[i];
            if now != self.signaled[i] {
                self.signaled[i] = now;
                report.moved[i] = true;
            }
        }
        let any = report.moved.iter().any(|m| *m);
        if any && self.signaled == self.submitted {
            report.busy_done = true;
        }
        report
    }

    /// True while any submitted work has not been signalled.
    #[must_use]
    pub fn out_of_work(&self) -> bool {
        self.signaled != self.submitted
    }

    /// `retireCanceledStamps`.
    ///
    /// `done` is the mapped stamp page. A cancellation that a later GPU fence
    /// already passed is dropped; otherwise the CPU writes the cancelled value
    /// once all earlier accepted work is complete, keeping the family's
    /// submission error.
    pub fn retire(&mut self, done: &[u32; STAMP_SLOTS]) -> RetireReport {
        let mut report = RetireReport::default();
        for i in 0..STAMP_SLOTS {
            if !self.cancel_pending[i] || self.submitting[i] {
                continue;
            }
            let value = done[i];
            let canceled = self.canceled[i];
            if reached(value, canceled) {
                self.cancel_pending[i] = false;
                report.resolved_by_gpu[i] = true;
            } else if !is_newer(self.accepted[i], canceled) && reached(value, self.cancel_after[i])
            {
                report.writes[i] = Some(canceled);
                self.cancel_pending[i] = false;
                self.canceled_completions = self.canceled_completions.wrapping_add(1);
            }
        }
        report.canceled_completions = self.canceled_completions;
        report
    }

    /// The 3 s "stamps did not move" watchdog.
    ///
    /// `assigned` is what the family's event machine holds for each stamp; when
    /// the GPU is being declared unavailable those values are the floor the
    /// stamps are retired to, so no event is completed below a value the family
    /// already handed out.
    pub fn watchdog(
        &mut self,
        now_ns: u64,
        out_of_work: bool,
        base: &mut [u32; STAMP_SLOTS],
        assigned: Option<[u32; STAMP_SLOTS]>,
        gpu_unavailable: bool,
    ) -> Watchdog {
        if !out_of_work {
            return Watchdog::NotDue;
        }
        if self.progress_ns == 0 {
            self.progress_ns = now_ns;
            return Watchdog::NotDue;
        }
        if now_ns.saturating_sub(self.progress_ns) <= STALL_WATCHDOG_NS {
            return Watchdog::NotDue;
        }
        self.progress_ns = now_ns;
        if !gpu_unavailable {
            return Watchdog::Delayed;
        }
        let mut values = [0u32; STAMP_SLOTS];
        for i in 0..STAMP_SLOTS {
            let mut value = self.submitted[i];
            if let Some(assigned) = assigned {
                if is_newer(assigned[i], value) {
                    value = assigned[i];
                }
            }
            self.submitted[i] = value;
            base[i] = value;
            values[i] = value;
            // The GPU never wrote these: treat them as signalled.
            self.signaled[i] = value;
        }
        self.forced_completions = self.forced_completions.wrapping_add(1);
        Watchdog::Forced { values }
    }
}

/// The three NVRAM/registry conditions that make the GPU "unavailable"
/// (`reset-busy`, `sleeping`, `!gr-persistent`).
#[must_use]
pub const fn gpu_unavailable(reset_busy: bool, sleeping: bool, gr_persistent: bool) -> bool {
    reset_busy || sleeping || !gr_persistent
}

/// The stamp interval accumulator (`stampDeliverMask_`).
#[derive(Clone, Copy, Debug, Default)]
pub struct StampDelivery {
    mask: u32,
}

impl StampDelivery {
    /// Empty accumulator.
    #[must_use]
    pub const fn new() -> Self {
        Self { mask: 0 }
    }

    /// One non-stall interrupt for `engine`.
    pub fn raise(&mut self, engine: Engine) {
        self.mask |= engine.bit();
    }

    /// Take the mask to pass to the client (clears it, as the source does before
    /// dropping the lock).
    pub fn take(&mut self) -> u32 {
        let mask = self.mask;
        self.mask = 0;
        mask
    }

    /// Current mask without clearing it.
    #[must_use]
    pub const fn peek(&self) -> u32 {
        self.mask
    }
}

/// The vblank slot table.
#[derive(Clone, Copy, Debug, Default)]
pub struct VblankSlots {
    slots: [Option<VblankClient>; MAX_VBLANK_CLIENTS],
}

impl VblankSlots {
    /// Empty table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `nvgsp-vblank-register`: first free slot, `NoResources` when full.
    ///
    /// Registering the same client twice takes two slots: the source only looks
    /// for a free slot, it does not deduplicate.
    pub fn register(&mut self, client: VblankClient) -> IoReturn {
        for slot in &mut self.slots {
            if slot.is_none() {
                *slot = Some(client);
                return IoReturn::Success;
            }
        }
        IoReturn::NoResources
    }

    /// `nvgsp-vblank-unregister`: first slot whose function **and** ref match.
    pub fn unregister(&mut self, client: VblankClient) -> IoReturn {
        for slot in &mut self.slots {
            if *slot == Some(client) {
                *slot = None;
                return IoReturn::Success;
            }
        }
        IoReturn::NoResources
    }

    /// Occupied slots (`NVGspControl-vblank-clients`).
    #[must_use]
    pub fn count(&self) -> u32 {
        self.slots.iter().filter(|s| s.is_some()).count() as u32
    }

    /// Copy of the table: take this **before** dropping the lock, then call the
    /// clients with no lock held.
    #[must_use]
    pub fn snapshot(&self) -> [Option<VblankClient>; MAX_VBLANK_CLIENTS] {
        self.slots
    }

    /// Slots that will be called for a vblank, in slot order.
    #[must_use]
    pub fn delivery_order(&self, deliver: bool) -> [Option<usize>; MAX_VBLANK_CLIENTS] {
        let mut out = [None; MAX_VBLANK_CLIENTS];
        if !deliver {
            return out;
        }
        for (i, slot) in self.slots.iter().enumerate() {
            if slot.is_some() {
                out[i] = Some(i);
            }
        }
        out
    }
}

/// The single stamp-callback slot (`stampFn_`/`stampRef_`).
#[derive(Clone, Copy, Debug, Default)]
pub struct StampClientSlot {
    client: Option<StampClient>,
}

impl StampClientSlot {
    /// Empty.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// `nvgsp-stamp-register` with a non-null function.
    pub fn register(&mut self, client: StampClient) -> IoReturn {
        self.client = if client.function == 0 {
            None
        } else {
            Some(client)
        };
        IoReturn::Success
    }

    /// `nvgsp-stamp-register` with a null function: "unregister p2" is a no-op
    /// on the function, so the source clears the ref and leaves nothing behind.
    pub fn unregister(&mut self, reference: u64) -> IoReturn {
        if self.client.map(|c| c.reference) == Some(reference) {
            self.client = None;
            return IoReturn::Success;
        }
        IoReturn::Success
    }

    /// Current client.
    #[must_use]
    pub fn get(&self) -> Option<StampClient> {
        self.client
    }
}

/// The reset-callback table (`resetDoneFn_[4]`).
#[derive(Clone, Copy, Debug, Default)]
pub struct ResetSlots {
    slots: [Option<(u64, u64)>; MAX_RESET_CLIENTS],
}

impl ResetSlots {
    /// Empty table.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Register `(function, ref)`; `NoResources` when full.
    pub fn register(&mut self, function: u64, reference: u64) -> IoReturn {
        for slot in &mut self.slots {
            if slot.is_none() {
                *slot = Some((function, reference));
                return IoReturn::Success;
            }
        }
        IoReturn::NoResources
    }

    /// Unregister by ref (the source matches `resetDoneRef_[c] == p2`).
    pub fn unregister(&mut self, reference: u64) -> IoReturn {
        for slot in &mut self.slots {
            if matches!(slot, Some((_, r)) if *r == reference) {
                *slot = None;
                return IoReturn::Success;
            }
        }
        IoReturn::NoResources
    }

    /// Callbacks to run after a reset, in slot order.
    #[must_use]
    pub fn callbacks(&self) -> [Option<(u64, u64)>; MAX_RESET_CLIENTS] {
        self.slots
    }

    /// Occupied slots.
    #[must_use]
    pub fn count(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }
}

/// The poller's arming state (`pollArmed_`, `pollIdle_`).
#[derive(Clone, Copy, Debug, Default)]
pub struct PollArm {
    armed: bool,
    idle: u32,
}

impl PollArm {
    /// Disarmed, idle count zero.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            armed: false,
            idle: 0,
        }
    }

    /// `kickStampPoll`: arm only if disarmed; resets the idle count.
    pub fn kick(&mut self) -> bool {
        self.idle = 0;
        if self.armed {
            return false;
        }
        self.armed = true;
        true
    }

    /// One callout iteration. `None` means the poller disarmed itself.
    ///
    /// `work_out` is "some stamp has not been signalled".
    pub fn step(&mut self, work_out: bool) -> Option<u64> {
        if !self.armed {
            return None;
        }
        if work_out {
            self.idle = 0;
            return Some(POLL_STEP_US);
        }
        let idle = self.idle;
        self.idle = self.idle.wrapping_add(1);
        if idle < POLL_IDLE_LOOKS {
            Some(POLL_IDLE_STEP_US)
        } else {
            self.armed = false;
            None
        }
    }

    /// `pollStop_`: the callout returns and disarms.
    pub fn stop(&mut self) {
        self.armed = false;
    }

    /// Armed right now.
    #[must_use]
    pub const fn armed(&self) -> bool {
        self.armed
    }

    /// Idle looks taken.
    #[must_use]
    pub const fn idle(&self) -> u32 {
        self.idle
    }
}

/// One `TaskClient` row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TaskClient {
    /// Owning `task_t`, opaque.
    pub task: u64,
    /// The inner `IOAccelNVGspUserClient`, opaque.
    pub inner: u64,
    /// Tag that names this client in kernel commands.
    pub tag: u32,
}

/// The task→client table used to route kernel commands.
#[derive(Clone, Copy, Debug)]
pub struct TaskClients {
    entries: [Option<TaskClient>; MAX_TASK_CLIENTS],
}

impl Default for TaskClients {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskClients {
    /// Empty table.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: [None; MAX_TASK_CLIENTS],
        }
    }

    /// `noteTaskClient`: drop every row with this inner client, then (for `add`)
    /// take the first free slot.
    pub fn note(&mut self, task: u64, inner: u64, tag: u32, add: bool) {
        for entry in &mut self.entries {
            if entry.map(|e| e.inner) == Some(inner) {
                *entry = None;
            }
        }
        if add {
            for entry in &mut self.entries {
                if entry.is_none() {
                    *entry = Some(TaskClient { task, inner, tag });
                    return;
                }
            }
        }
    }

    /// `clientForTag`: the submitting task's own client with that tag.
    #[must_use]
    pub fn for_tag(&self, task: u64, tag: u32) -> Option<TaskClient> {
        if task == 0 || tag == 0 {
            return None;
        }
        self.entries
            .iter()
            .flatten()
            .find(|e| e.task == task && e.tag == tag)
            .copied()
    }

    /// Occupied rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.iter().filter(|e| e.is_some()).count()
    }

    /// True when no client is registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Result of the client generation check before a native submit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Generation {
    /// `externalMethod(37)` succeeded; carry on.
    Current,
    /// The query failed: reject with [`SUBMISSION_ERROR_STALE_GENERATION`] and
    /// assign no stamp/FIFO event.
    Stale,
}

/// `owner->externalMethod(37, ...)`.
#[must_use]
pub const fn generation_check(result: IoReturn) -> Generation {
    if result.is_success() {
        Generation::Current
    } else {
        Generation::Stale
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(n: u64) -> VblankClient {
        VblankClient {
            function: 0x1000,
            reference: n,
        }
    }

    fn ms(v: u64) -> u64 {
        crate::clock::ms_to_ns(v)
    }

    #[test]
    fn stamp_window_arithmetic() {
        assert_eq!(STAMP_WINDOW_VA, 0x1_069F_0000);
        assert_eq!(stamp_va(0), 0x1_069F_0000);
        assert_eq!(stamp_va(1), 0x1_069F_0004);
        assert!(stamp_va_in_region(stamp_va(0)));
        assert!(stamp_va_in_region(stamp_va(0) + STAMP_BYTES - 4));
        assert!(!stamp_va_in_region(stamp_va(0) + STAMP_BYTES));
        assert!(!stamp_va_in_region(STAMP_WINDOW_VA - 4));
        assert!(!stamp_va_in_region(0));
    }

    #[test]
    fn stamp_records_only_accept_the_magic() {
        let mut rec = StampRec::new();
        assert_eq!(rec.magic, STAMP_MAGIC);
        assert_eq!(rec.idx, -1);
        assert!(write_stamp(&mut rec, 1, 42));
        assert_eq!(rec.idx, 1);
        assert_eq!(rec.value, 42);
        let mut foreign = StampRec {
            magic: 0,
            idx: 0,
            value: 0,
        };
        assert!(!write_stamp(&mut foreign, 1, 42));
        assert_eq!(foreign.idx, 0);
    }

    #[test]
    fn signed_helpers_wrap() {
        assert!(is_newer(5, 4));
        assert!(!is_newer(4, 4));
        assert!(!is_newer(3, 4));
        assert!(is_newer(0, u32::MAX), "wrapped counter");
        assert!(!is_newer(0x8000_0000, 0), "half the space away is behind");
        assert!(reached(4, 4));
        assert!(reached(5, 4));
        assert!(!reached(3, 4));
    }

    #[test]
    fn engine_bits_and_slots() {
        assert_eq!(Engine::Gr.index(), 0);
        assert_eq!(Engine::Ce.index(), 1);
        assert_eq!(Engine::Gr.bit(), 1);
        assert_eq!(Engine::Ce.bit(), 2);
        assert_eq!(Engine::from_index(0), Some(Engine::Gr));
        assert_eq!(Engine::from_index(1), Some(Engine::Ce));
        assert_eq!(Engine::from_index(2), None);
    }

    #[test]
    fn stamp_mask_accumulates_and_clears_before_the_call() {
        let mut d = StampDelivery::new();
        d.raise(Engine::Gr);
        d.raise(Engine::Gr);
        d.raise(Engine::Ce);
        assert_eq!(d.peek(), 3);
        assert_eq!(d.take(), 3);
        assert_eq!(d.take(), 0);
    }

    #[test]
    fn accepted_work_tracks_the_gpu_and_reports_busy() {
        let mut b = StampBook::new();
        b.begin(0);
        assert!(b.submitting[0]);
        b.record(ms(1), 0, 10, true);
        assert!(!b.submitting[0], "record clears submitting");
        assert_eq!(b.submitted[0], 10);
        assert_eq!(b.accepted[0], 10);
        assert!(b.out_of_work());

        let r = b.observe(&[10, 0]);
        assert_eq!(r.moved, [true, false]);
        assert!(r.busy_done);
        assert!(!b.out_of_work());

        // The GPU writing the same value again is not a move.
        let r = b.observe(&[10, 0]);
        assert_eq!(r.moved, [false, false]);
        assert!(!r.busy_done, "the source only reports busy_done when moved");
    }

    #[test]
    fn stale_stamp_values_are_ignored() {
        let mut b = StampBook::new();
        b.record(ms(1), 0, 10, true);
        // An out-of-order, older value must not move `submitted` back.
        b.record(ms(2), 0, 9, true);
        assert_eq!(b.submitted[0], 10);
        assert_eq!(b.accepted[0], 9, "accepted is overwritten unconditionally");
    }

    #[test]
    fn progress_stamp_moves_only_when_nothing_is_outstanding() {
        let mut b = StampBook::new();
        b.record(ms(1), 0, 10, true);
        assert_eq!(b.progress_ns, ms(1));
        // Nothing signalled yet, so submitted != signaled: no refresh.
        b.record(ms(2), 0, 11, true);
        assert_eq!(b.progress_ns, ms(1));
        // Once the GPU catches up, the next record refreshes it.
        let _ = b.observe(&[11, 0]);
        b.record(ms(3), 0, 12, true);
        assert_eq!(b.progress_ns, ms(3));
    }

    #[test]
    fn cancelled_stamp_waits_for_earlier_accepted_work() {
        let mut b = StampBook::new();
        b.record(ms(1), 0, 10, true);
        b.record(ms(1), 0, 11, false);
        assert!(b.cancel_pending[0]);
        assert_eq!(b.canceled[0], 11);
        assert_eq!(b.cancel_after[0], 10);
        assert_eq!(b.submitted[0], 11);

        // The GPU has not reached the preceding accepted value yet.
        let r = b.retire(&[9, 0]);
        assert_eq!(r.writes, [None, None]);

        // Now it has: the CPU writes the cancelled value.
        let r = b.retire(&[10, 0]);
        assert_eq!(r.writes[0], Some(11));
        assert_eq!(r.canceled_completions, 1);
        assert!(!b.cancel_pending[0]);

        // Idempotent afterwards.
        let r = b.retire(&[10, 0]);
        assert_eq!(r.writes, [None, None]);
    }

    #[test]
    fn cancelled_stamp_resolved_by_a_later_gpu_fence() {
        let mut b = StampBook::new();
        b.record(ms(1), 1, 20, true);
        b.record(ms(1), 1, 21, false);
        // The GPU ran past the cancelled value anyway.
        let r = b.retire(&[0, 21]);
        assert!(r.resolved_by_gpu[1]);
        assert_eq!(r.writes, [None, None]);
        assert!(!b.cancel_pending[1]);
        assert_eq!(b.canceled_completions, 0);
    }

    #[test]
    fn a_newer_accepted_stamp_defers_the_cancellation() {
        let mut b = StampBook::new();
        b.record(ms(1), 0, 10, true);
        b.record(ms(1), 0, 11, false);
        // A newer accepted submission exists.
        b.record(ms(1), 0, 12, true);
        // The GPU has not reached the cancelled value, so the first rule does
        // not fire; the newer accepted stamp must not be raced by a CPU write.
        let r = b.retire(&[10, 0]);
        assert_eq!(r.writes, [None, None]);
        assert!(b.cancel_pending[0]);
        assert_eq!(b.canceled_completions, 0);
    }

    #[test]
    fn submitting_blocks_cpu_retirement() {
        let mut b = StampBook::new();
        b.record(ms(1), 0, 10, true);
        b.record(ms(1), 0, 11, false);
        b.begin(0);
        let r = b.retire(&[10, 0]);
        assert_eq!(
            r.writes,
            [None, None],
            "excluded while a kick may be in flight"
        );
        assert!(b.cancel_pending[0]);
    }

    #[test]
    fn out_of_range_slots_are_ignored() {
        let mut b = StampBook::new();
        b.begin(2);
        b.record(ms(1), 2, 5, false);
        assert_eq!(b.submitted, [0, 0]);
        assert_eq!(b.cancel_pending, [false, false]);
    }

    #[test]
    fn watchdog_is_not_due_without_work_or_progress() {
        let mut b = StampBook::new();
        let mut base = [0u32; 2];
        assert_eq!(
            b.watchdog(ms(10_000), false, &mut base, None, true),
            Watchdog::NotDue
        );
        b.record(ms(1), 0, 5, true);
        // The record itself already refreshed the timestamp (nothing was
        // outstanding at that moment), so the watchdog is not due and does not
        // reseed.
        assert_eq!(
            b.watchdog(ms(2), true, &mut base, None, true),
            Watchdog::NotDue
        );
        assert_eq!(b.progress_ns, ms(1));
        // 3 s exactly after the last move is still "not due".
        assert_eq!(
            b.watchdog(ms(3_001), true, &mut base, None, true),
            Watchdog::NotDue
        );
    }

    #[test]
    fn watchdog_refuses_to_forge_while_the_gpu_is_available() {
        let mut b = StampBook::new();
        let mut base = [0u32; 2];
        b.record(ms(1), 0, 5, true);
        assert_eq!(
            b.watchdog(ms(2), true, &mut base, None, false),
            Watchdog::NotDue
        );
        assert_eq!(
            b.watchdog(ms(5_000), true, &mut base, None, false),
            Watchdog::Delayed
        );
        assert_eq!(b.progress_ns, ms(5_000));
        assert_eq!(base, [0, 0], "no CPU write");
        assert_eq!(b.forced_completions, 0);
    }

    #[test]
    fn watchdog_retires_lost_stamps_when_the_gpu_is_unavailable() {
        let mut b = StampBook::new();
        let mut base = [0u32; 2];
        b.record(ms(1), 0, 5, true);
        b.record(ms(1), 1, 7, true);
        let _ = b.watchdog(ms(2), true, &mut base, None, true);
        // The family handed out 9 for GR already: never complete below it.
        let r = b.watchdog(ms(5_000), true, &mut base, Some([9, 7]), true);
        assert_eq!(r, Watchdog::Forced { values: [9, 7] });
        assert_eq!(base, [9, 7]);
        assert_eq!(b.submitted, [9, 7]);
        assert_eq!(b.forced_completions, 1);
        assert!(!b.out_of_work());
    }

    #[test]
    fn unavailable_predicate_is_the_source_expression() {
        assert!(gpu_unavailable(true, false, true));
        assert!(gpu_unavailable(false, true, true));
        assert!(gpu_unavailable(false, false, false));
        assert!(!gpu_unavailable(false, false, true));
    }

    #[test]
    fn vblank_slots_take_four_and_report_no_resources() {
        let mut v = VblankSlots::new();
        for i in 0..MAX_VBLANK_CLIENTS as u64 {
            assert_eq!(v.register(client(i)), IoReturn::Success);
        }
        assert_eq!(v.count(), 4);
        assert_eq!(v.register(client(99)), IoReturn::NoResources);
        assert_eq!(v.count(), 4);
    }

    #[test]
    fn vblank_registration_does_not_deduplicate() {
        let mut v = VblankSlots::new();
        assert!(v.register(client(1)).is_success());
        assert!(v.register(client(1)).is_success());
        assert_eq!(v.count(), 2, "the source only looks for a free slot");
        assert!(v.unregister(client(1)).is_success());
        assert_eq!(v.count(), 1);
        assert!(v.unregister(client(1)).is_success());
        assert_eq!(v.count(), 0);
        assert_eq!(v.unregister(client(1)), IoReturn::NoResources);
    }

    #[test]
    fn vblank_unregister_matches_the_ref_too() {
        let mut v = VblankSlots::new();
        let _ = v.register(client(1));
        let other = VblankClient {
            function: 0x1000,
            reference: 2,
        };
        assert_eq!(v.unregister(other), IoReturn::NoResources);
        assert_eq!(v.count(), 1);
    }

    #[test]
    fn vblank_snapshot_is_a_copy_taken_before_unlocking() {
        let mut v = VblankSlots::new();
        let _ = v.register(client(1));
        let _ = v.register(client(2));
        let snapshot = v.snapshot();
        // A client unregisters while the delivery is in progress.
        let _ = v.unregister(client(1));
        assert_eq!(snapshot[0], Some(client(1)), "the snapshot still calls it");
        assert_eq!(v.count(), 1);
        let order = v.delivery_order(true);
        assert_eq!(order, [None, Some(1), None, None]);
        assert_eq!(v.delivery_order(false), [None, None, None, None]);
    }

    #[test]
    fn stamp_client_slot_is_single() {
        let mut s = StampClientSlot::new();
        let c = StampClient {
            function: 0x2000,
            reference: 3,
        };
        assert!(s.get().is_none());
        assert!(s.register(c).is_success());
        assert_eq!(s.get(), Some(c));
        // Replacing is allowed.
        let d = StampClient {
            function: 0x2000,
            reference: 4,
        };
        assert!(s.register(d).is_success());
        assert_eq!(s.get(), Some(d));
        // A null function clears it.
        assert!(s.unregister(4).is_success());
        assert!(s.get().is_none());
    }

    #[test]
    fn reset_slots_take_four() {
        let mut r = ResetSlots::new();
        for i in 0..MAX_RESET_CLIENTS as u64 {
            assert_eq!(r.register(0x3000, i), IoReturn::Success);
        }
        assert_eq!(r.count(), 4);
        assert_eq!(r.register(0x3000, 99), IoReturn::NoResources);
        assert_eq!(r.unregister(2), IoReturn::Success);
        assert_eq!(r.count(), 3);
        assert_eq!(r.unregister(2), IoReturn::NoResources);
        assert_eq!(r.callbacks()[3], Some((0x3000, 3)));
    }

    #[test]
    fn poll_runs_twenty_microseconds_while_work_is_out() {
        let mut p = PollArm::new();
        assert!(!p.armed());
        assert_eq!(p.step(true), None, "not armed");
        assert!(p.kick());
        assert!(!p.kick(), "already armed");
        for _ in 0..100 {
            assert_eq!(p.step(true), Some(POLL_STEP_US));
        }
        assert!(p.armed());
        assert_eq!(p.idle(), 0);
    }

    #[test]
    fn poll_takes_four_idle_looks_then_disarms() {
        let mut p = PollArm::new();
        assert!(p.kick());
        let mut looks = 0;
        while let Some(us) = p.step(false) {
            assert_eq!(us, POLL_IDLE_STEP_US);
            looks += 1;
        }
        assert_eq!(looks, POLL_IDLE_LOOKS);
        assert!(!p.armed());
        // The disarming call itself also increments the counter.
        assert_eq!(p.idle(), POLL_IDLE_LOOKS + 1);
    }

    #[test]
    fn work_out_resets_the_idle_counter() {
        let mut p = PollArm::new();
        assert!(p.kick());
        assert_eq!(p.step(false), Some(POLL_IDLE_STEP_US));
        assert_eq!(p.step(false), Some(POLL_IDLE_STEP_US));
        assert_eq!(p.step(true), Some(POLL_STEP_US));
        assert_eq!(p.idle(), 0);
        // Four more idle looks are needed before it disarms.
        for _ in 0..POLL_IDLE_LOOKS {
            assert_eq!(p.step(false), Some(POLL_IDLE_STEP_US));
        }
        assert_eq!(p.step(false), None);
    }

    #[test]
    fn stopping_the_poll_disarms() {
        let mut p = PollArm::new();
        assert!(p.kick());
        p.stop();
        assert!(!p.armed());
        assert_eq!(p.step(true), None);
    }

    #[test]
    fn task_clients_are_per_task_and_tag() {
        let mut t = TaskClients::new();
        t.note(0x100, 0x1000, 0xAAAA, true);
        t.note(0x100, 0x2000, 0xBBBB, true);
        t.note(0x200, 0x3000, 0xBBBB, true);
        assert_eq!(t.len(), 3);
        assert_eq!(t.for_tag(0x100, 0xAAAA).map(|e| e.inner), Some(0x1000));
        assert_eq!(t.for_tag(0x100, 0xBBBB).map(|e| e.inner), Some(0x2000));
        assert_eq!(t.for_tag(0x200, 0xBBBB).map(|e| e.inner), Some(0x3000));
        // Another task cannot reach this client.
        assert!(t.for_tag(0x200, 0xAAAA).is_none());
        // Tag 0 is not a client.
        assert!(t.for_tag(0x100, 0).is_none());
        assert!(t.for_tag(0, 0xAAAA).is_none());
        // Closing one client removes only that row.
        t.note(0x100, 0x1000, 0, false);
        assert_eq!(t.len(), 2);
        assert!(t.for_tag(0x100, 0xAAAA).is_none());
        assert_eq!(t.for_tag(0x100, 0xBBBB).map(|e| e.inner), Some(0x2000));
    }

    #[test]
    fn task_table_is_bounded_to_128() {
        let mut t = TaskClients::new();
        for i in 0..MAX_TASK_CLIENTS as u64 {
            t.note(1, 0x1000 + i, (i as u32) + 1, true);
        }
        assert_eq!(t.len(), MAX_TASK_CLIENTS);
        // A 129th client is dropped, not evicted.
        t.note(1, 0x9000, 0xFFFF, true);
        assert_eq!(t.len(), MAX_TASK_CLIENTS);
        assert!(t.for_tag(1, 0xFFFF).is_none());
        // Re-registering an existing inner replaces its row in place.
        t.note(2, 0x1000, 0x1234, true);
        assert_eq!(t.len(), MAX_TASK_CLIENTS);
        assert_eq!(t.for_tag(2, 0x1234).map(|e| e.inner), Some(0x1000));
    }

    #[test]
    fn generation_query_gates_the_submit() {
        assert_eq!(generation_check(IoReturn::Success), Generation::Current);
        assert_eq!(generation_check(IoReturn::Offline), Generation::Stale);
        assert_eq!(SUBMISSION_ERROR_STALE_GENERATION, 10);
        assert_eq!(GENERATION_SELECTOR, 37);
    }
}
