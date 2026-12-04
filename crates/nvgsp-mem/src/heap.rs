//! First-fit VRAM range heap.
//!
//! Direct port of `nvgsp::VramHeap<Cap>` in
//! `NVGspCore/NVGspVramHeap.hpp` (0.126.0, alignment added in 0.180.195).
//!
//! Ranges are kept sorted by start address in a fixed-capacity array, are never
//! coalesced, and never overlap. `fit` returns the lowest free address in
//! `[start, end)` whose start is a multiple of `align`; the caller keeps the
//! range <-> object mapping (the key is the start address).

/// One live VRAM range: `[phys, phys + bytes)`.
///
/// The fields are public so a caller can describe a range without going
/// through [`VramHeap::insert`]; such a hand-built range may wrap, which
/// [`VramRange::end`] clamps and [`VramRange::checked_end`] detects.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VramRange {
    pub phys: u64,
    pub bytes: u64,
}

impl VramRange {
    pub const fn new(phys: u64, bytes: u64) -> Self {
        Self { phys, bytes }
    }

    /// Exclusive end address, or `None` when the range would wrap.
    pub fn checked_end(self) -> Option<u64> {
        self.phys.checked_add(self.bytes)
    }

    /// Exclusive end address, saturating at [`u64::MAX`].
    ///
    /// `VramHeap::insert` rejects a range whose `phys + bytes` overflows, so
    /// every range stored in a heap ends exactly and never saturates. Only a
    /// `VramRange` built by hand from the public fields can wrap; for that case
    /// the end is clamped instead of aborting (this used to be an `expect`).
    /// Use [`checked_end`](Self::checked_end) when the difference between "ends
    /// at `u64::MAX`" and "wraps" matters.
    pub fn end(self) -> u64 {
        self.phys.saturating_add(self.bytes)
    }
}

/// Sorted, non-overlapping VRAM ranges with a fixed capacity (no allocation).
///
/// `CAP` is 65534 in the kext (`NVGspControl::kMaxMem`), one range per live
/// object; tests use smaller capacities.
#[derive(Clone, Debug)]
pub struct VramHeap<const CAP: usize> {
    ranges: [VramRange; CAP],
    count: usize,
}

impl<const CAP: usize> Default for VramHeap<CAP> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const CAP: usize> VramHeap<CAP> {
    pub fn new() -> Self {
        Self {
            ranges: [VramRange { phys: 0, bytes: 0 }; CAP],
            count: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        CAP
    }

    pub fn clear(&mut self) {
        self.count = 0;
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Live ranges, ascending by `phys`.
    pub fn ranges(&self) -> &[VramRange] {
        &self.ranges[..self.count]
    }

    /// Sum of all live range lengths (wrapping like the C++ `UInt64` sum in
    /// `vramInUseLocked`).
    pub fn total_bytes(&self) -> u64 {
        self.ranges()
            .iter()
            .fold(0u64, |sum, r| sum.wrapping_add(r.bytes))
    }

    /// Index of the first range with `phys >= addr` (C++ `lowerBound`).
    pub fn lower_bound(&self, addr: u64) -> usize {
        let mut lo = 0usize;
        let mut hi = self.count;
        while lo < hi {
            let mid = (lo + hi) / 2;
            if self.ranges[mid].phys < addr {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        lo
    }

    /// Lowest address `a >= start` with `[a, a + bytes)` free and
    /// `a + bytes <= end`; the result is a multiple of `align` (a power of
    /// two). Mirrors `VramHeap::fit(start, end, bytes, out, align)` exactly,
    /// including its alignment/overflow guards.
    pub fn fit(&self, start: u64, end: u64, bytes: u64, align: u64) -> Option<u64> {
        if bytes == 0
            || start >= end
            || bytes > end - start
            || align == 0
            || (align & (align - 1)) != 0
        {
            return None;
        }
        let mut cand = start;
        let mut i = self.lower_bound(start);
        // the range just below start may reach past it
        if i > 0 {
            let prev_end = self.ranges[i - 1].end();
            if prev_end > cand {
                cand = prev_end;
            }
        }
        loop {
            if cand > u64::MAX - align {
                return None;
            }
            cand = (cand + align - 1) & !(align - 1);
            if cand > end || bytes > end - cand {
                return None;
            }
            if i == self.count || self.ranges[i].phys >= cand + bytes {
                return Some(cand);
            }
            let top = self.ranges[i].end();
            if top > cand {
                cand = top;
            }
            i += 1;
        }
    }

    /// Insert `[phys, phys + bytes)`. Fails for an empty range, a full heap, a
    /// wrapping range, or any overlap (adjacent ranges are allowed and are not
    /// coalesced).
    pub fn insert(&mut self, phys: u64, bytes: u64) -> bool {
        if bytes == 0 || self.count == CAP {
            return false;
        }
        let Some(end) = phys.checked_add(bytes) else {
            return false;
        };
        let i = self.lower_bound(phys);
        if i < self.count && self.ranges[i].phys < end {
            return false; // overlaps next
        }
        if i > 0 && self.ranges[i - 1].end() > phys {
            return false; // overlaps prev
        }
        let mut k = self.count;
        while k > i {
            self.ranges[k] = self.ranges[k - 1];
            k -= 1;
        }
        self.ranges[i] = VramRange { phys, bytes };
        self.count += 1;
        true
    }

    /// Remove the range that starts at `phys`. The caller keys the range by
    /// its start address; another range may cover `phys`, in which case this
    /// fails.
    pub fn remove(&mut self, phys: u64) -> bool {
        let i = self.lower_bound(phys);
        if i == self.count || self.ranges[i].phys != phys {
            return false;
        }
        let mut k = i;
        while k + 1 < self.count {
            self.ranges[k] = self.ranges[k + 1];
            k += 1;
        }
        self.count -= 1;
        true
    }
}
