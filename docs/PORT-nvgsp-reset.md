# PORT: nvgsp-reset

Hardware-free port of the `NVGspControl` reset / sleep-wake / FBSR ordering:
`gpuReset`, the auto-reset policy, the PCIe FLR decision, the S3 quiesce and
resume decision tree, `resetForResume`'s keep/drop list and the `srStep_` state
machine.

- Crate: `crates/nvgsp-reset`
- Sources (read-only): `C:\hw\src\drivers\nvidia-metal-drivers-macos`
  - `NVGspControl/NVGspControl.cpp` (line numbers below are the 2026-11-28 export)
  - `NVGspControl/NVGspControl.hpp` (members, `resetGeneration()`)
  - `NVGspCore/NVGspLifecycle615.hpp` (handle constants only; see section 6)
  - `NVGspCore/NVGspBooterUnloadBlob.hpp` (reused through `nvgsp-fw`)
- Dependency: `nvgsp-fw` (path), for `WprMeta`, `radix_layout`,
  `UNLOAD_AD10X` and `parse_booter_load`. No other dependency.
- Host: Windows 11 Pro x86_64, rustc 1.100.0, edition 2024.
- Verification: `cargo test -p nvgsp-reset` -- **138 tests, 0 failed**;
  `cargo clippy -p nvgsp-reset --all-targets` -- no warnings from this crate
  except the pre-existing `NoteGpuEvent` variant-name lint in `src/event.rs`
  (untouched by this work); `cargo fmt -p nvgsp-reset -- --check` -- clean.

No IOKit, no `unsafe`, no MMIO. Every driver action is a method on one of the
traits in `src/hw.rs`; the sequences keep the C++ statement order, including the
parts that only publish an IORegistry property, so a recording mock can compare
the complete call order.

---

## 1. Shape

The C++ is a long procedural sequence whose correctness is mostly *ordering*:
which teardown happens before the reset generation moves, whether the sink is off
before GSP-RM suspends, whether the client VRAM copy is taken while the copy
engine still runs, and which resume path (SR or re-boot) is tried first. Porting
the register writes would add hardware without adding information; porting the
order makes the order testable.

`Machine` (`src/machine.rs`) is the analogue of `NVGspControl` for these paths.
It borrows `State` (the members the sequences read and write) plus eight trait
objects:

| Trait | C++ counterpart |
|---|---|
| `Mmio` | `Bar0Io`, `resetPulse`, `falconPoll`, `sec2Poll` |
| `Rpc` | `userRpc`, `userRpcLarge`, `srCtrl` |
| `VramStore` | `saveVramLocked`, `restoreVramLocked`, `freeSavedVramLocked`, `vramAccess`, `kceEnsure`, `drainEnginesLocked`, `thawLocked` |
| `Booter` | `booterUnload_`, `booter_`, `gsp_`, `init_`, `FwsecStaging`, `executeBooterLoad` |
| `Pcie` | `pciFlr`, `pciBusReset`, `armInterrupts`, `setBusMasterEnable` |
| `Gpu` | channel teardown/drop, `videoDropLocked`, `arenaDropAllLocked`, `dpSetPower`, `pollStatus`, `modesetHead0`, `resetDoneFn_[]` |
| `Clock` | `clock_get_uptime`, `IOSleep`, `IODelay`, `thread_call_enter[_delayed]` |
| `Properties` | `IOService::setProperty` |

`State` mirrors the C++ member names (`gpu_resets`, `gen_end`, `reset_busy`,
`sr_suspended`, `reset_retries`, ...) so a reviewer can diff it against
`NVGspControl.hpp`. Tests drive all eight traits from one `Rig`
(`src/mocks.rs`) that pushes every call and every property into a single ordered
`Vec<Event>`. The same `Rig` carries the shared fault-injection table
(section 3.1), so any one call can be failed without editing the sequence.

---

## 2. Source map

### 2.1 `gpuReset` (`src/gpu_reset.rs`)

| Source | Rust | Status |
|---|---|---|
| `:17392-17397` preconditions (outside, then inside `lock_`) | `reset_preconditions`, `ResetRejected` | full |
| `:17401-17406` claim `resetBusy_`, `noteGpuEvent("reset start")`, publish `reset-busy` | `gpu_reset` step 2/3 | full |
| `:17407` `resetPrivateDiagnostic_ = gpuResets_ == 0 && nvram` | step 4 | full |
| `:17408` `clientChannelsTeardown()` **before** the generation moves | step 5 | full (RM frees deferred) |
| `:17409-17413` `++gpuResets_` plus the three own-channel properties | step 6 | full |
| `:17419-17422` `saveVramLocked(false, true)`, kept on retry | step 7 | full |
| `:17423-17449` mechanism decision, soft unload or FLR/bus reset | step 8, `flr::ResetMechanism` | full (register work deferred) |
| `:17450-17453` `unloadFailures_` and its property | step 8 tail | full |
| `:17454-17461` `srSuspended_ = sleeping_ = false`, ring stalls, `gr-hung`/`ce-hung` | step 9 | full |
| `:17462` `resetForResume()` | step 10 | full (see 2.4) |
| `:17463-17468` `resetDriven_ = true`, `thread_call_enter(resumeCall_)`, queue failure | step 11 | full |

Teardown order: client channels (RM) -> generation bump -> client VRAM copy ->
FIFO-off/FBSR/unload (or the hardware reset) -> ring-stall reset ->
`resetForResume` (IRQ, video, channels, thaw, display) -> deferred resume. Video
and the client-channel *bookkeeping* die inside `resetForResume`, exactly as the
C++ does.

### 2.2 `resumeDriveCallout` (`src/resume.rs`)

| Source | Rust | Status |
|---|---|---|
| `:6206` `resumeAbort_` early return (no cleanup) | `resume_drive` guard | full |
| `:6207-6208` `resumeActive_`, `resume-drive` | step 2 | full |
| `:6216-6224` `restage`, `restoreQueues`, `resume-restaged`/`-queues` | step 3 | full |
| `:6226-6238` `executeBoot`, one 1 s retry, `grPersistent_ = false` | step 4 | full |
| `:6240-6250` `polls < 900`, 200 ms, stop on phase 32/33 | step 5 | full |
| `:6253-6262` phase read, modeset on 33, `resume-polls`/`-code` | step 6 | full |
| `:6267-6277` `resetRetries_` (clear on persistent GR, +1 max 2) | step 7 | full |
| `:6286-6300` client VRAM restore, `kceEnsure`, skipped/had-copy order | step 8 | full |
| `:6301-6309` second generation step (`genEnd_`), `client-generation` | step 9 | full |
| `:6310-6317` `noteGpuEvent("resume end phase ...")` | step 10 | full (same format string) |
| `:6318-6322` `resetBusy_ = false`, `resetDoneFn_[4]`, `reset-busy` | step 11 | full |
| `:6323-6328` release `resumeActive_`, schedule the 1 s retry | step 12 | full |

### 2.3 Auto reset (`src/autoreset.rs`)

| Source | Rust | Status |
|---|---|---|
| `:17478-17490` `nvgsp-autoreset` == `"1"` only | `Nvram::autoreset_from_byte`, `Nvram::autoreset` | full |
| `:17493` `!autoResetCall_ \|\| resumeActive_ \|\| !enabled` | `auto_reset_gate`, `AutoResetSkip` | full |
| `:17497-17501` "one is already on its way" | `plan_auto_reset` returns `None` | full |
| `:17502` two quiet minutes reset the streak | `plan_auto_reset` | full |
| `:17504-17509` streak >= 3: skip counter, 120 s, streak = 0 | `AutoResetPlan::skipped_branch` | full |
| `:17510-17512` 30 s window: wait for its end | `AUTO_RESET_WINDOW_NS` | full |
| `:17513-17518` streak/last/`thread_call_enter_delayed` | `schedule_auto_reset` | full |
| `:17521-17526` callout counters (even on `kIOReturnBusy`) | `auto_reset_callout` | full |

### 2.4 S3 (`src/s3.rs`)

| Source | Rust | Status |
|---|---|---|
| `:6059-6089` `quiesceForSleep` | `quiesce_for_sleep` | full |
| `:6096-6198` `resumeFromSleep` | `resume_from_sleep`, `WakePath` | full |
| `:6155-6167` `PERF_GET_CURRENT_PSTATE` alive probe | `alive_probe_payload`, `ALIVE_PROBE_*` | full (28-byte layout pinned) |
| `:6336-6439` `resetForResume` | `reset_for_resume`, `RESET_FOR_RESUME_DROPS`/`_KEEPS` | full list, modelled subset |
| `:6041-6057` `srEnabledByNvram` | `Nvram::sr_from_byte` | full |
| `:5982-6010` `sleepWakeHandler` | - | deferred (IOKit ack + ReBAR) |

Quiesce order is asserted end to end: native615 invalidation -> `vramFrozen_` ->
kext-heap VRAM copy (CE still running) -> `dpSetPower(false)` -> `srSuspend` ->
`sleeping_` fence.

Resume decision tree: SR resume -> VRAM restore -> modeset; else alive probe ->
fast wake; else generation bump + `resetForResume` + deferred re-boot. The
`kIOReturnBusy` interaction is covered too: with `native615Attempted_` set,
`srSuspend` refuses (`:16601`), the sleep still completes, and the wake takes the
probe path.

`resetForResume`'s 119 dropped members and 5 kept members are data
(`RESET_FOR_RESUME_DROPS`, `RESET_FOR_RESUME_KEEPS`); the test pins the counts,
the keep set and representative members, and `reset_for_resume` applies the
members `State` carries.

### 2.5 SR / FBSR (`src/sr.rs`)

| Source | Rust | Status |
|---|---|---|
| `:16463-16477` `GspFwSRMeta`, `kSrMetaMagic`, `kFbsrMemlist` | `GSP_FW_SR_META_*`, `FBSR_MEMLIST` | full |
| `:16484-16530` `srStageBuffers` | `sr_stage_plan`, `sr_stage_buffers` | full (sizes/order) |
| `:16600-16720` `srSuspend` (`srStep_` 1..6) | `sr_suspend`, `SrStep` | full |
| `:16632-16651` FBSR memory list | `build_fbsr_memlist` | full (byte-exact) |
| `:16722-16825` `executeUnload` | `execute_unload` | full (2-attempt loop, WPR2) |
| `:16827-16908` `srResume` | `sr_resume` | full |
| `:17528-17540` `srCycle` | `sr_cycle` | full |

The step encoding is preserved: `sr-step` is 1..6, and a failed `executeUnload`
publishes `0x80 | 5 == 0x85` (`SrStep::decode`).

### 2.6 FLR / bus reset (`src/flr.rs`)

| Source | Rust | Status |
|---|---|---|
| `:723-739` `flrModeByNvram` (first byte, `'1'`/`'2'`) | `mechanism` | full |
| `:17424-17427` `flrOpt`/`busOpt` | `flr_requested`, `ResetMechanism` | full |
| `:16920` `!pci_ \|\| !flrCapable_ \|\| !pcieCapOffset_` | `flr_preconditions` | full |
| `:17038` FLR success predicate | `flr_succeeded`, `HardwareReset::succeeded` | full |
| `:17046-17070` bus-reset preconditions (bridge walk, `0xffff` control) | `bus_reset_preconditions` | full |
| `:17149` bus-reset success predicate | `bus_reset_succeeded` | full |
| `:16926-17037`, `:17073-17139` register choreography | `hw::Pcie` | deferred |

The reason the unload is skipped for both hardware modes is carried in
`ResetMechanism::runs_soft_unload` and asserted: the forced unload leaves SEC2 at
`0xbadf5620` (PriError) and the following cold boot cannot reset the GSP falcon
(`:17433-17438`).

---

## 3. What is verified

`cargo test -p nvgsp-reset` -- 138 tests:

| File | Tests | Covers |
|---|---|---|
| `tests/gpu_reset.rs` | 20 | full golden order (soft/FLR/bus), precondition table, VRAM copy kept on retry, copy-channel/retry-budget restore short-circuits, resume-call queue failure, diagnostic generation, `resumeDriveCallout` golden order, restage/snapshot fallback, boot retry, 900-poll limit, retry budget (2), abort |
| `tests/s3.rs` | 21 | quiesce golden order, SR-off, native615 refusal, lock/pci early returns, `srResume` golden order, VRAM-restore failure, alive probe, dead GSP, SR failure fallback, callout-less dead path, `resetForResume` field by field, 119/5 keep-drop table, 20 s INIT_DONE budget |
| `tests/sr.rs` | 36 | plan arithmetic and every rejection, bundled blob parse, memlist bytes, full `srSuspend` golden order, buffer reuse, forced paths, mailbox timeout, bar0 failure, 2-attempt unload, WPR2 high word, FWSEC scratch bits, `srResume` stages (no vector, FALCON_OS failure, RISC-V, display restore), `srCycle` |
| `tests/autoreset.rs` | 14 | plan table (window/quiet/streak/wrap), gate order, skip counter, disabled, pending, callout counters |
| `tests/flr.rs` | 5 | mode, precondition and success tables |
| `tests/generation.rs` | 8 | `gpuResets_ + genEnd_` arithmetic and wrap, private-channel gate, one end step per generation, `IOReturn` values, NVRAM parsing |
| `tests/failure_injection.rs` | 26 | one test per row of the failure table in 3.2, each asserting the exact final `State`, the surfaced code and the window flags |
| `tests/faults.rs` | 8 | the injector itself: ordinal selection, sticky hang, per-signature code mapping, failed/hung reads, the shared table reaching a nested mock call, every `Method` named and addressable |

The golden arrays are compared element by element (`support::assert_events_eq`)
so a failure names the first differing index, and the sub-sequences are stored as
named expectations (`expected_sr_suspend`, `expected_execute_unload_one_attempt`,
`expected_reset_for_resume_*`) that the `gpuReset`/S3 goldens embed. That keeps
the large sequences literal without duplicating 200-event vectors.

Properties the goldens pin:

- `NVGspControl-ownchannel-auto` is written **twice** on the first reset
  (`ownChannelAuto()`'s function-static publishes itself, then `gpuReset` writes
  it) and once afterwards.
- `reset-vram-skipped`/`-had-copy` are published **before** the free and
  `-restored`/`-kce` **after** it.
- `sr-unload-booter-stage` is reset per attempt while
  `sr-unload-booter-mbox0` keeps the previous attempt's mailbox when SEC2
  short-circuits the second booter call.
- The S3 dead path frees the saved VRAM twice and thaws twice (once in
  `resumeFromSleep`, once in `resetForResume`).
- `resetBusy_` stays set while a retry is pending, and `resumeDriveCallout`'s
  abort path leaves it set (the C++ has no cleanup there).
- `srSuspend` writes `NVGspControl-sr-step` only at entry and after
  `executeUnload`, so steps 2..5 are invisible in IORegistry.

### 3.1 Fault injection

`src/fault.rs` adds one `Faults` table that `Rig` clones into all eight mocks,
so a test can fail a specific call of a specific trait method without editing
the sequence under test:

- `Method` names the **37** trait methods that have a failure channel.
- `Faults::fail_nth(method, n, code)` fails exactly the *n*th call of that
  method, counting from the first rule added for it (so a rule armed halfway
  through a scenario starts at one).
- `Faults::hang_from(method, n)` is sticky from the *n*th call on: the method
  keeps returning the value that leaves the caller's wait condition false.
- Every applied fault is pushed as `Event::Fault { method, fault }` into the
  same ordered log as the action; `Faults::hits` and `Faults::delivered` count
  and record them, and `assert_faults` fails a test if a configured rule never
  fired (a rule that never fires proves nothing).

The injected `IOReturn` is mapped onto the method's own signature:

| Trait shape | `Fault::Error(code)` | `Fault::Hang` |
|---|---|---|
| `-> bool` | `false` | `false` |
| `-> Option<u32>` (`read_boot0`, `stage_sr_buffers`) | `None` | `None` |
| `-> Option<u32>` (`read32`) | `None` (no `Read32` event: the read produced no value) | `Some(0)` (a register stuck at 0) |
| `-> RpcReply` | `RpcReply::failed(code)` | `failed(kIOReturnTimeout)` |
| `-> u32` (`sr_ctrl`, `modeset_head0`) | `code.raw()` | `u32::MAX` |
| `-> RestoreOutcome` | `{restored: false, skipped: 0}` | same |
| `-> HardwareReset` | `{applied: true, done: false, vendor_ok: false, bar_ok: false}` | same |
| `-> PollReport` | `{phase: 27, init_done: false}` | same |
| `-> BooterOutcome` | `{ok: false, mailbox0: code.raw(), stage: 4}` | `{ok: false, mailbox0: 0, stage: 4}` |
| `-> VbiosPrep` | `ok = false`, `rom_shadow_ok = false` | same |
| `-> FwsecOutcome` | `{staged: false, scratch: u32::MAX}` | same |
| `-> Sec2Outcome` | all-false | all-false |

Void methods (`releaseBar0`, `freeSavedVramLocked`, `thawLocked`,
`setSrArgs`, `dropInterrupts`, `setBusMasterEnable`, `videoDropLocked`,
`clientChannelsDropLocked`, `arenaDropAllLocked`, `noteGpuEvent`, the ring
stall reset, `dpSetPower`, `resetDoneFn_`, `setProperty`) and infallible reads
(`savedBytes`, `appVersion`, `clock_get_uptime`) are deliberately not
faultable: their signature has no failure channel in the C++ either, so an
injected "failure" could only lie. `MockVram::save` reports
`saved_bytes() == 0` after a failed copy, so "failed copy with bytes saved" is
not a representable state.

A hang never blocks the test process: every wait in this crate is bounded by a
counter (`2000` mailbox reads, `900` resume polls, `4000` `INIT_DONE` polls), so
a hung device ends in `kIOReturnTimeout` / phase 27. No test sleeps in real
time; `MockClock` only advances `now_ns`.

### 3.2 Failure point -> guaranteed outcome -> recovery

Every row is backed by a test in `tests/failure_injection.rs`; `tests/faults.rs`
covers the injector itself.

| # | Failure point | Guaranteed outcome | Recovery action | Test |
|---|---|---|---|---|
| 1 | `saveVramLocked(false, true)` fails in `gpuReset` | `reset-vram-saved=false`, `reset-vram-bytes=0`, reset continues, resume skips the whole restore block | next `gpuReset` takes a fresh copy (`resetVramSaved_` stayed false) | `gpu_reset_saves_nothing_when_the_client_copy_fails` |
| 2 | `drainEnginesLocked` fails in the client-only copy | drain false, copy still succeeds (`needGr=false`) | none | `a_failed_drain_is_fatal_only_when_gr_is_needed` |
| 3 | `drainEnginesLocked` fails in the S3 kext-heap copy | `sleep-vram-saved=false`, GSP still suspended | wake proceeds without the user-heap copy | `a_failed_drain_is_fatal_only_when_gr_is_needed` |
| 4 | `clientChannelsTeardown` reports nothing freed | unobservable: state and log identical to no fault | `gpuReset` ignores the freed count | `a_teardown_fault_is_unobservable_because_the_call_has_no_error_channel` |
| 5 | `srSuspend(true)` booter unload fails after both attempts | `sr-step=0x85`, `gpu-reset-unload=kIOReturnIOError`, `unload-failures=1`, buffers kept | `resumeDriveCallout` re-boots anyway | `a_failed_soft_unload_is_counted_and_the_resume_is_still_driven` |
| 6 | `executeBoot` fails twice | 2 calls, one virtual 1 s sleep, no poll, phase 0, retry #1, `reset-busy` stays | delayed retry (+1 s) | `execute_boot_failing_twice_spends_the_retry_budget` |
| 7 | phase never reaches 32/33 | 900 polls, 180 s virtual time, no modeset, window released when no retry | poll bound, then retry/give-up | `a_phase_that_never_reaches_33_stops_at_the_poll_bound` |
| 8 | `resetDoneFn_` panics | not emulated; callbacks run before the single `reset-busy=false`, so a panic would leave `resetBusy_` and `resumeActive_` set | none in the kext (no unwind protection) | `reset_done_callbacks_fire_inside_the_busy_window` |
| 9 | FBSR memlist fails before the WPR teardown | `sr-suspend-kr=kIOReturnIOError` (memlist surfaced as `kIOReturnBadArgument`), `sr-step=3`, GSP untouched, sleep completes | wake sees `srSuspended_=false` and probes/re-boots | `quiesce_memlist_failure_keeps_the_gsp_and_the_sleep_completes` |
| 10 | booter unload fails after the WPR teardown | `sr-step=0x85`, `srSuspended_=false`, `sleeping_=false`, buffers kept | forced retry reuses buffers; wake probes | `quiesce_teardown_failure_after_the_wpr_is_a_defined_abort` |
| 11 | `srResume` fails and the alive probe fails | `WakePath::Dead`, generation +1, `resetForResume`, resume queued | cold re-boot | `sr_resume_failure_takes_the_cold_reboot_path` |
| 12 | S3 VRAM restore fails | `WakePath::SrResumeVramLost`, generation +1, arena dropped, modeset | clients see the new generation | `sr_vram_restore_failure_bumps_the_generation` |
| 13 | reset-path restore partially skips | `reset-vram-skipped=3`, `reset-vram-restored=true`, generation unchanged | missing objects skipped, clients continue | `a_partial_restore_reports_the_skip_count_and_keeps_the_generation` |
| 14 | unload attempt 1 fails | attempts=2, per-attempt stage/mbox published, step=6, suspended | attempt 2 after 1 ms + GSP reset | `unload_attempt_one_fails_and_attempt_two_succeeds` |
| 15 | both unload attempts fail | `sr-step=0x85`, not suspended, not fenced, buffers kept | defined abort; retry with `force` | `both_unload_attempts_failing_is_a_defined_abort_state` |
| 16 | FBSR memlist fails (unforced) | step 3, no BAR0 map, no suspend | caller must not treat the sleep as suspended | `fbsr_memlist_failure_is_fatal_at_step_three` |
| 17 | FBSR memlist fails (forced) | `memlist-forced=true`, continues to FBSR_INIT and the unload, step=6 | forced path completes | `a_forced_suspend_continues_past_a_failed_memlist` |
| 18 | FLR precondition false | `Flr(default)`, `gpu-reset-flr=false`, no `flr-ready`, resume still queued | resume path | `a_flr_precondition_failure_still_drives_the_resume` |
| 19 | bus-reset precondition false (no bridge) | `gpu-reset-bus-reset=false`, no `flr-ready` | resume path | `a_bus_reset_without_a_bridge_is_not_a_success` |
| 20 | FLR/bus call fails | `applied=true, done=false`, published false, no `flr-ready` | resume path | `a_failed_flr_or_bus_call_publishes_false_and_no_ready_flag` |
| 21 | FLR/bus verify-after fails | published false, no `flr-ready` | resume path | `a_flr_that_ran_but_failed_verification_is_not_a_success` |
| 22 | auto-reset streak exhausted | `autoreset-skipped+1`, 120 s delay, streak=1 | one more try after two quiet minutes | `streak_exhaustion_skips_waits_and_publishes` |
| 23 | auto-reset quiet window | 1 s delay, streak restarted, skip counter untouched | normal schedule | `a_quiet_two_minutes_restarts_the_streak` |
| 24 | auto-reset suppressed | `NoCallout`/`ResumeActive`/`Disabled`/`AlreadyScheduled`, no counter change | none | `every_skip_reason_leaves_the_window_untouched` |
| 25 | auto-reset callout with a failing unload | callout returns success, counters published, reset queued | same reset path | `the_callout_counts_a_reset_even_when_the_unload_fails` |
| 26 | resume callout cannot be queued | `resetBusy_=false` but `resetDriven_=true` (stale) | none: reported in 3.4 | `a_resume_that_cannot_be_queued_leaves_reset_driven_behind` |
| 27 | `resumeAbort_` set | callout returns without touching anything, `resetBusy_` stays | none (kept from the C++) | `a_resume_abort_keeps_the_window_closed` |

### 3.3 Window invariants

`tests/support/mod.rs::Window` is the table of flag combinations a top-level
call may leave, checked after every failure scenario by `assert_window`:

`(reset_busy, reset_driven, resume_active, resume_abort, sleeping)`

| Window | Flags | Extra assertions |
|---|---|---|
| `Idle` | `(f, f, f, f, f)` | no sleep in flight |
| `ResetQueued` | `(t, t, f, f, f)` | `!srSuspended_`, `!vramFrozen_` |
| `RetryPending` | `(t, f, f, f, f)` | `!vramFrozen_` |
| `Aborted` | `(t, f, f, t, f)` | — |
| `Sleeping` | `(f, f, f, f, t)` | `vramFrozen_` |
| `SrSuspended` | `(f, f, f, f, t)` | `srSuspended_`, `!vramFrozen_` (no S3 copy) |
| `ColdRebootQueued` | `(f, f, f, f, f)` | `!vramFrozen_`, `!srSuspended_` |
| `QueueFailed` | `(f, t, f, f, f)` | documented defect, 3.4 |

`assert_global_invariants` additionally enforces, after every scenario:

- `!resumeActive_` — every top-level call releases it;
- `sleeping_ -> (vramFrozen_ || srSuspended_)` — there is no bare sleep fence;
- `srBuffersReady_ -> srMeta_.busAddress() != 0`;
- `srStep_` is 0, 1..=6, or `0x80 | 1..=5` (never `0x86`/an undefined abort);
- `restoreVramLocked(false)` never reports `restored` together with
  `skipped > 0` (the S3 call is all-or-nothing).

### 3.4 Invariants the current model cannot meet

These are real, reproduced by a test, and reported rather than smoothed over:

1. **A resume that cannot be queued leaves `resetDriven_` set.** `gpuReset`
   sets `resetDriven_ = true` before `thread_call_enter(resumeCall_)` and
   clears only `resetBusy_` when the call cannot be queued, so the driver is
   left with `resetBusy_ == false`, `resetDriven_ == true` and no callout
   (`Window::QueueFailed`, test
   `a_resume_that_cannot_be_queued_leaves_reset_driven_behind`). The next
   unrelated resume would then believe it came from a reset and spend the
   reset retry budget on it.
2. **`resumeAbort_` leaves the window closed with no owner.** The C++ has no
   cleanup on that path, so `resetBusy_` stays true and no callout is pending
   (`Window::Aborted`, test `a_resume_abort_keeps_the_window_closed`). The port
   keeps it because changing it would change the source behaviour.
3. **The client-channel teardown has no error channel.** A failed
   `clientChannelsTeardown()` is indistinguishable from "freed nothing"; the
   port cannot propagate a failure the C++ signature never had (test
   `a_teardown_fault_is_unobservable_because_the_call_has_no_error_channel`).
4. **A panic in `resetDoneFn_` cannot be contained.** A kext has no unwind
   protection, so a panicking callback leaves `resetBusy_` and `resumeActive_`
   set. Not emulated; the ordering that makes the consequence true is pinned
   by `reset_done_callbacks_fire_inside_the_busy_window`.
5. **S3 cannot represent a partial restore.** `restoreVramLocked(false)` is
   all-or-nothing, so "partially skips" is only testable on the reset path
   (`restoreVramLocked(true)`); the invariant helper rejects an S3 call that
   would claim both.

---

## 4. `nvgsp-fw` reuse

| Item | Where |
|---|---|
| `nvgsp_fw::WprMeta` | `sr::sr_stage_plan` input (`gsp_.metadata()`) |
| `nvgsp_fw::wpr::radix_layout` | `srStageBuffers` data/table sizing |
| `nvgsp_fw::UNLOAD_AD10X` (41 592 B) | `sr::unload_view` |
| `nvgsp_fw::parse_booter_load` | `sr::unload_view` |

`unload_view()` is asserted against the blob: image 40 704 B, two 384-byte
signatures, patch location 20 496, fuse 1, engine 1, ucode 3, one app. Those are
the values the driver's `booterUnload_` object carries; the port never embeds a
second copy of the blob.

`NVGspLifecycle615.hpp` is **not** covered by `nvgsp-fw` (only the five handle
constants exist, in `nvgsp-gsp::abi`). This crate therefore does not build or
decode lifecycle messages: `srCtrl` and the unload RPCs go through
`hw::Rpc::sr_ctrl` / `user_rpc` with the handle words read from `State`
(`internal_client`/`internal_device`/`internal_subdevice`). Copying
`buildRootClient615`/`decodeAlloc615`/`memoryProbeRange615` here would duplicate
work that belongs in `nvgsp-fw`/`nvgsp-gsp`; see section 6.

---

## 5. Deliberate deviations

1. **Unsigned underflow/overflow fails closed.** `srBytes` and `fbsrBytes` use
   `checked_*`; the C++ would wrap and then fail `radixLayout`. A wrap cannot
   produce a usable layout, so `SrStageError::SrBytesUnderflow` / `Overflow` is
   reported instead. Documented on the enum.
2. **`ownChannelAuto()`'s function-static is per-`State`.** In the kext it
   survives `stop()`; here a new `State` starts at `None` again. The observable
   double property write is preserved.
3. **`resetForResume` mutates the modelled subset.** The complete drop/keep list
   is data; members the port does not model are still listed.
4. **`grPersistent_` and `postInitPhase_` are inputs.** They are written by
   `pollStatusLocked`'s chain, which is outside this lane; `resume_drive` and
   `sr_resume` read them from `State` and the tests set them explicitly.
5. **`lk`/`ulk` are not modelled.** Each trait call is treated as atomic; the
   ordering between calls is what the port guarantees. The same applies to
   `userRpcOutstanding_`/`pingOutstanding_`, which quiesce clears but no modelled
   path reads.
6. **`noteGpuEvent` strings.** `"reset start"` and the reconstructed
   `"resume end phase {phase} gr-persistent {0|1} retry {0|1}"` use the same
   format as the C++ (`:6312`), verified literally in a golden.
7. **`sr_stage_plan` sizes are returned, not allocated.** `StageSrBuffers` is one
   trait call carrying the plan, so the allocation order inside
   `srStageBuffers` is not observable. The four published sizes are.

---

## 6. Deferred (hardware / other lanes)

| Area | Why | Where it lives |
|---|---|---|
| `pciFlr` register sequence: six BAR cells, PCIe Device Control FLR bit + 2000 ms poll, 200 ms settle, BAR readback, PMCSR D0, MSI address/data save/restore, command `0x2\|0x4`, 30 x 100 ms vendor/device re-read | config-space MMIO | `hw::Pcie::flr` |
| `pciBusReset`: provider walk to class `0x060400`, bridge control `0x3E` bit 6, 2 ms + 500 ms | config-space MMIO | `hw::Pcie::bus_reset` |
| `resetPulse`, `falconPoll`, `sec2Poll` bodies | register timing | `hw::Mmio` |
| `executeFwsecFrts` (FRTS/SB command, DMA transfers, mailbox) | falcon DMA | `hw::Booter::fwsec_sb` |
| `executeBooterLoad` (WPR2 carve, ucode load, `booterStage`) | falcon DMA | `hw::Booter::execute_booter_unload`/`_load` |
| `enableRomShadow` + PROM read + `parseVbiosFwsec` + `kBoot0`/fuse reads | VBIOS; parsers already in `nvgsp-fw::vbios` | `hw::Booter::prepare_vbios` returns the parsed-sized result |
| `userRpc` continuation split, `waitRpcSlotLocked(6000)`, 4 KiB reply copy, MSI drain | messaging | `hw::Rpc` |
| `saveVramLocked`/`restoreVramLocked` chunk allocation and CE pushes, `drainEnginesLocked`, `ceCopyBatchLocked`, `kceEnsure` | DMA | `hw::VramStore` |
| `clientChannelsTeardown`'s `clientChannelFreeRm` and `releaseGpuMemLocked` | RM lifecycle | `hw::Gpu::client_channels_teardown` |
| `videoDropLocked`, `clientChannelsDropLocked`, `arenaDropAllLocked` | object teardown | `hw::Gpu` |
| `executeBoot` internals (FWSEC/FRTS, booter load, `GMCAPI` chain), `pollStatusLocked` phases | boot chain | `hw::Booter::execute_boot`, `hw::Gpu::poll_status` |
| `stop()` (the "keep the two in sync" counterpart of `resetForResume`) | object teardown, not reset | not ported; the list is in section 2.4 |
| `sleepWakeHandler` (`acknowledgeSleepWakeNotification`, ReBAR re-program on `HasPoweredOn`) | IOKit PM | caller |
| `NVGspLifecycle615.hpp` builders/decoders (`buildAlloc615`, `buildRootClient615`, `decodeAlloc615`, `memoryProbeRange615`, ...) | not in `nvgsp-fw`; belongs there | `nvgsp-fw` (open) |
| `kMaxArenaCtx`/`kMaxMem` slot limits, `vramSavedBytes_` cap (4 GiB), portable-copy chunking (`nvgsp::evictChunks`) | allocation policy inside the deferred save | `hw::VramStore` |

---

## 7. Open questions for review

1. `srSuspend` still writes `NVGspControl-sr-step` only at start and after
   `executeUnload`, so steps 2..5 are invisible in IORegistry. That is the C++
   behaviour; the port keeps it and the tests assert exactly two writes.
2. `resumeDriveCallout`'s abort path leaves `resetBusy_` set. The port keeps that
   (and tests it), but it is a plausible wedged-clients bug in the kext.
   Reproduced and classified in 3.4 item 2.
3. `native615Attempted_` makes `srSuspend` return `kIOReturnBusy` on every sleep
   after a Metal client ran, which also disables the kext-heap VRAM copy. If
   `nvgsp-sr` is on, `quiesceForSleep` still publishes `sleep-vram-saved` for a
   copy that `srSuspend` never used. Ported as-is; flagged because it changes
   what S3 preserves.
4. `resetForResume` clears `dispInstOffset_` and `internalClient_` but not
   `srMeta_`/`srBuffersReady_`; a re-boot that reuses SR would need them
   re-staged. No code path does that today (SR is per sleep), but the state
   machine allows it.
5. `srResume`'s display-restore loop and its `sr-fifo-on` RPC are not fatal:
   a failed restore only publishes `sr-disp-restored = false`. Kept, and pinned
   by a test.
6. `gpuReset`'s resume-queue failure leaves `resetDriven_` set with no callout
   pending (`:17463-17468`). The port keeps the source order; the consequence
   and the test are in 3.4 item 1. This is a candidate fix in the kext, not in
   the port.
7. `srSuspend`'s memlist failure is surfaced as `kIOReturnBadArgument` even
   when the underlying page read failed with a different code (the injected
   `kIOReturnNoMemory` never reaches the caller). Faithful to the C++
   `memlist == nullptr` branch, but it loses attribution; see row 9/16 of 3.2.
