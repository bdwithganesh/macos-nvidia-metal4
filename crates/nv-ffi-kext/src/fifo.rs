//! `nv_gsp_fifo.h`: the 25 allocator-free declarations.
//!
//! * GPFIFO entry encode/decode/validate, the two tail builders, the combined
//!   segment tail, the wrap-safe fence comparison and the stamp-mode selector
//!   call the crate directly.
//! * The seven ring entry points keep the same scalar state as
//!   `nvgsp_fifo::Ring` (`pb_bytes`, `pb_off`, `seq`, `outstanding`, role) in a
//!   fixed pool of four static instances. `Ring` itself owns a 512-entry
//!   `Vec<GpEntry>` in its `Gpfifo`, so `Ring::new` cannot run here; none of
//!   the exported entry points touches that GPFIFO mirror (the header has no
//!   accessor for it), and the tests compare every plan/build/commit step with
//!   the real `Ring`.
//! * The CPU stamp queue is a static 4096-entry instance (96 KiB BSS) with the
//!   same push/entry/reset/advance state machine as `nvgsp_fifo::StampQueue`.
//!   `StampQueue` owns its entries in a `Vec`, so the crate type is not used.
//!
//! `nv_gsp_fifo_scheduler_*` needs `Box<RingScheduler>` plus a `Vec` of
//! recoveries; those six are deferred (see `docs/PORT-nv-ffi-kext.md`).

use core::ffi::c_void;
use core::mem::size_of;

use nvgsp_fifo::ring::{
    HOST_TAIL_WORDS, MAX_OUTSTANDING, PB_SLOT_BYTES, SEGMENT_TAIL_RESERVE_BYTES, slot_align,
};
use nvgsp_fifo::stamp::{STAMP_QUEUE_MASK, select_stamp_mode};
use nvgsp_fifo::tail::{
    COHERENCE_PROLOGUE, FENCE_TAIL_WORDS, IMMD_SET_REFERENCE, MAX_SEGMENT_TAIL_WORDS,
    STAMP_RELEASE_WORDS,
};
use nvgsp_fifo::{
    EXEC_MAX_SEGMENTS, GpEntry, GpuStamp, PendingStamp, STAMP_QUEUE_CAPACITY, SemRelease,
    StampFence, StampFenceState, StampMode, StampSink, exec_segment_valid, fence_reached,
};

use crate::abi::{
    NV_CRATE_GSP_FIFO, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_FULL, NV_ERR_NO_SPACE, NV_ERR_STATE,
    NV_OK, NvAbi, hdr_for, out_covers,
};
use crate::static_cell::StaticCell;

// ---------------------------------------------------------------------------
// ABI mirrors
// ---------------------------------------------------------------------------

/// `nv_gsp_fifo_host_plan`: `HostPlan`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspFifoHostPlan {
    pub hdr: NvAbi,
    /// Payload plus 8-word tail, in bytes.
    pub bytes: u32,
    /// Bytes the ring advances (256-byte aligned).
    pub slot_bytes: u32,
    pub drain: u32,
    pub wrap: u32,
}

/// `nv_gsp_fifo_segment_plan`: `SegmentPlan`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspFifoSegmentPlan {
    pub hdr: NvAbi,
    pub drain: u32,
    pub wrap: u32,
}

/// `nv_gsp_fifo_segment`: one 8-byte GPFIFO entry source.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspFifoSegment {
    pub va: u64,
    pub dwords: u32,
    /// `EXEC_NO_PREFETCH = 1`.
    pub flags: u32,
}

/// `nv_gsp_fifo_gp_entry`: decoded entry.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspFifoGpEntry {
    pub hdr: NvAbi,
    pub words: [u32; 2],
    pub va: u64,
    pub dwords: u32,
    pub flags: u32,
    pub sync_wait: u32,
    pub reserved: u32,
}

/// `nv_gsp_fifo_host_batch`: fence tail + GP entry for one `submitRing`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspFifoHostBatch {
    pub hdr: NvAbi,
    pub tail: [u32; FENCE_TAIL_WORDS],
    pub tail_words: u32,
    pub slot_bytes: u32,
    pub tail_va: u64,
    pub entry: NvGspFifoSegment,
}

/// `nv_gsp_fifo_segment_batch`: flattened tail + entries.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspFifoSegmentBatch {
    pub hdr: NvAbi,
    pub tail_words: [u32; MAX_SEGMENT_TAIL_WORDS],
    pub tail_count: u32,
    pub prologue_present: u32,
    pub prologue_va: u64,
    pub entries: [NvGspFifoSegment; EXEC_MAX_SEGMENTS as usize + 2],
    pub entry_count: u32,
    pub reserved: u32,
}

/// `nv_gsp_fifo_stamp`: `PendingStamp` plus two reserved words.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspFifoStamp {
    pub value: u32,
    pub seq: u32,
    /// Byte offset inside the stamp context block.
    pub offset: u32,
    /// `ClientChannel::serial`; 0 for the shared ring.
    pub serial: u32,
    /// Channel slot, or `0xffff` for the shared GR ring.
    pub slot: u16,
    pub reserved0: u16,
    pub reserved1: u32,
}

/// `nv_gsp_fifo_stamp_report`: `AdvanceReport` plus the pending count.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspFifoStampReport {
    pub hdr: NvAbi,
    pub moved: u32,
    pub advanced: u32,
    pub written: u32,
    /// Entries still queued after the pass (`tail - head`).
    pub pending: u32,
}

/// `nv_gsp_fifo_stamp_io`: the caller's fence lookup and stamp write.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspFifoStampIo {
    pub ctx: *mut c_void,
    /// 0 = Sem(value in `*out_value`), 1 = Complete, 2 = Unreadable,
    /// 3 = NoRing.
    pub state_for: Option<
        extern "C" fn(ctx: *mut c_void, stamp: *const NvGspFifoStamp, out_value: *mut u32) -> i32,
    >,
    /// `write_stamp(offset, value)`, non-zero on success.
    pub write_stamp: Option<extern "C" fn(ctx: *mut c_void, offset: u32, value: u32) -> i32>,
}

/// `struct nv_gsp_fifo_ring` (opaque).
#[repr(C)]
pub struct NvGspFifoRing {
    _private: [u8; 0],
}

/// `struct nv_gsp_fifo_stamp_queue` (opaque).
#[repr(C)]
pub struct NvGspFifoStampQueue {
    _private: [u8; 0],
}

/// `struct nv_gsp_fifo_scheduler` (opaque; no allocator-free constructor).
#[repr(C)]
pub struct NvGspFifoScheduler {
    _private: [u8; 0],
}

const _: () = assert!(size_of::<NvGspFifoHostPlan>() == 32);
const _: () = assert!(size_of::<NvGspFifoSegmentPlan>() == 24);
const _: () = assert!(size_of::<NvGspFifoSegment>() == 16);
const _: () = assert!(size_of::<NvGspFifoGpEntry>() == 48);
const _: () = assert!(size_of::<NvGspFifoHostBatch>() == 80);
const _: () = assert!(size_of::<NvGspFifoSegmentBatch>() == 1160);
const _: () = assert!(size_of::<NvGspFifoStamp>() == 24);
const _: () = assert!(size_of::<NvGspFifoStampReport>() == 32);
const _: () = assert!(size_of::<NvGspFifoStampIo>() == 24);
const _: () = assert!(MAX_SEGMENT_TAIL_WORDS == 15);
const _: () = assert!(FENCE_TAIL_WORDS == 8);
const _: () = assert!(STAMP_RELEASE_WORDS == 6);

// ---------------------------------------------------------------------------
// ABI / count
// ---------------------------------------------------------------------------

/// `nv_gsp_fifo_abi_info`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_abi_info(out: *mut NvAbi) -> i32 {
    // SAFETY: forwarded caller contract.
    unsafe { crate::abi::abi_info(out, NV_CRATE_GSP_FIFO) }
}

/// Declarations in `nv_gsp_fifo.h` implemented by this build.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_function_count() -> i32 {
    25
}

// ---------------------------------------------------------------------------
// GPFIFO entry codec
// ---------------------------------------------------------------------------

/// `GpEntry::encode()`: the caller validates with `segment_valid` first, as
/// the C++ does.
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
    let words = GpEntry::new(va, dwords, flags).encode();
    // SAFETY: `out_words` has two writable dwords per the header.
    unsafe {
        out_words.add(0).write(words[0]);
        out_words.add(1).write(words[1]);
    }
    NV_OK
}

/// `GpEntry::decode()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_entry_decode(words: *const u32, out: *mut NvGspFifoGpEntry) -> i32 {
    if words.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if !unsafe { out_covers::<NvGspFifoGpEntry>(out.cast::<NvAbi>()) } {
        return NV_ERR_ABI;
    }
    // SAFETY: two readable dwords.
    let raw = unsafe { [*words.add(0), *words.add(1)] };
    let entry = GpEntry::decode(raw);
    // SAFETY: size checked above; `out` is writable.
    unsafe {
        out.write(NvGspFifoGpEntry {
            hdr: hdr_for::<NvGspFifoGpEntry>(NV_CRATE_GSP_FIFO),
            words: raw,
            va: entry.va,
            dwords: entry.dwords,
            flags: entry.flags,
            sync_wait: u32::from(entry.sync_wait()),
            reserved: 0,
        });
    }
    NV_OK
}

/// `execSegmentValid()`: `NV_OK` or `NV_ERR_BAD_ARGUMENT`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_segment_valid(va: u64, dwords: u32, flags: u32) -> i32 {
    if exec_segment_valid(va, dwords, flags) {
        NV_OK
    } else {
        NV_ERR_BAD_ARGUMENT
    }
}

// ---------------------------------------------------------------------------
// Tail builders
// ---------------------------------------------------------------------------

/// `SemRelease::words()`: 8 dwords.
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
    let release = if wfi != 0 {
        SemRelease::wfi(sem_va, seq)
    } else {
        SemRelease::no_wfi(sem_va, seq)
    };
    let words = release.words();
    for (i, word) in words.iter().enumerate() {
        // SAFETY: `out_words` has FENCE_TAIL_WORDS writable dwords.
        unsafe { out_words.add(i).write(*word) };
    }
    NV_OK
}

/// `GpuStamp::words()`: 6 dwords, always with WFI.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_tail_stamp(stamp_va: u64, value: u32, out_words: *mut u32) -> i32 {
    if out_words.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let words = GpuStamp::new(stamp_va, value).words();
    for (i, word) in words.iter().enumerate() {
        // SAFETY: `out_words` has STAMP_RELEASE_WORDS writable dwords.
        unsafe { out_words.add(i).write(*word) };
    }
    NV_OK
}

/// `segment_tail()`: coherence head word, optional GPU stamp, then the fence.
///
/// Two-call protocol: `*out_count` always receives the required word count; on
/// `NV_ERR_NO_SPACE` nothing was written.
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
    if out_count.is_null() || (cap != 0 && out_words.is_null()) {
        return NV_ERR_BAD_ARGUMENT;
    }
    let mut words = [0u32; MAX_SEGMENT_TAIL_WORDS];
    let mut count = 0usize;
    if coherent != 0 {
        words[count] = IMMD_SET_REFERENCE;
        count += 1;
    }
    if has_stamp != 0 {
        for word in GpuStamp::new(stamp_va, stamp_value).words() {
            words[count] = word;
            count += 1;
        }
    }
    let release = if wfi != 0 {
        SemRelease::wfi(sem_va, seq)
    } else {
        SemRelease::no_wfi(sem_va, seq)
    };
    for word in release.words() {
        words[count] = word;
        count += 1;
    }
    // SAFETY: non-null caller output.
    unsafe { *out_count = count as u32 };
    if (cap as usize) < count {
        return NV_ERR_NO_SPACE;
    }
    for (i, word) in words.iter().take(count).enumerate() {
        // SAFETY: `out_words` has `cap >= count` writable dwords.
        unsafe { out_words.add(i).write(*word) };
    }
    NV_OK
}

/// Wrap-safe fence comparison: `(SInt32)(value - seq) >= 0`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_fence_reached(value: u32, seq: u32) -> i32 {
    i32::from(fence_reached(value, seq))
}

// ---------------------------------------------------------------------------
// Ring state (static pool, no Box)
// ---------------------------------------------------------------------------

/// Roles the header defines: 0 = GR, 1 = CE.
const ROLE_GR: u32 = 0;
/// Number of simultaneous rings. The driver has one GR and one CE ring; two
/// spare slots keep create/destroy sequences from failing after a reset.
const RING_SLOTS: usize = 4;

#[derive(Clone, Copy)]
struct RingState {
    role: u32,
    pb_bytes: u32,
    pb_va: u64,
    sem_va: u64,
    pb_off: u32,
    seq: u32,
    outstanding: u32,
}

#[derive(Clone, Copy)]
struct HostPlanC {
    bytes: u32,
    slot_bytes: u32,
    drain: bool,
    wrap: bool,
}

#[derive(Clone, Copy)]
struct SegmentPlanC {
    drain: bool,
    wrap: bool,
}

impl RingState {
    fn is_shared_gr(&self) -> bool {
        self.role == ROLE_GR
    }

    fn plan_host(&self, count_dwords: u32) -> Result<HostPlanC, i32> {
        let bytes = count_dwords
            .checked_add(HOST_TAIL_WORDS)
            .and_then(|words| words.checked_mul(4))
            .ok_or(NV_ERR_NO_SPACE)?;
        if bytes > self.pb_bytes {
            return Err(NV_ERR_NO_SPACE);
        }
        let overflow = u64::from(self.pb_off) + u64::from(bytes) > u64::from(self.pb_bytes);
        let drain = overflow || (self.is_shared_gr() && self.outstanding > MAX_OUTSTANDING);
        Ok(HostPlanC {
            bytes,
            slot_bytes: slot_align(bytes),
            drain,
            wrap: overflow,
        })
    }

    /// `finish_host_plan` plus the offset/outstanding half of
    /// `commit_host_submit`. The C ABI has no separate finish call, so the
    /// wrap/drain decision of `plan_host_submit` is recomputed here from the
    /// same state; the shim must not touch the ring between plan and commit
    /// (the hardware fence wait does not).
    fn commit_host(&mut self, bytes: u32) -> Result<(), i32> {
        let slot = slot_align(bytes);
        let overflow = u64::from(self.pb_off) + u64::from(slot) > u64::from(self.pb_bytes);
        let drain = overflow || (self.is_shared_gr() && self.outstanding > MAX_OUTSTANDING);
        if overflow {
            self.pb_off = 0;
        }
        if drain && self.is_shared_gr() {
            self.outstanding = 0;
        }
        let new_off = self.pb_off.checked_add(slot).ok_or(NV_ERR_NO_SPACE)?;
        if new_off > self.pb_bytes {
            return Err(NV_ERR_NO_SPACE);
        }
        self.pb_off = new_off;
        Ok(())
    }

    fn build_host(&self, count_dwords: u32, seq: u32) -> NvGspFifoHostBatch {
        let tail = SemRelease::wfi(self.sem_va, seq).words();
        let tail_va = self.pb_va + u64::from(self.pb_off);
        let dwords = count_dwords.saturating_add(HOST_TAIL_WORDS);
        let entry = GpEntry::new(tail_va, dwords, 0);
        NvGspFifoHostBatch {
            hdr: hdr_for::<NvGspFifoHostBatch>(NV_CRATE_GSP_FIFO),
            tail,
            tail_words: FENCE_TAIL_WORDS as u32,
            slot_bytes: slot_align(dwords.saturating_mul(4)),
            tail_va,
            entry: NvGspFifoSegment {
                va: entry.va,
                dwords: entry.dwords,
                flags: entry.flags,
            },
        }
    }

    fn plan_segments(&self, count: u32) -> Result<SegmentPlanC, i32> {
        if count == 0 || count > EXEC_MAX_SEGMENTS {
            return Err(NV_ERR_BAD_ARGUMENT);
        }
        let wrap = u64::from(self.pb_off) + u64::from(SEGMENT_TAIL_RESERVE_BYTES)
            > u64::from(self.pb_bytes);
        let drain = wrap || self.outstanding.saturating_add(count) > MAX_OUTSTANDING;
        Ok(SegmentPlanC { drain, wrap })
    }

    /// `finish_segment_plan` plus `commit_segments`; same recomputation note
    /// as [`Self::commit_host`].
    fn commit_segments(&mut self, count: u32, coherent: bool) -> Result<(), i32> {
        let plan = self.plan_segments(count)?;
        if plan.wrap {
            self.pb_off = 0;
        }
        if plan.drain {
            self.outstanding = 0;
        }
        let new_off = self
            .pb_off
            .checked_add(PB_SLOT_BYTES)
            .ok_or(NV_ERR_NO_SPACE)?;
        if new_off > self.pb_bytes {
            return Err(NV_ERR_NO_SPACE);
        }
        self.pb_off = new_off;
        self.outstanding = self
            .outstanding
            .saturating_add(count + 1 + u32::from(coherent));
        Ok(())
    }

    fn build_segments(
        &self,
        segments: &[NvGspFifoSegment],
        seq: u32,
        coherent: bool,
        no_wfi: bool,
        stamp: Option<GpuStamp>,
    ) -> Result<NvGspFifoSegmentBatch, i32> {
        if segments.is_empty() || segments.len() > EXEC_MAX_SEGMENTS as usize {
            return Err(NV_ERR_BAD_ARGUMENT);
        }
        for segment in segments {
            if !exec_segment_valid(segment.va, segment.dwords, segment.flags) {
                return Err(NV_ERR_BAD_ARGUMENT);
            }
        }
        let mut tail_words = [0u32; MAX_SEGMENT_TAIL_WORDS];
        let mut tail_count = 0usize;
        if coherent {
            tail_words[tail_count] = IMMD_SET_REFERENCE;
            tail_count += 1;
        }
        if let Some(stamp) = stamp {
            for word in stamp.words() {
                tail_words[tail_count] = word;
                tail_count += 1;
            }
        }
        let fence = SemRelease {
            sem_va: self.sem_va,
            seq,
            no_wfi,
        };
        for word in fence.words() {
            tail_words[tail_count] = word;
            tail_count += 1;
        }

        let tail_va = self.pb_va + u64::from(self.pb_off);
        let mut entries = [NvGspFifoSegment::default(); EXEC_MAX_SEGMENTS as usize + 2];
        let mut entry_count = 0usize;
        let prologue_va = if coherent {
            // The three prologue words sit after the tail in the same 256-byte
            // slot but their GP entry is queued before every segment entry.
            let va = tail_va + (tail_count as u64) * 4;
            entries[entry_count] = NvGspFifoSegment {
                va,
                dwords: COHERENCE_PROLOGUE.len() as u32,
                flags: 0,
            };
            entry_count += 1;
            va
        } else {
            0
        };
        for segment in segments {
            entries[entry_count] = *segment;
            entry_count += 1;
        }
        entries[entry_count] = NvGspFifoSegment {
            va: tail_va,
            dwords: tail_count as u32,
            flags: 0,
        };
        entry_count += 1;

        Ok(NvGspFifoSegmentBatch {
            hdr: hdr_for::<NvGspFifoSegmentBatch>(NV_CRATE_GSP_FIFO),
            tail_words,
            tail_count: tail_count as u32,
            prologue_present: u32::from(coherent),
            prologue_va,
            entries,
            entry_count: entry_count as u32,
            reserved: 0,
        })
    }
}

static RINGS: [StaticCell<RingState>; RING_SLOTS] = [
    StaticCell::new(),
    StaticCell::new(),
    StaticCell::new(),
    StaticCell::new(),
];

fn ring_index(handle: *const NvGspFifoRing) -> Option<usize> {
    let address = handle.cast::<c_void>();
    RINGS.iter().position(|cell| cell.is_handle(address))
}

fn ring_handle(index: usize) -> *mut NvGspFifoRing {
    RINGS[index].handle().cast::<NvGspFifoRing>()
}

/// `Ring::new()`. `role` is 0 (GR) or 1 (CE); capacity must be a positive
/// multiple of 256.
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
    if role > 1 || pb_bytes == 0 || pb_bytes % PB_SLOT_BYTES != 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    // `with` returning `Some` means the slot is live.
    let Some(index) = RINGS.iter().position(|cell| cell.with(|_| ()).is_none()) else {
        return NV_ERR_FULL;
    };
    RINGS[index].create(RingState {
        role,
        pb_bytes,
        pb_va,
        sem_va,
        pb_off: 0,
        seq: 0,
        outstanding: 0,
    });
    // SAFETY: non-null caller output.
    unsafe { *out = ring_handle(index) };
    NV_OK
}

/// `Ring::drop`: release the pool slot. Idempotent.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_destroy(ring: *mut NvGspFifoRing) -> i32 {
    let Some(index) = ring_index(ring) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    RINGS[index].destroy();
    NV_OK
}

/// `Ring::plan_host_submit()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_plan_host(
    ring: *mut NvGspFifoRing,
    count_dwords: u32,
    out: *mut NvGspFifoHostPlan,
) -> i32 {
    let Some(index) = ring_index(ring) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if !unsafe { out_covers::<NvGspFifoHostPlan>(out.cast::<NvAbi>()) } {
        return NV_ERR_ABI;
    }
    RINGS[index]
        .with(|state| match state.plan_host(count_dwords) {
            Ok(plan) => {
                // SAFETY: size checked above; `out` is writable.
                unsafe {
                    out.write(NvGspFifoHostPlan {
                        hdr: hdr_for::<NvGspFifoHostPlan>(NV_CRATE_GSP_FIFO),
                        bytes: plan.bytes,
                        slot_bytes: plan.slot_bytes,
                        drain: u32::from(plan.drain),
                        wrap: u32::from(plan.wrap),
                    });
                }
                NV_OK
            }
            Err(status) => status,
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `Ring::begin_host_submit()`: `++seq`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_begin_host(ring: *mut NvGspFifoRing, out_seq: *mut u32) -> i32 {
    let Some(index) = ring_index(ring) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out_seq.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    RINGS[index]
        .with_mut(|state| {
            state.seq = state.seq.wrapping_add(1);
            // SAFETY: non-null caller output.
            unsafe { *out_seq = state.seq };
            NV_OK
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `Ring::finish_host_plan()` + `commit_host_submit()` (the ABI has no finish
/// call). `async_` adds one to the shared-GR outstanding count.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_commit_host(
    ring: *mut NvGspFifoRing,
    bytes: u32,
    async_: i32,
) -> i32 {
    let Some(index) = ring_index(ring) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    RINGS[index]
        .with_mut(|state| match state.commit_host(bytes) {
            Ok(()) => {
                if async_ != 0 {
                    state.outstanding = state.outstanding.saturating_add(1);
                }
                NV_OK
            }
            Err(status) => status,
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `Ring::build_host_batch()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_build_host(
    ring: *const NvGspFifoRing,
    count_dwords: u32,
    seq: u32,
    out: *mut NvGspFifoHostBatch,
) -> i32 {
    let Some(index) = ring_index(ring) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if !unsafe { out_covers::<NvGspFifoHostBatch>(out.cast::<NvAbi>()) } {
        return NV_ERR_ABI;
    }
    RINGS[index]
        .with(|state| {
            // SAFETY: size checked above; `out` is writable.
            unsafe { out.write(state.build_host(count_dwords, seq)) };
            NV_OK
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `Ring::plan_segments()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_plan_segments(
    ring: *mut NvGspFifoRing,
    count: u32,
    out: *mut NvGspFifoSegmentPlan,
) -> i32 {
    let Some(index) = ring_index(ring) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if !unsafe { out_covers::<NvGspFifoSegmentPlan>(out.cast::<NvAbi>()) } {
        return NV_ERR_ABI;
    }
    RINGS[index]
        .with(|state| match state.plan_segments(count) {
            Ok(plan) => {
                // SAFETY: size checked above; `out` is writable.
                unsafe {
                    out.write(NvGspFifoSegmentPlan {
                        hdr: hdr_for::<NvGspFifoSegmentPlan>(NV_CRATE_GSP_FIFO),
                        drain: u32::from(plan.drain),
                        wrap: u32::from(plan.wrap),
                    });
                }
                NV_OK
            }
            Err(status) => status,
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `Ring::finish_segment_plan()` + `commit_segments()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_ring_commit_segments(
    ring: *mut NvGspFifoRing,
    count: u32,
    coherent: i32,
) -> i32 {
    let Some(index) = ring_index(ring) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    RINGS[index]
        .with_mut(|state| match state.commit_segments(count, coherent != 0) {
            Ok(()) => NV_OK,
            Err(status) => status,
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `Ring::build_segment_batch()`.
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
    let Some(index) = ring_index(ring) else {
        return NV_ERR_BAD_ARGUMENT;
    };
    if out.is_null() || (count != 0 && segments.is_null()) {
        return NV_ERR_BAD_ARGUMENT;
    }
    if count == 0 || count > EXEC_MAX_SEGMENTS {
        return NV_ERR_BAD_ARGUMENT;
    }
    if !unsafe { out_covers::<NvGspFifoSegmentBatch>(out.cast::<NvAbi>()) } {
        return NV_ERR_ABI;
    }
    // SAFETY: caller guarantees `count` readable entries for this call, and
    // `count != 0` with a non-null pointer.
    let segments = unsafe { core::slice::from_raw_parts(segments, count as usize) };
    let stamp = (has_stamp != 0).then(|| GpuStamp::new(stamp_va, stamp_value));
    RINGS[index]
        .with(|state| {
            match state.build_segments(segments, seq, coherent != 0, no_wfi != 0, stamp) {
                Ok(batch) => {
                    // SAFETY: size checked above; `out` is writable.
                    unsafe { out.write(batch) };
                    NV_OK
                }
                Err(status) => status,
            }
        })
        .unwrap_or(NV_ERR_STATE)
}

// ---------------------------------------------------------------------------
// CPU stamp queue (static instance, no Box)
// ---------------------------------------------------------------------------

const STAMP_CAP: usize = STAMP_QUEUE_CAPACITY as usize;

/// Same state as `nvgsp_fifo::StampQueue`; entries are inline instead of a
/// `Vec`. All-zero is the empty state (`PendingStamp::default()` is all zero),
/// so `create` can initialise 80 KiB without a stack temporary.
struct StampState {
    entries: [PendingStamp; STAMP_CAP],
    head: u32,
    tail: u32,
    written: u32,
    queued: u32,
}

static STAMPS: StaticCell<StampState> = StaticCell::new();

fn stamp_handle() -> *mut NvGspFifoStampQueue {
    STAMPS.handle().cast::<NvGspFifoStampQueue>()
}

fn is_stamp_queue(handle: *const NvGspFifoStampQueue) -> bool {
    STAMPS.is_handle(handle.cast())
}

struct StampFenceAdapter {
    io: *const NvGspFifoStampIo,
}

impl StampFence for StampFenceAdapter {
    fn state_for(&mut self, stamp: &PendingStamp) -> StampFenceState {
        // SAFETY: live caller table for this call (`stamp_advance` checks it).
        let io = unsafe { &*self.io };
        let Some(callback) = io.state_for else {
            return StampFenceState::NoRing;
        };
        let stamp = NvGspFifoStamp {
            value: stamp.value,
            seq: stamp.seq,
            offset: stamp.offset,
            serial: stamp.serial,
            slot: stamp.slot,
            reserved0: 0,
            reserved1: 0,
        };
        let mut value = 0u32;
        match callback(io.ctx, &stamp, &mut value) {
            0 => StampFenceState::Sem(value),
            1 => StampFenceState::Complete,
            2 => StampFenceState::Unreadable,
            // The header defines 0..3; anything else is treated as a missing
            // ring, which stops the queue instead of guessing.
            _ => StampFenceState::NoRing,
        }
    }
}

struct StampSinkAdapter {
    io: *const NvGspFifoStampIo,
}

impl StampSink for StampSinkAdapter {
    fn write_stamp(&mut self, offset: u32, value: u32) -> bool {
        // SAFETY: live caller table for this call.
        let io = unsafe { &*self.io };
        match io.write_stamp {
            Some(callback) => callback(io.ctx, offset, value) != 0,
            None => false,
        }
    }
}

/// `StampQueue::new()`: one static instance.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_queue_create(out: *mut *mut NvGspFifoStampQueue) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    STAMPS.create_zeroed();
    // SAFETY: non-null caller output.
    unsafe { *out = stamp_handle() };
    NV_OK
}

/// `StampQueue::drop`. Idempotent.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_queue_destroy(queue: *mut NvGspFifoStampQueue) -> i32 {
    if !is_stamp_queue(queue) {
        return NV_ERR_BAD_ARGUMENT;
    }
    STAMPS.destroy();
    NV_OK
}

/// `StampQueue::push()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_push(
    queue: *mut NvGspFifoStampQueue,
    stamp: *const NvGspFifoStamp,
) -> i32 {
    if !is_stamp_queue(queue) || stamp.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null const input of a frozen value type.
    let stamp = unsafe { &*stamp };
    let pending = PendingStamp {
        value: stamp.value,
        seq: stamp.seq,
        offset: stamp.offset,
        serial: stamp.serial,
        slot: stamp.slot,
    };
    STAMPS
        .with_mut(|state| {
            if state.tail.wrapping_sub(state.head) >= STAMP_QUEUE_CAPACITY {
                return NV_ERR_FULL;
            }
            state.entries[(state.tail & STAMP_QUEUE_MASK) as usize] = pending;
            state.tail = state.tail.wrapping_add(1);
            state.queued = pending.value;
            NV_OK
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `StampQueue::entry()`; `index` is masked with `kStampQ - 1`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_entry(
    queue: *const NvGspFifoStampQueue,
    index: u32,
    out: *mut NvGspFifoStamp,
) -> i32 {
    if !is_stamp_queue(queue) {
        return NV_ERR_BAD_ARGUMENT;
    }
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let Some(entry) = STAMPS.with(|state| state.entries[(index & STAMP_QUEUE_MASK) as usize])
    else {
        return NV_ERR_STATE;
    };
    // SAFETY: non-null caller output of a frozen value type.
    unsafe {
        *out = NvGspFifoStamp {
            value: entry.value,
            seq: entry.seq,
            offset: entry.offset,
            serial: entry.serial,
            slot: entry.slot,
            reserved0: 0,
            reserved1: 0,
        };
    }
    NV_OK
}

/// `StampQueue::reset()`: drop the positions, keep the storage.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_reset(queue: *mut NvGspFifoStampQueue) -> i32 {
    if !is_stamp_queue(queue) {
        return NV_ERR_BAD_ARGUMENT;
    }
    STAMPS
        .with_mut(|state| {
            state.head = 0;
            state.tail = 0;
            state.written = 0;
            state.queued = 0;
            NV_OK
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `StampQueue::advance()`: drives the ordered CPU stamp writes.
///
/// The report's `pending` is the number of entries still queued
/// (`tail - head`); the crate's `delivered` flag is the same as `moved` and is
/// not repeated in the C struct.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_fifo_stamp_advance(
    queue: *mut NvGspFifoStampQueue,
    enabled: i32,
    io: *const NvGspFifoStampIo,
    out: *mut NvGspFifoStampReport,
) -> i32 {
    if !is_stamp_queue(queue) || io.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if !unsafe { out_covers::<NvGspFifoStampReport>(out.cast::<NvAbi>()) } {
        return NV_ERR_ABI;
    }
    let mut fence = StampFenceAdapter { io };
    let mut sink = StampSinkAdapter { io };
    STAMPS
        .with_mut(|state| {
            let mut advanced = 0u32;
            while enabled != 0 && state.head != state.tail {
                let stamp = state.entries[(state.head & STAMP_QUEUE_MASK) as usize];
                let landed = match fence.state_for(&stamp) {
                    StampFenceState::Sem(value) => fence_reached(value, stamp.seq),
                    StampFenceState::Complete => true,
                    StampFenceState::Unreadable | StampFenceState::NoRing => false,
                };
                if !landed {
                    break;
                }
                // (SInt32)(value - written) > 0 ? value : written
                let value = if (stamp.value.wrapping_sub(state.written) as i32) > 0 {
                    stamp.value
                } else {
                    state.written
                };
                if !sink.write_stamp(stamp.offset, value) {
                    break;
                }
                state.written = value;
                state.head = state.head.wrapping_add(1);
                advanced += 1;
            }
            // SAFETY: size checked above; `out` is writable.
            unsafe {
                out.write(NvGspFifoStampReport {
                    hdr: hdr_for::<NvGspFifoStampReport>(NV_CRATE_GSP_FIFO),
                    moved: u32::from(advanced > 0),
                    advanced,
                    written: state.written,
                    pending: state.tail.wrapping_sub(state.head),
                });
            }
            NV_OK
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `select_stamp_mode()`: 0 none, 1 GPU, 2 CPU.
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
    // SAFETY: non-null caller output.
    unsafe {
        *out_mode = match mode {
            StampMode::None => 0,
            StampMode::Gpu => 1,
            StampMode::Cpu => 2,
        };
    }
    NV_OK
}

#[cfg(test)]
mod tests;
