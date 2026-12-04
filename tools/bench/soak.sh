#!/bin/bash
# soak.sh - mixed Metal load soak for the GOAL section 4 GPU gate.
#
# Runs gpu_microbench --soak-seconds N (buffer fill + buffer copy + FP32/FP16
# GEMM + draw + display present in one round-robin load), samples process RSS
# and, when the platform exposes one, a VRAM usage counter.  Emits a
# nvbench.soak.v1 JSON verdict whose thresholds come from config.json.
#
# This script does not invent missing data: a missing microbench JSON, missing
# present evidence, or a missing required VRAM counter is reported as a failure
# (or as an explicit skipped check when the config says it is optional).
#
# Usage:
#   cp config.example.json config.json   # edit thresholds; replace baseline
#   ./soak.sh --config config.json --duration 600
#   ./soak.sh --config config.json --duration 120 --skip-present
#
# Exit: 0 verdict pass, 1 verdict fail, 2 setup/usage error.

set -u
set -o pipefail

ROOT=$(cd "$(dirname "$0")" && pwd)
CONFIG="$ROOT/config.json"
OUTDIR=""
BIN="${BENCH_BIN:-$ROOT/build/gpu_microbench}"
SRC="$ROOT/gpu_microbench.m"
DURATION_OVERRIDE=""
INTERVAL_OVERRIDE=""
HARD_TIMEOUT_OVERRIDE=""
SKIP_PRESENT=0
NO_BUILD=0

usage() {
    cat >&2 <<EOF
Usage: $(basename "$0") [options]

  --config PATH        config JSON (default: $ROOT/config.json)
  --duration SECONDS   override soak.duration_s
  --interval SECONDS   override soak.sample_interval_s
  --hard-timeout SEC   override soak.hard_timeout_s (0 disables)
  --out DIR            artifact directory (default: $ROOT/out/<timestamp>)
  --bin PATH           gpu_microbench binary (default: $ROOT/build/gpu_microbench)
  --skip-present       run compute/copy/draw only (fails if soak.require_present=true)
  --no-build           do not rebuild even if the source is newer
  -h, --help           show this help
EOF
}

die() {
    echo "soak: error: $*" >&2
    exit 2
}

need_value() {
    [ "$2" -ge 2 ] || die "$1 requires a value"
}

while [ $# -gt 0 ]; do
    case "$1" in
        --config)       need_value "$1" $#; CONFIG="$2"; shift 2 ;;
        --config=*)     CONFIG="${1#*=}"; shift ;;
        --duration)     need_value "$1" $#; DURATION_OVERRIDE="$2"; shift 2 ;;
        --duration=*)   DURATION_OVERRIDE="${1#*=}"; shift ;;
        --interval)     need_value "$1" $#; INTERVAL_OVERRIDE="$2"; shift 2 ;;
        --interval=*)   INTERVAL_OVERRIDE="${1#*=}"; shift ;;
        --hard-timeout) need_value "$1" $#; HARD_TIMEOUT_OVERRIDE="$2"; shift 2 ;;
        --hard-timeout=*) HARD_TIMEOUT_OVERRIDE="${1#*=}"; shift ;;
        --out)          need_value "$1" $#; OUTDIR="$2"; shift 2 ;;
        --out=*)        OUTDIR="${1#*=}"; shift ;;
        --bin)          need_value "$1" $#; BIN="$2"; shift 2 ;;
        --bin=*)        BIN="${1#*=}"; shift ;;
        --skip-present) SKIP_PRESENT=1; shift ;;
        --no-build)     NO_BUILD=1; shift ;;
        -h|--help)      usage; exit 0 ;;
        *)              echo "soak: unknown argument: $1" >&2; usage; exit 2 ;;
    esac
done

[ -f "$CONFIG" ] || die "config not found: $CONFIG
Copy config.example.json to config.json and replace the baseline placeholders."

# --- python3 ---------------------------------------------------------------
PYTHON=""
for candidate in python3 /usr/bin/python3 python; do
    if command -v "$candidate" >/dev/null 2>&1 &&
       "$candidate" -c 'import sys; sys.exit(0 if sys.version_info >= (3, 7) else 1)' >/dev/null 2>&1; then
        PYTHON="$candidate"
        break
    fi
done
[ -n "$PYTHON" ] || die "python3 >= 3.7 is required (used for JSON config/verdict handling)"

"$PYTHON" - "$CONFIG" <<'PY' >/dev/null 2>&1 || die "invalid config JSON: $CONFIG"
import json, sys
cfg = json.load(open(sys.argv[1], encoding="utf-8"))
if cfg.get("schema") != "nvbench.config.v1":
    raise SystemExit("schema must be nvbench.config.v1")
if not isinstance(cfg.get("soak"), dict):
    raise SystemExit("missing soak object")
PY

cfg_get() {
    # cfg_get dotted.path default
    "$PYTHON" - "$CONFIG" "$1" "${2-}" <<'PY'
import json, sys
try:
    cfg = json.load(open(sys.argv[1], encoding="utf-8"))
    value = cfg
    for key in sys.argv[2].split("."):
        value = value[key]
    if isinstance(value, bool):
        print("true" if value else "false")
    elif value is None:
        print(sys.argv[3])
    else:
        print(value)
except Exception:
    print(sys.argv[3])
PY
}

DURATION=$(cfg_get soak.duration_s 120)
INTERVAL=$(cfg_get soak.sample_interval_s 5)
SETTLE=$(cfg_get soak.settle_s 30)
MAX_RSS_MB=$(cfg_get soak.max_rss_growth_mb 64)
MAX_METAL_MB=$(cfg_get soak.max_metal_alloc_growth_mb 256)
MAX_VRAM_MB=$(cfg_get soak.max_vram_growth_mb 256)
REQUIRE_VRAM=$(cfg_get soak.require_vram_sample false)
MAX_CB_ERRORS=$(cfg_get soak.max_command_buffer_errors 0)
MAX_DROPPED=$(cfg_get soak.max_dropped_frames 0)
MAX_P99=$(cfg_get soak.max_p99_present_ms 18.1)
MIN_FPS=$(cfg_get soak.min_present_fps 55)
REQUIRE_PRESENT=$(cfg_get soak.require_present true)
HARD_TIMEOUT=$(cfg_get soak.hard_timeout_s 0)
MIN_ELAPSED_FRACTION=$(cfg_get soak.min_elapsed_fraction 0.95)
REFRESH=$(cfg_get presentation.refresh_hz 60)

[ -n "$DURATION_OVERRIDE" ] && DURATION="$DURATION_OVERRIDE"
[ -n "$INTERVAL_OVERRIDE" ] && INTERVAL="$INTERVAL_OVERRIDE"
[ -n "$HARD_TIMEOUT_OVERRIDE" ] && HARD_TIMEOUT="$HARD_TIMEOUT_OVERRIDE"

case "$DURATION" in ''|*[!0-9]*) die "duration must be an integer number of seconds" ;; esac
case "$INTERVAL" in ''|*[!0-9]*) die "interval must be an integer number of seconds" ;; esac
case "$SETTLE" in ''|*[!0-9]*) die "settle_s must be an integer number of seconds" ;; esac
case "$HARD_TIMEOUT" in ''|*[!0-9]*) die "hard timeout must be an integer number of seconds" ;; esac
[ "$DURATION" -ge 1 ] || die "duration must be >= 1 second"
[ "$INTERVAL" -ge 1 ] || die "interval must be >= 1 second"
[ "$DURATION" -le 604800 ] || die "duration must be <= 604800 seconds (7 days)"

# Do not let settle consume so much of a short smoke run that no samples remain.
MAX_SETTLE=$((DURATION / 4))
if [ "$SETTLE" -gt "$MAX_SETTLE" ]; then
    SETTLE=$MAX_SETTLE
fi

if [ "$HARD_TIMEOUT" -gt 0 ] && [ "$HARD_TIMEOUT" -le "$DURATION" ]; then
    HARD_TIMEOUT=$((DURATION + 120))
fi

TS=$(date +%Y%m%d-%H%M%S)
[ -n "$OUTDIR" ] || OUTDIR="$ROOT/out/$TS"
mkdir -p "$OUTDIR" || die "cannot create output directory $OUTDIR"
JSON="$OUTDIR/microbench.json"
LOG="$OUTDIR/microbench.log"
SAMPLES="$OUTDIR/samples.tsv"
VERDICT="$OUTDIR/soak-verdict.json"

if [ "$SKIP_PRESENT" = 1 ] && [ "$REQUIRE_PRESENT" = "true" ]; then
    "$PYTHON" - "$VERDICT" <<'PY'
import json, sys
verdict = {
    "schema": "nvbench.soak.v1",
    "pass": False,
    "checks": [{
        "name": "present.required",
        "pass": False,
        "detail": "--skip-present conflicts with soak.require_present=true; no load was run",
    }],
    "failures": ["present.required"],
    "note": "no load was run",
}
text = json.dumps(verdict, indent=2, sort_keys=True) + "\n"
open(sys.argv[1], "w", encoding="utf-8").write(text)
sys.stdout.write(text)
PY
    echo "soak: verdict written to $VERDICT" >&2
    exit 1
fi

# --- build -----------------------------------------------------------------
if [ "$NO_BUILD" = 0 ]; then
    REBUILD=0
    if [ ! -x "$BIN" ]; then
        REBUILD=1
    elif [ "$SRC" -nt "$BIN" ]; then
        REBUILD=1
    fi
    if [ "$REBUILD" = 1 ]; then
        [ -f "$SRC" ] || die "source not found: $SRC"
        mkdir -p "$(dirname "$BIN")" || die "cannot create build directory"
        echo "soak: building $BIN" >&2
        if command -v xcrun >/dev/null 2>&1; then
            CC="xcrun --sdk macosx clang"
        else
            CC="clang"
        fi
        # shellcheck disable=SC2086
        $CC -fobjc-arc -O2 -Wall -Wextra -Wno-deprecated-declarations \
            -mmacosx-version-min=12.0 \
            -o "$BIN" "$SRC" \
            -framework Foundation -framework AppKit -framework Metal -framework QuartzCore \
            >>"$LOG" 2>&1 || die "build failed; see $LOG"
    fi
fi
[ -x "$BIN" ] || die "gpu_microbench binary is not executable: $BIN"

# --- VRAM sampler ----------------------------------------------------------
# Reads IOAccelerator registry properties when the installed driver exposes a
# used/allocated VRAM counter.  Returns {} instead of guessing when it does
# not.  Units are whatever ioreg reports; the verdict reports raw bytes and a
# MiB conversion without claiming a different source.
sample_vram() {
    "$PYTHON" - <<'PY' 2>/dev/null
import json, plistlib, subprocess
try:
    out = subprocess.check_output(
        ["/usr/sbin/ioreg", "-a", "-r", "-c", "IOAccelerator", "-d", "1"],
        stderr=subprocess.DEVNULL, timeout=5)
    plist = plistlib.loads(out)
except Exception:
    print("{}")
    raise SystemExit(0)

found = {}
def walk(node):
    if isinstance(node, dict):
        for key, value in node.items():
            if isinstance(value, (int, float)) and not isinstance(value, bool):
                low = str(key).lower()
                if ("vram" in low or "memory" in low) and any(
                        token in low for token in
                        ("used", "usage", "allocated", "free", "resident")):
                    found[str(key)] = value
            else:
                walk(value)
    elif isinstance(node, list):
        for item in node:
            walk(item)

walk(plist)
print(json.dumps(found, sort_keys=True))
PY
}

# --- run -------------------------------------------------------------------
ARGS=(--soak-seconds "$DURATION" --json "$JSON" --refresh-hz "$REFRESH")
if [ "$SKIP_PRESENT" = 1 ]; then
    ARGS+=(--skip-present)
fi

echo "soak: duration=${DURATION}s interval=${INTERVAL}s refresh=${REFRESH}Hz present=$([ "$SKIP_PRESENT" = 1 ] && echo off || echo on)" >&2
echo "soak: artifacts $OUTDIR" >&2

: >"$SAMPLES"
"$BIN" "${ARGS[@]}" >"$LOG" 2>&1 &
PID=$!
START_EPOCH=$(date +%s)

WATCH_PID=""
if [ "$HARD_TIMEOUT" -gt 0 ]; then
    (
        sleep "$HARD_TIMEOUT"
        if kill -0 "$PID" 2>/dev/null; then
            echo "soak: watchdog hard timeout after ${HARD_TIMEOUT}s, terminating $PID" >>"$LOG"
            kill -TERM "$PID" 2>/dev/null
            sleep 5
            kill -KILL "$PID" 2>/dev/null
        fi
    ) &
    WATCH_PID=$!
fi

if [ "$SETTLE" -gt 0 ]; then
    echo "soak: settling ${SETTLE}s before RSS/VRAM sampling (startup allocations excluded)" >&2
    sleep "$SETTLE"
fi

while kill -0 "$PID" 2>/dev/null; do
    STATE=$(ps -o stat= -p "$PID" 2>/dev/null | tr -d '[:space:]')
    [ -n "$STATE" ] || break
    case "$STATE" in
        Z*) break ;;
    esac
    NOW=$(date +%s)
    RSS_KB=$(ps -o rss= -p "$PID" 2>/dev/null | tr -d '[:space:]')
    [ -n "$RSS_KB" ] || RSS_KB=0
    VRAM_JSON=$(sample_vram)
    [ -n "$VRAM_JSON" ] || VRAM_JSON='{}'
    printf '%s\t%s\t%s\n' "$NOW" "$RSS_KB" "$VRAM_JSON" >>"$SAMPLES"
    sleep "$INTERVAL"
done

set +e
wait "$PID"
RC=$?

if [ -n "$WATCH_PID" ]; then
    kill "$WATCH_PID" 2>/dev/null || true
    wait "$WATCH_PID" 2>/dev/null || true
fi

ELAPSED=$(( $(date +%s) - START_EPOCH ))
echo "soak: microbench exited rc=$RC after ${ELAPSED}s" >&2
[ -f "$JSON" ] || echo "soak: warning: microbench JSON is missing: $JSON" >&2

# --- verdict ---------------------------------------------------------------
"$PYTHON" - "$CONFIG" "$JSON" "$SAMPLES" "$RC" "$DURATION" "$LOG" "$VERDICT" "$OUTDIR" <<'PY'
import datetime
import json
import math
import os
import sys

cfg_path, bench_path, samples_path, rc_s, requested_s, log_path, verdict_path, outdir = sys.argv[1:9]
try:
    requested = float(requested_s)
except ValueError:
    requested = 0.0
try:
    rc = int(rc_s)
except ValueError:
    rc = -1

def load(path):
    try:
        with open(path, encoding="utf-8") as fh:
            return json.load(fh)
    except Exception:
        return None

cfg = load(cfg_path) or {}
soak = cfg.get("soak") if isinstance(cfg.get("soak"), dict) else {}
bench = load(bench_path)
bench = bench if isinstance(bench, dict) else {}

checks = []
def add(name, ok, detail, value=None, limit=None, skipped=False):
    checks.append({
        "name": name,
        "pass": bool(ok),
        "detail": detail,
        "value": value,
        "limit": limit,
        "skipped": bool(skipped),
    })

def cfg_int(key, default):
    try:
        return int(soak.get(key, default))
    except (TypeError, ValueError):
        return default

def cfg_float(key, default):
    try:
        value = float(soak.get(key, default))
        return value if math.isfinite(value) else default
    except (TypeError, ValueError):
        return default

max_rss_mb = cfg_float("max_rss_growth_mb", 64)
max_metal_mb = cfg_float("max_metal_alloc_growth_mb", 256)
max_vram_mb = cfg_float("max_vram_growth_mb", 256)
require_vram = bool(soak.get("require_vram_sample", False))
max_cb = cfg_int("max_command_buffer_errors", 0)
max_dropped = cfg_int("max_dropped_frames", 0)
max_p99 = cfg_float("max_p99_present_ms", 18.1)
min_fps = cfg_float("min_present_fps", 0)
require_present = bool(soak.get("require_present", True))
min_elapsed_fraction = cfg_float("min_elapsed_fraction", 0.95)

add("microbench.exit_code", rc == 0, f"exit_code={rc}")
add("microbench.json", bool(bench), f"path={bench_path}")
add("microbench.ok", bench.get("ok") is True,
    f"ok={bench.get('ok')!r}")

errors = bench.get("errors") if isinstance(bench.get("errors"), list) else []
cb_errors = [e for e in errors if isinstance(e, dict) and e.get("code") == "command_buffer_error"]
add("microbench.command_buffer_errors", len(cb_errors) <= max_cb,
    f"command_buffer_errors={len(cb_errors)} max={max_cb}",
    len(cb_errors), max_cb)
add("microbench.errors", len(errors) == 0,
    f"errors={len(errors)} max=0", len(errors), 0)

tests = bench.get("tests") if isinstance(bench.get("tests"), dict) else {}
required = ["buffer_fill", "buffer_copy", "gemm_fp32", "gemm_fp16", "draw_plain", "draw_pipelined"]
for name in required:
    entry = tests.get(name) if isinstance(tests.get(name), dict) else {}
    add(f"test.{name}.status", entry.get("status") == "ok",
        f"status={entry.get('status')!r}")

present = tests.get("present") if isinstance(tests.get("present"), dict) else {}
if require_present:
    add("present.status", present.get("status") == "ok",
        f"status={present.get('status')!r}")
    try:
        dropped = int(present.get("dropped_frames"))
    except (TypeError, ValueError):
        dropped = None
    add("present.dropped_frames", dropped is not None and dropped <= max_dropped,
        f"dropped={dropped} max={max_dropped}", dropped, max_dropped)
    try:
        p99 = float(present.get("interval_ms", {}).get("p99_ms"))
    except (AttributeError, TypeError, ValueError):
        p99 = None
    add("present.p99_ms", p99 is not None and p99 <= max_p99,
        f"p99={p99} ms max={max_p99} ms", p99, max_p99)
    try:
        requested_frames = int(present.get("requested_frames"))
        presented_frames = int(present.get("presented_frames"))
        not_presented = int(present.get("not_presented"))
    except (TypeError, ValueError):
        requested_frames = presented_frames = not_presented = None
    add("present.complete",
        requested_frames is not None and presented_frames is not None
        and presented_frames >= requested_frames and not_presented == 0,
        f"presented={presented_frames} requested={requested_frames} "
        f"not_presented={not_presented}")
    try:
        fps = float(present.get("fps"))
    except (TypeError, ValueError):
        fps = None
    if min_fps > 0:
        add("present.fps", fps is not None and fps >= min_fps,
            f"fps={fps} min={min_fps}", fps, min_fps)
else:
    add("present.required", True,
        "present not required by config; present loop skipped", skipped=True)

# RSS samples: ps rss is KiB on macOS.
rows = []
try:
    with open(samples_path, encoding="utf-8") as fh:
        for line in fh:
            parts = line.rstrip("\n").split("\t")
            if len(parts) < 2:
                continue
            try:
                rss_kb = int(parts[1])
            except ValueError:
                continue
            vram = {}
            if len(parts) > 2 and parts[2]:
                try:
                    parsed = json.loads(parts[2])
                    if isinstance(parsed, dict):
                        vram = parsed
                except json.JSONDecodeError:
                    pass
            rows.append({"rss_kb": rss_kb, "vram": vram})
except OSError:
    rows = []

rss_values = [r["rss_kb"] for r in rows if r["rss_kb"] > 0]
if rss_values:
    rss_start, rss_end, rss_max = rss_values[0], rss_values[-1], max(rss_values)
    growth_mb = (rss_max - rss_start) / 1024.0
    add("rss.growth_mb", growth_mb <= max_rss_mb,
        f"growth={growth_mb:.1f} MiB max={max_rss_mb:.1f} MiB",
        growth_mb, max_rss_mb)
    samples = {
        "count": len(rows),
        "rss_kb_start": rss_start,
        "rss_kb_end": rss_end,
        "rss_kb_max": rss_max,
        "rss_growth_mb": round(growth_mb, 3),
    }
else:
    add("rss.samples", False, "no non-zero RSS samples were collected", 0, 1)
    samples = {"count": len(rows)}

# Metal allocation growth is a public Metal counter, not total VRAM.
memory = bench.get("memory") if isinstance(bench.get("memory"), dict) else {}
try:
    metal_start = int(memory.get("metal_allocated_bytes_start"))
    metal_end = int(memory.get("metal_allocated_bytes_end"))
    metal_growth_mb = (metal_end - metal_start) / (1024.0 * 1024.0)
    add("metal_alloc.growth_mb", metal_growth_mb <= max_metal_mb,
        f"growth={metal_growth_mb:.1f} MiB max={max_metal_mb:.1f} MiB",
        metal_growth_mb, max_metal_mb)
    samples["metal_allocated_bytes_start"] = metal_start
    samples["metal_allocated_bytes_end"] = metal_end
    samples["metal_allocated_growth_mb"] = round(metal_growth_mb, 3)
except (TypeError, ValueError):
    add("metal_alloc.growth_mb", False,
        "memory.metal_allocated_bytes_start/end missing from microbench JSON")

# VRAM counter, if the installed driver exposes one.
vram_keys = sorted({key for row in rows for key in row["vram"]})
if vram_keys:
    vram_out = {}
    for key in vram_keys:
        values = [row["vram"][key] for row in rows if key in row["vram"]]
        if not values:
            continue
        delta = max(values) - values[0]
        delta_mb = delta / (1024.0 * 1024.0)
        vram_out[key] = {
            "start": values[0],
            "max": max(values),
            "growth_raw": delta,
            "growth_mib_if_bytes": round(delta_mb, 3),
        }
        add(f"vram.{key}.growth", delta_mb <= max_vram_mb,
            f"growth={delta_mb:.1f} MiB (assuming bytes) max={max_vram_mb:.1f} MiB",
            delta_mb, max_vram_mb)
    samples["vram"] = vram_out
else:
    add("vram.available", not require_vram,
        "no used/allocated VRAM counter found via ioreg IOAccelerator"
        + ("; required by config" if require_vram else "; optional"),
        skipped=not require_vram)
    samples["vram"] = {}

soak_info = bench.get("soak") if isinstance(bench.get("soak"), dict) else {}
try:
    elapsed = float(soak_info.get("elapsed_s", 0))
except (TypeError, ValueError):
    elapsed = 0.0
add("soak.duration", elapsed >= requested * min_elapsed_fraction,
    f"elapsed={elapsed:.1f}s requested={requested:.1f}s "
    f"min_fraction={min_elapsed_fraction:.2f}",
    elapsed, requested * min_elapsed_fraction)
add("soak.completed", soak_info.get("stopped_early") is False,
    f"stopped_early={soak_info.get('stopped_early')!r}")

failures = [check["name"] for check in checks if not check["pass"]]
verdict = {
    "schema": "nvbench.soak.v1",
    "pass": len(failures) == 0,
    "started_utc": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "config": cfg_path,
    "microbench_json": bench_path,
    "log": log_path,
    "outdir": outdir,
    "requested_duration_s": requested,
    "exit_code": rc,
    "checks": checks,
    "failures": failures,
    "samples": samples,
    "soak": soak_info,
    "limitations": [
        "presentedTime is the compositor presentation timestamp, not physical scanout",
        "Metal currentAllocatedSize is not total VRAM usage",
        "RSS growth is not a VRAM leak proof",
        "kernel RC/MMU faults and WindowServer restarts require unified-log capture outside this script",
    ],
}
text = json.dumps(verdict, indent=2, sort_keys=True) + "\n"
try:
    with open(verdict_path, "w", encoding="utf-8") as fh:
        fh.write(text)
except OSError as exc:
    sys.stderr.write(f"soak: cannot write {verdict_path}: {exc}\n")
    raise SystemExit(2)
sys.stdout.write(text)
sys.stderr.write(f"soak: {'PASS' if verdict['pass'] else 'FAIL'} "
                 f"({len(failures)} failed / {len(checks)} checks)\n")
raise SystemExit(0 if verdict["pass"] else 1)
PY
VRC=$?
echo "soak: verdict written to $VERDICT" >&2
exit "$VRC"
