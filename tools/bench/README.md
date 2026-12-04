# tools/bench - GOAL section 4 GPU measurement harness

This directory contains the measurement harness for the GPU rows of
[GOAL.md](../../GOAL.md) section 4. It produces evidence; it does not make a
performance claim by itself.

**Status (2026-11-28):** code added and checked off-device (Objective-C syntax
and Mach-O link checked against the macOS 26 SDK headers/tbd; `compare.py`
self-test 17/17). It has **not** been run on the EVM macOS guest from this
Windows host, so no section 4 number is claimed here. A run with no Metal
device, no GUI session, a shader error, a command-buffer error, or a failed
verification produces an error and a non-zero exit, never a substitute number.

## Files

| File | Purpose |
|---|---|
| `gpu_microbench.m` | Metal microbenchmark. Fill/copy bandwidth, FP32/FP16 GEMM, plain/pipelined draw, CAMetalLayer present. One JSON object on stdout. |
| `soak.sh` | Mixed load for a configurable duration, samples RSS (and VRAM when a registry counter exists), emits `nvbench.soak.v1` verdict JSON. |
| `compare.py` | Standard-library comparator: candidate vs measured baseline using GOAL thresholds. Exits non-zero on regression. |
| `config.example.json` | Thresholds and placeholder baseline path/note. Copy to `config.json`; **replace the baseline placeholders with measured data**. |
| `../../docs/MEASURE.md` | Measurement protocol, field definitions, baseline conversion, and explicit gaps. |

## Prerequisites

* macOS 12 or newer with a GUI login session for the present loop. The EVM
  reference is macOS 26.7.3.
* Xcode command line tools (`xcrun`, `clang`).
* `python3` 3.7 or newer for `compare.py` and `soak.sh` JSON handling.
* The display mode under test must already be set. This harness does not change
  the display mode and does not switch to 144/240 Hz.

No private headers are used. The only APIs are public Foundation, AppKit,
QuartzCore/CAMetalLayer and Metal.

## Build

```sh
cd /path/to/macos-all-drivers-rust/tools/bench
mkdir -p build out
chmod +x soak.sh compare.py

xcrun --sdk macosx clang -fobjc-arc -O2 -Wall -Wextra \
  -Wno-deprecated-declarations -mmacosx-version-min=12.0 \
  -o build/gpu_microbench gpu_microbench.m \
  -framework Foundation -framework AppKit -framework Metal -framework QuartzCore
```

`-fobjc-arc` is mandatory; the source has a compile-time `#error` without it.
`soak.sh` runs the same build automatically when the binary is missing or older
than the source (disable with `--no-build`).

## Run the microbenchmark

```sh
# what Metal sees
./build/gpu_microbench --list-devices

# full benchmark, one JSON object on stdout and a copy in out/
./build/gpu_microbench --json out/microbench.json

# smoke test, no present loop (compute/copy/draw only)
./build/gpu_microbench --quick --skip-present --json out/quick.json

# GOAL presentation window: 60 Hz * 600 s = 36000 frames of present pacing
./build/gpu_microbench --present-frames 36000 --refresh-hz 60 \
  --json out/present-60hz-600s.json

# mixed-load stability evidence is a separate run (soak.sh wraps this mode)
./build/gpu_microbench --soak-seconds 600 --refresh-hz 60 \
  --json out/soak-60hz-600s.json
```

The present loop creates a 1280x720 borderless window. It must be visible and
not covered by another window; covering it can change compositor pacing. On an
SSH/headless session `NSScreen` or `nextDrawable` will fail with a clear error
JSON and exit code 2. Use `--skip-present` only when presentation evidence is
not part of the run, and remember that `compare.py` fails a required present
test.

Useful options: `--device-index N`, `--fill-mb`, `--copy-mb`, `--gemm-n`
(multiple of 16), `--iters`, `--draw-cbs`, `--draws-per-cb`,
`--present-frames`, `--refresh-hz`, `--soak-seconds`, `--max-errors`,
`--sample-cap`, `--json PATH`, `--quick`, `--skip-present`.

Exit codes: `0` ok, `1` measurement/test failure, `2` setup/environment/usage
failure. On setup failure the JSON has `ok:false` and `error`.

### What the numbers mean

| Test | `median_ms` is | Throughput field | Bytes/ops convention |
|---|---|---|---|
| `buffer_fill` | commit -> completion of one blit fill | `bytes_per_s` | bytes written = buffer size |
| `buffer_copy` | commit -> completion of one blit copy | `bytes_per_s` | bytes moved = 2 x buffer size (read + write) |
| `gemm_fp32` / `gemm_fp16` | commit -> completion of one NxNxN dispatch | `gflops`, `flops_per_s` | 2*N^3 FLOPs |
| `draw_plain` | encode + commit + wait for one command buffer | `draws_per_s` | draw calls completed / wall time |
| `draw_pipelined` | commit -> completion with 3 command buffers in flight | `draws_per_s` | draw calls completed / wall time |
| `present` | no `median_ms`; see `interval_ms` | `fps` | presented frames; `presentedTime` intervals |

All latency statistics use nearest-rank median/p99 over the stored samples.
`sampling` is `full` for normal benchmark runs and `reservoir` when a long soak
exceeds `--sample-cap`; exact `min`/`max`/`mean` are always kept. A failed test
has `status:"error"` and a `message`; do not read a number from it.

The measurements include submission and synchronization overhead (commit to
completion). They do not subtract driver launch overhead. Compare the same
workload on both sides.

## Run the soak

```sh
cp config.example.json config.json
# edit config.json -> replace baseline placeholders and set thresholds/duration

./soak.sh --config config.json --duration 120
./soak.sh --config config.json --duration 28800 --out out/soak-8h
```

`soak.sh` runs one `gpu_microbench --soak-seconds N` process that round-robins
fill, copy, FP32 GEMM, FP16 GEMM, draw and one present per cycle. While it runs,
the shell samples process RSS (`ps -o rss=`) and tries `ioreg -a -r -c
IOAccelerator` for a used/allocated VRAM counter. It waits `soak.settle_s`
before sampling so the microbench's one-time buffer allocations are not counted
as a leak. If the installed driver exposes no VRAM counter, the verdict records
`vram.available` as skipped (or failed when `soak.require_vram_sample` is true);
it never invents a VRAM number.

Artifacts in the output directory:

```text
microbench.json      raw microbench document
microbench.log       stdout/stderr of the run
samples.tsv          timestamp, RSS KiB, VRAM JSON per sample
soak-verdict.json    nvbench.soak.v1 pass/fail verdict (also printed)
```

The verdict checks exit code, `ok`, errors, required test statuses, present
drops/p99/completeness/fps, RSS growth, Metal allocation growth, optional VRAM
growth, and elapsed duration. A missing JSON or missing required present
evidence fails. `hard_timeout_s` is a watchdog; if it is not greater than the
requested duration, it is raised to duration + 120 s.

Use `--skip-present` only for a compute/copy soak. If
`soak.require_present=true`, the script fails fast because a skipped present
cannot satisfy the presentation gate.

## Compare against a baseline

```sh
python3 compare.py --self-test

python3 compare.py \
  --baseline baseline-windows.json \
  --candidate out/microbench.json \
  --config config.json \
  --out out/compare.json

# check "no regression vs best measured macOS build" as a second baseline
python3 compare.py --baseline baseline-macos-best.json \
  --candidate out/microbench.json --config config.json
```

`compare.py` reads thresholds from `config.json` `thresholds` (built-in GOAL
defaults apply when omitted) and prints a PASS/FAIL line per check. Exit codes:
`0` pass, `1` regression/threshold failure, `2` invalid input or an unmeasured
placeholder baseline. It rejects a baseline whose note still contains
`REPLACE WITH MEASURED BASELINE`, a zero/negative baseline metric, a missing
required test, a candidate `ok:false`, and any command-buffer error.

`--self-test` builds synthetic fixtures in a temporary directory and proves the
pass path, compute/bandwidth/draw regressions, dropped frame, p99 latency, CPU
cost, short presentation window, missing test, candidate error, required
present skipped, zero baseline, unit conversion (`gflops` vs `flops_per_s`,
`bytes_per_s` vs `gb_per_s`), and CLI exit codes 0/1/2.

### Thresholds in `config.example.json`

| Key | GOAL reference |
|---|---|
| `compute_ratio_min: 0.90` | compute >= 90% of the Windows 617.42 reference |
| `bandwidth_ratio_min: 0.90` | fill/copy bandwidth >= 90% of baseline |
| `draw_ratio_min: 1.00` | draw throughput >= Windows reference and best macOS |
| `max_dropped_frames: 0` | zero dropped frames |
| `present_p99_ms_max_by_refresh_hz` | 18.1 ms at 60 Hz (GOAL); 6.9/4.2 ms at 144/240 Hz |
| `cpu_submit_fraction_max: 0.25` | CPU per submission <= 25% of frame budget |
| `required_present_window_s: 600` | presentation gate needs 10 minutes of evidence |
| `soak.duration_s` | example is 120 s; GOAL is 28800 s (8 h), 86400 s for release |

For a short harness smoke test only, a local `config.json` may set
`required_present_window_s` to `0`; never use that config for a GOAL claim, and
never lower `max_dropped_frames`/p99 to turn a failure into a pass. The
comparator allows 1 s of boundary slack for the 600 s window so a 600 s soak
that closes a few milliseconds early still counts as ten minutes.

The 144/240 Hz p99 limits are frame budgets, not a separately measured Windows
flip reference. Set them to whatever the measured contract for that mode is;
do not claim them from a 60 Hz run.

## Windows 617.42 baseline: schema and conversion

There is **no Windows runner in this directory**, and Metal cannot run on the
Windows host. The Windows reference must be measured on the same RTX 4080 with
the same workload parameters, using CUDA/cuBLAS for compute and bandwidth and
D3D12/DXGI for draw/present, then converted to `nvbench.microbench.v1`.

Workload parameters to match:

| Test | Size / count | Repetitions | Notes |
|---|---|---|---|
| fill | 256 MiB private buffer | 3 warmup + 20 measured | write-only fill |
| copy | 256 MiB source -> 256 MiB dest | 3 + 20 | report 2 x 256 MiB moved |
| GEMM | 1024 x 1024 x 1024 | 3 + 20 | FP32 and FP16, FP32/half accumulation must be stated |
| draw | 512x512 target, 1024 draws/CB, 30 CBs | 2 warmup CBs | plain and 3-in-flight |
| present | 1280x720, display refresh under test | 10 min for GOAL | Windows: DXGI flip + PresentMon; macOS: CAMetalLayer proxy |

Minimal converted baseline (all zeros are **placeholders**, not measurements):

```json
{
  "schema": "nvbench.microbench.v1",
  "_note": "REPLACE WITH MEASURED BASELINE - zeros below are placeholders",
  "ok": true,
  "platform": {
    "os": "windows",
    "driver": "NVIDIA 617.42",
    "model": "same physical RTX 4080 / same machine"
  },
  "device": {"name": "NVIDIA GeForce RTX 4080", "registry_id": 0},
  "tests": {
    "buffer_fill": {"status": "ok", "bytes_per_s": 0},
    "buffer_copy": {"status": "ok", "bytes_per_s": 0},
    "gemm_fp32": {"status": "ok", "gflops": 0},
    "gemm_fp16": {"status": "ok", "gflops": 0},
    "draw_plain": {"status": "ok", "draws_per_s": 0},
    "draw_pipelined": {"status": "ok", "draws_per_s": 0},
    "present": {
      "status": "ok",
      "requested_frames": 36000,
      "presented_frames": 36000,
      "not_presented": 0,
      "dropped_frames": 0,
      "refresh_hz": 60,
      "window_s": 600,
      "interval_ms": {"p99_ms": 0},
      "cpu_ms": {"p99_ms": 0},
      "fps": 0
    }
  }
}
```

Accepted unit alternatives (normalised by `compare.py`): `flops_per_s` (divided
by 1e9 to GFLOP/s), `gb_per_s` (x 1e9) and `gib_per_s` (x 2^30) instead of
`bytes_per_s`. Keep the units in the field names; do not put GB/s in
`bytes_per_s`.

Cross-platform honesty:

* The Windows `present` p99 from PresentMon is a submit-to-scanout/flip
  measurement. The macOS `interval_ms` p99 here is a CAMetalLayer
  compositor-timestamp proxy. They are **not** the same metric; do not use the
  proxy alone to claim GOAL flip latency.
* D3D12 and Metal draw submissions are not identical. Use the same draw count,
  render target size, pipeline state and submission pattern, and record that in
  `platform` or a notes file.
* Device registry IDs differ across OSes; `compare.py` does not require them to
  match. It does warn when `platform.os` differs.
* A converted baseline must keep the raw Windows log/command and a hash next to
  it. The JSON is an index into evidence, not the evidence.

## What this harness does NOT measure

* **Physical scanout / flip-to-photon latency.** `presentedTime` is the
  compositor presentation timestamp, not when the display scanned out.
* **Zero drops over 10 minutes** unless you actually run a 10-minute (or
  longer) present window. The default 240-frame run is a smoke test.
* **144/240 Hz** unless the display is in that mode and `presentation.refresh_hz`
  (and the per-refresh thresholds) are set.
* **Video decode** (H.264/HEVC/Main10, NVDEC/NVENC), **video encode**,
  MPS/MPSGraph, CoreML, MetalFX, WebKit/WebGL or application workloads.
* **True VRAM usage/leaks.** Metal `currentAllocatedSize` is only Metal's own
  allocation counter. `soak.sh` tries IOAccelerator registry counters when the
  driver exposes them; absence is reported, not guessed.
* **Kernel RC/MMU/reset faults, WindowServer restarts, kernel panics.** The
  soak only sees failures returned to this process; collect the unified log and
  kernel/WindowServer state separately.
* **Boot-to-first-picture, sleep/wake, hotplug, fault injection, recovery
  time**, display mode changes, HDMI/audio, or any non-NVIDIA device.
* **Full GEMM numerical conformance.** GEMM is spot-checked at 66 elements;
  FP16 uses a 5e-2 absolute/relative tolerance because the kernel accumulates
  in half. This is a benchmark sanity check, not a correctness suite.
* **8 h/24 h stability by default.** The example soak duration is 120 s. GOAL
  requires 28800 s (and 86400 s for release); configure and run it explicitly.

If any of these is part of a claim, it needs a separate test and evidence.

## Evidence discipline

* Keep the command line, full JSON, log, `config.json`, baseline file, macOS
  build, driver versions, display mode, boot session UUID and WindowServer PID
  with every result.
* Do not edit numbers. Re-run instead.
* A missing field, a skipped required test, a placeholder baseline or a
  non-zero exit is a failure, not a pass.
* The harness fails closed on purpose. If you need to measure only compute, use
  `--skip-present`, but then do not use that run for the presentation gate.
