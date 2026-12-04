# Port: `nvaccel`

Pure logic from `NVAccelerator` — the RTX 4080's IOAcceleratorFamily2 kext — as
a dependency-free Rust crate (`crates/nvaccel`).

Status: **ported and host-tested, NOT hardware-validated.** 121 tests pass on
Windows (`cargo test -p nvaccel`, rustc 1.100.0, edition 2024, plus
`cargo clippy --all-targets` clean). Nothing in this crate calls IOKit, maps
memory, writes a register or issues an RPC, so it makes no claim about what the
GPU or IOAcceleratorFamily2 does with these values. The measured behaviour it
encodes was last verified by the C++ kext on the real hardware, not by this port.

## 1. What is in the crate

| Module | Contents |
|---|---|
| `gate` | `accel.enable` + `NVAcceleratorGo` launch sequence with phase-33 / `gr-persistent` prerequisites and the 120×2 s / 15×2 s / 3×20 s retry policy, the crash-guard marker, the kernel launcher, the 60 s boot-hold contract, the 17-step `start()` order and the display-machine framebuffer retry |
| `agdc` | `vendor_doDeviceAttribute`: byte-exact 0x1 / 0x3 / 0x711 / 0x921 / 0x925 / 0x980 / 0x2001 replies, the 15 documented 0x711 sub-answers, the administrator override table and the 0x8000 cursor entry |
| `flip` | `statsSubmit`/`statsCopy`/`statsPublish` pacing maths, 256-entry rings, late/empty/skipped classification, pending-transaction age, vblank accounting, copy-engine retry policy, ring-progress generation checks, surface LRU, copy-row clamping, `NVGspFlipCopy` builder, and the single publish path for 30 keys |
| `stamp` | stamp records and GPU VA window, accept/cancel/retire ordering, the 3 s lost-stamp watchdog, stamp masks, poll cadence, vblank/reset/stamp client slots, the task→client table, the client generation gate |
| `props` | every property / NVRAM / platform-call / service key in `NVAccelerator.cpp` with its type and disposition, and the `start()` publication |
| `ports` | the IOKit / IOAcceleratorFamily2 trait boundary |
| `mock` | recording `AcceleratorPort` with injectable answers |
| `clock` | nanosecond `Clock` trait and a virtual clock for tests |

`#![forbid(unsafe_code)]`, no dependencies, no allocation on any decision path
(the mock and the test buffers allocate). Unlike `nvgsp-display`, this crate is
`std`, because its consumers are the property log and the AGDC reply buffers, not
a kernel staticlib; see §5.

## 2. Source map

### `NVAccelerator/NVAccelerator.cpp` (2,550 lines)

| Lines | Symbol | Disposition |
|---|---|---|
| 41-68 | `NVStampRec`, `NVAccelEventMachine::writeStamp` | `stamp::{StampRec, write_stamp}` (+ magic check) |
| 123-143 | `scheduleFbRetry` / `fbRetryCallout` | `gate::FbRetry` (2 s × 90, `FbLog`) |
| 240-271 | `kTxnColor`/`kTxnDirty`, `unorm16` | deferred (§7, gamma path) |
| 347-373 | pacing/counter fields | `flip::Presenter`, `PacingStats`, `FlipQueue`, `CopyEnginePolicy`, `VblankAccount` |
| 392-398 | `isTransactionComplete` | `flip::FlipQueue::pending_complete` (>100 ms reads complete) |
| 498-519 | `surfaceMap` | `flip::SurfaceLru` (6 slots, strict `<` LRU pick) |
| 540-548 | `onVblank` | `stamp::StampDelivery` + documented "kick the flip callout" step |
| 551-643 | `statsReset`/`statsSubmit`/`statsCopy`/`statsPublish` | `flip::{PacingStats, Presenter::publish}` (30 keys, source order and types) |
| 647-685 | `flipCallout` | `flip::FlipQueue` (take/skip/render-wait/async) + `Presenter::note_presented` |
| 687-699 | `ringProgress` / `ringsPassed` | `flip::rings_passed`, `flip::seq_reached` |
| 703-716 | `renderDone` | boundary: `testEventUnlocked` on the family event machine |
| 739-764 | `setupVsync` | `flip::VblankAccount::setup` |
| 766-785 | `waitVblank` | `flip::VblankAccount::{begin_wait, finish_wait}` (20 ms, `>64 && 2t>w`) |
| 787-834 | `flipOnCopyEngine` | `flip::CopyEnginePolicy` (+ `flip::flip_copy`) |
| 862-909 | `mapFramebuffer` | boundary: aperture mapping; the pitch/geometry validation is documented, not ported |
| 911-939 | `applyPostGamma` | deferred (§7) |
| 941-1006 | `submitTransaction` | `flip::FlipQueue::submit` + `Presenter::note_submit` + the 4 ms backstop constant |
| 1010-1039 | `copySurface` | `flip::plan_copy` (clamp chain) |
| 1183-1215 | `setProperties` (AGDC overrides) | `agdc::Overrides::apply_admin_update` (all-or-nothing, empty clears) |
| 1217-1240 | `applyOverride` | `agdc::Overrides::{set, apply}` (power-of-two slots, `0x196c-8` limit, zero-then-copy) |
| 1242-1404 | `vendor_doDeviceAttribute` | `agdc::{Agdc::dispatch, vendor_info, gpu_capability, flag_word, framebuffers, fb_flag, build_711_sub, sub_bit}` |
| 1540-1569 | `okCallout` | deferred (§7: `probeAccelerator`/`requestProbe` are family calls) |
| 1571-1678 | `start` | `gate::{start, START_SEQUENCE, StartInputs, StartOutcome}`, `props::publish_start_properties` |
| 1680-1705 | `stop` | ordering documented; thread-call teardown is IOKit-side |
| 1919-2025 | `NVAccelLauncher` | `gate::{LauncherGate, LauncherAction, LaunchOutcome}` (1 s poll, 4 result texts) |
| 2028-2100 | `NVExecKernelCommand`, `NVAccelChannel` | deferred (§7: needs `IOAccelFIFOChannel2`) |
| 2116-2198 | `NVAccelCommandQueue::processSegmentKernelCommand` | `stamp::{generation_check, TaskClients}` (error 10, tag routing) |
| 2200-2227 | `nativeStart` | deferred except the `nvgsp-stamp-register` failure rule (§7) |
| 2233-2265 | `stampIrq` / `checkStamps` | `stamp::StampBook::observe`, `gpu_unavailable` consumers |
| 2389-2397 | `kickStampPoll` | `stamp::PollArm::kick` |
| 2401-2422 | `beginNativeStamp` / `recordNativeStamp` | `stamp::StampBook::{begin, record}` |
| 2424-2445 | `retireCanceledStamps` | `stamp::StampBook::retire` |
| 2448-2510 | `pollCallout` | `stamp::{PollArm, StampBook::watchdog}`, `STALL_WATCHDOG_NS` |
| 2513-2534 | `noteTaskClient` / `clientForTag` | `stamp::TaskClients` (128 rows) |
| 2542-2550 | `NVAccelEventMachine::init` | documented: the stamp base must be set before signalling |

### Headers and the NVGspControl side (context)

| File / lines | Disposition |
|---|---|
| `AGDC.hpp` (39) | `AppleGraphicsDeviceControl` vtable context only; no type is ported |
| `IOAF2.hpp` (698), `IOAF2Pipe.hpp` (65) | read for `signalStamp`, `setStampBaseAddress`, `getStamp`, `writeStampCommand`, `isTransactionComplete` and `IOAccelDisplayPipe`'s 40 slots; nothing is ported (vtable/offset behaviour stays in the shim) |
| `module.cpp` (12) | kext boilerplate, not ported |
| `Info.plist` (87) | `KEXT_BUNDLE_VERSION` is an input (`gate::StartInputs::version`) |
| `NVGspControl.cpp` 1060-1267 | boot hold (`bootHold_`, 60 s cap, `releaseBootHold(reason)`), `NVGspControl-agdc-711` cursor entry → `gate::BootHold`, `agdc::cursor_711_entry` |
| `NVGspControl.cpp` 1985-2024, 2040-2076 | stamp mask bit (`kVecCeNs ? 2 : 1`), vblank snapshot-then-unlock delivery → `stamp::{StampDelivery, VblankSlots::snapshot}` |
| `NVGspControl.cpp` 2135-2424 | the 13 platform functions, their argument layouts and their refusals → `ports::{PlatformCall, StampRegion, RingProgress}`, `props::KEYS` |
| `NVGspControl.cpp` 3805-3914 | `flipCopy` validation (version 1, rows/width non-zero, `width <= srcRow`, `width <= dstRow`) → documented in §4 |
| `NVGspControl.cpp` 6255-6344 | reset retry (`closed` at phase 33 with `gr-persistent No` gets ≤2 more tries) → documented, not ported (reset lane) |
| `NVGspControl.cpp` 16170-16209 | phase/`gr-persistent`/`ready` publication → the gate's inputs |
| `NVGspControl.cpp` 17615-17704 | CPU-ordered stamp queue (`kStampQ`, `stampAdvanceLocked`, `stampDeliverMask_ \|= 1`) → already ported in `nvgsp-fifo`; this crate only consumes the *accelerator* side |
| `NVGspControl.hpp` 475-514, 1040-1089 | `kMaxVblankClients = 4`, `kStampCtxOff`, `kStampBytes`, `stampFn_`, `stampDeliverMask_`, `kStampQ`, `PendingStamp` → `stamp::{MAX_VBLANK_CLIENTS, STAMP_CTX_OFF, STAMP_BYTES}` |
| `NVGspControlUserClient.cpp` 900-949 | `accelGo` (publishes `NVAcceleratorGo`, sets `NVGspControl-accel-go`) → `gate::LaunchSequence` success path |
| `tools/nvaccel/nvaccel-go.sh` (77) | the userspace gate: file test, 120×2 s, 15×2 s, 3×(20 s alarm, 5 s), marker handling → `gate::{LaunchSequence, CrashGuard}` |
| `tools/nvaccel/nvaccel_go.c` | selector 32 → `gate::LaunchSequence::SendGo` |

**Totals:** ≈3,450 source lines read in `NVAccelerator/` (2,550 + 698 + 65 + 39 +
12 + 87), ≈1,195 lines of `NVGspControl.c(pp)`/`.hpp`/user-client and shell
script read for the contract, and 4,657 lines of non-test Rust in this crate
(including 1,100+ doc-comment lines), 2,281 lines of test code, 121 tests.

## 3. Golden values asserted by the tests

| Area | Values |
|---|---|
| AGDC 0x1 | `u32 0x10000` @0, `"NVIDIA"` @4, `(0x10de<<16)\|0x2704` @0x24, `1` @0x28, size 0x2c |
| AGDC 0x921 | `1`@0x08, `0x400000500`@0x1c, `0x500`@0x44, `0x40000000000`@0x50, `1`@0x84, size 0xb0; only bytes 0x08/0x1d/0x20/0x45/0x54/0x84 non-zero |
| AGDC 0x980 | mask `2` ×4 for one display, `6` ×4 for two, `n` at 0x20..0x30, **0x30 overwritten with `nfb_`** (0 with no display), provider @0x34, tokens @0x3c/0x44 |
| AGDC 0x711 sub 0x1 | `0x500000001`@0x08, `0x800000000`@0x18, `0x30300`@0x2c, `-1.0f,1.0f`@0x30 |
| AGDC 0x711 sub 0x2 | count 1, flags 5, plane mask 1, `0x8000000000`@0x18 (type 0x80 at 0x1c), `0.0f,1.0f`@0x2c, `1024`@0x34 |
| AGDC 0x711 sub 0x10 | height **before** width (2160 @base+8, 3840 @base+0xc), max = mode, `0x10000`@base+0x18, bases 0x28 and 0x1b0 |
| AGDC 0x8000 cursor | `[1, 0, 0x10000, 1, 64, 64, 64, 64]` (32 bytes at reply offset 8) |
| Pacing | intervals 15/25/40 ms → late20 2, late33 1; submit gaps 16/14/20 ms → avg 16.67 ms; latency 5/4/15/35 ms |
| Ring | 259 copies: index 0 ← entry 256 (interval 267 ms, latency 257 ms), index 3 ← entry 3 (14 ms), `ring_head == 259` |
| CE backoff | 33rd consecutive failure with 0 successes arms `retry_at = copies + 256`, clears `fails`; 8 logged failures |
| Vblank | 65 timeouts with 1:1 success ratio disables at the 65th; 2:1 stays on through 200 |
| Stamp VA | `0x104000000 + 0x29F0000 = 0x1_069F_0000`, region `0xF000`, `stamp_va(1) = ...004` |
| Gate | 120 chain reads = 119 sleeps = 238 s; 15 gr reads = 30 s; `go_alarm_at = now + 20 s` |
| Boot hold | `arm @0` → cap fires at exactly 60 s; release wins over the cap |

## 4. Deliberate divergences and preserved quirks

1. **`IoReturn` is an enum, not a number.** The source compares `kIOReturn*`
   constants and publishes them as `UInt32`. Only two values are stated in the
   source (`0` and `0xe00002c7`, the latter in a comment at line 1247), so
   `IoReturn::raw()` returns `Some` for those and `None` for the rest. Property
   values that would carry an unknown code publish `ports::UNKNOWN_IORETURN`
   unless the shim supplies the real number
   (`CopyEnginePolicy::set_last_error_raw`, `Presenter::set_gamma_last_raw`).
   This is the one place where the port cannot be byte-identical without
   inventing IOKit constants, and it is explicit rather than silent.
2. **AGDC 0x980/0x711 return tokens, not pointers.** `filtered_doDeviceAttribute`
   converts `IOService *` to registry IDs before the reply reaches user space. The
   crate writes opaque `u64` tokens supplied by the caller (`FramebufferSet`,
   `Token`).
3. **Two "copies" counters, kept apart.** `copies_` (the pipe's own count, which
   drives `ceRetryAt_ = copies_ + 256` and the "every 1024" format log) and
   `stCopies_` (what the pacing ring publishes) are separate fields, as in the
   source; `Presenter::note_presented` advances both in the source's order
   (`copySurface` then `statsCopy`).
4. **Preserved source bug/quirks.**
   * 0x980: the five `u32 = n` writes are followed by `u32(0x30) = nfb_`, so with
     no framebuffer offset 0x30 reads 0 while the masks still say one display.
   * 0x925: the reply buffer is *not* zeroed, only offset 8 is written; index
     `== count` is accepted (`idx <= max`).
   * 0x711: the whole 0x196c request is echoed back first, and the sub-answer only
     overlays its own fields; `idx < max` uses `max = nfb_ ? nfb_ : 1`.
   * 0x711 sub 0x8000 from the driver itself is *count 1 + zeros*; the cursor
     entry arrives through the override (`"32768"`), which the crate models as
     `agdc::cursor_711_entry` plus `Overrides::apply` zeroing bytes 8..0x196c.
   * `recordNativeStamp` refreshes the progress timestamp against the **old**
     `submitted` value, before advancing it.
   * `retireCanceledStamps` refuses a CPU write while a newer *accepted* stamp
     exists, even if all earlier work is complete.
   * The poller increments `pollIdle_` on the disarming iteration too (5 after 4
     looks).
   * `statsCopy` only samples latency when `submit_at != 0 && now > submit_at`
     and only samples an interval when `last_copy != 0 && now > last_copy`, so a
     same-timestamp copy produces no sample at all.
5. **The gate is split from the side effects.** `LaunchSequence` returns an
   `Action` (`SleepUntil`, `SendGo`, `GoTimedOut`, …) and the harness performs it;
   this mirrors the shell script's control flow one-to-one, including the
   20 s `alarm` around each `nvaccel_go` and the stale-marker fix (0.180.11: a
   stale `/var/db/nvaccel.pending` must not skip the accelerator).
6. **`gr-persistent` is best effort.** The shell waits at most 15 × 2 s and then
   proceeds; the crate keeps that asymmetry (`Prereq` is fatal, `GrPersistent` is
   not).
7. **`std`, not `no_std`.** The crate's outputs are property logs and 0x196c
   reply buffers; the mock needs owned records. The decision types themselves
   allocate nothing.
8. **`props::KEYS` scope is `NVAccelerator.cpp`.** Keys that only exist on the
   `NVGspControl` side (`NVGspControl-post-init-phase`, `-ready`, `-boot-hold`,
   `nvgsp-boothold`, `NVGspControl-vblank-clients`) are documented in
   `gate`/`stamp` as context and deliberately excluded from the table.

## 5. What stays in the shim (hardware / family boundary)

Declared by `ports::AcceleratorPort` (the complete list of side effects this
crate can cause):

* `start` / `stop` (`IOGraphicsAccelerator2::start`, object allocation, AGDC
  attach/register).
* `publish` / `remove` (`setProperty`, `removeProperty`) and the read side
  (`read_number`, `read_flag`, `read_nvram_flag`, `agdc_711_override`).
* `register_vblank` / `unregister_vblank` / `register_stamp` (slot search in
  NVGspControl).
* `submit_flip` (`nvgsp-flip-copy`).
* `ring_progress`, `stamp_region`, `boot_hold_release`, `gamma_set`.

Deliberately **not** modelled, because the source reaches them with raw pointer
arithmetic or they are pure IOKit mechanism:

* `IOAccelEventMachine2` at `IOGraphicsAccelerator2 + 0x380` and the fence
  machine at `+0x390`; `testEventUnlocked`, `signalStamp`, `getStamp`,
  `setStampBaseAddress`, `notify_fences`.
* `IOAccelDisplayPipeTransaction2 + 0x38`/`+0x48` (colour tables and dirty bits)
  and `+0x60` (the event the transaction waits on).
* `IOFrameBuffer::getApertureRange` / `createMappingInTask` cache modes,
  `IOSurface::getMemoryDescriptor`/`getBytesPerRow`/`getAllocSize`.
* `IOLock`, `thread_call_*`, `IOSleep`, `clock_interval_to_deadline`.
* `IOAccelFIFOChannel2::submitCommands`, `IOAccelCommandQueue`, the
  `IOAccelSegmentResourceList` allocation.
* `IOAccelSharedUserClient2` passthrough for connect type `'NVGP'`.
* `NVGspKernelSubmit` marshalling and `nvgsp-submit-stamp` admission.

## 6. Deferred list

Keys (in `props::KEYS` with `Disposition::Deferred` and a reason):

| Key | Why |
|---|---|
| `PerformanceStatistics` | merged from the family's dictionary every second; that merge and the timer are IOKit-side |
| `Device Utilization %` | member of the above |
| `Renderer Utilization %` | member of the above |
| `Tiler Utilization %` | member of the above |
| `vramUsedBytes` | member; needs `NVGspControl-mem-vram-bytes` |
| `vramFreeBytes` | member; needs `VRAM,totalMB` |
| `In use system memory` | member; needs `NVGspControl-mem-sys-bytes` |
| `Temperature(C)` | member; fed by `nvgsp-gpu-temp` |
| `NVAccelerator-alive-60s` | the 60 s callout also calls `probeAccelerator` and `requestProbe` (family calls) |
| `NVAccelerator-native` | set by `nativeStart` (channel bring-up) |
| `NVAccelerator-em-missing` | decision needs the family's event-machine pointer |
| `NVAccelerator-em-stampbase-ptrs-count` | value is four family-internal words at +0x20/+0x28/+0x30 |

Behaviour deferred:

1. `NVAccelChannel` / `NVAccelCommandQueue` submission (segments, `dwords`,
   flags, `NVGspKernelSubmit`, `submitCommands`, `setEventStamp`). The
   *generation gate* that precedes it is ported (`stamp::generation_check`).
2. `applyPostGamma` / `unorm16` / the gamma hash cache and `nvgsp-gamma-set`
   upload. The counters that publish it exist (`Presenter::gamma_*`), the table
   conversion does not.
3. `okCallout`'s reprobe (`IOFramebuffer::probeAccelerator`,
   `IOGraphicsAccelerator2::requestProbe`) and the `nvaccel-reprobe` switch.
4. `statCallout` / `sampleCallout` / `withUtilization` / the `setProperty`
   override that merges `PerformanceStatistics`.
5. `mapFramebuffer`'s aperture validation except `plan_copy`'s clamps, and the
   cache-mode choice (sysmem vs write-combined).
6. `populateAccelConfig` field values, `NVAccelTask`'s IORangeAllocator, the
   `NVAccelResource`/`MemoryMap`/`VidMemory`/`SysMemory` overrides.
7. New-user-client plumbing for `'NVGP'` (`IOAccelNVGspSharedClient`), including
   `tag_` generation.
8. `stop()`'s thread-call teardown and `free()`'s release order (only documented).
9. The reset lane: `NVGspControl`'s ≤2 retries after a phase-33 reset without
   `gr-persistent`, and `NVAccelDisplayPipe::onResetDone`/`restoreCallout` (the
   last-frame restore). `BootHold`, `ring_progress` and `ResetSlots` are the
   accelerator-side pieces and are ported.
10. `Info.plist`'s personality (`IOResourceMatch`, `IOProviderClass`) and the
    kext version string beyond passing it in.

## 7. Tests (121)

| Module | Tests | Covers |
|---|---:|---|
| `gate` | 19 | disabled without the file, 120×2 s chain wait (exact 238 s), ready→poll-now, 15×2 s best-effort gr wait, go alarm + 5 s backoff + third-attempt success, stale marker, launcher texts and 10 000 polls, fb retry 90, boot-hold cap/release/ordering, 17-step start order, start failure cases, region-size gate, cadence constants |
| `agdc` | 24 | 0x1/0x3/0x921/0x980/0x925 byte-exact goldens (incl. the 0x30 quirk and the un-zeroed 0x925 reply), 0x711 echo + overlay, all 15 subs handled once, unknown subs, idx/max gate, short input, wrong sizes, cursor entry, override table (power-of-two slots, size limit, all-or-nothing, zero-then-copy), GSP override fallback, log budgets |
| `flip` | 31 | classification boundaries (20/33 ms strict), 4-step golden sequence, zero-gap/zero-latency rules, 259-entry ring wrap and clamps, reset, queue skip/interval/100 ms, CE 33-failure backoff and success reset, vblank disable at 65 (1:1) and stay-on (2:1), signed sequence wrap, `rings_passed`, surface LRU (hit, first-eviction-slot-0, 6 slots), `plan_copy` five clamp paths, `flip_copy`, full 30-key publish order/types, foreign pipe, gamma counters, unknown-IOReturn sentinel |
| `stamp` | 30 | window VA and region check, magic, signed helpers, engine bits, mask accumulate/clear, accept/track/busy, stale values, progress refresh order, cancel→retire (three orderings), submitting exclusion, watchdog (not due / delayed / forced with the family's assigned floor), unavailable predicate, vblank slots (4, no dedupe, ref match, snapshot), stamp/reset slots, poll cadence and disarm, task table (128 cap, per-task/tag, close), generation gate |
| `props` | 7 | no duplicates, source list ↔ rows both ways, published/deferred disjoint, `start()` publication set and dict members, published types |
| `mock` | 5 | recording, last-write-wins, vblank bound, flip result repetition, injected reads |
| `clock` | 2 | conversions, virtual clock monotonicity |
| `tests/source_keys.rs` | 3 | re-scans `NVAccelerator.cpp` (15 call prefixes) and asserts every key found has a row **and** is in `SOURCE_KEYS`; every row is Published/Consumed/Deferred with a reason; a log format string is not mistaken for a key |

The scanner test skips (with a message) when `NVAccelerator.cpp` is absent, so
the crate still tests on a machine without the source tree; the hand-extracted
`props::SOURCE_KEYS` list is checked unconditionally.

## 8. Unresolved

1. **No hardware or kext run.** The port has never driven a real `start()`, an
   AGDC query from IOPresentment, a flip or a stamp. Whether these answers still
   satisfy WindowServer/CoreDisplay is unproven here; the reference is the C++
   kext's last verified session.
2. **Only two `IOReturn` numbers are stated by the source.** §4.1 explains the
   sentinel; a shim that publishes `-ce-last-err`/`-gamma-last` must pass the real
   numeric code or accept `0xffffffff`.
3. **The AGDC 0x711 layouts are transcriptions, not a specification.** Field
   names (`maxFrames`, `nonAtomicPeriod`, …) come from comments; the byte offsets
   and values are exact, the semantics are the C++'s.
4. **0x980 pointer semantics** depend on `filtered_doDeviceAttribute` converting
   tokens to registry IDs; the crate only produces the token slots.
5. **Gate timing is derived from the shell script**, not from a run: 120 polls,
   119 sleeps and 238 s assume the script's `sleep 2` after every failed read.
6. **`props::KEYS` completeness is limited to `NVAccelerator.cpp`.** Keys the
   accelerator reads through NVGspControl-only paths are listed as context, so a
   key introduced in `NVGspControl.cpp` alone will not appear.
7. **`start()`'s ported body is the decision order, not the calls.** `gate::start`
   calls `port.start` and publishes the four keys; the other 13 steps are
   documented as `START_SEQUENCE` and left to the shim. A shim that follows a
   different order is not detected by the tests.
8. **`docs/COVERAGE.md` was not updated** (this lane may only write
   `crates/nvaccel/**` and this file). The row is:
   `nvaccel | NVAccelerator/ (2550 + 698 + 65 + 39 + 12 + 87), NVGspControl stamp/vblank/boot-hold/flip sections | 3450 (source read) / 4657 (Rust) | 121 | ported (host-tested)`.
9. **Other lanes' crates appear concurrently** under `crates/`; a workspace-wide
   `cargo test` can transiently fail to load a member that is still being
   written. `cargo test -p nvaccel` was re-run to green from the real workspace.
