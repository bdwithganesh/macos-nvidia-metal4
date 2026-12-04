//! Golden and property tests for the first-fit VRAM range heap.
//!
//! The golden values are derived by hand from `NVGspVramHeap.hpp`; the property
//! test compares against an independent brute-force model of "lowest aligned
//! free address".

mod common;

use common::Rng;
use nvgsp_mem::{VramHeap, VramRange};

fn heap<const CAP: usize>(ranges: &[(u64, u64)]) -> VramHeap<CAP> {
    let mut h = VramHeap::new();
    for &(phys, bytes) in ranges {
        assert!(h.insert(phys, bytes), "fixture insert failed");
    }
    h
}

fn overlaps(ranges: &[(u64, u64)], addr: u64, bytes: u64) -> bool {
    ranges
        .iter()
        .any(|&(p, b)| addr < p + b && p < addr + bytes)
}

/// Literal translation of the C++ intent, independent of the binary search:
/// scan every aligned candidate from `start` upwards.
fn brute_fit(ranges: &[(u64, u64)], start: u64, end: u64, bytes: u64, align: u64) -> Option<u64> {
    if bytes == 0 || start >= end || bytes > end - start || align == 0 || (align & (align - 1)) != 0
    {
        return None;
    }
    let mut a = start;
    while a <= end - bytes {
        if a % align == 0 && !overlaps(ranges, a, bytes) {
            return Some(a);
        }
        a += 1;
    }
    None
}

#[test]
fn lower_bound_golden() {
    let h: VramHeap<8> = heap(&[(0x1000, 0x1000), (0x4000, 0x1000), (0x8000, 0x1000)]);
    assert_eq!(h.lower_bound(0), 0);
    assert_eq!(h.lower_bound(0x1000), 0);
    assert_eq!(h.lower_bound(0x1001), 1);
    assert_eq!(h.lower_bound(0x4000), 1);
    assert_eq!(h.lower_bound(0x8000), 2);
    assert_eq!(h.lower_bound(0x9000), 3);
    assert_eq!(h.lower_bound(u64::MAX), 3);
    assert_eq!(VramHeap::<1>::new().lower_bound(0), 0);
}

#[test]
fn insert_keeps_sorted_order_without_coalescing() {
    let mut h: VramHeap<8> = VramHeap::new();
    assert!(h.insert(0x4000, 0x1000));
    assert!(h.insert(0x1000, 0x1000));
    assert!(h.insert(0x8000, 0x1000));
    // Adjacent ranges are legal and are stored separately, as in the C++.
    assert!(h.insert(0x2000, 0x1000));
    assert!(h.insert(0x3000, 0x1000));
    assert_eq!(h.count(), 5);
    let ranges: Vec<(u64, u64)> = h.ranges().iter().map(|r| (r.phys, r.bytes)).collect();
    assert_eq!(
        ranges,
        vec![
            (0x1000, 0x1000),
            (0x2000, 0x1000),
            (0x3000, 0x1000),
            (0x4000, 0x1000),
            (0x8000, 0x1000)
        ]
    );
    assert_eq!(h.total_bytes(), 0x5000);
}

#[test]
fn insert_rejects_overlap_duplicate_wrap_and_zero() {
    let mut h: VramHeap<8> = heap(&[(0x1000, 0x1000), (0x4000, 0x1000)]);
    // overlap with the next range (starts inside it)
    assert!(!h.insert(0x1800, 0x100));
    // overlap with the previous range (ends inside it)
    assert!(!h.insert(0x800, 0x900));
    // duplicate start
    assert!(!h.insert(0x1000, 0x1000));
    // empty
    assert!(!h.insert(0x2000, 0));
    // wraps
    assert!(!h.insert(u64::MAX, 1));
    assert!(!h.insert(u64::MAX - 1, 2));
    // exactly touching both neighbours is allowed
    assert!(h.insert(0x2000, 0x2000));
    assert_eq!(h.count(), 3);
}

#[test]
fn insert_last_address_is_legal() {
    // `phys + bytes == UINT64_MAX` is accepted (no wrap); an address whose end
    // would wrap is rejected, exactly like the C++ guard.
    let mut h: VramHeap<4> = VramHeap::new();
    assert!(h.insert(u64::MAX - 1, 1));
    assert_eq!(h.ranges()[0], VramRange::new(u64::MAX - 1, 1));
    assert_eq!(h.ranges()[0].end(), u64::MAX);
    assert!(!h.insert(u64::MAX, 1));
    assert!(!h.insert(u64::MAX - 1, 2));
    let mut h2: VramHeap<4> = VramHeap::new();
    assert!(h2.insert(u64::MAX - 0x1000, 0x1000));
    assert_eq!(h2.ranges()[0].end(), u64::MAX);
}

#[test]
fn hand_built_wrapping_range_is_clamped_not_a_panic() {
    // `VramRange` has public fields, so this range is representable even
    // though `insert` would reject it. `end()` used to `expect` on it.
    let wrapped = VramRange::new(u64::MAX, 2);
    assert_eq!(wrapped.checked_end(), None);
    assert_eq!(wrapped.end(), u64::MAX);

    let exact = VramRange::new(u64::MAX - 1, 1);
    assert_eq!(exact.checked_end(), Some(u64::MAX));
    assert_eq!(exact.end(), u64::MAX);

    // A heap never stores a wrapping range, so the saturating end equals the
    // checked end for every stored range.
    let h: VramHeap<4> = heap(&[(0x1000, 0x1000), (u64::MAX - 0x1000, 0x1000)]);
    for range in h.ranges() {
        assert_eq!(range.end(), range.checked_end().expect("heap range ends"));
    }
}

#[test]
fn remove_is_keyed_by_start_address_only() {
    let mut h: VramHeap<8> = heap(&[(0x1000, 0x1000), (0x4000, 0x1000)]);
    assert!(!h.remove(0x1800)); // inside a range, not its start
    assert!(!h.remove(0x2000)); // hole
    assert!(h.remove(0x1000));
    assert_eq!(h.count(), 1);
    assert_eq!(h.ranges()[0].phys, 0x4000);
    assert!(!h.remove(0x1000));
    assert!(h.remove(0x4000));
    assert!(h.is_empty());
}

#[test]
fn fit_lowest_address_golden() {
    let empty: VramHeap<4> = VramHeap::new();
    assert_eq!(empty.fit(0, 0x10000, 0x1000, 1), Some(0));

    // A range at 0x1000 does not stop a 0x1000-byte allocation at 0: 0 is free
    // and already aligned for every tested alignment (including 0x2000).
    let h: VramHeap<8> = heap(&[(0x1000, 0x1000)]);
    assert_eq!(h.fit(0, 0x10000, 0x1000, 1), Some(0));
    assert_eq!(h.fit(0, 0x10000, 0x1000, 0x1000), Some(0));
    assert_eq!(h.fit(0, 0x10000, 0x1000, 0x2000), Some(0));
    // Starting exactly at the range with 0x2000 alignment skips over it.
    assert_eq!(h.fit(0x1000, 0x10000, 0x1000, 0x2000), Some(0x2000));

    // Gap between two ranges: lowest fit is 0x2000.
    let h: VramHeap<8> = heap(&[(0x1000, 0x1000), (0x4000, 0x1000)]);
    assert_eq!(h.fit(0, 0x10000, 0x2000, 1), Some(0x2000));

    // A range straddling `start` pushes the candidate to its end.
    let h: VramHeap<8> = heap(&[(0, 0x2000)]);
    assert_eq!(h.fit(0x1000, 0x10000, 0x1000, 1), Some(0x2000));

    // Alignment can push into a following range, which then pushes again.
    let h: VramHeap<8> = heap(&[(0x1000, 0x1000)]);
    assert_eq!(h.fit(0x900, 0x10000, 0x1000, 0x1000), Some(0x2000));

    // No room after the last range.
    let h: VramHeap<8> = heap(&[(0, 0x1000)]);
    assert_eq!(h.fit(0, 0x2000, 0x1000, 0x2000), None);
    assert_eq!(h.fit(0, 0x3000, 0x1000, 0x2000), Some(0x2000));
}

#[test]
fn fit_rejects_invalid_arguments() {
    let h: VramHeap<8> = heap(&[(0x1000, 0x1000)]);
    assert_eq!(h.fit(0, 0x100, 0, 1), None);
    assert_eq!(h.fit(0x100, 0x100, 1, 1), None);
    assert_eq!(h.fit(0x100, 0x50, 1, 1), None);
    assert_eq!(h.fit(0, 0x100, 0x101, 1), None);
    assert_eq!(h.fit(0, 0x100, 0x10, 0), None);
    assert_eq!(h.fit(0, 0x100, 0x10, 3), None);
    assert_eq!(h.fit(0, 0x100, 0x10, 6), None);
    // 0x1_0000_0000_0000_0000 would be align 2^64, not representable; 2^63 is
    // accepted by the power-of-two check but trips the overflow guard when the
    // candidate is large.
    assert_eq!(h.fit(u64::MAX - 1, u64::MAX, 1, 2), None);
    assert_eq!(h.fit(u64::MAX - 1, u64::MAX, 1, 1 << 63), None);
}

#[test]
fn capacity_is_fixed() {
    let mut h: VramHeap<4> = VramHeap::new();
    for i in 0..4u64 {
        assert!(h.insert(i * 0x1000, 0x1000));
    }
    assert_eq!(h.count(), 4);
    assert_eq!(h.capacity(), 4);
    // A full heap rejects even a non-overlapping range.
    assert!(!h.insert(0x9000, 0x1000));
    assert!(h.remove(0x1000));
    assert!(h.insert(0x9000, 0x1000));
    h.clear();
    assert_eq!(h.count(), 0);
    assert_eq!(h.total_bytes(), 0);
}

#[test]
fn property_random_sequences_match_bruteforce() {
    let mut rng = Rng::new(0x5EED_1234_ABCD_0001);
    let mut h: VramHeap<24> = VramHeap::new();
    let mut model: Vec<(u64, u64)> = Vec::new();

    for step in 0..4000 {
        match rng.below(3) {
            0 => {
                let phys = rng.below(0x3000);
                let bytes = 1 + rng.below(0x400);
                let expect = model.len() < 24
                    && phys.checked_add(bytes).is_some()
                    && !overlaps(&model, phys, bytes);
                let got = h.insert(phys, bytes);
                assert_eq!(
                    got, expect,
                    "insert step {step} phys {phys:#x} bytes {bytes:#x}"
                );
                if got {
                    model.push((phys, bytes));
                    model.sort_unstable();
                }
            }
            1 => {
                let addr = if model.is_empty() {
                    rng.below(0x3000)
                } else {
                    model[rng.below(model.len() as u64) as usize].0
                };
                let expect = model.iter().any(|&(p, _)| p == addr);
                let got = h.remove(addr);
                assert_eq!(got, expect, "remove step {step}");
                model.retain(|&(p, _)| p != addr);
            }
            _ => {
                let start = rng.below(0x2000);
                let end = start + 1 + rng.below(0x1000);
                let bytes = 1 + rng.below(0x600);
                let align = 1u64 << rng.below(7);
                let expect = brute_fit(&model, start, end, bytes, align);
                let got = h.fit(start, end, bytes, align);
                assert_eq!(
                    got, expect,
                    "fit step {step} [{start:#x},{end:#x}) {bytes:#x} align {align:#x}"
                );
                if let Some(addr) = got {
                    assert!(!overlaps(&model, addr, bytes));
                    assert_eq!(addr % align, 0);
                    assert!(addr + bytes <= end);
                }
            }
        }

        // Invariants: sorted, non-overlapping, mirror of the model, totals.
        let ranges: Vec<(u64, u64)> = h.ranges().iter().map(|r| (r.phys, r.bytes)).collect();
        for w in ranges.windows(2) {
            assert!(w[0].0 + w[0].1 <= w[1].0, "ranges overlap or are unsorted");
        }
        assert_eq!(ranges, model, "heap diverged from model at step {step}");
        assert_eq!(h.count(), model.len());
        let expected_total: u64 = model.iter().map(|&(_, b)| b).sum();
        assert_eq!(h.total_bytes(), expected_total);
    }
}
