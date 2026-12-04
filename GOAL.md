# GOAL — full native performance, fully stable, NVIDIA on macOS

This is the acceptance contract for the Rust reimplementation. It is deliberately
measurable. A claim that cannot be tied to a number below and to hardware evidence
does not count as done.

## 1. Mission

Replace the C/C++/ObjC NVIDIA driver stack for the RTX 4080 on macOS 26.7.3 with
Rust logic behind minimal Apple shims, and reach **native performance, full stability
and full functionality — better than the stock/baseline driver for each device**.

"Native" means the device's own engine does the work. No CPU emulation counted as
acceleration. No unimplemented path returning success.

## 2. What "stock" means here (baseline definition)

| Device | Baseline driver | Why |
|---|---|---|
| RTX 4080 (AD103) | **Windows NVIDIA 617.42** on the same GPU, plus Apple AGX stack behaviour as the OS-side reference | There is no Apple/NVIDIA macOS driver for this GPU; Windows is the only complete driver for the silicon, so it is the performance reference. AGX is the reference for macOS integration semantics. |
| Zen CPU/SMC telemetry | SMCAMDProcessor 1.0.1 / AMDRyzenCPUPowerManagement 0.7.6 (installed) | Installed baseline |

"Better than stock" is judged per device by the metrics in §4, on the same machine,
same macOS build, same workload, with both drivers' logs preserved.

## 2b. Hardware-only rendering mandate

Every pixel and every GPU operation must execute on the RTX 4080 through this
driver. There is no acceptable software rendering path in the finished product.

Mandatory:
- Rasterization, compute, blit/copy, tiling, MSAA resolve, mip generation, video
  decode/encode, compositing (WindowServer/CoreAnimation), presentation and cursor
  must all be GPU work.
- The CPU may only do control work (mode math, EDID parsing, command encoding,
  memory bookkeeping). Any CPU pixel work is a defect.
- Every known fallback site (CPU mips, CPU resolve, CPU detile/copy, software
  compositor, software cursor, CPU clip) must be enumerated in
  `docs/SOFTWARE-PATHS.md`, increment a named counter at runtime, and make the
  measurement harness fail if it fires during a qualification run.
- An app that silently gets a software path must be visible: the driver reports
  `*-fallback-*` counters and the bench config treats any non-zero value as FAIL.

Coverage is not "Metal tests pass"; it is the API + application matrix in
`docs/GPU-API-MATRIX.md`: Metal 3, Metal 4, OpenGL 4.1 bridge, MetalFX, MPS /
MPSGraph, QuartzCore compositing, VideoToolbox, NVK/Vulkan, display present, plus
representative apps/games/compute workloads. Every row needs a hardware test and a
pass criterion, and every refusal must be explicit (no silent CPU fallback).

## 2c. Apple Silicon

Two different things, kept separate so nothing is over-claimed:

**Achievable (required):**
- Every crate, shim header and C ABI surface must be **architecture-neutral and
  cross-check clean for `aarch64-apple-darwin`** (`cargo check --target
  aarch64-apple-darwin`), with a CI gate. No x86-only intrinsics without a scalar
  fallback; no unaligned pointer casts (parsers already read byte slices); explicit
  little-endian conversions; `usize` width assumptions audited.
- Any `cfg(target_arch = "aarch64")` block needs a test that runs on the host via a
  scalar path, or an explicit "not run here" note in the port doc.
- Performance intent: identical inputs must cost within 5% on arm64 vs x86_64 for
  the pure-logic crates. A benchmark that can run on both is the only accepted
  evidence (no estimate from code reading).

**Impossible (fail closed):**
- Apple Silicon has no supported path to an NVIDIA PCIe GPU (no eGPU support, no
  Apple-signed NVIDIA kext, arm64e kext/DriverKit constraints). The driver must
  therefore **refuse to attach** on Apple Silicon — no fake device, no fallback
  Metal device, no emulation.
- No driver-optimization claim is made for Apple Silicon GPU work because no such
  work can exist.

Status 2026-11-28: `scripts/check-arm64.ps1` passes for the whole workspace
(`aarch64-apple-darwin`), including the no-default-features check for the no_std
crates. `nv-ffi-kext` is excluded (a no_std staticlib with its own panic handler
cannot be cargo-checked alongside std for this target; its kernel link is checked
on x86_64 macOS). Tests were **not** executed on arm64 — no Apple Silicon runner is
available here, so the 5% performance target is unmeasured.

## 3. Hard rules — no fake implementations, no fake code
A submission is rejected if any of these is true:

1. **Stub success**: a selector, ioctl, capability or callback returns success while
   doing nothing, or returns a zeroed result that a caller treats as valid.
2. **Advertised but unimplemented**: a capability bit, GPU family, pixel format, codec
   or feature is advertised without a passing test that exercises the real path.
3. **Silent fallback counted as native**: any CPU copy, emulation or software path
   used in a claim must be labelled, reported in telemetry and excluded from the
   performance numbers.
4. **Swallowed errors**: an error path returns success, logs nothing, or loses the
   original status. Every failure must surface a typed error and, where the OS
   expects one, a correct error code.
5. **Test that cannot fail**: tests asserting constants against themselves, skipping
   the hardware path, or auto-passing on missing fixtures. Missing fixture = failure
   or explicit skip with a tracked reason.
6. **Invented constants**: register values, offsets, limits or command words that
   cannot be traced to a source line, a captured log or a vendor document.
7. **Fabricated evidence**: benchmark numbers, soak results or hardware logs that were
   not produced by a recorded run.
8. **Copying without licence review**: third-party code ported without a recorded
   licence decision (see DECISIONS D1).

Enforcement: `docs/COVERAGE.md` + `docs/PORT-*.md` must map every function to
ported / shim / hardware-boundary; review rejects an unmapped function.

## 4. Performance targets (per device, measured)

All numbers are compared against the baseline on the same machine.

### GPU (RTX 4080)

| Metric | Target |
|---|---|
| Compute throughput (FP32/FP16/INT8 GEMM, bandwidth) | >= 90% of Windows 617.42 on the same GPU; no regression vs the best measured macOS build |
| Draw throughput (draws/s, tile and plain) | >= Windows reference for the same workload; >= best measured macOS build |
| Desktop presentation | 60 Hz: 0 dropped frames over 10 min (current panel BenQ PD2705U is 4K60; 144/240 Hz rows require a 144/240 Hz panel and are unmeasurable on this hardware until one is attached) |
| Flip latency (submit -> scanout) | p99 <= 18.1 ms at 60 Hz (Windows D3D12 reference measured 17.00 ms) |
| CPU cost per submission | <= 25% of frame budget at 60 Hz; no per-submit RPC without caching |
| Boot-to-first-picture | no regression vs current best (head-lit 10.69 s), zero blank frames after head-lit |
| VRAM behaviour under load | settled delta <= 0 MiB beyond documented reservations; no leak over 1 h |
| Video decode | H.264/HEVC/Main10 exact frames (600/600), zero duplicates/late discards |
| Stability | 8 h mixed soak, 0 resets, 0 RC/MMU faults, 0 WindowServer restarts; recovery from an injected fault < 5 s |

## 5. Stability definition

- 24 h desktop + workload soak with zero panics, zero kext unloads, zero resets.
- Every error path exercised by a test: allocation failure, timeout, MMU fault, reset,
  sleep/wake, device unplug.
- Recovery is measured, not asserted: injected fault -> usable GPU/device again in a
  bounded time, with the event and cause published in the registry/logs.
- No regression in boot time or power state (GPU must return to idle P-state).

## 6. Definition of done

Per driver:
1. All source functions mapped (ported / shim / boundary) in `docs/PORT-*.md`.
2. `cargo test` green plus hardware tests from §4 recorded with logs and hashes.
3. Baseline comparison table filled with measured numbers (both sides).
4. 8 h soak for the driver, 24 h for release candidates.
5. No rule from §3 violated; review signed off in `docs/REVIEW-*.md`.

Whole project: all installed drivers replaced, all §4 metrics met, 24 h soak green,
and a documented rollback to the previous stack.

## 7. Current status (2026-11-28, honest)

- 26 Rust crates + `xtask`, **1,872 host tests green, 0 failed**
  (`cargo test --workspace`); five C ABI staticlibs (`nv_ffi`,
  `-mm`, `-media`, `-gpu`, `-kext`); coverage
  ledger in `docs/COVERAGE.md` with real per-crate numbers.
- Ported logic: firmware/VBIOS/WPR, GSP control/msgq, VRAM heap/eviction, VA arenas,
  GPFIFO/fences/stamps, display (EDID/DPCM/mode/gamma/cursor), video (H.264/HEVC
  parse + NVDEC/NVENC builders), Metallib container, caps policy, accelerator gate,
  NVDisplay logic, probes, user-client ABI, reset/power state machines, NVK glue.
- **Not done**: kext/ObjC shims linked on macOS, hardware execution of the Rust code,
  Main10/hevc conformance window, AIR IR builder.
- Therefore: performance and stability targets are **not yet measured**. Nothing in
  §4 is claimed today.

## 8. Non-goals

- No host OS change (Windows 11 Pro stays the host).
- No Apple Silicon NVIDIA support (impossible without hardware).
- No rewriting Apple frameworks or Mesa; only the driver layers.
- No claim of "better than stock" before the §4 table is measured on hardware.
