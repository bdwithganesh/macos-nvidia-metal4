//! Counter and snapshot behaviour: recording, totals, resets, `Other` keys and
//! cross-thread accumulation.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::thread;

use nvhwd::{FallbackKind as K, Telemetry};

#[test]
fn fresh_telemetry_is_clean() {
    let tel = Telemetry::new();
    let snap = tel.snapshot();
    assert!(snap.is_clean());
    assert_eq!(snap.total(), 0);
    assert_eq!(snap.epoch(), 0);
    assert_eq!(snap.entries().count(), 0);
    assert_eq!(snap.observed_kinds().count(), 0);
}

#[test]
fn record_counts_per_kind() {
    let tel = Telemetry::new();
    tel.record(K::CpuMips);
    tel.record(K::CpuMips);
    tel.record(K::CpuCopy);

    let snap = tel.snapshot();
    assert_eq!(snap.count(K::CpuMips), 2);
    assert_eq!(snap.count(K::CpuCopy), 1);
    assert_eq!(snap.count(K::CpuResolve), 0);
    assert_eq!(snap.total(), 3);
    assert!(!snap.is_clean());
}

#[test]
fn record_n_accumulates_per_kind() {
    let tel = Telemetry::new();
    tel.record_n(K::CpuDetile, 7);
    tel.record_n(K::CpuDetile, 5);
    tel.record_n(K::CpuClip, 2);

    let snap = tel.snapshot();
    assert_eq!(snap.count(K::CpuDetile), 12);
    assert_eq!(snap.count(K::CpuClip), 2);
    assert_eq!(snap.total(), 14);
}

#[test]
fn zero_events_do_not_prove_instrumentation() {
    let tel = Telemetry::new();
    tel.record_n(K::CpuResolve, 0);

    let snap = tel.snapshot();
    assert!(snap.is_clean());
    assert!(!snap.was_observed(K::CpuResolve));
}

#[test]
fn snapshot_total_and_entries_agree() {
    let tel = Telemetry::new();
    tel.record_n(K::CpuMips, 3);
    tel.record_n(K::SoftwareCursor, 4);

    let snap = tel.snapshot();
    let entries: Vec<(K, u64)> = snap.entries().collect();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries.iter().map(|(_, n)| *n).sum::<u64>(), snap.total());
    assert!(entries.contains(&(K::CpuMips, 3)));
    assert!(entries.contains(&(K::SoftwareCursor, 4)));
}

#[test]
fn snapshot_is_a_frozen_copy() {
    let tel = Telemetry::new();
    tel.record(K::CpuCopy);
    let first = tel.snapshot();
    tel.record(K::CpuCopy);

    assert_eq!(first.count(K::CpuCopy), 1);
    assert_eq!(tel.snapshot().count(K::CpuCopy), 2);
}

#[test]
fn other_kind_equality_is_text_based() {
    assert_eq!(K::Other("sw-foo"), K::Other("sw-foo"));
    assert_ne!(K::Other("sw-foo"), K::Other("sw-bar"));
    assert_ne!(K::Other("cpu-copy"), K::CpuCopy);
}

#[test]
fn other_texts_are_distinct_counters() {
    let tel = Telemetry::new();
    tel.record_n(K::Other("sw-raster-on-cpu"), 2);
    tel.record(K::Other("sw-present-on-cpu"));

    let snap = tel.snapshot();
    assert_eq!(snap.count(K::Other("sw-raster-on-cpu")), 2);
    assert_eq!(snap.count(K::Other("sw-present-on-cpu")), 1);
    assert_eq!(snap.total(), 3);
    assert!(snap.was_observed(K::Other("sw-raster-on-cpu")));
    assert!(!snap.was_observed(K::Other("sw-never-used")));
}

#[test]
fn reset_zeroes_counts_and_bumps_epoch() {
    let tel = Telemetry::new();
    tel.record_n(K::CpuMips, 4);
    assert_eq!(tel.epoch(), 0);

    tel.reset();
    let snap = tel.snapshot();
    assert_eq!(snap.epoch(), 1);
    assert_eq!(snap.total(), 0);
    assert!(snap.is_clean());
}

#[test]
fn reset_keeps_calibration_evidence() {
    let tel = Telemetry::new();
    tel.record(K::CpuResolve);
    tel.reset();

    let snap = tel.snapshot();
    assert_eq!(snap.count(K::CpuResolve), 0);
    assert!(snap.was_observed(K::CpuResolve));
}

#[test]
fn reset_calibration_clears_evidence_but_not_counters() {
    let tel = Telemetry::new();
    tel.record_n(K::CpuDetile, 2);
    tel.reset_calibration();

    let snap = tel.snapshot();
    assert_eq!(snap.count(K::CpuDetile), 2);
    assert!(!snap.was_observed(K::CpuDetile));
    assert_eq!(snap.epoch(), 0);
}

#[test]
fn record_after_reset_starts_over() {
    let tel = Telemetry::new();
    tel.record_n(K::CpuCopy, 3);
    tel.reset();
    tel.record(K::CpuCopy);

    assert_eq!(tel.snapshot().count(K::CpuCopy), 1);
}

#[test]
fn telemetry_accepts_concurrent_records() {
    let tel = Arc::new(Telemetry::new());
    let mut handles = Vec::new();
    for _ in 0..8 {
        let tel = Arc::clone(&tel);
        handles.push(thread::spawn(move || {
            for _ in 0..1_000 {
                tel.record(K::CpuCopy);
            }
        }));
    }
    for handle in handles {
        handle.join().expect("recorder thread panicked");
    }

    let snap = tel.snapshot();
    assert_eq!(snap.count(K::CpuCopy), 8_000);
    assert_eq!(snap.total(), 8_000);

    // The observed set must be a subset of the named kinds and contain the
    // one kind every thread recorded.
    let observed: BTreeSet<K> = snap.observed_kinds().collect();
    assert!(observed.contains(&K::CpuCopy));
    assert!(observed.iter().all(|kind| kind.index().is_some()));
}
