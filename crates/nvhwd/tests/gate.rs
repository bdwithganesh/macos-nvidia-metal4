//! The gate: zero counters plus proven instrumentation.

use nvhwd::{FallbackKind as K, GateError, HardwareOnlyGate, Snapshot, Telemetry};

fn snapshot_with(pairs: &[(K, u64)]) -> Snapshot {
    let mut snap = Snapshot::empty();
    for (kind, n) in pairs {
        snap.record_n(*kind, *n);
    }
    snap
}

#[test]
fn clean_snapshot_passes() {
    let gate = HardwareOnlyGate::new(&[K::CpuMips]);
    assert_eq!(gate.check(&Snapshot::empty()), Ok(()));
}

#[test]
fn gate_lists_every_nonzero_kind_with_counts() {
    let gate = HardwareOnlyGate::new(&[K::CpuMips]);
    let snap = snapshot_with(&[(K::CpuMips, 2), (K::Other("sw-cursor-on-cpu"), 1)]);

    match gate.check(&snap) {
        Err(GateError::Fallbacks(hits)) => {
            assert_eq!(hits.hits().len(), 2);
            assert!(hits.hits().contains(&(K::CpuMips, 2)));
            assert!(hits.hits().contains(&(K::Other("sw-cursor-on-cpu"), 1)));
        }
        other => panic!("expected Fallbacks, got {other:?}"),
    }
}

#[test]
fn gate_total_is_sum_of_hits() {
    let gate = HardwareOnlyGate::new(&[K::CpuMips]);
    let snap = snapshot_with(&[(K::CpuCopy, 3), (K::CpuDetile, 4)]);

    match gate.check(&snap) {
        Err(GateError::Fallbacks(hits)) => {
            assert_eq!(hits.total(), 7);
            assert_eq!(
                hits.kinds().collect::<Vec<_>>(),
                vec![K::CpuDetile, K::CpuCopy]
            );
        }
        other => panic!("expected Fallbacks, got {other:?}"),
    }
}

#[test]
fn empty_requirement_list_is_rejected() {
    let gate = HardwareOnlyGate::new(&[]);
    assert_eq!(
        gate.require_instrumented(&Snapshot::empty()),
        Err(GateError::NoRequirements)
    );
    assert_eq!(
        gate.certify(&Snapshot::empty()),
        Err(GateError::NoRequirements)
    );
}

#[test]
fn instrumented_kind_passes() {
    let gate = HardwareOnlyGate::new(&[K::CpuResolve]);
    let snap = snapshot_with(&[(K::CpuResolve, 1)]);
    assert_eq!(gate.require_instrumented(&snap), Ok(()));
}

#[test]
fn missing_instrumentation_fails_and_names_kind() {
    let gate = HardwareOnlyGate::new(&[K::CpuMips, K::CpuDetile]);
    let snap = snapshot_with(&[(K::CpuMips, 1)]);

    assert_eq!(
        gate.require_instrumented(&snap),
        Err(GateError::Uninstrumented {
            missing: vec![K::CpuDetile]
        })
    );
}

#[test]
fn instrumentation_survives_counter_reset() {
    let tel = Telemetry::new();
    tel.record(K::CpuMips);
    tel.reset();

    let gate = HardwareOnlyGate::new(&[K::CpuMips]);
    assert_eq!(gate.certify(&tel.snapshot()), Ok(()));
}

#[test]
fn certify_requires_clean_counters() {
    let gate = HardwareOnlyGate::new(&[K::CpuMips]);
    let snap = snapshot_with(&[(K::CpuMips, 1)]);

    assert!(matches!(gate.certify(&snap), Err(GateError::Fallbacks(_))));
}

#[test]
fn certify_requires_instrumentation() {
    let gate = HardwareOnlyGate::new(&[K::CpuCopy]);
    assert_eq!(
        gate.certify(&Snapshot::empty()),
        Err(GateError::Uninstrumented {
            missing: vec![K::CpuCopy]
        })
    );
}

#[test]
fn certify_passes_when_both_hold() {
    let tel = Telemetry::new();
    tel.record_n(K::CpuCopy, 3);
    tel.reset();

    let gate = HardwareOnlyGate::new(&[K::CpuCopy]);
    assert_eq!(gate.certify(&tel.snapshot()), Ok(()));
}

#[test]
fn other_kind_appears_in_gate_error() {
    let gate = HardwareOnlyGate::new(&[K::CpuMips]);
    let snap = snapshot_with(&[(K::Other("sw-fallback-x"), 4)]);

    let err = gate.check(&snap).unwrap_err();
    let text = err.to_string();
    assert!(text.contains("sw-fallback-x"), "{text}");
    assert!(text.contains("=4"), "{text}");
}

#[test]
fn free_require_instrumented_matches_the_gate_method() {
    let gate = HardwareOnlyGate::new(&[K::CpuDetile]);
    let clean = Snapshot::empty();
    let observed = snapshot_with(&[(K::CpuDetile, 1)]);

    assert_eq!(
        nvhwd::require_instrumented(&clean, gate.required()),
        gate.require_instrumented(&clean)
    );
    assert_eq!(
        nvhwd::require_instrumented(&observed, gate.required()),
        gate.require_instrumented(&observed)
    );
    assert_eq!(
        nvhwd::require_instrumented(&clean, &[]),
        Err(GateError::NoRequirements)
    );
}

#[test]
fn duplicate_requirements_are_deduplicated() {
    let gate = HardwareOnlyGate::new(&[K::CpuMips, K::CpuMips, K::CpuCopy]);
    assert_eq!(gate.required(), &[K::CpuMips, K::CpuCopy]);

    assert_eq!(
        gate.require_instrumented(&Snapshot::empty()),
        Err(GateError::Uninstrumented {
            missing: vec![K::CpuMips, K::CpuCopy]
        })
    );
}
