//! `shims/include/nv_gsp_fifo.h` over `crates/nvgsp-fifo`.
//!
//! 31 declarations, 31 exports.  Tail words, GPFIFO entries, PB slot
//! accounting, fence outcomes and stamp ordering all come straight from the
//! crate; the wrapper only marshals.
//!
//! # Ring / scheduler ownership
//!
//! The header exposes `nv_gsp_fifo_ring` and `nv_gsp_fifo_scheduler` as
//! separate handles, while `RingScheduler` owns its two `Ring` values.  The
//! wrapper keeps the rings in the caller's handles and moves them into the
//! scheduler for the duration of each `scheduler_*` call that touches ring
//! state, then moves them back:
//!
//! ```text
//! scheduler_wait/ sync:   ring handle --take--> scheduler --give back--> ring handle
//! ```
//!
//! The `Ring` value itself is moved, not cloned, so the two views can never
//! diverge and no `Vec` is allocated per call.  Consequences, which the shim
//! must honour:
//!
//! * the ring handles passed to `scheduler_create` must stay alive until
//!   `scheduler_destroy`, and a scheduler must not outlive its rings;
//! * a ring borrowed by a scheduler is not available to a concurrent
//!   `ring_*` call; this wrapper is single-threaded per client, exactly like
//!   the `lock_` the kext holds around `waitFence` (Q9 in `docs/SHIMS.md`);
//! * `scheduler_create` moves the rings in and immediately back, so
//!   `nv_gsp_fifo_ring_*` keeps working between scheduler calls.
//!
//! # Tails
//!
//! `tail_segment` and `ring_build_segments` report `NV_ERR_NO_SPACE` rather
//! than truncating (the header's fixed arrays are bounded by
//! `NV_GSP_FIFO_MAX_SEGMENT_TAIL_WORDS` and `EXEC_MAX_SEGMENTS + 2`).

use core::ffi::c_void;
use core::mem::size_of;

use nvgsp_fifo::stamp::select_stamp_mode;
use nvgsp_fifo::tail::segment_tail;
use nvgsp_fifo::{
    AdvanceReport as CrateAdvanceReport, EXEC_MAX_SEGMENTS, Engine, FenceRead, FenceRing, GpEntry,
    GpuStamp, NoteKind, PendingStamp, Ring, RingError, RingRole, RingScheduler,
    STAMP_QUEUE_CAPACITY, STAMP_SHARED_SLOT, Segment, SemRelease, StampFence, StampFenceState,
    StampMode, StampQueue, StampSink, SyncReport, TimeSource, WaitError, fence_reached,
};

use crate::common::{
    NV_CRATE_GSP_FIFO, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_FULL, NV_ERR_NO_SPACE,
    NV_ERR_NOT_FOUND, NV_ERR_NOT_READY, NV_ERR_STATE, NV_OK, NvAbi, hdr_for, output_fits,
};

/// `NV_GSP_FIFO_ENTRY_COUNT`.
pub const NV_GSP_FIFO_ENTRY_COUNT: u32 = 512;
/// `NV_GSP_FIFO_MAX_OUTSTANDING`.
pub const NV_GSP_FIFO_MAX_OUTSTANDING: u32 = 384;
/// `NV_GSP_FIFO_EXEC_MAX_SEGMENTS`.
pub const NV_GSP_FIFO_EXEC_MAX_SEGMENTS: u32 = 64;
/// `NV_GSP_FIFO_MAX_SEGMENT_TAIL_WORDS`.
pub const NV_GSP_FIFO_MAX_SEGMENT_TAIL_WORDS: usize = 15;
/// `NV_GSP_FIFO_STAMP_QUEUE_CAPACITY`.
pub const NV_GSP_FIFO_STAMP_QUEUE_CAPACITY: u32 = 4096;
/// `NV_GSP_FIFO_STAMP_SHARED_SLOT`.
pub const NV_GSP_FIFO_STAMP_SHARED_SLOT: u16 = 0xffff;

// ---------------------------------------------------------------------------
// Struct mirrors
// ---------------------------------------------------------------------------

/// `nv_gsp_fifo_host_plan`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFifoHostPlan {
    /// ABI header (filled by the callee).
    pub hdr: NvAbi,
    /// Payload plus tail, in bytes.
    pub bytes: u32,
    /// Bytes the ring advances.
    pub slot_bytes: u32,
    /// The caller must drain before committing.
    pub drain: u32,
    /// `pb_off` must be reset after the drain.
    pub wrap: u32,
}

/// `nv_gsp_fifo_segment_plan`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFifoSegmentPlan {
    /// ABI header (filled by the callee).
    pub hdr: NvAbi,
    /// The caller must drain before committing.
    pub drain: u32,
    /// `pb_off` must be reset after the drain.
    pub wrap: u32,
}

/// `nv_gsp_fifo_segment`: one 8-byte GPFIFO entry source.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFifoSegment {
    /// Pushbuffer VA.
    pub va: u64,
    /// Push length in dwords.
    pub dwords: u32,
    /// `EXEC_NO_PREFETCH` = 1.
    pub flags: u32,
}

/// `nv_gsp_fifo_gp_entry`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFifoGpEntry {
    /// ABI header (filled by the callee).
    pub hdr: NvAbi,
    /// The two GPFIFO dwords.
    pub words: [u32; 2],
    /// Decoded push VA with the low two bits cleared.
    pub va: u64,
    /// Decoded push length in dwords.
    pub dwords: u32,
    /// Decoded flags (only bit 0 is ever set).
    pub flags: u32,
    /// Bit 31 of `words[1]`.
    pub sync_wait: u32,
    /// Reserved, 0.
    pub reserved: u32,
}

/// `nv_gsp_fifo_host_batch`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFifoHostBatch {
    /// ABI header (filled by the callee).
    pub hdr: NvAbi,
    /// Fence tail dwords.
    pub tail: [u32; 8],
    /// Number of valid `tail` dwords (always 8).
    pub tail_words: u32,
    /// Bytes the ring advances.
    pub slot_bytes: u32,
    /// GPU VA of the tail.
    pub tail_va: u64,
    /// The GPFIFO entry pointing at the payload and tail.
    pub entry: NvGspFifoSegment,
}

/// `nv_gsp_fifo_segment_batch`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvGspFifoSegmentBatch {
    /// ABI header (filled by the callee).
    pub hdr: NvAbi,
    /// Segment tail dwords.
    pub tail_words: [u32; NV_GSP_FIFO_MAX_SEGMENT_TAIL_WORDS],
    /// Number of valid `tail_words` entries.
    pub tail_count: u32,
    /// A coherence prologue entry is present.
    pub prologue_present: u32,
    /// GPU VA of the coherence prologue.
    pub prologue_va: u64,
    /// GPFIFO entries: prologue (if any), segments, tail.
    pub entries: [NvGspFifoSegment; NV_GSP_FIFO_EXEC_MAX_SEGMENTS as usize + 2],
    /// Number of valid `entries`.
    pub entry_count: u32,
    /// Reserved, 0.
    pub reserved: u32,
}

impl Default for NvGspFifoSegmentBatch {
    fn default() -> Self {
        Self {
            hdr: NvAbi::default(),
            tail_words: [0; NV_GSP_FIFO_MAX_SEGMENT_TAIL_WORDS],
            tail_count: 0,
            prologue_present: 0,
            prologue_va: 0,
            entries: [NvGspFifoSegment::default(); NV_GSP_FIFO_EXEC_MAX_SEGMENTS as usize + 2],
            entry_count: 0,
            reserved: 0,
        }
    }
}

/// `nv_gsp_fifo_fence_outcome`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFifoFenceOutcome {
    /// ABI header (filled by the callee).
    pub hdr: NvAbi,
    /// The fence reached `seq`.
    pub reached: u32,
    /// Last semaphore value reported to the caller.
    pub completed: u32,
    /// The final semaphore read succeeded.
    pub sem_read_ok: u32,
    /// Timeout after the stall cap.
    pub used_us: u32,
    /// Interruptible sleep slices.
    pub sleeps: u32,
    /// Wake vectors observed.
    pub wakes: u32,
    /// Time spent in the wait.
    pub elapsed_us: u64,
    /// NoteKind: 0 none, 1 note, 2 transition.
    pub note: u32,
    /// A stall capture is due.
    pub capture_due: u32,
    /// The caller must run `stampAdvanceLocked`.
    pub advance_stamps: u32,
    /// The fence caught up and `outstanding` was zeroed.
    pub outstanding_cleared: u32,
    /// 1 = a Recovery was produced.
    pub recovery: u32,
    /// Engine of the recovery (0 GR, 1 CE).
    pub recovery_engine: u32,
    /// Stall start of the recovery.
    pub recovery_since_us: u64,
}

/// `nv_gsp_fifo_now_us`.
pub type NvGspFifoNowUs = unsafe extern "C" fn(*mut c_void) -> u64;
/// `nv_gsp_fifo_delay_us` / `nv_gsp_fifo_sleep_us`.
pub type NvGspFifoDelayFn = unsafe extern "C" fn(*mut c_void, u32);
/// `nv_gsp_fifo_read_sem`; non-zero on success.
pub type NvGspFifoReadSem = unsafe extern "C" fn(*mut c_void, u32, *mut u32) -> i32;

/// `nv_gsp_fifo_wait_io`: clocks and the semaphore read.
///
/// All four callbacks are required: `wait_sem` is bounded by its iteration
/// count, but `wait_fence_sleep` terminates on the clock, so a NULL
/// `delay_us`/`sleep_us` could spin forever.  A missing callback is
/// `NV_ERR_BAD_ARGUMENT` at the entry point instead.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspFifoWaitIo {
    /// The caller's context.
    pub ctx: *mut c_void,
    /// Monotonic microsecond clock.
    pub now_us: Option<NvGspFifoNowUs>,
    /// Busy-wait.
    pub delay_us: Option<NvGspFifoDelayFn>,
    /// Interruptible sleep.
    pub sleep_us: Option<NvGspFifoDelayFn>,
    /// Read the engine's fence semaphore.
    pub read_sem: Option<NvGspFifoReadSem>,
}

/// `nv_gsp_fifo_stamp`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFifoStamp {
    /// Stamp value.
    pub value: u32,
    /// Ring sequence this stamp releases.
    pub seq: u32,
    /// Byte offset inside the stamp context block.
    pub offset: u32,
    /// Client channel serial (0 for the shared ring).
    pub serial: u32,
    /// Channel slot, or `0xFFFF`.
    pub slot: u16,
    /// Reserved, 0.
    pub reserved0: u16,
    /// Reserved, 0.
    pub reserved1: u32,
}

/// `nv_gsp_fifo_stamp_report`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspFifoStampReport {
    /// ABI header (filled by the callee).
    pub hdr: NvAbi,
    /// At least one entry advanced.
    pub moved: u32,
    /// Entries advanced.
    pub advanced: u32,
    /// `stampWritten_` after the pass.
    pub written: u32,
    /// Entries still queued.
    pub pending: u32,
}

/// `nv_gsp_fifo_state_for`; 0 Sem, 1 Complete, 2 Unreadable, 3 NoRing.
pub type NvGspFifoStateFor =
    unsafe extern "C" fn(*mut c_void, *const NvGspFifoStamp, *mut u32) -> i32;
/// `nv_gsp_fifo_write_stamp`; non-zero on success.
pub type NvGspFifoWriteStamp = unsafe extern "C" fn(*mut c_void, u32, u32) -> i32;

/// `nv_gsp_fifo_stamp_io`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspFifoStampIo {
    /// The caller's context.
    pub ctx: *mut c_void,
    /// Fence state of a queued stamp.
    pub state_for: Option<NvGspFifoStateFor>,
    /// Write one ordered stamp dword.
    pub write_stamp: Option<NvGspFifoWriteStamp>,
}

// ---------------------------------------------------------------------------
// Opaque handles
// ---------------------------------------------------------------------------

/// `nv_gsp_fifo_ring`.
pub struct NvGspFifoRing {
    inner: Option<Ring>,
    /// A scheduler holds this handle; see the module comment.
    in_scheduler: bool,
}

/// `nv_gsp_fifo_scheduler`.
pub struct NvGspFifoScheduler {
    inner: RingScheduler,
    gr: *mut NvGspFifoRing,
    ce: *mut NvGspFifoRing,
}

/// `nv_gsp_fifo_stamp_queue`.
pub struct NvGspFifoStampQueue {
    queue: StampQueue,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn ring_error(error: RingError) -> i32 {
    match error {
        RingError::BadCapacity | RingError::BadSegmentCount | RingError::BadSegment => {
            NV_ERR_BAD_ARGUMENT
        }
        RingError::NoSpace | RingError::SlotOverflow => NV_ERR_NO_SPACE,
    }
}

fn engine_from_c(engine: u32) -> Option<Engine> {
    match engine {
        0 => Some(Engine::Gr),
        1 => Some(Engine::Ce),
        _ => None,
    }
}

fn segment_from_gp(entry: GpEntry) -> NvGspFifoSegment {
    NvGspFifoSegment {
        va: entry.va,
        dwords: entry.dwords,
        flags: entry.flags,
    }
}

/// # Safety
///
/// `ring` must be null or a valid, exclusively borrowed handle created by
/// `nv_gsp_fifo_ring_create`.
unsafe fn ring_mut<'a>(ring: *mut NvGspFifoRing) -> Result<&'a mut Ring, i32> {
    if ring.is_null() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: the caller guarantees a live, exclusively used handle.
    let handle = unsafe { &mut *ring };
    match handle.inner.as_mut() {
        Some(ring) => Ok(ring),
        None => Err(NV_ERR_STATE),
    }
}

/// # Safety
///
/// `ring` must be null or a valid, shared handle created by
/// `nv_gsp_fifo_ring_create`.
unsafe fn ring_ref<'a>(ring: *const NvGspFifoRing) -> Result<&'a Ring, i32> {
    if ring.is_null() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: the caller guarantees a live, shared handle.
    let handle = unsafe { &*ring };
    match handle.inner.as_ref() {
        Some(ring) => Ok(ring),
        None => Err(NV_ERR_STATE),
    }
}

// ---------------------------------------------------------------------------
// Version / count
// ---------------------------------------------------------------------------

/// `nv_gsp_fifo_abi_info`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_abi_info(out: *mut NvAbi) -> i32 {
    crate::common::abi_info(out, NV_CRATE_GSP_FIFO)
}

/// Number of functions declared in `nv_gsp_fifo.h` (31).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_function_count() -> i32 {
    31
}

// ---------------------------------------------------------------------------
// Entry codec
// ---------------------------------------------------------------------------

/// `nv_gsp_fifo_entry_encode`: validates the segment, then `GpEntry::encode()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_entry_encode(
    va: u64,
    dwords: u32,
    flags: u32,
    out_words: *mut u32,
) -> i32 {
    if out_words.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let segment = Segment::new(va, dwords, flags);
    if segment.validate().is_err() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let words = GpEntry::new(va, dwords, flags).encode();
    // SAFETY: `out_words` points at the caller's two-dword array.
    unsafe { core::ptr::copy_nonoverlapping(words.as_ptr(), out_words, words.len()) };
    NV_OK
}

/// `nv_gsp_fifo_entry_decode`: `GpEntry::decode()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_entry_decode(words: *const u32, out: *mut NvGspFifoGpEntry) -> i32 {
    if words.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `words` points at the caller's two-dword entry; `out` is
    // writable and its header is checked before any field is written.
    let (input, out) = unsafe { ([*words, *words.add(1)], &mut *out) };
    if !output_fits(&out.hdr, size_of::<NvGspFifoGpEntry>()) {
        return NV_ERR_ABI;
    }
    let entry = GpEntry::decode(input);
    *out = NvGspFifoGpEntry {
        hdr: hdr_for::<NvGspFifoGpEntry>(NV_CRATE_GSP_FIFO),
        words: input,
        va: entry.va,
        dwords: entry.dwords,
        flags: entry.flags,
        sync_wait: u32::from(entry.sync_wait()),
        reserved: 0,
    };
    NV_OK
}

/// `nv_gsp_fifo_segment_valid`: 1 when `execSegmentValid` accepts the segment.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_segment_valid(va: u64, dwords: u32, flags: u32) -> i32 {
    i32::from(Segment::new(va, dwords, flags).is_valid())
}

// ---------------------------------------------------------------------------
// Tails
// ---------------------------------------------------------------------------

/// `nv_gsp_fifo_tail_sem`: the eight-word semaphore release.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_tail_sem(
    sem_va: u64,
    seq: u32,
    wfi: i32,
    out_words: *mut u32,
) -> i32 {
    if out_words.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let release = SemRelease {
        sem_va,
        seq,
        no_wfi: wfi == 0,
    };
    let words = release.words();
    // SAFETY: `out_words` points at the caller's eight-dword array.
    unsafe { core::ptr::copy_nonoverlapping(words.as_ptr(), out_words, words.len()) };
    NV_OK
}

/// `nv_gsp_fifo_tail_stamp`: the six-word GPU stamp release.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_tail_stamp(stamp_va: u64, value: u32, out_words: *mut u32) -> i32 {
    if out_words.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let words = GpuStamp::new(stamp_va, value).words();
    // SAFETY: `out_words` points at the caller's six-dword array.
    unsafe { core::ptr::copy_nonoverlapping(words.as_ptr(), out_words, words.len()) };
    NV_OK
}

/// `nv_gsp_fifo_tail_segment`: coherence head + optional stamp + fence.
///
/// `out_count` always receives the required dword count.  `out_words = NULL`
/// (with `cap = 0`) is the size query and returns `NV_OK`; a non-null but
/// too-small array returns `NV_ERR_NO_SPACE` after writing the dwords that fit.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn nv_gsp_fifo_tail_segment(
    coherent: i32,
    wfi: i32,
    has_stamp: i32,
    stamp_va: u64,
    stamp_value: u32,
    sem_va: u64,
    seq: u32,
    out_words: *mut u32,
    cap: u32,
    out_count: *mut u32,
) -> i32 {
    if out_count.is_null() || (out_words.is_null() && cap != 0) {
        return NV_ERR_BAD_ARGUMENT;
    }
    let stamp = if has_stamp != 0 {
        Some(GpuStamp::new(stamp_va, stamp_value))
    } else {
        None
    };
    let fence = SemRelease {
        sem_va,
        seq,
        no_wfi: wfi == 0,
    };
    let words = segment_tail(coherent != 0, stamp, fence);
    // SAFETY: `out_count` was checked non-null.
    unsafe { *out_count = words.len() as u32 };
    if out_words.is_null() {
        return NV_OK;
    }
    let copied = core::cmp::min(cap as usize, words.len());
    if copied != 0 {
        // SAFETY: `out_words` is non-null and the caller guarantees `cap`
        // writable dwords; `copied <= cap`.
        unsafe {
            core::ptr::copy_nonoverlapping(words.as_ptr(), out_words, copied);
        }
    }
    if copied < words.len() {
        return NV_ERR_NO_SPACE;
    }
    NV_OK
}

// ---------------------------------------------------------------------------
// Ring
// ---------------------------------------------------------------------------

/// `nv_gsp_fifo_ring_create`: `Ring::new()`; `role` is 0 GR / 1 CE.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_create(
    role: u32,
    pb_bytes: u32,
    pb_va: u64,
    sem_va: u64,
    out: *mut *mut NvGspFifoRing,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let role = match role {
        0 => RingRole::SharedGr,
        1 => RingRole::SharedCe,
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    let ring = match Ring::new(role, pb_bytes, pb_va, sem_va) {
        Ok(ring) => ring,
        Err(error) => return ring_error(error),
    };
    let handle = Box::new(NvGspFifoRing {
        inner: Some(ring),
        in_scheduler: false,
    });
    // SAFETY: `out` is non-null and writable.
    unsafe { *out = Box::into_raw(handle) };
    NV_OK
}

/// `nv_gsp_fifo_ring_destroy`.
///
/// A ring that was handed to `nv_gsp_fifo_scheduler_create` must not be
/// destroyed before the scheduler: the scheduler would keep using a freed
/// address.  That ordering error is reported as `NV_ERR_STATE` instead of
/// freeing the ring.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_destroy(ring: *mut NvGspFifoRing) -> i32 {
    if ring.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the handle came from `nv_gsp_fifo_ring_create` and is destroyed
    // exactly once.
    let handle = unsafe { &mut *ring };
    if handle.in_scheduler {
        return NV_ERR_STATE;
    }
    // SAFETY: as above; no scheduler references the handle.
    unsafe { drop(Box::from_raw(ring)) };
    NV_OK
}

/// `nv_gsp_fifo_ring_plan_host`: `plan_host_submit()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_plan_host(
    ring: *mut NvGspFifoRing,
    count_dwords: u32,
    out: *mut NvGspFifoHostPlan,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated by `ring_ref`; `out` is non-null.
    let ring = match unsafe { ring_ref(ring) } {
        Ok(ring) => ring,
        Err(status) => return status,
    };
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspFifoHostPlan>()) {
        return NV_ERR_ABI;
    }
    match ring.plan_host_submit(count_dwords) {
        Ok(plan) => {
            *out = NvGspFifoHostPlan {
                hdr: hdr_for::<NvGspFifoHostPlan>(NV_CRATE_GSP_FIFO),
                bytes: plan.bytes,
                slot_bytes: plan.slot_bytes,
                drain: u32::from(plan.drain),
                wrap: u32::from(plan.wrap),
            };
            NV_OK
        }
        Err(error) => ring_error(error),
    }
}

/// `nv_gsp_fifo_ring_begin_host`: `++*ring.seq`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_begin_host(ring: *mut NvGspFifoRing, out_seq: *mut u32) -> i32 {
    if out_seq.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated by `ring_mut`; `out_seq` is non-null.
    let ring = match unsafe { ring_mut(ring) } {
        Ok(ring) => ring,
        Err(status) => return status,
    };
    // SAFETY: `out_seq` was checked non-null.
    unsafe { *out_seq = ring.begin_host_submit() };
    NV_OK
}

/// `nv_gsp_fifo_ring_commit_host`: `commit_host_submit()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_commit_host(
    ring: *mut NvGspFifoRing,
    bytes: u32,
    async_: i32,
) -> i32 {
    // SAFETY: validated by `ring_mut`.
    let ring = match unsafe { ring_mut(ring) } {
        Ok(ring) => ring,
        Err(status) => return status,
    };
    match ring.commit_host_submit(bytes, async_ != 0) {
        Ok(()) => NV_OK,
        Err(error) => ring_error(error),
    }
}

/// `nv_gsp_fifo_ring_build_host`: `build_host_batch()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_build_host(
    ring: *const NvGspFifoRing,
    count_dwords: u32,
    seq: u32,
    out: *mut NvGspFifoHostBatch,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated by `ring_ref`; `out` is non-null.
    let ring = match unsafe { ring_ref(ring) } {
        Ok(ring) => ring,
        Err(status) => return status,
    };
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspFifoHostBatch>()) {
        return NV_ERR_ABI;
    }
    let batch = ring.build_host_batch(count_dwords, seq);
    *out = NvGspFifoHostBatch {
        hdr: hdr_for::<NvGspFifoHostBatch>(NV_CRATE_GSP_FIFO),
        tail: batch.tail,
        tail_words: batch.tail.len() as u32,
        slot_bytes: batch.slot_bytes,
        tail_va: batch.tail_va,
        entry: segment_from_gp(batch.entry),
    };
    NV_OK
}

/// `nv_gsp_fifo_ring_plan_segments`: `plan_segments()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_plan_segments(
    ring: *mut NvGspFifoRing,
    count: u32,
    out: *mut NvGspFifoSegmentPlan,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated by `ring_ref`; `out` is non-null.
    let ring = match unsafe { ring_ref(ring) } {
        Ok(ring) => ring,
        Err(status) => return status,
    };
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspFifoSegmentPlan>()) {
        return NV_ERR_ABI;
    }
    match ring.plan_segments(count) {
        Ok(plan) => {
            *out = NvGspFifoSegmentPlan {
                hdr: hdr_for::<NvGspFifoSegmentPlan>(NV_CRATE_GSP_FIFO),
                drain: u32::from(plan.drain),
                wrap: u32::from(plan.wrap),
            };
            NV_OK
        }
        Err(error) => ring_error(error),
    }
}

/// `nv_gsp_fifo_ring_commit_segments`: `commit_segments()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_commit_segments(
    ring: *mut NvGspFifoRing,
    count: u32,
    coherent: i32,
) -> i32 {
    // SAFETY: validated by `ring_mut`.
    let ring = match unsafe { ring_mut(ring) } {
        Ok(ring) => ring,
        Err(status) => return status,
    };
    match ring.commit_segments(count, coherent != 0) {
        Ok(()) => NV_OK,
        Err(error) => ring_error(error),
    }
}

/// `nv_gsp_fifo_ring_build_segments`: `build_segment_batch()` flattened.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn nv_gsp_fifo_ring_build_segments(
    ring: *mut NvGspFifoRing,
    segments: *const NvGspFifoSegment,
    count: u32,
    seq: u32,
    coherent: i32,
    no_wfi: i32,
    has_stamp: i32,
    stamp_va: u64,
    stamp_value: u32,
    out: *mut NvGspFifoSegmentBatch,
) -> i32 {
    if out.is_null() || segments.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if count == 0 || count > EXEC_MAX_SEGMENTS {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the caller guarantees `count` readable segments and `out` is
    // writable with a header that is checked below.
    let (inputs, out) = unsafe {
        (
            core::slice::from_raw_parts(segments, count as usize),
            &mut *out,
        )
    };
    if !output_fits(&out.hdr, size_of::<NvGspFifoSegmentBatch>()) {
        return NV_ERR_ABI;
    }
    // SAFETY: validated by `ring_ref`.
    let ring = match unsafe { ring_ref(ring) } {
        Ok(ring) => ring,
        Err(status) => return status,
    };
    let mut parsed: Vec<Segment> = Vec::with_capacity(inputs.len());
    for segment in inputs {
        parsed.push(Segment::new(segment.va, segment.dwords, segment.flags));
    }
    let stamp = if has_stamp != 0 {
        Some(GpuStamp::new(stamp_va, stamp_value))
    } else {
        None
    };
    match ring.build_segment_batch(&parsed, coherent != 0, stamp, seq, no_wfi != 0) {
        Ok(batch) => {
            let mut flattened = NvGspFifoSegmentBatch {
                hdr: hdr_for::<NvGspFifoSegmentBatch>(NV_CRATE_GSP_FIFO),
                ..NvGspFifoSegmentBatch::default()
            };
            flattened.tail_count = batch.tail_words.len() as u32;
            for (dst, src) in flattened.tail_words.iter_mut().zip(batch.tail_words.iter()) {
                *dst = *src;
            }
            flattened.prologue_present = u32::from(batch.prologue_va.is_some());
            flattened.prologue_va = batch.prologue_va.unwrap_or(0);
            flattened.entry_count = batch.entries.len() as u32;
            for (dst, src) in flattened.entries.iter_mut().zip(batch.entries.iter()) {
                *dst = segment_from_gp(*src);
            }
            *out = flattened;
            NV_OK
        }
        Err(error) => ring_error(error),
    }
}

/// `nv_gsp_fifo_fence_reached`: wrap-safe `(SInt32)(value - seq) >= 0`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_fence_reached(value: u32, seq: u32) -> i32 {
    i32::from(fence_reached(value, seq))
}

// ---------------------------------------------------------------------------
// Scheduler
// ---------------------------------------------------------------------------

struct CProbe {
    ctx: *mut c_void,
    read_sem: NvGspFifoReadSem,
}

impl FenceRing for CProbe {
    fn read_fence(&mut self, engine: Engine) -> FenceRead {
        let mut value = 0u32;
        // SAFETY: `read_sem` was validated non-null; `value` is a stack local
        // owned by this call and `ctx` is the caller's opaque pointer.
        let ok = unsafe { (self.read_sem)(self.ctx, engine as u32, &mut value) };
        if ok != 0 {
            FenceRead::Value(value)
        } else {
            // The header has no "ring disappeared" channel, so a failed read is
            // always the MMIO-error arm.
            FenceRead::MmioError
        }
    }
}

struct CClock {
    ctx: *mut c_void,
    now_us: NvGspFifoNowUs,
    delay_us: NvGspFifoDelayFn,
    sleep_us: NvGspFifoDelayFn,
}

impl TimeSource for CClock {
    fn now_us(&self) -> u64 {
        // SAFETY: validated non-null; the caller's clock callback is allowed to
        // observe its own context.
        unsafe { (self.now_us)(self.ctx) }
    }

    fn delay_us(&mut self, us: u32) {
        // SAFETY: as in `now_us`.
        unsafe { (self.delay_us)(self.ctx, us) }
    }

    fn sleep_us(&mut self, us: u32) {
        // SAFETY: as in `now_us`.
        unsafe { (self.sleep_us)(self.ctx, us) }
    }
}

impl NvGspFifoScheduler {
    /// Moves the caller's rings into the scheduler for one call.
    ///
    /// # Safety
    ///
    /// The `gr`/`ce` pointers stored in `self` must be null or live handles,
    /// and no other code may borrow those handles at the same time.
    unsafe fn import_rings(&mut self) {
        if !self.gr.is_null() {
            // SAFETY: guaranteed by the caller; the handle is live and no
            // other borrow exists for the duration of this call.
            self.inner.gr = unsafe { (*self.gr).inner.take() };
        }
        if !self.ce.is_null() {
            // SAFETY: as above.
            self.inner.ce = unsafe { (*self.ce).inner.take() };
        }
    }

    /// Moves the rings back after the call.
    ///
    /// # Safety
    ///
    /// Same contract as [`import_rings`](Self::import_rings).
    unsafe fn export_rings(&mut self) {
        if !self.gr.is_null() {
            // SAFETY: guaranteed by the caller; the handle is live.
            unsafe { (*self.gr).inner = self.inner.gr.take() };
        }
        if !self.ce.is_null() {
            // SAFETY: as above.
            unsafe { (*self.ce).inner = self.inner.ce.take() };
        }
    }
}

/// `nv_gsp_fifo_scheduler_create`: `RingScheduler::new(gr, ce)`.
///
/// Either ring may be NULL.  The scheduler borrows both handles: they must
/// outlive it, and the same handle must not be given to a second scheduler.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_scheduler_create(
    gr: *mut NvGspFifoRing,
    ce: *mut NvGspFifoRing,
    out: *mut *mut NvGspFifoScheduler,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if !gr.is_null() && gr == ce {
        return NV_ERR_BAD_ARGUMENT;
    }
    // Both handles must currently own their ring, otherwise a second
    // scheduler would silently see an empty engine.  A handle already owned by
    // another scheduler is refused for the same reason.
    if !gr.is_null() {
        // SAFETY: the caller passes a handle from `nv_gsp_fifo_ring_create`.
        let handle = unsafe { &*gr };
        if handle.in_scheduler || handle.inner.is_none() {
            return NV_ERR_STATE;
        }
    }
    if !ce.is_null() {
        // SAFETY: as above.
        let handle = unsafe { &*ce };
        if handle.in_scheduler || handle.inner.is_none() {
            return NV_ERR_STATE;
        }
    }
    // SAFETY: both handles were just checked to own a ring.
    let gr_ring = unsafe { gr.as_mut().and_then(|handle| handle.inner.take()) };
    // SAFETY: as above.
    let ce_ring = unsafe { ce.as_mut().and_then(|handle| handle.inner.take()) };
    let mut scheduler = NvGspFifoScheduler {
        inner: RingScheduler::new(gr_ring, ce_ring),
        gr,
        ce,
    };
    // SAFETY: both stored pointers are the live handles checked above.
    unsafe { scheduler.export_rings() };
    if !gr.is_null() {
        // SAFETY: checked above.
        unsafe { (*gr).in_scheduler = true };
    }
    if !ce.is_null() {
        // SAFETY: checked above.
        unsafe { (*ce).in_scheduler = true };
    }
    let handle = Box::new(scheduler);
    // SAFETY: `out` is non-null and writable.
    unsafe { *out = Box::into_raw(handle) };
    NV_OK
}

/// `nv_gsp_fifo_scheduler_destroy`.
///
/// Gives the ring handles back (clears the scheduler marker) so they can be
/// destroyed or handed to a new scheduler.  The rings themselves are not freed.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_scheduler_destroy(sched: *mut NvGspFifoScheduler) -> i32 {
    if sched.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the handle came from `nv_gsp_fifo_scheduler_create`, is
    // destroyed exactly once, and its rings (if any) outlive it by contract.
    let scheduler = unsafe { &mut *sched };
    if !scheduler.gr.is_null() {
        // SAFETY: the ring outlives the scheduler by contract.
        unsafe { (*scheduler.gr).in_scheduler = false };
    }
    if !scheduler.ce.is_null() {
        // SAFETY: as above.
        unsafe { (*scheduler.ce).in_scheduler = false };
    }
    // SAFETY: as above; the rings were given back by the last call.
    unsafe { drop(Box::from_raw(sched)) };
    NV_OK
}

/// `nv_gsp_fifo_scheduler_reset`: `apply_reset()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_scheduler_reset(
    sched: *mut NvGspFifoScheduler,
    gr_persistent: i32,
    ce_persistent: i32,
) -> i32 {
    if sched.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null handle used exclusively by the caller.
    let sched = unsafe { &mut *sched };
    sched
        .inner
        .apply_reset(gr_persistent != 0, ce_persistent != 0);
    NV_OK
}

/// `nv_gsp_fifo_scheduler_wait`: `wait_fence()` driven through `io`.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn nv_gsp_fifo_scheduler_wait(
    sched: *mut NvGspFifoScheduler,
    engine: u32,
    seq: u32,
    timeout_us: u32,
    io: *const NvGspFifoWaitIo,
    out: *mut NvGspFifoFenceOutcome,
) -> i32 {
    if sched.is_null() || io.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let engine = match engine_from_c(engine) {
        Some(engine) => engine,
        None => return NV_ERR_BAD_ARGUMENT,
    };
    // SAFETY: three non-null pointers; `io` is a const input of the header's
    // fixed layout and `out` is writable.
    let (io, out) = unsafe { (&*io, &mut *out) };
    if !output_fits(&out.hdr, size_of::<NvGspFifoFenceOutcome>()) {
        return NV_ERR_ABI;
    }
    let (now_us, delay_us, sleep_us, read_sem) =
        match (io.now_us, io.delay_us, io.sleep_us, io.read_sem) {
            (Some(now_us), Some(delay_us), Some(sleep_us), Some(read_sem)) => {
                (now_us, delay_us, sleep_us, read_sem)
            }
            _ => return NV_ERR_BAD_ARGUMENT,
        };
    let mut probe = CProbe {
        ctx: io.ctx,
        read_sem,
    };
    let mut clock = CClock {
        ctx: io.ctx,
        now_us,
        delay_us,
        sleep_us,
    };
    // SAFETY: non-null handle used exclusively; its ring pointers are the live
    // handles documented at `scheduler_create`.
    let sched = unsafe { &mut *sched };
    // SAFETY: as above; no other borrow of the rings exists during the call.
    unsafe { sched.import_rings() };
    let result = sched
        .inner
        .wait_fence(engine, seq, timeout_us, &mut probe, &mut clock);
    // SAFETY: as above; the scheduler gives the rings back before returning.
    unsafe { sched.export_rings() };
    let outcome = match result {
        Ok(outcome) => outcome,
        // No ring for this engine, or the ring was torn down while sleeping:
        // both are `kIOReturnNotReady` in the kext.
        Err(WaitError::NoRing | WaitError::RingGone) => return NV_ERR_NOT_READY,
    };
    let recovery = outcome.recovery;
    *out = NvGspFifoFenceOutcome {
        hdr: hdr_for::<NvGspFifoFenceOutcome>(NV_CRATE_GSP_FIFO),
        reached: u32::from(outcome.reached),
        completed: outcome.completed,
        sem_read_ok: u32::from(outcome.sem_read_ok),
        used_us: outcome.used_us,
        sleeps: outcome.sleeps,
        wakes: outcome.wakes,
        elapsed_us: outcome.elapsed_us,
        // NoteKind 1 covers both "reached" and "missed": the header's comment
        // says "1 = note", and a missed wait is exactly the note the engine-0
        // path needs.  A hung transition is 2.
        note: match (outcome.note, outcome.transition.is_some()) {
            (NoteKind::NotRequested, false) => 0,
            (_, true) => 2,
            _ => 1,
        },
        capture_due: u32::from(outcome.capture_due),
        advance_stamps: u32::from(outcome.advance_stamps),
        outstanding_cleared: u32::from(outcome.outstanding_cleared),
        recovery: u32::from(recovery.is_some()),
        recovery_engine: recovery.map_or(0, |recovery| engine_to_c(recovery.engine)),
        recovery_since_us: recovery.map_or(0, |recovery| recovery.stalled_since_us),
    };
    NV_OK
}

fn engine_to_c(engine: Engine) -> u32 {
    match engine {
        Engine::Gr => 0,
        Engine::Ce => 1,
    }
}

/// `nv_gsp_fifo_scheduler_recoveries`: `take_recoveries()`.
///
/// If `cap` is too small the recoveries are *not* drained: `*out_count` gets
/// the total and the call returns `NV_ERR_NO_SPACE`, so a second call with the
/// real size cannot lose an entry.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_scheduler_recoveries(
    sched: *mut NvGspFifoScheduler,
    out_engine: *mut u32,
    out_sem: *mut u32,
    out_since_us: *mut u64,
    cap: u32,
    out_count: *mut u32,
) -> i32 {
    if sched.is_null() || out_count.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if cap != 0 && (out_engine.is_null() || out_sem.is_null() || out_since_us.is_null()) {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null handle used exclusively by the caller.
    let sched = unsafe { &mut *sched };
    let total = sched.inner.recoveries().len();
    if cap as usize >= total {
        let taken = sched.inner.take_recoveries();
        for (index, recovery) in taken.iter().enumerate() {
            // SAFETY: `index < taken.len() <= cap`; the three arrays were
            // checked non-null when `cap != 0` (and `taken` is non-empty here
            // only in that case).
            unsafe {
                *out_engine.add(index) = engine_to_c(recovery.engine);
                *out_sem.add(index) = recovery.sem;
                *out_since_us.add(index) = recovery.stalled_since_us;
            }
        }
        // SAFETY: `out_count` was checked non-null.
        unsafe { *out_count = taken.len() as u32 };
        return NV_OK;
    }
    for (index, recovery) in sched.inner.recoveries().iter().enumerate() {
        if index >= cap as usize {
            break;
        }
        // SAFETY: `index < cap` and the three arrays hold `cap` entries.
        unsafe {
            *out_engine.add(index) = engine_to_c(recovery.engine);
            *out_sem.add(index) = recovery.sem;
            *out_since_us.add(index) = recovery.stalled_since_us;
        }
    }
    // SAFETY: `out_count` was checked non-null.
    unsafe { *out_count = total as u32 };
    NV_ERR_NO_SPACE
}

/// `nv_gsp_fifo_scheduler_sync`: `sync_ring_seq()`; `*out_resynced` is 1 when
/// either ring's sequence was re-read.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_scheduler_sync(
    sched: *mut NvGspFifoScheduler,
    gr: i32,
    ce: i32,
    io: *const NvGspFifoWaitIo,
    out_resynced: *mut u32,
) -> i32 {
    if sched.is_null() || io.is_null() || out_resynced.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `io` is a const input of the header's fixed layout.
    let io = unsafe { &*io };
    let read_sem = match io.read_sem {
        Some(read_sem) => read_sem,
        None => return NV_ERR_BAD_ARGUMENT,
    };
    let mut probe = CProbe {
        ctx: io.ctx,
        read_sem,
    };
    // SAFETY: non-null handle used exclusively; ring pointers are the live
    // handles documented at `scheduler_create`.
    let sched = unsafe { &mut *sched };
    // SAFETY: as above.
    unsafe { sched.import_rings() };
    let report: SyncReport = sched.inner.sync_ring_seq(gr != 0, ce != 0, &mut probe);
    // SAFETY: as above.
    unsafe { sched.export_rings() };
    // SAFETY: `out_resynced` was checked non-null.
    unsafe {
        *out_resynced = u32::from(report.gr.is_some() || report.ce.is_some());
    }
    NV_OK
}

// ---------------------------------------------------------------------------
// Stamp queue
// ---------------------------------------------------------------------------

/// `nv_gsp_fifo_stamp_queue_create`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_queue_create(out: *mut *mut NvGspFifoStampQueue) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let queue = Box::new(NvGspFifoStampQueue {
        queue: StampQueue::new(),
    });
    // SAFETY: `out` is non-null and writable.
    unsafe { *out = Box::into_raw(queue) };
    NV_OK
}

/// `nv_gsp_fifo_stamp_queue_destroy`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_queue_destroy(queue: *mut NvGspFifoStampQueue) -> i32 {
    if queue.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the handle came from `nv_gsp_fifo_stamp_queue_create` and is
    // destroyed exactly once.
    unsafe { drop(Box::from_raw(queue)) };
    NV_OK
}

/// `nv_gsp_fifo_stamp_push`: `push()`; `NV_ERR_FULL` when 4096 are queued.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_push(
    queue: *mut NvGspFifoStampQueue,
    stamp: *const NvGspFifoStamp,
) -> i32 {
    if queue.is_null() || stamp.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both pointers are non-null; `stamp` is a const input of the
    // header's fixed layout.
    let (queue, stamp) = unsafe { (&mut *queue, &*stamp) };
    let pending = PendingStamp {
        value: stamp.value,
        seq: stamp.seq,
        offset: stamp.offset,
        serial: stamp.serial,
        slot: stamp.slot,
    };
    match queue.queue.push(pending) {
        Ok(()) => NV_OK,
        Err(_) => NV_ERR_FULL,
    }
}

/// `nv_gsp_fifo_stamp_entry`: the queued entry at absolute position `index`.
///
/// Only positions inside the live window `[head, head + len)` are served; a
/// stale slot (already advanced, or never written) is `NV_ERR_NOT_FOUND`
/// instead of returning uninitialised queue contents.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_entry(
    queue: *const NvGspFifoStampQueue,
    index: u32,
    out: *mut NvGspFifoStamp,
) -> i32 {
    if queue.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both pointers are non-null; `queue` is a shared handle and `out`
    // is writable.
    let (queue, out) = unsafe { (&*queue, &mut *out) };
    if index.wrapping_sub(queue.queue.head()) >= queue.queue.len() {
        return NV_ERR_NOT_FOUND;
    }
    let stamp = queue.queue.entry(index);
    *out = NvGspFifoStamp {
        value: stamp.value,
        seq: stamp.seq,
        offset: stamp.offset,
        serial: stamp.serial,
        slot: stamp.slot,
        reserved0: 0,
        reserved1: 0,
    };
    NV_OK
}

/// `nv_gsp_fifo_stamp_reset`: `reset()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_reset(queue: *mut NvGspFifoStampQueue) -> i32 {
    if queue.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null handle used exclusively by the caller.
    unsafe { &mut *queue }.queue.reset();
    NV_OK
}

struct CStampFence {
    ctx: *mut c_void,
    state_for: NvGspFifoStateFor,
}

impl StampFence for CStampFence {
    fn state_for(&mut self, stamp: &PendingStamp) -> StampFenceState {
        let input = NvGspFifoStamp {
            value: stamp.value,
            seq: stamp.seq,
            offset: stamp.offset,
            serial: stamp.serial,
            slot: stamp.slot,
            reserved0: 0,
            reserved1: 0,
        };
        let mut value = 0u32;
        // SAFETY: `state_for` was validated non-null; `input` and `value` are
        // stack locals owned by this call and `ctx` is the caller's pointer.
        let code = unsafe { (self.state_for)(self.ctx, &input, &mut value) };
        match code {
            0 => StampFenceState::Sem(value),
            1 => StampFenceState::Complete,
            // 2 and 3 are the header's own Unreadable/NoRing arms.  An
            // out-of-range code is treated as Unreadable, which stops the
            // queue: a broken callback must never let a stamp overtake work
            // that has not landed.
            _ => StampFenceState::Unreadable,
        }
    }
}

struct CStampSink {
    ctx: *mut c_void,
    write_stamp: NvGspFifoWriteStamp,
}

impl StampSink for CStampSink {
    fn write_stamp(&mut self, offset: u32, value: u32) -> bool {
        // SAFETY: validated non-null; the arguments are values and `ctx` is the
        // caller's opaque pointer.
        unsafe { (self.write_stamp)(self.ctx, offset, value) != 0 }
    }
}

/// `nv_gsp_fifo_stamp_advance`: `advance()` driven through `io`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_advance(
    queue: *mut NvGspFifoStampQueue,
    enabled: i32,
    io: *const NvGspFifoStampIo,
    out: *mut NvGspFifoStampReport,
) -> i32 {
    if queue.is_null() || io.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: three non-null pointers; `io` is a const input of the header's
    // fixed layout and `out` is writable.
    let (io, out) = unsafe { (&*io, &mut *out) };
    if !output_fits(&out.hdr, size_of::<NvGspFifoStampReport>()) {
        return NV_ERR_ABI;
    }
    let (state_for, write_stamp) = match (io.state_for, io.write_stamp) {
        (Some(state_for), Some(write_stamp)) => (state_for, write_stamp),
        _ => return NV_ERR_BAD_ARGUMENT,
    };
    // SAFETY: non-null handle used exclusively by the caller.
    let queue = unsafe { &mut *queue };
    let mut fence = CStampFence {
        ctx: io.ctx,
        state_for,
    };
    let mut sink = CStampSink {
        ctx: io.ctx,
        write_stamp,
    };
    let report: CrateAdvanceReport = queue.queue.advance(enabled != 0, &mut sink, &mut fence);
    *out = NvGspFifoStampReport {
        hdr: hdr_for::<NvGspFifoStampReport>(NV_CRATE_GSP_FIFO),
        moved: u32::from(report.moved),
        advanced: report.advanced,
        written: report.written,
        pending: queue.queue.len(),
    };
    NV_OK
}

/// `nv_gsp_fifo_stamp_mode`: 0 none, 1 GPU, 2 CPU.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_mode(
    stamp_present: i32,
    engine_is_gr: i32,
    any_client_channel: i32,
    queue_len: u32,
    out_mode: *mut u32,
) -> i32 {
    if out_mode.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let mode = select_stamp_mode(
        stamp_present != 0,
        engine_is_gr != 0,
        any_client_channel != 0,
        queue_len,
    );
    // SAFETY: `out_mode` was checked non-null.
    unsafe {
        *out_mode = match mode {
            StampMode::None => 0,
            StampMode::Gpu => 1,
            StampMode::Cpu => 2,
        };
    }
    NV_OK
}

// The header's queue capacity and shared slot are asserted against the crate's
// own constants so a future crate change cannot silently shift this ABI.
const _: () = assert!(STAMP_QUEUE_CAPACITY == NV_GSP_FIFO_STAMP_QUEUE_CAPACITY);
const _: () = assert!(STAMP_SHARED_SLOT == NV_GSP_FIFO_STAMP_SHARED_SLOT);
