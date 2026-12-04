# PORT: nvgsp-fifo

Pure-state port of the GPFIFO ring, fence-wait, stall-recovery and
CPU-ordered stamp scheduling core from the native NVIDIA macOS driver.

- Crate: `crates/nvgsp-fifo`
- Sources (read-only): `C:\hw\src\drivers\nvidia-metal-drivers-macos`
  - `NVGspControl/NVGspControl.cpp`
  - `NVGspControl/NVGspControl.hpp`
  - `NVGspCore/NVGspExec.hpp`
  - `NVGspCore/NVGspChannel.hpp`
  - `NVGspCore/NVGspChainWait.hpp`
- Host: Windows 11 Pro x86_64, rustc 1.100.0, edition 2024.
- Verification: `cargo test -p nvgsp-fifo` (137 test cases: 136 passed,
  1 ignored known repro, 0 failed).

No IOKit, no `unsafe`, no external crates, no hardware access. Time, register
access and ring lookup are behind traits (`TimeSource`, `Mmio`, `FenceRing`).
The crate produces the exact words, entries, sequence numbers, wait budgets and
recovery decisions the kernel produces; the caller performs the actual MMIO,
doorbell and lock operations.

---

## 1. Source map

Line numbers refer to the 2026-11-20 export in `C:\hw\src`.

### 1.1 GPFIFO entry codec

| Source | Rust | Status |
|---|---|---|
| `NVGspExec.hpp:12-16` `execSegmentValid` | `exec::exec_segment_valid`, `Segment::validate` | full |
| `NVGspExec.hpp:18-23` `execEntryHigh` | `exec::entry_high`, `entry_low`, `GpEntry::{encode,decode}` | full |

Entry layout: low dword `va & 0xfffffffc`; high dword
`((va >> 32) & 0xff) | (dwords << 10) | (flags & 1 ? 0x80000000 : 0)`.
The 21-bit length field sits at bits 30:10; bit 31 is
`NVC56F_GP_ENTRY1_SYNC_WAIT` (the source's `kExecNoPrefetch`). Bits 9:8 and the
low two bits are reserved and zero in every host-built entry.

Golden vector: pushbuffer VA `0x106990000`, 18 dwords ->
`[0x06990000, 0x00004801]`.

### 1.2 Ring / GPFIFO

| Source | Rust | Status |
|---|---|---|
| `NVGspControl.cpp:7248-7347` `submitRing` | `fence::RingScheduler::submit_host` + `ring::Ring` | scheduling half |
| `NVGspControl.cpp:4653-4848` `submitSegments` | `fence::RingScheduler::submit_segments` + `ring::Ring` | scheduling half |
| `7261-7286` PUT/GET masks and GPFIFO entry | `ring::Gpfifo`, `USERD_GP_GET/PUT` | full |
| `7228-7232` entries before GET | `Gpfifo::capture_before_get` | full |
| `7305`, `7345` slot advance | `ring::slot_align`, `commit_host_submit` | full |
| `4834-4835` segment slot/outstanding | `Ring::commit_segments` | full |

Rules reproduced:

- PB advance is `(bytes + 255) & ~255` for host submits; segment submits
  advance exactly 256 bytes.
- `bytes > pbBytes` -> `NoSpace` (`bytes = (count + 8) * 4`).
- Host drain when `pbOff + bytes > pbBytes` or (shared GR only)
  `outstanding > 384`; drain fence timeout 2 s.
- Segment drain when `pbOff + 64 > pbBytes` or `outstanding + n > 384`; drain
  fence timeout 2 s. `outstanding` is zeroed after a successful segment drain.
- GPFIFO has 512 entries and every PUT/GET update uses `& 0x1ff`.
- Host sync submission adds no outstanding entry; async adds one. A segment
  submission adds `n + 1 + coherence` (tail plus optional prologue).
- Sequence numbers are `u32` and wrap; every comparison is
  `(value.wrapping_sub(seq) as i32) >= 0`.

### 1.3 Tails

| Source | Rust | Status |
|---|---|---|
| `7267-7270` host fence tail | `tail::SemRelease::words` | full |
| `4792-4795` segment fence incl. NO-WFI | `SemRelease`, `segment_tail` | full |
| `4781` coherence head word | `IMMD_SET_REFERENCE` | full |
| `4777`, `4798-4799` 3-word prologue | `COHERENCE_PROLOGUE`, `SegmentBatch::prologue_va` | full |
| `4786-4791` GPU stamp release | `tail::GpuStamp::words` | full |

Golden vectors (GR semaphore VA `0x1069ff000`, stamp `0x1069f0040`):

```text
fence (WFI)   [0x20050017, 0x069ff000, 1, seq, 0, 0x00100001, 0x20010008, 0]
fence (NO-WFI)[0x20050017, 0x069ff000, 1, seq, 0, 0x00000001, 0x20010008, 0]
stamp         [0x20050017, 0x069f0040, 1, value, 0, 0x00100001]
coh prologue  [0x80000014, 0x2001000d, 0x70000000]
```

The NO-WFI variant differs from the default in word 5 only. The coherence head
word is prepended to the tail; the three-word prologue is written immediately
after the tail in the same 256-byte slot but its GPFIFO entry is queued first.

### 1.4 Fence waits, stalls and recovery

| Source | Rust | Status |
|---|---|---|
| `7126-7140` `waitRingSem` | `fence::wait_sem` | full |
| `7087-7123` `waitFenceSleep` | `fence::wait_fence_sleep` | full |
| `7159-7165` `stallCapUs` | `RingStall::stall_cap` | full |
| `7168-7182` `noteRingWaitLocked` | `RingStall::note`, `RingScheduler::note_wait` | full |
| `7186-7202` `ringHungLocked` | `RingScheduler::apply_hang` / `Recovery` | outputs |
| `7209-7246` `captureStallLocked` | `StallCapture`, `StallSnapshot` | data fields |
| `7147-7152` `syncRingSeqLocked` | `RingScheduler::sync_ring_seq` | full |
| `7154-7156` `stallFor` | `RingScheduler::{stall, stall_mut}` | full |
| `7442-7477` `waitFence` | `RingScheduler::wait_fence` | shared GR/CE |
| `7418-7434` `submitGrAsync` | `submit_host(async = true)` | full |
| `7327-7342` submit spin and 100 ms naps | `poll_submit_fence` | full |
| `7063-7079` `readRingSem` | `FenceRing` boundary | not ported |
| `17492+` `scheduleAutoResetLocked` | - | not ported |

Wait policy, exactly:

1. A ring that has a stall entry gets `stallCapUs` applied first: once
   `stalled` and the timeout is above 20 ms, the wait becomes 20 ms while the
   ring is `hung` or the semaphore still reads the stalled value. A moved
   semaphore restores the full timeout. Waits at or below 20 ms are never
   changed.
2. Sleepy wait (`intrArmed_ && vector armed && !inIntr_`, GR/CE only):
   50 us spin (`min(timeout, 50)`), then up to 300 us of polling in 5 us steps,
   then 200 us interruptible sleep slices. The ring is re-resolved after every
   sleep; a torn-down ring returns `RingGone` (`kIOReturnNotReady`). The timer
   starts after the 50 us head.
3. Non-sleepy wait: one loop for `timeout + 1` reads, with a 1 us `IODelay`
   after iteration 64.
4. A wait of at least 20 ms updates stall state on completion. A failed wait
   whose effective timeout was at least 100 ms asks for a stall capture.
5. `noteRingWaitLocked`: `reached` clears `stalled` only when the semaphore
   moved; an unchanged semaphore leaves it set. A failure (re)anchors
   `stalled`/`sem`/`since`; 5 s with no semaphore movement while stalled marks
   the ring hung.
6. `ringHungLocked`: GR sets `grPersistent_ = false` (channel given up, like
   after an RC), CE leaves persistence alone but `ceRing()` refuses to hand the
   ring out. Both are cleared by a reset. `Recovery` reports
   `gr_channel_dropped`, `gr_ring_handed_out` and `ce_ring_handed_out`.
7. `captureStallLocked` is rate-limited to one snapshot per 5 s, including
   `where`, boot ms, want/sem/seq/GET/PUT, the two entries before GET, the GR
   diagnostic words, arena/owner/switch fields, outstanding and MMU fault
   count.

### 1.5 Stamp queue

| Source | Rust | Status |
|---|---|---|
| `NVGspControl.hpp:1060-1068` queue fields | `stamp::StampQueue` | full |
| `17644-17676` `stampAdvanceLocked` | `StampQueue::advance` | full |
| `4758-4761` full-queue rejection | `StampQueue::pre_submit` | full |
| `4782-4785` CPU/GPU stamp choice | `select_stamp_mode` | full |
| `4837-4845` queue push and fields | `PendingStamp`, `StampQueue::push` | full |
| `2337-2343` stamp query diagnostics | - | not ported |
| `17719-17721` queue reset | `StampQueue::reset` | full |

Rules reproduced:

- 4096 entries, `% 4096` indexing, `tail - head` length, full at 4096.
- Advance is oldest-first and stops at the first entry whose own fence has not
  landed. A later completed submission never overtakes an earlier one.
- A slot whose `serial` changed (reused after close) or whose channel is gone
  completes without waiting for the new channel's sequence.
- A closing channel with a still-readable ring uses its fence; an unreadable
  ring or a non-handed-out shared ring stops the queue.
- `stampWritten_` never goes backwards: the write value is
  `q.value` only when `(q.value - stampWritten_) as i32 > 0`, otherwise
  `stampWritten_`. This also handles stamp wrap.
- A failed stamp write leaves the entry queued.
- On the 0.178.12 path, `stampAdvanceLocked` runs before the full check; a
  submission is rejected only if the queue is still full afterwards. It must
  never fall back to a GPU stamp: that could complete earlier work early.
- Stamp offset is `stampVa - (0x104000000 + 0x29F0000)`, truncated to `u32`.
  Selector-21 validation range is `[0x1069f0000, 0x1069f0000 + 0xF000)`.

---

## 2. State-machine API summary

| Type | Role |
|---|---|
| `Ring` | PB offset/capacity/VA, sequence, outstanding, GPFIFO GET/PUT |
| `Gpfifo` | 512 entries, masks, entries before GET |
| `RingScheduler` | shared GR/CE rings, stall trackers, availability, submits |
| `StallTracker` (`RingStall`) | cap, note, 5 s hang transition |
| `RingScheduler::wait_fence` | full fence wait policy and recovery outputs |
| `StampQueue` | ordered queue, advance, push, pre-submit gate |
| `VirtualClock` | deterministic `TimeSource` |
| `MockMmio` | in-memory register file with failure injection |
| `MockFenceRing` | MMIO-backed fence with time schedule, ring-gone window |
| `MockStampFence` | client slot table with live/closing/gone/unreadable states |
| `RecordingStampSink` | ordered stamp write recorder |

Every wait returns its diagnostics rather than logging them: effective timeout,
elapsed time, sleep/wake counts, note kind, hang transition, capture flag and
whether the submission's own fence cleared `outstanding`.

---

## 3. Tests

`cargo test -p nvgsp-fifo` runs 137 test cases: 58 unit tests in the modules
and 79 integration tests (78 run, 1 `#[ignore]`d known repro). The new
robustness suites are deterministic and add under 0.1 s to the run.

| File | Tests | Covers |
|---|---:|---|
| `src/exec.rs` | 9 | golden entries, 21-bit length, no-prefetch bit, VA boundaries, validation order |
| `src/tail.rs` | 10 | golden GR/CE tails, NO-WFI, stamp release, coherence tail/prologue |
| `src/ring.rs` | 13 | 256-byte slots, exact-capacity fill, wrap, outstanding gates, GPFIFO wrap/capture |
| `src/fence.rs` | 0 | policy is exercised through integration tests |
| `src/stamp.rs` | 18 | 4096 boundary, FIFO blocking, slot reuse, write failure, value clamp/wrap |
| `src/clock.rs`, `src/mmio.rs`, `src/mock.rs` | 8 | traits and mocks |
| `tests/fence_timing.rs` | 11 | 50/300/200 timing, sleeps, ring-gone, 20 ms note, 100 ms capture, naps |
| `tests/ring_submit.rs` | 11 | host submit golden, async, wrap/drain, segment CPU/GPU stamp, NO-WFI, gates |
| `tests/stall_recovery.rs` | 12 | cap, 5 s hang, GR drop, CE handout, reset, sync, capture fields/rate limit |
| `tests/stamp_order.rs` | 8 | out-of-order completions must not advance early, wrap-safe compare |
| `tests/ring_matrix.rs` | 10 | PB offsets 0/256/cap-256/cap, slot counts 1..=8, 384 gates, sequence wrap, signed semaphore compare |
| `tests/adversarial_order.rs` | 11 | reverse/duplicate/future completions, full-queue drain, stale serial, cancel after retire |
| `tests/stall_boundaries.rs` | 14 | exact 5 s boundary, re-anchor, 20 ms cap, GR/CE recovery, capture limit, t=0 regression |
| `tests/property_stamp_ring.rs` | 2 | 5,000-step fixed-seed PRNG over submit/complete/stamp; transcript replay |

Specific required scenarios:

- Golden tail vectors, including `0x00100001` vs `0x00000001`.
- Wrap-safe comparison at `u32::MAX`, across the wrap and at the half-range
  boundary (`0x7fffffff` ahead, `0x80000000` behind).
- Space accounting at exact ring capacity, 256-byte alignment, PB offset
  allowed to rest at `pbBytes`, GPFIFO PUT wrap at 511 -> 0.
- Virtual-clock stall timing: the first 20 ms wait sets the stall, subsequent
  waits cap at 20 ms while the semaphore is pinned, a moved semaphore restores
  the full budget, and 5 s of no movement hangs the ring.
- Out-of-order stamp completions: entries 1 and 2 landed while entry 0 is still
  running, and the queue writes nothing; after entry 0 lands, all three are
  written in queue order.
- Capacity matrix at every PB boundary for host and segment submissions, plus
  the 384-entry outstanding edges (`383 + 1 = 384` passes, `384 + 1 = 385`
  drains).
- Adversarial single-threaded interleavings: reverse completion, duplicate
  completion, future sequence on a non-head channel, 4096-deep queue full then
  drain, slot reuse with a stale serial, cancellation after retire.
- A 5,000-step property run with a deterministic PRNG over random host/segment
  submits, random completion order, and CPU stamps; the same seed replays an
  identical transcript.

---

## 4. Coverage

| Source | Lines read | Lines ported | Ported functions |
|---|---:|---:|---|
| `NVGspControl.cpp` scheduling sections | ~1,100 | ~460 | 12 full, 3 partial |
| `NVGspExec.hpp` | 25 | 25 | 2 / 2 |
| `NVGspControl.hpp` (Ring, RingStall, stamp queue, counters) | ~70 | ~35 | 4 structures |
| `NVGspChannel.hpp` | 297 | 0 | ABI read only; not scheduling |
| `NVGspChainWait.hpp` | 34 | 0 | status-drain policy, not FIFO |

Full ports: `execSegmentValid`, `execEntryHigh`, `waitRingSem`,
`waitFenceSleep`, `stallCapUs`, `noteRingWaitLocked`, `ringHungLocked`
(outputs), `captureStallLocked` (data), `syncRingSeqLocked`, `stampAdvanceLocked`,
`stallFor`, the CPU/GPU stamp selection.

Partial ports: `submitRing` and `submitSegments` (all ring/fence/stall/queue
bookkeeping; MMIO writes, doorbell and properties are boundaries), `waitFence`
(shared GR/CE only).

Not ported: `readRingSem`/`ringWrite`/`pramin*` hardware paths,
`clientRingLocked`/`ClientChannel` lifecycle, video engines, auto-reset
scheduling, IORegistry/log side effects, selector-21 stamp query.

Coverage is deliberately counted as source lines read and ported, not Rust
line count. The excluded lines are hardware transactions or unrelated
subsystems, not skipped scheduling logic.

---

## 5. Unresolved items and deliberate divergences

1. **Client channels.** `RingScheduler` models only the shared GR and CE rings.
   The stamp queue models client slots (`slot`, `serial`, `Complete` on reuse)
   through `StampFence`, but `clientRingLocked`, `grRingFor(owner)` and the
   per-channel `outstanding`/generation gates are not implemented. A caller
   with client channels must supply the slot table and can still use the queue.
2. **`asyncOutstanding_` global.** In the source, `submitGrAsync` increments the
   single global counter even when the submission went to a client ring. This
   crate keeps one outstanding counter per `Ring`. The shared-GR behaviour
   (drain above 384) is exact; the client-ring quirk is not reproduced.
3. **Video engines.** `waitFence` engine >= 2 and `videoMarkDeadLocked` are out
   of scope. `Engine` has `Gr` and `Ce` only.
4. **Auto reset.** `scheduleAutoResetLocked` (1 s initial, 30 s / 120 s streak
   policy) is not ported. `Recovery` reports the ring availability outputs but
   does not schedule a reset.
5. **Submit MMIO and doorbells.** `submit_host`/`submit_segments` return the
   tail words, GPFIFO entries, sequence and PB slot to write. They do not write
   PRAMIN/BAR1, ring the doorbell (`0xBB0090`), program CHRAM enable or the
   runlist internal doorbell, or read PUT back. The caller must treat any write
   failure as `kIOReturnIOError`; this crate assumes the writes succeeded.
6. **`waitFenceSleep` timer coalescing.** The kernel sleeps on a 200 us deadline
   but macOS coalesces it (observed ~3.4 ms with 1 ms slices). The virtual
   clock advances exactly 200 us per slice, so the crate models the policy, not
   the host timer latency.
7. **Busy-spin time.** `wait_sem` charges 1 us per iteration only after the
   first 64, matching `IODelay(1)`. The first 65 reads consume no virtual time;
   a 50 us head spin therefore completes at virtual t=0. Real elapsed time in
   that window is CPU-speed dependent.
8. **Arena/trust gates.** `arenaOwnsRangeLocked`, the user-client generation
   check, `waitChannelMutationLocked` and the `trusted` bypass are caller
   preconditions. `SegmentSubmit::trusted/admin` only select the documented
   gate/NO-WFI behaviour.
9. **Diagnostics.** Stall capture data is produced, but the IORegistry
   properties, `IOLog` line, Xid event journal and `seg-stage`/`seg-reject-va`
   properties are not.
10. **`NVGspChannel.hpp` and `NVGspChainWait.hpp`.** The channel-allocation ABI
    and the status-drain exit policy were read for context and constants but
    are not part of the FIFO scheduling core; nothing is claimed as ported.
11. **Selector-21 stamp query (`2337-2343`)** is a diagnostic read (queued vs
    written stamp) and is not ported.
12. **`Ring::new` capacity check.** The crate requires a positive multiple of
    256 because the slot model depends on it. All kernel ring capacities
    (`0x60000`, `0x1E0000`, client rings) satisfy this; a non-conforming ring
    returns `BadCapacity` instead of silently mis-accounting.
13. **Capture rate-limit sentinel at t = 0 (fixed 2026-11-28).**
    `StallCapture::maybe_capture` used `last_us != 0` as "a capture already
    happened", mirroring `lastStallAbs_ && ns < 5 s` in the source, so a clock
    whose first capture happened at exactly 0 accepted the next one 1 us later.
    Fixed with an explicit `captured: bool`; the regression test
    `capture_rate_limit_is_lost_when_the_first_capture_is_at_zero` now runs
    (no `#[ignore]`) and asserts the 5 s window from a t = 0 first capture.

---

## 6. Build and test

```sh
cargo test -p nvgsp-fifo
cargo clippy -p nvgsp-fifo --all-targets
```

The crate is a normal workspace member (`crates/*`) and has no dependencies.
The workspace loading is shared with the other lanes; if a sibling crate is
mid-write, `cargo test -p nvgsp-fifo` can transiently fail before compiling this
crate. The crate itself was verified in isolation during development and again
through the workspace command at handoff.

---

## 7. Robustness invariants and the tests that prove them

Every row below is enforced by a test that fails if the property is broken; the
property run (last row) checks its invariants after each of 5,000 steps.

| # | Invariant | Test | File |
|---:|---|---|---|
| 1 | Host bytes are `(count + 8) * 4` and consume one 256-byte slot for every count 1..=8 at `pb_off` 0, 256, `cap - 256` and `cap`. | `host_plan_boundary_matrix` | `tests/ring_matrix.rs` |
| 2 | Segment submissions reserve 64 bytes, wrap only when `pb_off + 64 > pb_bytes`, advance exactly 256 bytes and add `n + 1 + coherent` outstanding. | `segment_plan_boundary_matrix` | `tests/ring_matrix.rs` |
| 3 | The host drain gate is strictly `outstanding > 384`, applies to shared GR only, and a wrap drain clears only the GR counter. | `host_outstanding_gate_is_strict_and_shared_gr_only` | `tests/ring_matrix.rs` |
| 4 | The segment drain gate is `outstanding + n > 384` on GR and CE, and a successful segment drain zeroes outstanding on both. | `segment_outstanding_gate_boundary_matrix` | `tests/ring_matrix.rs` |
| 5 | A payload that exactly fills the ring is accepted; one dword more is `NoSpace`; `u32::MAX` cannot overflow into a size. | `host_submission_fills_exactly_one_ring_and_nothing_more` | `tests/ring_matrix.rs` |
| 6 | `slot_align` rounds up to 256 and saturates at `u32::MAX & ~255`; PB offsets stay aligned through every commit. | `slot_alignment_matrix` | `tests/ring_matrix.rs` |
| 7 | Capacity 0 / non-multiple-of-256 is rejected; every positive multiple of 256 is accepted. | `ring_capacity_acceptance_matrix` | `tests/ring_matrix.rs` |
| 8 | `++seq` wraps `u32::MAX -> 0`, the tail releases the wrapped value, and a semaphore that wrapped to 0 is a landed fence. | `sequence_wrap_from_u32_max_and_landing_on_zero` | `tests/ring_matrix.rs` |
| 9 | `(value - seq) as i32 >= 0` holds for every wrap offset: `0x7fffffff` is ahead, `0x80000000` is behind. | `signed_semaphore_compare_matrix_across_wrap` | `tests/ring_matrix.rs` |
| 10 | The largest segment tail (15 words) plus the 3-word prologue (72 bytes) still fits inside the last 256-byte slot. | `last_slot_fits_the_maximum_segment_tail_plus_prologue` | `tests/ring_matrix.rs` |
| 11 | Completions arriving newest-first never move the stamp queue until the oldest submission lands; then the prefix retires in queue order. | `completions_in_reverse_order_never_advance_the_queue` | `tests/adversarial_order.rs` |
| 12 | A duplicate completion is idempotent for both the ring counter and the stamp queue (no double write, no double clear). | `duplicate_completion_and_repeat_advance_are_idempotent` | `tests/adversarial_order.rs` |
| 13 | A future sequence on a non-head channel cannot jump a blocked head, even when it is far past its own queued sequence. | `future_sequence_on_a_later_channel_does_not_jump_the_blocked_head` | `tests/adversarial_order.rs` |
| 14 | A semaphore ahead of `ring.seq` is signed-reached but does not clear `outstanding`; only an exact `v == ring.seq` does. | `a_future_semaphore_does_not_clear_outstanding` | `tests/adversarial_order.rs` |
| 15 | A full 4096-entry queue rejects without writing; after half the fences land the gate advances exactly that prefix and accepts again. | `full_queue_drains_exactly_the_landed_prefix_then_accepts` | `tests/adversarial_order.rs` |
| 16 | A full queue with `grRing()` false stays rejected; it never falls back to an unordered GPU stamp. | `full_queue_without_a_handed_out_ring_stays_rejected` | `tests/adversarial_order.rs` |
| 17 | A stale serial completes on slot reuse without reading the new channel; a stamp for the new serial still waits for its own sequence. | `stale_serial_completes_while_the_reused_slot_waits_for_its_own_seq` | `tests/adversarial_order.rs` |
| 18 | Cancelling a channel after its work retired neither rewrites the stamp nor loses a later completed stamp queued for that channel. | `cancel_after_retire_does_not_rewrite_or_lose_a_stamp` | `tests/adversarial_order.rs` |
| 19 | A rewound completion never rewinds `stampWritten_`; an older stamp value is clamped to the last written value. | `a_rewound_completion_never_rewinds_the_written_stamp` | `tests/adversarial_order.rs` |
| 20 | Out-of-order host completions keep `outstanding` until the ring's own sequence is reached. | `out_of_order_host_completions_keep_outstanding_until_the_ring_seq` | `tests/adversarial_order.rs` |
| 21 | A semaphore ahead of the ring is not credited to a future async submission, which still owes a completion. | `a_semaphore_ahead_of_the_ring_is_not_credited_to_future_submissions` | `tests/adversarial_order.rs` |
| 22 | The hang transition happens exactly at 5,000,000 us without movement, one microsecond early does not, and it is reported once. | `five_second_hang_boundary_is_exact`, `scheduler_hang_boundary_matches_for_gr_and_ce` | `tests/stall_boundaries.rs` |
| 23 | Semaphore progress re-anchors both `sem` and `since_us`, restarting the 5 s window. | `progress_reanchors_the_hang_timer` | `tests/stall_boundaries.rs` |
| 24 | A reached wait clears `stalled` only when the semaphore moved; `hung` stays sticky until a reset. | `reached_wait_clears_the_stall_only_when_the_semaphore_moved`, `hung_is_sticky_until_a_reset` | `tests/stall_boundaries.rs` |
| 25 | `stallCapUs` returns the input unchanged at or below 20 ms, caps only a pinned/hung stalled ring at 20 ms, and never reads the semaphore when the answer does not depend on it. | `stall_cap_boundary_matrix_never_increases_a_timeout` | `tests/stall_boundaries.rs` |
| 26 | A hung ring caps a 1 s fence wait at 20 ms (19,936 us of virtual spin) and emits no second transition. | `a_hung_ring_caps_the_wait_at_twenty_ms` | `tests/stall_boundaries.rs` |
| 27 | GR recovery drops the channel and handout; CE recovery leaves persistence alone but stops handout; recoveries are reported once, oldest first. | `recovery_outputs_differ_for_gr_and_ce` | `tests/stall_boundaries.rs` |
| 28 | A reset clears both stall/hang trackers and restores both rings and the submit gate. | `reset_restores_both_rings_after_hangs` | `tests/stall_boundaries.rs` |
| 29 | Stall capture is rate-limited to exactly 5 s (4,999,999 us rejected, 5,000,000 accepted) and the limiter is shared by GR and CE. | `capture_rate_limit_is_exact_at_five_seconds`, `capture_rate_limit_is_shared_between_gr_and_ce` | `tests/stall_boundaries.rs` |
| 30 | The snapshot carries boot ms, want/sem/seq/GET/PUT, the two entries before GET, diagnostics, outstanding and MMU faults from the ring at the capture instant. | `capture_snapshot_records_the_ring_position_exactly` | `tests/stall_boundaries.rs` |
| 31 | The 5 s window uses wrapping `u64` arithmetic across `u64::MAX`. | `hang_window_uses_wrapping_time_arithmetic` | `tests/stall_boundaries.rs` |
| 32 | The 5 s capture window also holds when the first capture happens at exactly t = 0 (regression for the `last_us != 0` sentinel). | `capture_rate_limit_is_lost_when_the_first_capture_is_at_zero` | `tests/stall_boundaries.rs` |
| 33 | Over 5,000 fixed-seed random steps: the completion semaphore and `stampWritten_` never decrease; no stamp advances past the in-order completion watermark; `outstanding` equals the sum of live plus not-yet-drained contributions; `pb_off` stays 256-aligned and inside capacity, restarting at one slot after a wrap; every stamp is written once in queue order; GPFIFO PUT is the masked entry count. The same seed replays an identical transcript. | `random_submit_complete_stamp_traffic_keeps_every_invariant`, `the_same_seed_replays_an_identical_transcript` | `tests/property_stamp_ring.rs` |
