//! Run deltas, the bench verdict, and the reset / instrumentation traps that
//! would otherwise turn a fallback run into a false pass.

use nvhwd::{FallbackKind as K, GateError, HardwareOnlyGate, RunReport, Snapshot, Telemetry};

#[test]
fn clean_run_passes() {
    let tel = Telemetry::new();
    let mut run = RunReport::start(&tel);
    run.end(&tel);

    assert_eq!(run.verdict(), Ok(()));
    assert!(run.start_snapshot().is_clean());
    assert!(run.end_snapshot().expect("end snapshot").is_clean());
    assert_eq!(run.delta().expect("delta").total(), 0);
}

#[test]
fn fallback_during_run_fails() {
    let tel = Telemetry::new();
    let mut run = RunReport::start(&tel);
    tel.record_n(K::CpuCopy, 2);
    run.end(&tel);

    match run.verdict() {
        Err(GateError::Fallbacks(hits)) => {
            assert_eq!(hits.total(), 2);
            assert_eq!(hits.hits(), &[(K::CpuCopy, 2)]);
        }
        other => panic!("expected Fallbacks, got {other:?}"),
    }
}

#[test]
fn baseline_is_excluded_from_delta() {
    let tel = Telemetry::new();
    tel.record_n(K::CpuMips, 5); // before the run, e.g. resource loading
    let mut run = RunReport::start(&tel);
    tel.record(K::CpuCopy);
    run.end(&tel);

    let delta = run.delta().expect("delta");
    assert_eq!(delta.count(K::CpuMips), 0);
    assert_eq!(delta.count(K::CpuCopy), 1);
    assert_eq!(delta.total(), 1);
}

#[test]
fn verdict_before_end_is_incomplete() {
    let tel = Telemetry::new();
    let run = RunReport::start(&tel);

    assert_eq!(run.verdict(), Err(GateError::Incomplete));
    assert!(run.delta().is_none());
}

#[test]
fn verdict_detects_reset_during_run() {
    let tel = Telemetry::new();
    let mut run = RunReport::start(&tel);
    tel.record(K::CpuCopy);
    tel.reset(); // would launder the counter back to zero
    run.end(&tel);

    // The raw delta really is zero; only the epoch check catches the reset.
    assert_eq!(run.delta().expect("delta").total(), 0);
    assert_eq!(
        run.verdict(),
        Err(GateError::ResetDuringRun {
            start_epoch: 0,
            end_epoch: 1
        })
    );

    let gate = HardwareOnlyGate::new(&[K::CpuCopy]);
    assert!(matches!(
        run.verdict_with(&gate),
        Err(GateError::ResetDuringRun { .. })
    ));
}

#[test]
fn delta_is_saturating_and_never_underflows() {
    let mut start = Snapshot::empty();
    start.record_n(K::CpuCopy, 5);
    let end = Snapshot::empty();

    let delta = end.delta_since(&start);
    assert_eq!(delta.count(K::CpuCopy), 0);
    assert_eq!(delta.total(), 0);
    assert!(!delta.was_observed(K::CpuCopy));
}

#[test]
fn window_observed_excludes_pre_run_kinds() {
    let tel = Telemetry::new();
    tel.record(K::CpuMips); // calibration before the baseline
    let mut run = RunReport::start(&tel);
    tel.record(K::CpuCopy);
    run.end(&tel);

    let delta = run.delta().expect("delta");
    assert!(!delta.was_observed(K::CpuMips));
    assert!(delta.was_observed(K::CpuCopy));

    // The window-scoped view is a diagnostic: a kind exercised before the
    // baseline does not count as instrumentation *for this window*.
    let gate = HardwareOnlyGate::new(&[K::CpuMips]);
    assert_eq!(
        gate.require_instrumented(&delta),
        Err(GateError::Uninstrumented {
            missing: vec![K::CpuMips]
        })
    );
}

#[test]
fn verdict_with_uses_calibration_evidence() {
    let tel = Telemetry::new();
    tel.record(K::CpuMips); // calibration phase
    tel.reset(); // zero counters, keep the evidence
    let mut run = RunReport::start(&tel);
    run.end(&tel);

    assert_eq!(
        run.verdict_with(&HardwareOnlyGate::new(&[K::CpuMips])),
        Ok(())
    );
    assert_eq!(
        run.verdict_with(&HardwareOnlyGate::new(&[K::CpuCopy])),
        Err(GateError::Uninstrumented {
            missing: vec![K::CpuCopy]
        })
    );
}

#[test]
fn end_can_be_refreshed() {
    let tel = Telemetry::new();
    let mut run = RunReport::start(&tel);
    run.end(&tel);
    assert_eq!(run.verdict(), Ok(()));

    tel.record(K::CpuCopy);
    run.end(&tel);
    assert!(matches!(run.verdict(), Err(GateError::Fallbacks(_))));
}

#[test]
fn verdict_with_reports_fallbacks_before_instrumentation() {
    let tel = Telemetry::new();
    let mut run = RunReport::start(&tel);
    tel.record(K::CpuCopy);
    run.end(&tel);

    // CpuMips was never observed, but the real fallback must be reported.
    match run.verdict_with(&HardwareOnlyGate::new(&[K::CpuMips])) {
        Err(GateError::Fallbacks(hits)) => assert_eq!(hits.total(), 1),
        other => panic!("expected Fallbacks, got {other:?}"),
    }
}

#[test]
fn incomplete_wins_over_instrumentation() {
    let tel = Telemetry::new();
    let run = RunReport::start(&tel);
    let gate = HardwareOnlyGate::new(&[K::CpuMips]);

    assert_eq!(run.verdict_with(&gate), Err(GateError::Incomplete));
}
