# MEASURE - GOAL section 4 measurement contract (GPU)

This document is the measurement protocol for the GPU rows of
[GOAL.md](../GOAL.md) section 4. It describes what the harness in
[`tools/bench/`](../tools/bench/) actually measures, how a Windows 617.42
baseline is represented, and which GOAL rows remain unmeasured.

**Status (2026-11-28):** the harness exists and its Python comparator passes
17/17 synthetic self-test cases. The Objective-C source has been syntax- and
link-checked against the macOS 26 SDK headers/tbd off-device. It has **not**
been run against a Metal device from this Windows host. Therefore:

* no GOAL section 4 GPU number is claimed by this document;
* no readiness percentage is increased by adding the harness;
* the EVM result must be produced on the macOS guest with a real Metal device.

## 1. Authority and definitions

* Acceptance contract: `GOAL.md` sections 2, 3 and 4.
* Baseline: Windows NVIDIA 617.42 on the **same physical RTX 4080** for
  compute/draw/presentation; the best measured macOS build for the "no
  regression" clause.
* Evidence: a recorded run with its command line, complete JSON, log, config,
  baseline, driver versions, macOS build, display mode, boot session UUID and
  WindowServer PID. A number without that chain is not evidence.
* A missing device, missing test, missing required present evidence, failed
  command buffer, failed verification or placeholder baseline is a failure.
  It is never converted to zero or skipped silently.

## 2. Evidence chain

```text
config.json (thresholds, baseline path)
        |
        +--> gpu_microbench --json out/microbench.json     (candidate)
        |
        +--> soak.sh --config config.json --duration N     (mixed-load verdict)
        |
        +--> compare.py --baseline baseline.json \
                         --candidate out/microbench.json \
                         --config config.json --out out/compare.json
        |
        +--> raw log, samples.tsv, command line, hashes, machine state
```

Three artifacts are required for a GPU claim:

1. a candidate `nvbench.microbench.v1` JSON whose `ok` is true;
2. a `nvbench.compare.v1` report with `pass:true` against the Windows baseline
   **and** against the best measured macOS baseline;
3. a `nvbench.soak.v1` verdict with `pass:true` for the stability/VRAM part that
   this harness covers.

The soak verdict does not replace kernel/WindowServer log review. See section 8.

## 3. GOAL row -> harness mapping

| GOAL section 4 row | Harness field | Threshold in `config.example.json` | What it proves | Status |
|---|---|---|---|---|
| Compute FP32/FP16/bandwidth >= 90% of Windows 617.42 | `tests.gemm_fp32.gflops`, `tests.gemm_fp16.gflops`, `tests.buffer_fill.bytes_per_s`, `tests.buffer_copy.bytes_per_s` | `compute_ratio_min 0.90`, `bandwidth_ratio_min 0.90` | same-workload ratio against a converted Windows baseline | needs a measured Windows baseline and a macOS run |
| Draw throughput >= Windows reference, >= best macOS | `tests.draw_plain.draws_per_s`, `tests.draw_pipelined.draws_per_s` | `draw_ratio_min 1.00` | same draw-count/state submission throughput | needs both baselines; D3D12/Metal draw paths are not identical |
| 60 Hz: 0 dropped over 10 min | `tests.present.dropped_frames`, `presented_frames`, `window_s` | `max_dropped_frames 0`, `required_present_window_s 600` | present pacing over the configured window | requires a 10-minute GUI run; short run is smoke only |
| 144/240 Hz: 0 dropped | same, with `refresh_hz` 144/240 | per-refresh maps | same, at the selected mode | requires the display to actually be in that mode |
| Flip latency p99 <= 18.1 ms at 60 Hz (Windows D3D12 17.00 ms) | `tests.present.interval_ms.p99_ms` | `present_p99_ms_max_by_refresh_hz["60"] = 18.1` | **compositor presentation interval**, not physical scanout | **partial/proxy**; see section 8 |
| CPU cost per submission <= 25% of 60 Hz budget | `tests.present.cpu_ms.p99_ms` | `cpu_submit_fraction_max 0.25` x frame budget | encode+commit CPU time per presented frame | partial; excludes `nextDrawable` wait and OS scheduling |
| Boot-to-first-picture no regression | not measured | n/a | n/a | **not covered**; use the separate boot evidence |
| VRAM settled delta <= 0 MiB, no 1 h leak | `soak` RSS, `memory.metal_allocated_bytes_*`, optional `ioreg` VRAM counter | `soak.max_rss_growth_mb`, `max_metal_alloc_growth_mb`, `max_vram_growth_mb` | Metal allocation and process RSS growth; optional registry counter | **partial**; not total VRAM, no 1 h proof unless run 1 h |
| Video decode 600/600 exact | not measured | n/a | n/a | **not covered** |
| 8 h mixed soak, 0 resets/RC/MMU/WS restarts, recovery <5 s | `soak` duration/errors | `soak.duration_s` (example 120 s; GOAL 28800 s) | no command-buffer failure seen by this process | **partial**; RC/MMU/WindowServer logs are external |

Rows with "not covered" must not be reported as met because the GPU benchmark
passed. The harness is deliberately narrow.

## 4. Field definitions and units

### 4.1 Buffer fill (`tests.buffer_fill`)

* One blit `fillBuffer` of `buffer_bytes` bytes in a private buffer.
* `median_ms` is commit to `waitUntilCompleted`, excluding encoder setup.
* `bytes_per_s = buffer_bytes / (median_ms / 1000)`.
* `bytes_per_op` is the number written (one pass). There is no read term.
* A 4096-byte readback verifies the fill byte after timing. A mismatch fails
  the test; no bandwidth number is emitted for a failed fill.

### 4.2 Buffer copy (`tests.buffer_copy`)

* One device-to-device blit copy of `buffer_bytes`.
* `bytes_per_s = 2 * buffer_bytes / (median_ms / 1000)` (read + write).
* A 4096-byte readback verifies the copied pattern after timing.
* `direction` is `device_to_device`; this is not host/PCIe bandwidth.

### 4.3 GEMM (`tests.gemm_fp32`, `tests.gemm_fp16`)

* N x N x N, default N = 1024, 16x16 tiled MSL kernel.
* `gflops = 2 * N^3 / (median_ms / 1000) / 1e9`.
* FP32: float inputs, float accumulation, float output.
* FP16: half inputs, **half accumulation**, half output. The field `accum`
  states `fp16`; do not present it as an FP32-accumulate HGEMM.
* 66 elements (corners, centre and pseudo-random positions) are compared to a
  CPU double-precision reference over the same half/float inputs after a
  device-to-host blit. FP32 tolerance 1e-3, FP16 tolerance 5e-2 absolute and
  relative. Failure marks `verified:false` and fails the test.
* This is a spot check, not a numerical conformance suite. It catches garbage,
  NaNs, wrong indexing and most broken kernels; it does not prove bit-exactness.

### 4.4 Draw (`tests.draw_plain`, `tests.draw_pipelined`)

* 512x512 BGRA8 offscreen render target, 1024 triangle draws per command
  buffer, 30 command buffers by default.
* `draw_plain`: encode, commit and wait for each command buffer.
* `draw_pipelined`: up to 3 command buffers in flight; completion latency is
  commit -> wait, throughput is completed draw calls / total wall time.
* `draws_per_s = completed_draw_calls / wall_seconds`.
* `median_ms` is per-command-buffer latency, not per individual draw.
* `cpu_ms.median_ms` is encode+commit CPU time for one command buffer;
  `cpu_us_per_draw` divides it by `draws_per_cb`.
* Any command-buffer error fails the test, even if some samples exist.

### 4.5 Present (`tests.present`)

* Real `CAMetalLayer` attached to a visible 1280x720 borderless `NSWindow`.
* Each frame acquires a drawable, encodes a clear + one triangle, registers
  `addPresentedHandler`, calls `presentDrawable:` and commits.
* `presentedTime` is recorded from the presented handler. It is the compositor
  presentation timestamp, **not** a hardware scanout timestamp.
* `interval_ms` statistics are deltas between consecutive valid presented
  timestamps. The first frame starts the chain and has no delta. The same
  values are also exposed as flat `median_ms`, `p99_ms`, `min_ms`, `max_ms`,
  `mean_ms` aliases for schema uniformity.
* `dropped_frames` counts missing vsync slots from interval deltas:
  when `delta > 1.5 * expected_interval`, add
  `round(delta / expected_interval) - 1` (minimum 0).
* `fps = (presented_frames - 1) / (last_presented - first_presented)`.
* `window_s` is the submission wall time from the first present attempt to the
  end of command-buffer drain, not the presented-time span. `compare.py`
  allows 1 s of boundary slack when checking the 600 s requirement, so a
  600 s run that closes a few milliseconds early still counts as ten minutes.
* `cpu_ms` is encode+commit only; it excludes the blocking `nextDrawable`
  wait, so it is not total app CPU per frame.
* `not_presented = requested_frames - callbacks`; any positive value fails.
* `bad_timestamps` or `out_of_order` fail the test.
* `refresh_hz` comes from `--refresh-hz`, then `NSScreen.maximumFramesPerSecond`,
  then 60; `refresh_source` records which path was used.
* A headless/SSH run fails with `present_setup_failed` or `nextDrawable nil`.
  `--skip-present` intentionally omits this evidence and `compare.py` fails a
  required present test.

### 4.6 Statistics

* Nearest-rank percentile: sorted index `ceil(p * n) - 1`, clamped.
* `samples` is the number of observations; `samples_used` is how many are kept.
* Normal benchmark runs keep all observations (`sampling:"full"`). Long soak
  runs use reservoir sampling at `--sample-cap` (default 20000); median/p99 are
  then estimates, while `min`/`max`/`mean` stay exact. The JSON says which mode
  was used.
* A test with no samples is an error; there is no zero-filled placeholder.

### 4.7 Health fields

* Top-level `ok` is true only when `errors` is empty and every test is `ok`
  (or explicitly `skipped` for present with `--skip-present`).
* `errors[]` entries have `test`, `code` and `message`. Command-buffer failures
  use `code:"command_buffer_error"`.
* Exit codes: 0 ok, 1 measurement/test failure, 2 setup/environment/usage
  failure.

## 5. Baseline protocol

### 5.1 Windows 617.42 reference

Measure on the same physical RTX 4080, same machine, same display, same power
and clock policy. Use the workload parameters in `tools/bench/README.md`:

* 256 MiB fill, 256 MiB device copy, 3 warmup + 20 measured.
* 1024^3 FP32 and FP16 GEMM, 3 + 20; state the accumulation type.
* 512x512, 1024 draws/CB, 30 CBs, plain and 3-in-flight.
* 1280x720 present at the refresh under test; PresentMon for Windows.

Convert to `nvbench.microbench.v1` with the same field names. Keep the raw
Windows command/log and a SHA-256 beside the JSON. The converted JSON is not a
substitute for the raw evidence.

Recommended: run the Windows suite three times, keep all three, choose the
median run per metric, and record the selection rule. Do not choose the best
single outlier.

### 5.2 macOS best-build reference

Run the same `gpu_microbench` workload on the best measured macOS build. This
is the "no regression vs the best measured macOS build" side of GOAL section 4.
Keep `baseline-macos-best.json` separate from the Windows baseline; compare the
candidate against both.

### 5.3 Placeholder rule

`config.example.json` contains a baseline note with
`REPLACE WITH MEASURED BASELINE`. `compare.py` rejects that note and rejects
zero/negative baseline metrics. Do not edit a baseline JSON to make a
comparison pass; measure again.

### 5.4 Units accepted by `compare.py`

| Canonical field | Accepted alternatives | Normalisation |
|---|---|---|
| `tests.*.bytes_per_s` | `gb_per_s`, `gib_per_s` | x 1e9, x 2^30 |
| `tests.gemm_*.gflops` | `flops_per_s` | / 1e9 |
| `tests.draw_*.draws_per_s` | none | draws/s |
| `tests.present.interval_ms.p99_ms` | none | ms |
| `tests.present.cpu_ms.p99_ms` | none | ms |

## 6. Run protocol

### 6.1 Preflight

1. Boot the EVM macOS guest to a GUI login session. Record `sw_vers`, kernel
   build, boot session UUID, WindowServer PID, driver/bundle versions and the
   display mode (`system_profiler SPDisplaysDataType`, or the project display
   tooling).
2. Confirm the RTX 4080 is owned by the guest and `gpu_microbench
   --list-devices` shows the expected device name/registry ID.
3. Close other GPU clients. Do not cover the benchmark window. Do not start
   another benchmark, screen capture or video playback during the run.
4. Build with the exact command in `tools/bench/README.md`.

### 6.2 Benchmark and presentation

```sh
./build/gpu_microbench --json out/microbench-60hz.json
./build/gpu_microbench --present-frames 36000 --refresh-hz 60 \
  --json out/present-60hz-600s.json
```

`--present-frames 36000` is 60 Hz x 600 s. A mixed-load 600 s run is separate:

```sh
./build/gpu_microbench --soak-seconds 600 --refresh-hz 60 \
  --json out/soak-60hz-600s.json
```

The soak-mode document now measures both draw modes (plain in the loop and a
pipelined draw block before it), so it can also be fed to `compare.py`; the
clean presentation window above is still preferred for the presentation row.

For 144/240 Hz, switch the display first, then repeat with `--refresh-hz 144`
or `--refresh-hz 240` and set `presentation.refresh_hz` in the config. A 60 Hz
run cannot prove the 144/240 Hz rows.

### 6.3 Soak

```sh
./soak.sh --config config.json --duration 28800 --out out/soak-8h
```

The 8 h GOAL soak is a long run; the 120 s example is a smoke test. For release
candidates, run 24 h. Inspect `samples.tsv` and the unified log/WindowServer
state separately; the soak verdict only covers this process's view.

### 6.4 Compare

```sh
python3 compare.py --baseline baseline-windows.json \
  --candidate out/present-60hz-600s.json --config config.json \
  --out out/compare-windows.json

python3 compare.py --baseline baseline-macos-best.json \
  --candidate out/present-60hz-600s.json --config config.json \
  --out out/compare-macos-best.json
```

A candidate used for the presentation gate should be the 600 s (or longer)
run, because the comparator checks `required_present_window_s`. A short
`--quick` run is for harness smoke only.

### 6.5 Evidence directory

Recommended layout:

```text
evidence/<YYYYMMDD>-gpu-<boot-uuid>/
  config.json
  baseline-windows.json
  baseline-macos-best.json
  microbench-60hz.json
  present-60hz-600s.json
  soak-8h/
    microbench.json
    microbench.log
    samples.tsv
    soak-verdict.json
  compare-windows.json
  compare-macos-best.json
  system.txt          # sw_vers, boot UUID, WindowServer PID, display mode
  driver.txt          # bundle versions and SHA-256
  commands.txt        # exact commands, start/end timestamps
  SHA256SUMS
```

## 7. Acceptance rules

A GPU performance/stability claim may cite section 4 only if:

1. The candidate JSON has `ok:true`, every required test `status:"ok"`, and an
   empty `errors[]`.
2. `compare.py` exits 0 against the measured Windows baseline **and** the best
   macOS baseline, with the GOAL thresholds from `config.example.json` (or a
   stricter reviewed config).
3. The presentation evidence covers the required window (600 s for the 10-minute
   row) at the claimed refresh, with `dropped_frames == 0` and
   `presented_frames >= requested_frames`.
4. The soak verdict is `pass:true` for the claimed duration, with no
   command-buffer errors and thresholds satisfied.
5. Kernel RC/MMU/reset, WindowServer restart and unified-log checks are recorded
   separately. This harness does not replace them.
6. Any GOAL row not covered (video decode, boot-to-first-picture, true scanout
   latency, 8 h/24 h stability, non-NVIDIA devices) is reported as open.

Passing `compare.py` on a short smoke run does not satisfy rule 3 or 4.

## 8. Limitations and gaps (explicit)

1. **No physical scanout measurement.** `CAMetalLayer.presentedTime` is a
   compositor timestamp. The GOAL flip-latency row cannot be closed from this
   alone; it needs a WindowServer/IOSurface/scanout trace or an equivalent
   instrumented measurement.
2. **Windows baseline is converted, not run by this tool.** CUDA/cuBLAS and
   D3D12/DXGI measurements are different APIs. Same workload parameters and
   units are required; draw/present comparisons are inherently approximate.
3. **Present window in a GUI session only.** Headless/SSH runs fail. The window
   must be visible and uncovered.
4. **No 144/240 Hz mode switching.** The display mode must be set externally
   and verified; the harness only reports the refresh it observes or is given.
5. **No video decode/encode, MPS/MPSGraph, CoreML, MetalFX, WebKit or
   application tests.**
6. **VRAM is partial.** `currentAllocatedSize` is not total VRAM. `ioreg`
   counters are optional and units are whatever the driver reports; RSS is host
   memory, not VRAM. `soak.sh` waits `settle_s` before sampling so one-time
   buffer allocation is not counted as growth, but a 1 h leak proof still
   requires a 1 h run and a reliable VRAM source.
7. **Stability is partial.** The soak sees only command-buffer errors and its
   own allocations. It does not parse kernel RC/MMU/reset events, WindowServer
   restarts, panics or the unified log.
8. **Numerical checks are spot checks.** 66 GEMM elements and a 4096-byte
   fill/copy verification are sanity checks, not full conformance.
9. **CPU cost is partial.** `present.cpu_ms` excludes `nextDrawable` blocking
   and OS scheduling; the 25% budget check is a lower-bound-style estimate, not
   a full per-frame CPU profile.
10. **No fault injection/recovery timing, sleep/wake, hotplug, power/clock,
    ECC or multi-GPU tests.**
11. **No non-NVIDIA devices.** Ethernet/Wi-Fi/BT/audio/SMC/USB4/xHCI/Hyper-V
    have separate measurement needs.
12. **Raw per-sample arrays are not emitted.** The JSON stores count,
    percentiles, min/max/mean and the sampling mode. Re-run or use the external
    logs for deeper distributions; do not reconstruct samples.

## 9. Review checklist

* [ ] Candidate JSON is from a recorded run, not hand-edited.
* [ ] `ok:true`, no errors, all required tests `ok`.
* [ ] Baseline is measured on the same GPU/machine, not a placeholder.
* [ ] `compare.py` passed against Windows **and** best macOS.
* [ ] Presentation evidence covers >=600 s at the claimed refresh.
* [ ] Soak covers the claimed duration and passed.
* [ ] RC/MMU/reset/WindowServer/unified-log review is attached separately.
* [ ] Every uncovered GOAL row is listed as open, not silently passed.
* [ ] Config thresholds were not lowered to turn a fail into a pass.
* [ ] Commands, versions, boot UUID, display mode and hashes are archived.

## 10. Current status and next steps

* Harness code: present in `tools/bench/`.
* `compare.py --self-test`: 17/17 synthetic cases pass (pass path, compute,
  bandwidth, draw, dropped frames, p99, CPU, short window, missing test,
  candidate error, required present skipped, zero baseline, unit conversion,
  CLI exit codes 0/1/2).
* Objective-C: syntax- and Mach-O-link-checked against the macOS 26 SDK
  headers/tbd on the Windows host. Not executed on Metal.
* Hardware runs: none in this change. Consequently engineering readiness and
  ordinary Metal readiness are unchanged (99% engineering, ordinary Metal
  19/20 as of the current project checkpoint).
* Next measurement work: run the 60 Hz benchmark and 600 s present window on the
  EVM guest; produce the Windows 617.42 converted baseline; run `compare.py`;
  repeat at 144/240 Hz; run the 8 h soak; then attach unified-log/WindowServer
  evidence. Video decode, boot-to-first-picture and true scanout latency remain
  separate gates.
