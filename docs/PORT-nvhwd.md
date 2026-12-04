# PORT - nvhwd

Rust port of the "hardware-only rendering" rule for the macOS NVIDIA driver
work. The crate does not port driver behaviour; it ports the *evidence* that
the driver stayed on the GPU.

- Crate: `crates/nvhwd`
- Authoritative inventory: `docs/SOFTWARE-PATHS.md` (19 rows, real path
  `C:\hw\src\drivers\nvidia-metal-drivers-macos`)
- Verify with: `cargo test -p nvhwd`
- Dependencies: none. `std` only, `#![forbid(unsafe_code)]`, edition 2024.
- Source scan: 2026-11-28 export of the driver tree.

The crate itself never touches Metal, IORegistry, the filesystem or the
environment. It counts events the shim reports and certifies a snapshot. A
green test run here proves the *rule* is correct; it does not prove the driver
is hardware-only today. The inventory shows it is not (see
`docs/SOFTWARE-PATHS.md` section 2).

## 1. Invariants

1. A run is hardware-only only when every fallback counter delta is 0. There
   is no allow-list, no per-kind exemption and no "small number is fine".
2. Counters alone are not evidence. A required kind must have been observed
   during calibration, so a binary with the probes compiled out fails instead
   of passing silently.
3. `reset()` zeroes counters and increments the epoch; calibration evidence
   survives. A run whose start and end epochs differ fails, so a mid-run reset
   cannot launder a fallback back to zero.
4. `require_instrumented` on an empty required list is an error, never a pass.
5. A verdict asked before `end()` is `Incomplete`, never a pass.
6. Counters saturate at `u64::MAX`; deltas saturate at 0. Neither wraps.
7. The gate is data, not policy: it does not decide which kinds a platform
   *should* produce. The bench supplies that list per scenario.

## 2. API map

| Item | Signature | Semantics |
|---|---|---|
| `FallbackKind` | enum, `#[repr(u8)]`, discriminants 1-9 | Closed taxonomy. `Other(&'static str)` is the escape hatch and compares by text |
| `FallbackKind::NAMED` | `[FallbackKind; 9]` | Named kinds in discriminant order |
| `FallbackKind::index` | `fn() -> Option<usize>` | 0-8 for named, `None` for `Other` |
| `FallbackKind::name` | `fn() -> &'static str` | Lowercase token, e.g. `cpu-mips`; `Other` returns its token |
| `FallbackKind::telemetry_key` | `fn() -> Option<&'static str>` | `NVHWD-fallback-<name>` for named; `None` for `Other` |
| `Telemetry::new` / `default` | `fn() -> Telemetry` | Epoch 0, all counters 0, nothing observed |
| `Telemetry::record` | `fn(&self, FallbackKind)` | One event, from any thread |
| `Telemetry::record_n` | `fn(&self, FallbackKind, u64)` | `n` events; `n == 0` is ignored and proves nothing |
| `Telemetry::snapshot` | `fn(&self) -> Snapshot` | Per-counter point-in-time copy; quiesce before exact totals |
| `Telemetry::reset` | `fn(&self)` | Zero counters, epoch += 1, keep calibration evidence |
| `Telemetry::reset_calibration` | `fn(&self)` | Clear observed set; counters and epoch untouched |
| `Telemetry::epoch` | `fn(&self) -> u64` | Current epoch |
| `Snapshot::empty` | `fn() -> Snapshot` | All-zero snapshot, epoch 0 |
| `Snapshot::count` / `total` / `is_clean` | read-only | 0 for absent kinds; total saturating |
| `Snapshot::was_observed` / `observed_kinds` | read-only | Calibration evidence in this epoch |
| `Snapshot::entries` | iterator of `(FallbackKind, u64)` | Only non-zero kinds, kind order |
| `Snapshot::record` / `record_n` | `fn(&mut self, ...)` | Build a snapshot by hand (tests, shim replay) |
| `Snapshot::nonzero` | `fn(&self) -> Option<FallbackHits>` | Typed failure payload |
| `Snapshot::delta_since` | `fn(&self, &Snapshot) -> Snapshot` | Saturating difference; observed set is window-scoped |
| `HardwareOnlyGate::new` | `fn(&[FallbackKind]) -> Self` | Required kinds, de-duplicated, order kept |
| `HardwareOnlyGate::check` | `fn(&self, &Snapshot) -> Result<(), GateError>` | Counter rule only |
| `HardwareOnlyGate::require_instrumented` | `fn(&self, &Snapshot) -> Result<(), GateError>` | Calibration rule only |
| `require_instrumented` (free fn) | `fn(&Snapshot, &[FallbackKind]) -> Result<(), GateError>` | Same rule without building a gate |
| `HardwareOnlyGate::certify` | `fn(&self, &Snapshot) -> Result<(), GateError>` | Both; counters first |
| `RunReport::start` | `fn(&Telemetry) -> Self` | Baseline snapshot |
| `RunReport::end` | `fn(&mut self, &Telemetry) -> &mut Self` | End snapshot; may be refreshed |
| `RunReport::delta` | `fn(&self) -> Option<Snapshot>` | `None` before `end` |
| `RunReport::verdict` | `fn(&self) -> Result<(), GateError>` | Fail on any delta > 0, reset, or missing end |
| `RunReport::verdict_with` | `fn(&self, &HardwareOnlyGate) -> Result<(), GateError>` | Verdict plus calibration evidence at the end snapshot |
| `GateError` | enum | `Fallbacks`, `Uninstrumented`, `NoRequirements`, `Incomplete`, `ResetDuringRun` |
| `FallbackHits` | struct | `hits()`, `total()`, `kinds()`, `Display` |

### Why `verdict_with` uses the end snapshot, not the delta

Calibration and measurement cannot overlap: the event that proves a probe
alive is itself a fallback, so a run that both proves instrumentation and
measures zero is impossible. The supported sequence is calibrate -> `reset()`
-> measure. `reset()` keeps the observation set, so the end snapshot carries
the proof while the delta stays clean. The delta's own observed set is
window-scoped on purpose and is a diagnostic ("did this workload touch the
kind?"), not the certification input. Two tests pin this:
`verdict_with_uses_calibration_evidence` and
`window_observed_excludes_pre_run_kinds` (`tests/run_report.rs`).

## 3. Source evidence

Kinds are not invented; each maps to at least one scanned site. Full table in
`docs/SOFTWARE-PATHS.md`; the mapping that matters for review:

| Kind | Sites | Evidence |
|---|---:|---|
| `CpuMips` | 1 | `NVMTLDevice.m:4978`, body `:4522-4561`, env `NVMTL_CPU_MIPS` at `:4648` |
| `CpuResolve` | 1 | `NVMTLDevice.m:2456`, body `:4492-4520`, env `NVMTL_CPU_RESOLVE` at `:4686` |
| `CpuDetile` | 3 | `NVMTLGsp.m:1626-1631`, `:1658-1663`, `:1692-1706`; CPU BL loop `:232-...` |
| `CpuCopy` | 7 | `NVMTLDevice.m:4897-4902`, `:4931-4936`, `:5271-5272`; `NVMTLGsp.m:1595-1600`, `:1708-1711`, `:2428-2433`; `NVAccelerator.cpp:1027-1028` |
| `CpuTextureUpload` | 2 | `NVMTLDevice.m:818`, `:822`, `:869-872` |
| `CpuClip` | 1 | `NVMTLRender.m:139-158`, call site `NVMTLDevice.m:4045` |
| `SoftwareCursor` | 3 | `NVFramebuffer.cpp:2486-2490`; `NVDisplay.cpp:1611`, `:1658` |
| `SoftwareCompositor` | 1 (OS-side) | `NVAccelerator.cpp:1615-1623`, `NVDisplay.cpp:488-496` |
| `CpuShader` | 0 | Absent; `NVMTLRender.m:155-157` fails instead of shading on the CPU |

## 4. Shim contract

### 4.1 C ABI

This crate cannot export C symbols itself: `#![forbid(unsafe_code)]` rules out
`#[unsafe(no_mangle)] extern "C"`. The ABI below belongs in `nv-ffi` (or a new
`nvhwd-ffi`), wrapping one process-global `Telemetry`. It does not exist yet -
this is the contract, not a description of shipped code.

```c
/* kind: declared FallbackKind discriminant, 1..9 (not index(), which is 0..8).
   0 and >9 are ignored. */
void     nvhwd_record(uint32_t kind, uint64_t n);
void     nvhwd_record_other(const char *token, uint64_t n); /* [a-z0-9-], <= 32 */
uint64_t nvhwd_count(uint32_t kind);
uint64_t nvhwd_total(void);
uint64_t nvhwd_calibration_mask(void);   /* bit n = kind n observed */
uint64_t nvhwd_epoch(void);
void     nvhwd_reset(void);
void     nvhwd_reset_calibration(void);
/* 0 = certified, 1 = fallbacks, 2 = uninstrumented, 3 = no requirements,
   4 = incomplete. Returns the same text as GateError::Display in `why`. */
int      nvhwd_gate(const uint32_t *required, size_t n, char *why, size_t cap);
```

`nvhwd_record` must be safe to call from any thread and from a signal-free
driver context. It must not allocate on the hot path for named kinds; the
`Other` path allocates once per new token.

### 4.2 Counting rules

These rules keep numbers comparable between runs. Changing them is a contract
change, not a driver detail.

| Site class | One event per | Not per |
|---|---|---|
| M1 mips | `generateMipmapsForTexture:` invocation that takes the CPU path | level, slice |
| M2 resolve | render-pass resolve that takes the CPU path | sample, texel |
| G1-G6 copy/fill/detile | `nvCeCopy`/`nvCeCopy2DBL`/`nvCeCopyBLRegion`/`nvCeCopySurf`/`nvCeFill` call that takes the CPU branch | byte, row |
| M3-M5 bounce copies | copy call that bounces through CPU memory | row, exec op |
| M6/M7 uploads | `replaceRegion`/`getBytes`/`nvBLCopy` call that does the CPU repack | row, level |
| D1 display | frame presented with the CPU copy | row, frame retry |
| C1 cursor attribute | transition to "no hardware cursor" (not every query) | query |
| C2/C3 cursor calls | rejected `setCursorImage`/`setCursorState` call | pixel |
| R1 draw | `nvRenderDraw` call | triangle, vertex |
| S1 compositor | transition to software compositing (0 or 1 per boot) | frame |

Placement is immediately inside the fallback branch, after the condition and
before the CPU work, so a failed/aborted fallback is not counted as a
completed one. `docs/SOFTWARE-PATHS.md` gives the exact line per site.

### 4.3 Where the shim reports from

| Domain | Sites | Publication |
|---|---|---|
| ObjC MTL driver (user space) | M1-M7, G1-G6, R1 | counters in the process; aggregate through the `NVGspControl` user client or the bench harness |
| Kext (`NVAccelerator`, `NVDisplay`, `NVFramebuffer`) | D1, C1-C3, S1 | `setProperty` on the service, same style as `NVDisplay-hwcursor` (`NVDisplay.cpp:1591`) |

Proposed keys and types are in `docs/SOFTWARE-PATHS.md` section 5. No key is
published today.

## 5. Bench rule

A benchmark may print "hardware-only: PASS" only when **all** of these hold:

1. Calibration ran in a separate phase and `NVHWD-calibration-mask` covers
   every kind in the bench's required list.
2. `Telemetry::reset()` was called after calibration and before
   `RunReport::start`.
3. No counter delta is greater than 0 - not the total, not any single kind.
4. Start and end snapshots have the same epoch (no reset during the run).
5. `RunReport::end` was called; `verdict` is not asked earlier.
6. The required list is not empty.

Exact failure conditions, in the order the API reports them:

| Condition | Result |
|---|---|
| `end` never called | `Err(Incomplete)` -> FAIL |
| epoch changed between start and end | `Err(ResetDuringRun)` -> FAIL |
| any per-kind delta > 0 | `Err(Fallbacks(hits))` -> FAIL |
| a required kind absent from calibration | `Err(Uninstrumented { missing })` -> FAIL |
| required list empty | `Err(NoRequirements)` -> FAIL |

A frame time, percentile or fps improvement never overrides a failure. A run
that fails may be reported as "not hardware-only" with the hits and counts;
it may not be reported as PASS with a note.

Canonical sequence:

```rust
use nvhwd::{FallbackKind, HardwareOnlyGate, RunReport, Telemetry};

let tel = Telemetry::new();
// 1. calibration: deliberately provoke every required kind
tel.record(FallbackKind::CpuCopy);
tel.record(FallbackKind::CpuDetile);
// 2. start the measured window from clean counters, evidence kept
tel.reset();
let mut run = RunReport::start(&tel);
// 3. workload
run.end(&tel);
// 4. certify
let gate = HardwareOnlyGate::new(&[FallbackKind::CpuCopy, FallbackKind::CpuDetile]);
assert_eq!(run.verdict_with(&gate), Ok(()));
```

Calibration recipes per kind (what the harness has to provoke):

| Kind | Provocation |
|---|---|
| `CpuMips` | texture with `NVMTL_CPU_MIPS=1`, or an unhandled format/3D sRGB/MSAA texture, then `generateMipmaps` |
| `CpuResolve` | MSAA pass with resolve and `NVMTL_CPU_RESOLVE=1`, or a format the GPU resolve refuses |
| `CpuDetile` | block-linear texture upload/readback with the copy engine off for native615 (`NVMTL_N615_CE=0` and `NVMTL_N615_VRAM=0`, or a kernel without the copy-engine property), or both sides CPU-mapped sysmem |
| `CpuCopy` | buffer blit/fill on the same sysmem path, or `nvaccel-ceflip=0` for the display path |
| `CpuTextureUpload` | `replaceRegion`/`getBytes` on a block-linear or private-linear texture |
| `CpuClip` | one v1 draw through `nvRenderDraw` |
| `SoftwareCursor` | query `kIOHardwareCursorAttribute`, or drive `setCursorImage` with the HW cursor gate off (`nvdisp-hwcursor=0`) |
| `SoftwareCompositor` | bench a boot where no IOAccelerator is registered before WindowServer binds |
| `CpuShader` | none exists; putting it in `required` makes every run fail, which is the intended signal until a CPU shading path exists |

## 6. Tests

`cargo test -p nvhwd` runs 43 tests: 42 integration tests across four files
plus 1 doctest. All pass on Windows (verified 2026-11-28, rustc 1.100.0,
`cargo clippy -p nvhwd --all-targets -- -D warnings` clean, `cargo fmt` clean).

| File | Tests | Names |
|---|---:|---|
| `tests/telemetry.rs` | 13 | `fresh_telemetry_is_clean`, `record_counts_per_kind`, `record_n_accumulates_per_kind`, `zero_events_do_not_prove_instrumentation`, `snapshot_total_and_entries_agree`, `snapshot_is_a_frozen_copy`, `other_kind_equality_is_text_based`, `other_texts_are_distinct_counters`, `reset_zeroes_counts_and_bumps_epoch`, `reset_keeps_calibration_evidence`, `reset_calibration_clears_evidence_but_not_counters`, `record_after_reset_starts_over`, `telemetry_accepts_concurrent_records` |
| `tests/gate.rs` | 13 | `clean_snapshot_passes`, `gate_lists_every_nonzero_kind_with_counts`, `gate_total_is_sum_of_hits`, `empty_requirement_list_is_rejected`, `instrumented_kind_passes`, `missing_instrumentation_fails_and_names_kind`, `instrumentation_survives_counter_reset`, `certify_requires_clean_counters`, `certify_requires_instrumentation`, `certify_passes_when_both_hold`, `other_kind_appears_in_gate_error`, `free_require_instrumented_matches_the_gate_method`, `duplicate_requirements_are_deduplicated` |
| `tests/run_report.rs` | 11 | `clean_run_passes`, `fallback_during_run_fails`, `baseline_is_excluded_from_delta`, `verdict_before_end_is_incomplete`, `verdict_detects_reset_during_run`, `delta_is_saturating_and_never_underflows`, `window_observed_excludes_pre_run_kinds`, `verdict_with_uses_calibration_evidence`, `end_can_be_refreshed`, `verdict_with_reports_fallbacks_before_instrumentation`, `incomplete_wins_over_instrumentation` |
| `tests/kinds.rs` | 5 | `named_kinds_are_unique`, `telemetry_keys_are_unique_and_prefixed`, `index_roundtrip_for_named_kinds`, `other_kind_has_no_slot_or_key`, `names_are_stable_lowercase_tokens` |
| `src/lib.rs` doctest | 1 | the calibrate -> reset -> measure -> certify example |

Coverage of the requested behaviours:

| Requirement | Test(s) |
|---|---|
| recording / resume (counts, totals, `Other`) | `record_counts_per_kind`, `record_n_accumulates_per_kind`, `snapshot_total_and_entries_agree`, `other_*` |
| gate pass/fail with typed kinds and counts | `clean_snapshot_passes`, `gate_lists_every_nonzero_kind_with_counts`, `gate_total_is_sum_of_hits`, `other_kind_appears_in_gate_error` |
| delta correctness across resets | `reset_zeroes_counts_and_bumps_epoch`, `record_after_reset_starts_over`, `delta_is_saturating_and_never_underflows`, `verdict_detects_reset_during_run` |
| required-kind instrumentation | `missing_instrumentation_fails_and_names_kind`, `instrumentation_survives_counter_reset`, `verdict_with_uses_calibration_evidence`, `empty_requirement_list_is_rejected`, `free_require_instrumented_matches_the_gate_method` |
| `Other(&str)` equality | `other_kind_equality_is_text_based`, `other_texts_are_distinct_counters` |
| thread safety | `telemetry_accepts_concurrent_records` (8 threads x 1000) |

## 7. Gaps

- **No shim, no ABI.** The crate is a library plus rule. Nothing calls it from
  ObjC/C yet; section 4.1 is the required surface, not shipped code.
- **No key publishing.** User-space MTL counters need a kernel channel to
  reach IORegistry. Not implemented, not assumed.
- **The driver is not hardware-only today.** The inventory lists 18 driver
  sites; the crate will (correctly) fail any bench that runs through them.
  Removing/gating them is separate work.
- **`docs/COVERAGE.md` has no `nvhwd` row.** This lane may only write
  `crates/nvhwd/**`, `docs/PORT-nvhwd.md` and `docs/SOFTWARE-PATHS.md`, so the
  ledger row is left for the lane that owns it.
- **No instrumentation test for the ObjC sites.** The shim does not exist, so
  nothing yet asserts that each inventoried line actually calls `record()`.
  A source-scan test (like the key-table scan in `nvprobe`) is the natural
  follow-up once the shim lands.
- **No explicit CI entry, but none is needed.** `scripts/ci.ps1` runs
  `cargo test --workspace` and `cargo fmt --all -- --check`, so this crate is
  picked up automatically; no step list was edited under this lane's write
  restriction.
- **`SoftwareCompositor` cannot be certified from driver code.** S1 is a
  probe/bench observation; a run that loses the accelerator after boot is not
  detected by a boot-time check.
- **Counting granularity is a choice, not a measurement.** Section 4.2 fixes
  one event per invocation so numbers are comparable; it is not a bandwidth
  metric and must not be reported as one.
- Line numbers age with the source export; re-scan before trusting them.
