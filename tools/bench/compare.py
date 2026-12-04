#!/usr/bin/env python3
"""
compare.py - GOAL section 4 baseline comparison for gpu_microbench JSON.

Compares a candidate nvbench.microbench.v1 document against a measured
baseline (Windows 617.42 reference and/or the best measured macOS build)
and exits non-zero if any configurable GOAL threshold regresses.

Only the Python standard library is used.  No Metal is touched here; this
tool just reads evidence JSON.  Missing numbers are failures, never zeros.
"""

from __future__ import annotations

import argparse
import copy
import contextlib
import io
import json
import math
import os
import sys
import tempfile
from typing import Any, Dict, List, Optional, Tuple

SCHEMA = "nvbench.microbench.v1"
CONFIG_SCHEMA = "nvbench.config.v1"
REPORT_SCHEMA = "nvbench.compare.v1"

DEFAULT_THRESHOLDS: Dict[str, Any] = {
    # GOAL section 4: compute/bandwidth >= 90% of the Windows reference.
    "compute_ratio_min": 0.90,
    "bandwidth_ratio_min": 0.90,
    # GOAL section 4: draw throughput >= Windows reference.
    "draw_ratio_min": 1.00,
    # GOAL section 4: zero dropped frames; p99 flip <= 18.1 ms at 60 Hz.
    "max_dropped_frames": 0,
    "present_p99_ms_max_by_refresh_hz": {"60": 18.1, "144": 6.9, "240": 4.2},
    "frame_budget_ms_by_refresh_hz": {"60": 16.7, "144": 6.9, "240": 4.2},
    # GOAL section 4: CPU cost per submission <= 25% of frame budget.
    "cpu_submit_fraction_max": 0.25,
    "max_command_buffer_errors": 0,
    "required_tests": [
        "buffer_fill",
        "buffer_copy",
        "gemm_fp32",
        "gemm_fp16",
        "draw_plain",
        "draw_pipelined",
        "present",
    ],
    "require_present": True,
    # GOAL section 4 asks for 10 minutes of presentation evidence.
    "required_present_window_s": 600.0,
    "min_present_fps": 0.0,
}

DEFAULT_PRESENTATION = {"refresh_hz": 60.0}


class CompareError(Exception):
    """Invalid input or an unmeasured baseline.  Maps to exit code 2."""


def load_json(path: str) -> Any:
    try:
        with open(path, "r", encoding="utf-8") as fh:
            return json.load(fh)
    except OSError as exc:
        raise CompareError(f"cannot read {path}: {exc}") from exc
    except json.JSONDecodeError as exc:
        raise CompareError(f"invalid JSON in {path}: {exc}") from exc


def deep_merge(base: Dict[str, Any], override: Dict[str, Any]) -> Dict[str, Any]:
    out = copy.deepcopy(base)
    for key, value in override.items():
        if isinstance(value, dict) and isinstance(out.get(key), dict):
            out[key] = deep_merge(out[key], value)
        else:
            out[key] = copy.deepcopy(value)
    return out


def thresholds_from_config(cfg: Dict[str, Any]) -> Dict[str, Any]:
    thresholds = copy.deepcopy(DEFAULT_THRESHOLDS)
    section = cfg.get("thresholds")
    if section is not None:
        if not isinstance(section, dict):
            raise CompareError("config thresholds must be an object")
        thresholds = deep_merge(thresholds, section)
    return thresholds


def presentation_from_config(cfg: Dict[str, Any]) -> Dict[str, Any]:
    pres = copy.deepcopy(DEFAULT_PRESENTATION)
    section = cfg.get("presentation")
    if section is not None:
        if not isinstance(section, dict):
            raise CompareError("config presentation must be an object")
        pres = deep_merge(pres, section)
    return pres


def _schema(doc: Any, what: str) -> str:
    if not isinstance(doc, dict):
        raise CompareError(f"{what} must be a JSON object")
    schema = doc.get("schema")
    if schema != SCHEMA:
        raise CompareError(
            f"{what} schema is {schema!r}, expected {SCHEMA!r}"
        )
    return schema


def _lookup(mapping: Any, hz: float, default: float) -> float:
    if not isinstance(mapping, dict):
        return default
    for key, value in mapping.items():
        try:
            key_hz = float(key)
            value_f = float(value)
        except (TypeError, ValueError):
            continue
        if abs(key_hz - hz) < 0.51:
            return value_f
    return default


def _num(doc: Dict[str, Any], path: str) -> float:
    cur: Any = doc
    for key in path.split("."):
        if not isinstance(cur, dict) or key not in cur:
            raise CompareError(f"missing {path}")
        cur = cur[key]
    if isinstance(cur, bool) or not isinstance(cur, (int, float)):
        raise CompareError(f"{path} is not a number: {cur!r}")
    value = float(cur)
    if not math.isfinite(value):
        raise CompareError(f"{path} is not finite: {cur!r}")
    return value


def _lookup_test(doc: Dict[str, Any], test: str) -> Optional[Dict[str, Any]]:
    tests = doc.get("tests")
    if not isinstance(tests, dict):
        return None
    value = tests.get(test)
    return value if isinstance(value, dict) else None


def _check(
    name: str,
    ok: bool,
    kind: str,
    detail: str,
    candidate: Optional[float] = None,
    baseline: Optional[float] = None,
    threshold: Optional[float] = None,
) -> Dict[str, Any]:
    return {
        "name": name,
        "kind": kind,
        "pass": bool(ok),
        "detail": detail,
        "candidate": candidate,
        "baseline": baseline,
        "threshold": threshold,
    }


def _metric(doc: Dict[str, Any], test: str, kind: str) -> float:
    """Read a metric with explicit unit normalization.

    Baseline documents may be converted from CUDA/D3D12 measurements and use
    flops_per_s/gb_per_s instead of gflops/bytes_per_s.  Comparing those raw
    numbers without conversion would silently produce a 1e9 error.
    """
    if kind == "bytes":
        paths = [f"tests.{test}.bytes_per_s"]
        multipliers = [1.0]
        for field, factor in (("gb_per_s", 1e9), ("gib_per_s", 1073741824.0)):
            paths.append(f"tests.{test}.{field}")
            multipliers.append(factor)
        last: Optional[CompareError] = None
        for path, factor in zip(paths, multipliers):
            try:
                return _num(doc, path) * factor
            except CompareError as exc:
                last = exc
        raise CompareError(str(last))
    if kind == "gflops":
        try:
            return _num(doc, f"tests.{test}.gflops")
        except CompareError as first:
            try:
                return _num(doc, f"tests.{test}.flops_per_s") / 1e9
            except CompareError:
                raise first
    if kind == "draws":
        return _num(doc, f"tests.{test}.draws_per_s")
    raise CompareError(f"unknown metric kind {kind!r}")


def _ratio_values_check(
    checks: List[Dict[str, Any]],
    name: str,
    cand: float,
    base: float,
    min_ratio: float,
    unit: str,
) -> None:
    if base <= 0.0:
        checks.append(
            _check(
                name,
                False,
                "ratio",
                f"baseline value is {base:g}{unit}; a measured positive baseline is required",
                candidate=cand,
                baseline=base,
                threshold=min_ratio,
            )
        )
        return
    ratio = cand / base
    ok = ratio + 1e-12 >= min_ratio
    checks.append(
        _check(
            name,
            ok,
            "ratio",
            f"candidate={cand:.6g}{unit} baseline={base:.6g}{unit} "
            f"ratio={ratio:.4f} min={min_ratio:.2f}",
            candidate=cand,
            baseline=base,
            threshold=min_ratio,
        )
    )


def _ratio_check(
    checks: List[Dict[str, Any]],
    name: str,
    baseline: Dict[str, Any],
    candidate: Dict[str, Any],
    test: str,
    kind: str,
    min_ratio: float,
    unit: str,
) -> None:
    try:
        cand = _metric(candidate, test, kind)
        base = _metric(baseline, test, kind)
    except CompareError as exc:
        checks.append(_check(name, False, "ratio", str(exc), threshold=min_ratio))
        return
    _ratio_values_check(checks, name, cand, base, min_ratio, unit)


def _absolute_max_check(
    checks: List[Dict[str, Any]],
    name: str,
    doc: Dict[str, Any],
    path: str,
    limit: float,
    unit: str = "",
) -> None:
    try:
        value = _num(doc, path)
    except CompareError as exc:
        checks.append(
            _check(name, False, "absolute_max", str(exc), threshold=limit)
        )
        return
    ok = value <= limit + 1e-12
    suffix = f" {unit}" if unit else ""
    checks.append(
        _check(
            name,
            ok,
            "absolute_max",
            f"value={value:.6g}{suffix} max={limit:.6g}{suffix}",
            candidate=value,
            threshold=limit,
        )
    )


def _absolute_min_check(
    checks: List[Dict[str, Any]],
    name: str,
    doc: Dict[str, Any],
    path: str,
    minimum: float,
    unit: str = "",
) -> None:
    try:
        value = _num(doc, path)
    except CompareError as exc:
        checks.append(
            _check(name, False, "absolute_min", str(exc), threshold=minimum)
        )
        return
    ok = value + 1e-12 >= minimum
    suffix = f" {unit}" if unit else ""
    checks.append(
        _check(
            name,
            ok,
            "absolute_min",
            f"value={value:.6g}{suffix} min={minimum:.6g}{suffix}",
            candidate=value,
            threshold=minimum,
        )
    )


def evaluate(
    baseline: Dict[str, Any],
    candidate: Dict[str, Any],
    thresholds: Dict[str, Any],
    presentation: Dict[str, Any],
    baseline_label: str,
    candidate_label: str,
) -> Dict[str, Any]:
    _schema(baseline, "baseline")
    _schema(candidate, "candidate")

    checks: List[Dict[str, Any]] = []
    warnings: List[str] = []

    # --- candidate self-reported health -----------------------------------
    if candidate.get("ok") is not True:
        checks.append(
            _check(
                "candidate.ok",
                False,
                "health",
                "candidate JSON has ok != true; see its errors[]",
            )
        )
    else:
        checks.append(_check("candidate.ok", True, "health", "ok=true"))

    errs = candidate.get("errors")
    if not isinstance(errs, list):
        checks.append(
            _check("candidate.errors", False, "health", "candidate.errors is not an array")
        )
        errs = []
    cb_errors = [
        e
        for e in errs
        if isinstance(e, dict) and e.get("code") == "command_buffer_error"
    ]
    max_cb = int(thresholds.get("max_command_buffer_errors", 0))
    checks.append(
        _check(
            "candidate.command_buffer_errors",
            len(cb_errors) <= max_cb,
            "health",
            f"count={len(cb_errors)} max={max_cb}",
            candidate=float(len(cb_errors)),
            threshold=float(max_cb),
        )
    )
    checks.append(
        _check(
            "candidate.errors",
            len(errs) == 0,
            "health",
            f"count={len(errs)} max=0",
            candidate=float(len(errs)),
            threshold=0.0,
        )
    )

    # A baseline is evidence too.  Missing ok is tolerated for converted
    # reference documents, but an explicit ok=false is not.
    if baseline.get("ok") is False:
        checks.append(
            _check(
                "baseline.ok",
                False,
                "health",
                "baseline JSON has ok=false; it is not valid evidence",
            )
        )

    base_platform = baseline.get("platform") if isinstance(baseline.get("platform"), dict) else {}
    cand_platform = candidate.get("platform") if isinstance(candidate.get("platform"), dict) else {}
    if base_platform.get("os") and cand_platform.get("os") and base_platform.get("os") != cand_platform.get("os"):
        warnings.append(
            "baseline and candidate are from different operating systems "
            f"({base_platform.get('os')} vs {cand_platform.get('os')}); "
            "only same-workload metrics may be compared"
        )

    tests = candidate.get("tests")
    if not isinstance(tests, dict):
        raise CompareError("candidate has no tests object")

    required = thresholds.get("required_tests")
    if not isinstance(required, list) or not required:
        required = list(DEFAULT_THRESHOLDS["required_tests"])
    require_present = bool(thresholds.get("require_present", True))

    for test in required:
        if not isinstance(test, str):
            continue
        entry = tests.get(test)
        if not isinstance(entry, dict):
            checks.append(
                _check(f"test.{test}.status", False, "test_status", "missing test object")
            )
            continue
        status = entry.get("status")
        allowed = status == "ok"
        if test == "present" and not require_present and status == "skipped":
            allowed = True
        checks.append(
            _check(
                f"test.{test}.status",
                allowed,
                "test_status",
                f"status={status!r}" + ("" if allowed else " (expected 'ok')"),
            )
        )

    # --- measured ratios --------------------------------------------------
    ratio_min = float(thresholds.get("compute_ratio_min", 0.90))
    bandwidth_min = float(thresholds.get("bandwidth_ratio_min", 0.90))
    draw_min = float(thresholds.get("draw_ratio_min", 1.00))

    _ratio_check(
        checks, "bandwidth.fill", baseline, candidate,
        "buffer_fill", "bytes", bandwidth_min, " B/s",
    )
    _ratio_check(
        checks, "bandwidth.copy", baseline, candidate,
        "buffer_copy", "bytes", bandwidth_min, " B/s",
    )
    _ratio_check(
        checks, "compute.fp32", baseline, candidate,
        "gemm_fp32", "gflops", ratio_min, " GFLOP/s",
    )
    _ratio_check(
        checks, "compute.fp16", baseline, candidate,
        "gemm_fp16", "gflops", ratio_min, " GFLOP/s",
    )
    _ratio_check(
        checks, "draw.plain", baseline, candidate,
        "draw_plain", "draws", draw_min, " draws/s",
    )
    _ratio_check(
        checks, "draw.pipelined", baseline, candidate,
        "draw_pipelined", "draws", draw_min, " draws/s",
    )

    # --- presentation -----------------------------------------------------
    present = _lookup_test(candidate, "present")
    config_refresh = float(presentation.get("refresh_hz", 60.0) or 60.0)

    if not require_present:
        if present is None or present.get("status") == "skipped":
            checks.append(
                _check(
                    "present.required",
                    True,
                    "presentation",
                    "present not required; skipped by configuration",
                )
            )
        elif present.get("status") != "ok":
            checks.append(
                _check(
                    "present.status",
                    False,
                    "presentation",
                    f"present was measured but status={present.get('status')!r}",
                )
            )
    elif present is None:
        checks.append(
            _check("present.present", False, "presentation", "missing present test")
        )
    else:
        status = present.get("status")
        if status != "ok":
            checks.append(
                _check(
                    "present.status",
                    False,
                    "presentation",
                    f"status={status!r}; present evidence is required by GOAL section 4",
                )
            )

        try:
            refresh = _num(present, "refresh_hz")
        except CompareError:
            refresh = config_refresh
            warnings.append(
                f"present.refresh_hz missing; using config presentation.refresh_hz={refresh:g}"
            )
        p99_limit = _lookup(
            thresholds.get("present_p99_ms_max_by_refresh_hz"),
            refresh,
            18.1,
        )
        budget_ms = _lookup(
            thresholds.get("frame_budget_ms_by_refresh_hz"),
            refresh,
            (1000.0 / refresh) if refresh > 0 else 16.7,
        )

        _absolute_max_check(
            checks, "present.p99_ms", present, "interval_ms.p99_ms", p99_limit, "ms"
        )

        max_dropped = float(thresholds.get("max_dropped_frames", 0))
        _absolute_max_check(
            checks, "present.dropped_frames", present, "dropped_frames", max_dropped
        )

        _absolute_max_check(
            checks, "present.not_presented", present, "not_presented", 0.0
        )

        requested = None
        presented = None
        try:
            requested = _num(present, "requested_frames")
        except CompareError:
            pass
        try:
            presented = _num(present, "presented_frames")
        except CompareError:
            pass
        if requested is None or presented is None:
            checks.append(
                _check(
                    "present.presented_frames",
                    False,
                    "presentation",
                    "requested_frames/presented_frames missing",
                )
            )
        else:
            checks.append(
                _check(
                    "present.presented_frames",
                    presented + 1e-9 >= requested,
                    "presentation",
                    f"presented={presented:g} requested={requested:g}",
                    candidate=presented,
                    threshold=requested,
                )
            )

        window_required = float(thresholds.get("required_present_window_s", 0.0) or 0.0)
        if window_required > 0.0:
            try:
                window_s = _num(present, "window_s")
            except CompareError as exc:
                checks.append(
                    _check("present.window_s", False, "absolute_min", str(exc),
                           threshold=window_required)
                )
            else:
                # A 600 s soak can close its present window a few milliseconds
                # before the wall-clock deadline; allow one second of boundary
                # slack without weakening the 10-minute requirement.
                ok = window_s + 1.0 >= window_required
                checks.append(
                    _check(
                        "present.window_s",
                        ok,
                        "absolute_min",
                        f"value={window_s:.6g} s min={window_required:.6g} s "
                        f"(1 s boundary tolerance)",
                        candidate=window_s,
                        threshold=window_required,
                    )
                )

        cpu_fraction = float(thresholds.get("cpu_submit_fraction_max", 0.25))
        cpu_limit = budget_ms * cpu_fraction
        _absolute_max_check(
            checks, "present.cpu_p99_ms", present, "cpu_ms.p99_ms", cpu_limit, "ms"
        )

        min_fps = float(thresholds.get("min_present_fps", 0.0) or 0.0)
        if min_fps > 0.0:
            _absolute_min_check(checks, "present.fps", present, "fps", min_fps, "fps")

    failures = [c for c in checks if not c["pass"]]
    return {
        "schema": REPORT_SCHEMA,
        "pass": len(failures) == 0,
        "checks": checks,
        "failure_names": [c["name"] for c in failures],
        "warnings": warnings,
        "baseline": {
            "label": baseline_label,
            "platform": baseline.get("platform"),
            "device": baseline.get("device"),
        },
        "candidate": {
            "label": candidate_label,
            "platform": candidate.get("platform"),
            "device": candidate.get("device"),
        },
        "thresholds": thresholds,
    }


def resolve_baseline(
    args: argparse.Namespace, cfg: Dict[str, Any], config_path: Optional[str]
) -> Tuple[Dict[str, Any], str]:
    if getattr(args, "baseline", None):
        path = os.path.abspath(args.baseline)
        doc = load_json(path)
        label = path
    else:
        section = cfg.get("baseline")
        if not isinstance(section, dict):
            raise CompareError(
                "no baseline supplied: pass --baseline PATH or set config baseline.file"
            )
        note = section.get("note") or section.get("_note") or ""
        if "REPLACE WITH MEASURED BASELINE" in str(note).upper():
            raise CompareError(
                "config baseline is still a placeholder: "
                "REPLACE WITH MEASURED BASELINE (measure baseline.json or pass --baseline)"
            )
        inline = section.get("inline")
        if inline is not None:
            doc = inline
            label = "config baseline.inline"
            if isinstance(doc, str):
                raise CompareError(
                    "baseline.inline is a string placeholder; "
                    "REPLACE WITH MEASURED BASELINE"
                )
        elif section.get("file"):
            path = str(section["file"])
            if not os.path.isabs(path):
                base_dir = os.path.dirname(os.path.abspath(config_path)) if config_path else os.getcwd()
                path = os.path.join(base_dir, path)
            doc = load_json(path)
            label = path
        elif isinstance(section.get("tests"), dict):
            doc = section
            label = "config baseline object"
        else:
            raise CompareError(
                "baseline is a placeholder: REPLACE WITH MEASURED BASELINE "
                "(set config baseline.file or pass --baseline)"
            )

    _schema(doc, "baseline")
    note = doc.get("note") or doc.get("_note") or ""
    if "REPLACE WITH MEASURED BASELINE" in str(note).upper():
        raise CompareError(
            f"baseline {label} is still a placeholder: REPLACE WITH MEASURED BASELINE"
        )
    tests = doc.get("tests")
    if not isinstance(tests, dict) or not tests:
        raise CompareError(f"baseline {label} has no measured tests")
    return doc, label


def run_compare(args: argparse.Namespace) -> Dict[str, Any]:
    cfg: Dict[str, Any] = {}
    if getattr(args, "config", None):
        cfg = load_json(args.config)
        if not isinstance(cfg, dict):
            raise CompareError("config must be a JSON object")
        if cfg.get("schema") is not None and cfg.get("schema") != CONFIG_SCHEMA:
            raise CompareError(
                f"config schema is {cfg.get('schema')!r}, expected {CONFIG_SCHEMA!r}"
            )

    if not getattr(args, "candidate", None):
        raise CompareError("--candidate PATH is required")

    baseline, baseline_label = resolve_baseline(args, cfg, getattr(args, "config", None))
    candidate = load_json(args.candidate)
    _schema(candidate, "candidate")

    thresholds = thresholds_from_config(cfg)
    presentation = presentation_from_config(cfg)
    return evaluate(
        baseline,
        candidate,
        thresholds,
        presentation,
        baseline_label,
        os.path.abspath(args.candidate),
    )


def print_report(report: Dict[str, Any]) -> None:
    base = report["baseline"]
    cand = report["candidate"]
    print(f"baseline : {base['label']}")
    if base.get("platform"):
        print(f"           platform={base['platform'].get('os', '?')} "
              f"driver={base['platform'].get('driver', '?')}")
    print(f"candidate: {cand['label']}")
    if cand.get("platform"):
        print(f"           platform={cand['platform'].get('os', '?')} "
              f"device={cand['platform'].get('model', '?')}")
    for warning in report.get("warnings", []):
        print(f"warning  : {warning}")
    for check in report["checks"]:
        mark = "PASS" if check["pass"] else "FAIL"
        print(f"[{mark}] {check['name']}: {check['detail']}")
    failures = len(report["failure_names"])
    total = len(report["checks"])
    print(f"RESULT: {'PASS' if report['pass'] else 'FAIL'} "
          f"({failures} failed / {total} checks)")


def _fixture_base() -> Dict[str, Any]:
    return {
        "schema": SCHEMA,
        "ok": True,
        "platform": {"os": "windows", "driver": "617.42"},
        "device": {"name": "NVIDIA GeForce RTX 4080", "registry_id": 1234},
        "tests": {
            "buffer_fill": {"status": "ok", "bytes_per_s": 600e9},
            "buffer_copy": {"status": "ok", "bytes_per_s": 500e9},
            "gemm_fp32": {"status": "ok", "gflops": 40.0},
            "gemm_fp16": {"status": "ok", "gflops": 80.0},
            "draw_plain": {"status": "ok", "draws_per_s": 2.0e6},
            "draw_pipelined": {"status": "ok", "draws_per_s": 4.0e6},
            "present": {
                "status": "ok",
                "requested_frames": 36000,
                "presented_frames": 36000,
                "not_presented": 0,
                "dropped_frames": 0,
                "refresh_hz": 60,
                "window_s": 600.0,
                "interval_ms": {"p99_ms": 16.5},
                "cpu_ms": {"p99_ms": 2.0},
                "fps": 60.0,
            },
        },
        "errors": [],
    }


def _fixture_candidate() -> Dict[str, Any]:
    cand = copy.deepcopy(_fixture_base())
    cand["platform"] = {"os": "macos", "driver": "NVMTLDriver test"}
    cand["device"] = {"name": "NVIDIA GeForce RTX 4080", "registry_id": 4321}
    cand["tests"]["buffer_fill"]["bytes_per_s"] = 0.95 * 600e9
    cand["tests"]["buffer_copy"]["bytes_per_s"] = 0.95 * 500e9
    cand["tests"]["gemm_fp32"]["gflops"] = 0.95 * 40.0
    cand["tests"]["gemm_fp16"]["gflops"] = 0.95 * 80.0
    cand["tests"]["draw_plain"]["draws_per_s"] = 1.0 * 2.0e6
    cand["tests"]["draw_pipelined"]["draws_per_s"] = 1.0 * 4.0e6
    cand["tests"]["present"].update(
        {
            "requested_frames": 36000,
            "presented_frames": 36000,
            "not_presented": 0,
            "dropped_frames": 0,
            "interval_ms": {"p99_ms": 17.0},
            "cpu_ms": {"p99_ms": 2.5},
            "fps": 60.0,
        }
    )
    return cand


def _write_json(path: str, doc: Any) -> None:
    with open(path, "w", encoding="utf-8") as fh:
        json.dump(doc, fh, indent=2, sort_keys=True)


def _self_report(
    baseline: Dict[str, Any],
    candidate: Dict[str, Any],
    config_path: str,
    thresholds: Dict[str, Any],
    presentation: Dict[str, Any],
) -> Dict[str, Any]:
    return evaluate(
        baseline,
        candidate,
        thresholds,
        presentation,
        "self-test baseline",
        "self-test candidate",
    )


def self_test() -> int:
    print("[self-test] building synthetic fixtures")
    base = _fixture_base()
    cand = _fixture_candidate()
    thresholds = copy.deepcopy(DEFAULT_THRESHOLDS)
    presentation = copy.deepcopy(DEFAULT_PRESENTATION)
    results: List[Tuple[str, bool]] = []

    def record(name: str, ok: bool, detail: str = "") -> None:
        results.append((name, ok))
        print(f"[self-test] {'PASS' if ok else 'FAIL'} {name}"
              + (f" ({detail})" if detail and not ok else ""))

    # 1. Healthy candidate: every GOAL check passes.
    report = _self_report(base, cand, "", thresholds, presentation)
    record("pass_path", report["pass"], ",".join(report["failure_names"]))

    failing_cases = [
        ("compute_regression",
         lambda d: d["tests"]["gemm_fp32"].__setitem__("gflops", 0.75 * 40.0),
         "compute.fp32"),
        ("fp16_regression",
         lambda d: d["tests"]["gemm_fp16"].__setitem__("gflops", 0.80 * 80.0),
         "compute.fp16"),
        ("bandwidth_regression",
         lambda d: d["tests"]["buffer_copy"].__setitem__("bytes_per_s", 0.80 * 500e9),
         "bandwidth.copy"),
        ("draw_regression",
         lambda d: d["tests"]["draw_plain"].__setitem__("draws_per_s", 0.90 * 2.0e6),
         "draw.plain"),
        ("dropped_frame",
         lambda d: d["tests"]["present"].__setitem__("dropped_frames", 1),
         "present.dropped_frames"),
        ("p99_latency",
         lambda d: d["tests"]["present"]["interval_ms"].__setitem__("p99_ms", 20.0),
         "present.p99_ms"),
        ("cpu_cost",
         lambda d: d["tests"]["present"]["cpu_ms"].__setitem__("p99_ms", 5.0),
         "present.cpu_p99_ms"),
        ("short_present_window",
         lambda d: d["tests"]["present"].__setitem__("window_s", 60.0),
         "present.window_s"),
        ("missing_test",
         lambda d: d["tests"].pop("gemm_fp16"),
         "test.gemm_fp16.status"),
        ("candidate_error",
         lambda d: (d.__setitem__("ok", False),
                    d.setdefault("errors", []).append(
                        {"test": "present", "code": "command_buffer_error", "message": "boom"})),
         "candidate.ok"),
    ]

    for name, mutate, expected_failure in failing_cases:
        doc = copy.deepcopy(cand)
        mutate(doc)
        rep = _self_report(base, doc, "", thresholds, presentation)
        ok = (not rep["pass"]) and expected_failure in rep["failure_names"]
        record(name, ok, f"failures={rep['failure_names']}")

    # Present required but skipped must fail.
    skipped = copy.deepcopy(cand)
    skipped["tests"]["present"] = {"status": "skipped", "reason": "--skip-present"}
    rep = _self_report(base, skipped, "", thresholds, presentation)
    record("present_skipped_required",
           (not rep["pass"]) and "present.status" in rep["failure_names"],
           f"failures={rep['failure_names']}")

    # A zero/placeholder baseline must never pass.
    zero = copy.deepcopy(base)
    zero["tests"]["buffer_fill"]["bytes_per_s"] = 0
    rep = _self_report(zero, cand, "", thresholds, presentation)
    record("zero_baseline",
           (not rep["pass"]) and "bandwidth.fill" in rep["failure_names"],
           f"failures={rep['failure_names']}")

    # Unit conversion: flops_per_s vs gflops and gb_per_s vs bytes_per_s must
    # compare in the same unit, not produce a 1e9 pass.
    converted_base = copy.deepcopy(base)
    converted_base["tests"]["gemm_fp32"].pop("gflops")
    converted_base["tests"]["gemm_fp32"]["flops_per_s"] = 40.0e9
    converted_base["tests"]["buffer_copy"].pop("bytes_per_s")
    converted_base["tests"]["buffer_copy"]["gb_per_s"] = 500.0
    converted_cand = copy.deepcopy(cand)
    converted_cand["tests"]["gemm_fp32"].pop("gflops")
    converted_cand["tests"]["gemm_fp32"]["flops_per_s"] = 0.95 * 40.0e9
    converted_cand["tests"]["buffer_copy"].pop("bytes_per_s")
    converted_cand["tests"]["buffer_copy"]["gb_per_s"] = 0.95 * 500.0
    rep = _self_report(converted_base, converted_cand, "", thresholds, presentation)
    record("unit_conversion", rep["pass"], f"failures={rep['failure_names']}")

    # CLI exit codes and placeholder-baseline handling.
    with tempfile.TemporaryDirectory(prefix="nvbench-selftest-") as tmp:
        cfg_path = os.path.join(tmp, "config.json")
        base_path = os.path.join(tmp, "baseline.json")
        cand_path = os.path.join(tmp, "candidate.json")
        bad_path = os.path.join(tmp, "candidate-bad.json")
        placeholder_path = os.path.join(tmp, "config-placeholder.json")

        config = {
            "schema": CONFIG_SCHEMA,
            "thresholds": thresholds,
            "baseline": {"file": base_path},
        }
        _write_json(cfg_path, config)
        _write_json(base_path, base)
        _write_json(cand_path, cand)

        bad = copy.deepcopy(cand)
        bad["tests"]["gemm_fp32"]["gflops"] = 1.0
        _write_json(bad_path, bad)

        rc_pass = main(["--quiet", "--config", cfg_path, "--candidate", cand_path])
        rc_fail = main(["--quiet", "--config", cfg_path, "--candidate", bad_path])
        record("cli_exit_pass", rc_pass == 0, f"rc={rc_pass}")
        record("cli_exit_fail", rc_fail == 1, f"rc={rc_fail}")

        _write_json(
            placeholder_path,
            {
                "schema": CONFIG_SCHEMA,
                "baseline": {
                    "note": "REPLACE WITH MEASURED BASELINE before comparing",
                    "file": "does-not-exist.json",
                    "inline": None,
                },
                "thresholds": thresholds,
            },
        )
        with contextlib.redirect_stderr(io.StringIO()):
            rc_placeholder = main(
                ["--quiet", "--config", placeholder_path, "--candidate", cand_path]
            )
        record("placeholder_exit_2", rc_placeholder == 2, f"rc={rc_placeholder}")
    failures = [name for name, ok in results if not ok]
    print(f"[self-test] {len(results) - len(failures)}/{len(results)} cases passed")
    if failures:
        print(f"[self-test] failed cases: {', '.join(failures)}")
        return 1
    print("[self-test] PASS: compare.py pass/fail/error paths behave as specified")
    return 0


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(
        description="Compare nvbench microbench JSON against a measured baseline "
                    "using GOAL section 4 thresholds."
    )
    parser.add_argument("--baseline", help="measured baseline nvbench.microbench.v1 JSON")
    parser.add_argument("--candidate", help="candidate nvbench.microbench.v1 JSON")
    parser.add_argument("--config", help="nvbench.config.v1 thresholds/baseline file")
    parser.add_argument("--out", help="write the comparison report JSON here")
    parser.add_argument("--self-test", action="store_true",
                        help="run synthetic fixtures proving pass/fail paths")
    parser.add_argument("--quiet", action="store_true", help="suppress the text report")
    args = parser.parse_args(argv)

    if args.self_test:
        return self_test()

    if not args.candidate:
        parser.error("--candidate PATH is required unless --self-test is used")

    try:
        report = run_compare(args)
    except CompareError as exc:
        print(f"compare: error: {exc}", file=sys.stderr)
        return 2

    if not args.quiet:
        print_report(report)

    if args.out:
        try:
            out_dir = os.path.dirname(os.path.abspath(args.out))
            if out_dir:
                os.makedirs(out_dir, exist_ok=True)
            _write_json(args.out, report)
        except OSError as exc:
            print(f"compare: cannot write {args.out}: {exc}", file=sys.stderr)
            return 2

    return 0 if report["pass"] else 1


if __name__ == "__main__":
    sys.exit(main())
