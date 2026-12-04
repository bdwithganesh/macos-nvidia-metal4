//! Pushbuffer ring, GPFIFO PUT/GET and outstanding accounting.
//!
//! Sources:
//!
//! * `submitRing` (`NVGspControl.cpp:7248-7347`): `bytes = (count + 8) * 4`,
//!   `bytes > pbBytes -> NoSpace`, wrap when `pbOff + bytes > pbBytes` or when
//!   the shared GR ring has more than 384 host entries in flight, one slot
//!   advance of `(bytes + 255) & ~255` bytes.
//! * `submitSegments` (`4756-4845`): reserve 64 bytes for the tail before the
//!   comparison, drain when `outstanding + n > 384`, wrap when
//!   `pbOff + 64 > pbBytes`, advance exactly 256 bytes, add
//!   `n + 1 + coherence` to `outstanding`.
//! * USERD PUT (`userdPhys + 0x8c`) and the 512-entry GPFIFO masks `& 0x1ff`
//!   (`7279-7286`, `4802-4820`).
//! * Stall capture reads the two entries before GP_GET (`7228-7232`).

use alloc::vec;
use alloc::vec::Vec;
use core::fmt;

use crate::exec::{EXEC_MAX_SEGMENTS, GpEntry, Segment};
use crate::tail::{COHERENCE_PROLOGUE, FENCE_TAIL_WORDS, GpuStamp, SemRelease, segment_tail};

/// PB space granularity: every submission consumes whole 256-byte slots.
pub const PB_SLOT_BYTES: u32 = 256;
/// GPFIFO entries per ring (`& 0x1ff`).
pub const GPFIFO_ENTRY_COUNT: u32 = 512;
/// GPFIFO index mask used by every PUT/GET path.
pub const GPFIFO_INDEX_MASK: u32 = GPFIFO_ENTRY_COUNT - 1;
/// Dwords in the host fence tail appended by `submitRing`.
pub const HOST_TAIL_WORDS: u32 = FENCE_TAIL_WORDS as u32;
/// Minimum PB room reserved before a segment submission (tail + prologue).
pub const SEGMENT_TAIL_RESERVE_BYTES: u32 = 64;
/// `asyncOutstanding_ > 384` / `outstanding + n > 384`.
pub const MAX_OUTSTANDING: u32 = 384;
/// USERD GP_GET / GP_PUT dword offsets.
pub const USERD_GP_GET: u64 = 0x88;
pub const USERD_GP_PUT: u64 = 0x8c;

/// Which ring a [`Ring`] models. Only `SharedGr` has the 384-entry host
/// outstanding gate and only shared/client rings have a stall entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingRole {
    /// The persistent GR ring (`subPbOff_`/`subSeq_`).
    SharedGr,
    /// The persistent copy-engine ring (`cePbOff_`/`ceSeq_`).
    SharedCe,
    /// One per-client GR channel (`ClientChannel::pbOff`/`seq`, slot < 32).
    Client { slot: u16 },
}

impl RingRole {
    #[must_use]
    pub const fn is_shared_gr(self) -> bool {
        matches!(self, Self::SharedGr)
    }

    #[must_use]
    pub const fn is_shared_ce(self) -> bool {
        matches!(self, Self::SharedCe)
    }
}

/// Ring planning errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RingError {
    /// Capacity is zero or not a multiple of 256.
    BadCapacity,
    /// The host payload plus its 8-word tail does not fit in the whole ring.
    NoSpace,
    /// Segment count outside `1..=64`.
    BadSegmentCount,
    /// A segment failed [`Segment::validate`].
    BadSegment,
    /// A slot advance would move beyond the end of the ring.
    SlotOverflow,
}

impl fmt::Display for RingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadCapacity => f.write_str("ring capacity is not a positive multiple of 256"),
            Self::NoSpace => f.write_str("submission does not fit in the ring"),
            Self::BadSegmentCount => f.write_str("segment count outside 1..=64"),
            Self::BadSegment => f.write_str("invalid segment"),
            Self::SlotOverflow => f.write_str("slot advance overflowed the ring"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for RingError {}

/// Space decision for one `submitRing` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostPlan {
    /// Payload plus 8-word tail, in bytes.
    pub bytes: u32,
    /// Bytes the ring advances after a successful write (256-byte aligned).
    pub slot_bytes: u32,
    /// The caller must wait for `seq` and reset the shared GR outstanding
    /// count before committing.
    pub drain: bool,
    /// `pbOff` must be reset to zero after a successful drain.
    pub wrap: bool,
}

/// Space decision for one `submitSegments` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentPlan {
    /// The caller must wait for `seq` and zero `outstanding`.
    pub drain: bool,
    /// `pbOff` must be reset to zero after a successful drain.
    pub wrap: bool,
}

/// The host fence tail and GPFIFO entry built for one `submitRing` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HostBatch {
    pub tail: [u32; FENCE_TAIL_WORDS],
    pub tail_va: u64,
    pub entry: GpEntry,
    pub slot_bytes: u32,
}

/// The segment tail and GPFIFO entries built for one `submitSegments` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SegmentBatch {
    /// Tail dwords written at `pb_va + pb_off`.
    pub tail_words: Vec<u32>,
    pub tail_va: u64,
    /// Coherence prologue written after the tail when `coherent` was set.
    pub prologue_va: Option<u64>,
    /// Entries in GPFIFO order: prologue (if any), segments, tail.
    pub entries: Vec<GpEntry>,
    /// The ring always advances one 256-byte slot for a segment submission.
    pub slot_bytes: u32,
    /// Entries added to `outstanding`: `segs + 1 + coherent`.
    pub outstanding_add: u32,
}

/// 512-entry GPFIFO with the source's PUT/GET masks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gpfifo {
    put: u32,
    get: u32,
    entries: Vec<GpEntry>,
}

impl Default for Gpfifo {
    fn default() -> Self {
        Self::new()
    }
}

impl Gpfifo {
    #[must_use]
    pub fn new() -> Self {
        Self {
            put: 0,
            get: 0,
            entries: vec![GpEntry::default(); GPFIFO_ENTRY_COUNT as usize],
        }
    }

    #[must_use]
    pub fn put(&self) -> u32 {
        self.put
    }

    #[must_use]
    pub fn get(&self) -> u32 {
        self.get
    }

    /// GPU-side progress, for capture tests and replayed traces.
    pub fn set_get(&mut self, get: u32) {
        self.get = get & GPFIFO_INDEX_MASK;
    }

    /// Write one entry at GP_PUT and advance it with `& 0x1ff`.
    pub fn push(&mut self, entry: GpEntry) -> u32 {
        let index = self.put & GPFIFO_INDEX_MASK;
        self.entries[index as usize] = entry;
        self.put = (self.put + 1) & GPFIFO_INDEX_MASK;
        index
    }

    /// Entry at `GET - back`, masked like `captureStallLocked`.
    #[must_use]
    pub fn entry_before_get(&self, back: u32) -> GpEntry {
        let index = self.get.wrapping_sub(back) & GPFIFO_INDEX_MASK;
        self.entries[index as usize]
    }

    /// The four dwords `captureStallLocked` reads: entry at GET-1 then GET-2.
    #[must_use]
    pub fn capture_before_get(&self) -> [u32; 4] {
        let newest = self.entry_before_get(1).encode();
        let older = self.entry_before_get(2).encode();
        [newest[0], newest[1], older[0], older[1]]
    }

    /// Raw slot contents, for diagnostics.
    #[must_use]
    pub fn entries(&self) -> &[GpEntry] {
        &self.entries
    }
}

/// Pure PB/GPFIFO state for one ring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ring {
    pub role: RingRole,
    /// `Ring::pbBytes`: PB capacity, a multiple of 256.
    pub pb_bytes: u32,
    /// GPU VA of the PB start (`ring.pbVa`), used only to build entries.
    pub pb_va: u64,
    /// `Ring::semVa`.
    pub sem_va: u64,
    /// `*ring.pbOff`, always a multiple of 256 at rest.
    pub pb_off: u32,
    /// `*ring.seq`.
    pub seq: u32,
    /// `asyncOutstanding_` / `ceOutstanding_` / `ClientChannel::outstanding`.
    pub outstanding: u32,
    pub gpfifo: Gpfifo,
}

impl Ring {
    /// # Errors
    ///
    /// [`RingError::BadCapacity`] unless `pb_bytes` is a positive multiple of
    /// [`PB_SLOT_BYTES`].
    pub fn new(role: RingRole, pb_bytes: u32, pb_va: u64, sem_va: u64) -> Result<Self, RingError> {
        if pb_bytes == 0 || pb_bytes % PB_SLOT_BYTES != 0 {
            return Err(RingError::BadCapacity);
        }
        Ok(Self {
            role,
            pb_bytes,
            pb_va,
            sem_va,
            pb_off: 0,
            seq: 0,
            outstanding: 0,
            gpfifo: Gpfifo::new(),
        })
    }

    /// Port of the space decision at the top of `submitRing`.
    ///
    /// # Errors
    ///
    /// [`RingError::NoSpace`] when the payload plus tail exceeds the whole PB.
    pub fn plan_host_submit(&self, count_dwords: u32) -> Result<HostPlan, RingError> {
        let bytes = count_dwords
            .checked_add(HOST_TAIL_WORDS)
            .and_then(|words| words.checked_mul(4))
            .ok_or(RingError::NoSpace)?;
        if bytes > self.pb_bytes {
            return Err(RingError::NoSpace);
        }
        let overflow = u64::from(self.pb_off) + u64::from(bytes) > u64::from(self.pb_bytes);
        let drain = overflow || (self.role.is_shared_gr() && self.outstanding > MAX_OUTSTANDING);
        Ok(HostPlan {
            bytes,
            slot_bytes: slot_align(bytes),
            drain,
            wrap: overflow,
        })
    }

    /// Apply the drain/wrap half of a host plan after the fence wait succeeded.
    ///
    /// The source zeroes `asyncOutstanding_` only for the shared GR ring, not
    /// for CE (`7261-7264`).
    pub fn finish_host_plan(&mut self, plan: &HostPlan) {
        if plan.drain && self.role.is_shared_gr() {
            self.outstanding = 0;
        }
        if plan.wrap {
            self.pb_off = 0;
        }
    }

    /// `++*ring.seq`.
    pub fn begin_host_submit(&mut self) -> u32 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    /// Build the fence tail and GP entry for the current `pb_off`/`seq`.
    #[must_use]
    pub fn build_host_batch(&self, count_dwords: u32, seq: u32) -> HostBatch {
        let tail = SemRelease::wfi(self.sem_va, seq).words();
        let tail_va = self.pb_va.saturating_add(u64::from(self.pb_off));
        let dwords = count_dwords.saturating_add(HOST_TAIL_WORDS);
        HostBatch {
            tail,
            tail_va,
            entry: GpEntry::new(tail_va, dwords, 0),
            slot_bytes: slot_align(dwords.saturating_mul(4)),
        }
    }

    /// Apply the successful-write half of `submitRing`.
    ///
    /// # Errors
    ///
    /// [`RingError::SlotOverflow`] if the aligned slot does not fit, which the
    /// preceding plan makes impossible for a 256-aligned `pb_off`.
    pub fn commit_host_submit(&mut self, bytes: u32, async_: bool) -> Result<(), RingError> {
        let slot = slot_align(bytes);
        let new_off = self
            .pb_off
            .checked_add(slot)
            .ok_or(RingError::SlotOverflow)?;
        if new_off > self.pb_bytes {
            return Err(RingError::SlotOverflow);
        }
        self.pb_off = new_off;
        if async_ {
            // 0.103.0: ++asyncOutstanding_ in the async branch.
            self.outstanding = self.outstanding.saturating_add(1);
        }
        Ok(())
    }

    /// Port of the space decision in `submitSegments`.
    ///
    /// # Errors
    ///
    /// [`RingError::BadSegmentCount`] for `n == 0` or `n > 64`.
    pub fn plan_segments(&self, n: u32) -> Result<SegmentPlan, RingError> {
        if n == 0 || n > EXEC_MAX_SEGMENTS {
            return Err(RingError::BadSegmentCount);
        }
        let wrap = u64::from(self.pb_off) + u64::from(SEGMENT_TAIL_RESERVE_BYTES)
            > u64::from(self.pb_bytes);
        let drain = wrap || self.outstanding.saturating_add(n) > MAX_OUTSTANDING;
        Ok(SegmentPlan { drain, wrap })
    }

    /// Apply drain/wrap after the 2 s fence wait succeeded.
    ///
    /// `submitSegments` zeroes `outstanding` for every engine, unlike
    /// `submitRing`.
    pub fn finish_segment_plan(&mut self, plan: &SegmentPlan) {
        if plan.drain {
            self.outstanding = 0;
        }
        if plan.wrap {
            self.pb_off = 0;
        }
    }

    /// `++*ring.seq` for a segment submission.
    pub fn begin_segment_submit(&mut self) -> u32 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    /// Build the tail, prologue placement and GP entries at the current
    /// `pb_off`. `gpu_stamp` is `Some` only when the CPU stamp queue is not
    /// used for this submission.
    ///
    /// # Errors
    ///
    /// [`RingError::BadSegmentCount`] or [`RingError::BadSegment`].
    pub fn build_segment_batch(
        &self,
        segments: &[Segment],
        coherent: bool,
        gpu_stamp: Option<GpuStamp>,
        seq: u32,
        no_wfi: bool,
    ) -> Result<SegmentBatch, RingError> {
        if segments.is_empty() || segments.len() > EXEC_MAX_SEGMENTS as usize {
            return Err(RingError::BadSegmentCount);
        }
        if !segments.iter().all(Segment::is_valid) {
            return Err(RingError::BadSegment);
        }
        let fence = SemRelease {
            sem_va: self.sem_va,
            seq,
            no_wfi,
        };
        let tail_words = segment_tail(coherent, gpu_stamp, fence);
        let tail_va = self.pb_va.saturating_add(u64::from(self.pb_off));
        let mut entries = Vec::with_capacity(segments.len() + 2);
        let prologue_va = if coherent {
            // The three prologue words sit right after the tail inside the
            // same 256-byte slot (`proPhys = tailPhys + tw*4`), but their GP
            // entry is queued before every segment entry.
            let va = tail_va.saturating_add((tail_words.len() as u64) * 4);
            entries.push(GpEntry::new(va, COHERENCE_PROLOGUE.len() as u32, 0));
            Some(va)
        } else {
            None
        };
        entries.extend(
            segments
                .iter()
                .map(|s| GpEntry::new(s.va, s.dwords, s.flags)),
        );
        entries.push(GpEntry::new(tail_va, tail_words.len() as u32, 0));
        Ok(SegmentBatch {
            tail_words,
            tail_va,
            prologue_va,
            entries,
            slot_bytes: PB_SLOT_BYTES,
            outstanding_add: (segments.len() as u32)
                .saturating_add(1)
                .saturating_add(u32::from(coherent)),
        })
    }

    /// Apply the successful-write half of `submitSegments`.
    ///
    /// # Errors
    ///
    /// [`RingError::SlotOverflow`] when the 256-byte advance leaves the ring.
    pub fn commit_segments(&mut self, n: u32, coherent: bool) -> Result<(), RingError> {
        let new_off = self
            .pb_off
            .checked_add(PB_SLOT_BYTES)
            .ok_or(RingError::SlotOverflow)?;
        if new_off > self.pb_bytes {
            return Err(RingError::SlotOverflow);
        }
        self.pb_off = new_off;
        self.outstanding = self
            .outstanding
            .saturating_add(n)
            .saturating_add(1)
            .saturating_add(u32::from(coherent));
        Ok(())
    }

    /// Fence comparison as used by every wait: `(SInt32)(v - seq) >= 0`.
    #[must_use]
    pub fn fence_reached(&self, value: u32) -> bool {
        crate::fence::fence_reached(value, self.seq)
    }
}

/// `(bytes + 255) & ~255` from `submitRing`.
#[must_use]
pub fn slot_align(bytes: u32) -> u32 {
    bytes.saturating_add(PB_SLOT_BYTES - 1) & !(PB_SLOT_BYTES - 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gr_ring() -> Ring {
        Ring::new(RingRole::SharedGr, 0x60000, 0x10699_0000, 0x1069_ff000).unwrap()
    }

    #[test]
    fn host_plan_bytes_and_slot_alignment() {
        let ring = gr_ring();
        let plan = ring.plan_host_submit(10).unwrap();
        assert_eq!(plan.bytes, 72);
        assert_eq!(plan.slot_bytes, 256);
        assert!(!plan.drain);
        assert!(!plan.wrap);
        assert_eq!(slot_align(0), 0);
        assert_eq!(slot_align(1), 256);
        assert_eq!(slot_align(256), 256);
        assert_eq!(slot_align(257), 512);
    }

    #[test]
    fn host_plan_rejects_more_than_the_ring() {
        // 0x60000 bytes = 393216; a payload of 393216 dwords is far too big.
        let ring = gr_ring();
        assert_eq!(ring.plan_host_submit(0x60000 / 4), Err(RingError::NoSpace));
        assert_eq!(ring.plan_host_submit(u32::MAX), Err(RingError::NoSpace));
    }

    #[test]
    fn host_wraps_only_when_payload_does_not_fit_before_the_end() {
        let mut ring = Ring::new(RingRole::SharedGr, 512, 0, 0).unwrap();
        // 120 payload dwords + 8 tail = 512 bytes: exactly the ring.
        let plan = ring.plan_host_submit(120).unwrap();
        assert_eq!(plan.bytes, 512);
        assert!(!plan.wrap);
        ring.finish_host_plan(&plan);
        let _ = ring.begin_host_submit();
        ring.commit_host_submit(plan.bytes, false).unwrap();
        assert_eq!(ring.pb_off, 512);

        // Now even one dword wraps.
        let plan = ring.plan_host_submit(1).unwrap();
        assert!(plan.wrap);
        assert!(plan.drain);
        ring.finish_host_plan(&plan);
        assert_eq!(ring.pb_off, 0);
    }

    #[test]
    fn host_slot_can_leave_pb_off_at_capacity() {
        let mut ring = Ring::new(RingRole::SharedGr, 1024, 0, 0).unwrap();
        ring.pb_off = 768;
        let plan = ring.plan_host_submit(1).unwrap();
        assert_eq!(plan.bytes, 36);
        assert!(!plan.wrap);
        ring.commit_host_submit(plan.bytes, false).unwrap();
        assert_eq!(ring.pb_off, 1024);
        let plan = ring.plan_host_submit(1).unwrap();
        assert!(plan.wrap);
        assert!(plan.drain);
    }

    #[test]
    fn outstanding_gate_is_shared_gr_only() {
        let mut ring = gr_ring();
        ring.outstanding = MAX_OUTSTANDING + 1;
        assert!(ring.plan_host_submit(1).unwrap().drain);
        assert!(!ring.plan_host_submit(1).unwrap().wrap);

        let mut ce = Ring::new(RingRole::SharedCe, 0x1E0000, 0, 0).unwrap();
        ce.outstanding = MAX_OUTSTANDING + 1;
        assert!(!ce.plan_host_submit(1).unwrap().drain);
    }

    #[test]
    fn segment_plan_reserves_64_bytes_and_counts_outstanding() {
        let mut ring = Ring::new(RingRole::SharedGr, 1024, 0, 0).unwrap();
        ring.pb_off = 1024 - 256;
        assert!(!ring.plan_segments(1).unwrap().wrap);
        ring.pb_off = 1024;
        assert!(ring.plan_segments(1).unwrap().wrap);

        let mut ring = gr_ring();
        ring.outstanding = 383;
        assert!(!ring.plan_segments(1).unwrap().drain);
        ring.outstanding = 384;
        assert!(ring.plan_segments(1).unwrap().drain);
        ring.outstanding = 0;
        assert_eq!(ring.plan_segments(0), Err(RingError::BadSegmentCount));
        assert_eq!(ring.plan_segments(65), Err(RingError::BadSegmentCount));
    }

    #[test]
    fn segment_commit_accounts_for_prologue() {
        let mut ring = gr_ring();
        let seq = ring.begin_segment_submit();
        let segs = [Segment::new(0x1041_0000, 16, 0)];
        let batch = ring
            .build_segment_batch(&segs, true, None, seq, false)
            .unwrap();
        assert_eq!(batch.outstanding_add, 3);
        assert_eq!(batch.slot_bytes, 256);
        ring.commit_segments(1, true).unwrap();
        assert_eq!(ring.pb_off, 256);
        assert_eq!(ring.outstanding, 3);

        ring.commit_segments(2, false).unwrap();
        assert_eq!(ring.pb_off, 512);
        assert_eq!(ring.outstanding, 6);
    }

    #[test]
    fn segment_batch_entry_order_and_prologue_placement() {
        let ring = gr_ring();
        let segs = [
            Segment::new(0x1041_0000, 16, 0),
            Segment::new(0x1041_1000, 4, 1),
        ];
        let batch = ring
            .build_segment_batch(&segs, true, Some(GpuStamp::new(0x1069_f0040, 7)), 2, false)
            .unwrap();
        assert_eq!(batch.tail_words.len(), 15);
        let prologue_va = batch.tail_va + 15 * 4;
        assert_eq!(batch.prologue_va, Some(prologue_va));
        assert_eq!(
            batch.entries,
            vec![
                GpEntry::new(prologue_va, 3, 0),
                GpEntry::new(0x1041_0000, 16, 0),
                GpEntry::new(0x1041_1000, 4, 1),
                GpEntry::new(batch.tail_va, 15, 0),
            ]
        );
    }

    #[test]
    fn segment_batch_validates_segments() {
        let ring = gr_ring();
        let bad = [Segment::new(1, 4, 0)];
        assert_eq!(
            ring.build_segment_batch(&bad, false, None, 1, false),
            Err(RingError::BadSegment)
        );
        assert_eq!(
            ring.build_segment_batch(&[], false, None, 1, false),
            Err(RingError::BadSegmentCount)
        );
    }

    #[test]
    fn host_batch_entry_points_at_pb_and_counts_the_tail() {
        let ring = gr_ring();
        let batch = ring.build_host_batch(10, 1);
        assert_eq!(batch.tail, SemRelease::wfi(0x1069_ff000, 1).words());
        assert_eq!(batch.tail_va, 0x10699_0000);
        assert_eq!(batch.entry.encode(), [0x0699_0000, 0x0000_4801]);
        assert_eq!(batch.slot_bytes, 256);
    }

    #[test]
    fn sequence_numbers_wrap_like_the_u32_counters() {
        let mut ring = gr_ring();
        ring.seq = u32::MAX;
        assert_eq!(ring.begin_host_submit(), 0);
        assert_eq!(ring.begin_segment_submit(), 1);
    }

    #[test]
    fn gpfifo_put_wraps_and_capture_reads_entries_before_get() {
        let mut g = Gpfifo::new();
        for i in 0..GPFIFO_ENTRY_COUNT {
            g.push(GpEntry::new(u64::from(i) * 4, 1, 0));
        }
        assert_eq!(g.put(), 0);
        g.set_get(0);
        let cap = g.capture_before_get();
        // GET=0 -> the last two entries are slots 511 and 510.
        assert_eq!(cap, [511 * 4, 0x0000_0400, 510 * 4, 0x0000_0400]);
        assert_eq!(g.entry_before_get(1).va, 511 * 4);
        assert_eq!(g.entry_before_get(2).va, 510 * 4);
        g.set_get(1);
        assert_eq!(g.entry_before_get(1).va, 0);
        assert_eq!(g.entry_before_get(2).va, 511 * 4);
    }

    #[test]
    fn bad_capacity_is_rejected() {
        assert_eq!(
            Ring::new(RingRole::SharedGr, 0, 0, 0),
            Err(RingError::BadCapacity)
        );
        assert_eq!(
            Ring::new(RingRole::SharedGr, 100, 0, 0),
            Err(RingError::BadCapacity)
        );
    }
}
