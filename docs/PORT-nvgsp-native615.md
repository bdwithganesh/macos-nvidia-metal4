# PORT: nvgsp-native615

Pure state machine of the native615 runtime that Metal and VideoToolbox use:
the sixteen owned client slots, the `runClientGr615` phase ladder, the
RC-vs-MMU-notice attribution and cancel rules, the PMU clock/boost gates, and
the VAS/PTE mapping plans.

- Crate: `crates/nvgsp-native615`
- Sources (read-only): `C:\hw\src\drivers\nvidia-metal-drivers-macos`
  - `NVGspControl/NVGspIsolation615.inc` (3011 lines)
  - `NVGspControl/NVGspClientGr615.inc` (1049 lines)
  - `NVGspControl/NVGspNative615.inc` (486 lines)
  - `NVGspControl/NVGspFault615.inc` (167 lines)
  - `NVGspControl/NVGspControl.cpp` (18174 lines; native615 sections only)
  - `NVGspControl/NVGspControl.hpp` (client fields, gates)
  - `NVGspCore/NVGspFault615.hpp` (169)
  - `NVGspCore/NVGspClientGr615.hpp` (176)
  - `NVGspCore/NVGspExternalVas615.hpp` (95)
  - `NVGspCore/NVGspMmu615.hpp` (27)
  - `NVGspCore/NVGspLifecycle615.hpp` (161)
  - `NVGspCore/NVGspVideo.hpp` (216)
  - `NVGspCore/NVGspGrBlob615.hpp` (89)
- Host: Windows 11 Pro x86_64, edition 2024, rust-version 1.85.
- Verification: `cargo test -p nvgsp-native615` -> **89 passed, 0 failed**;
  `cargo clippy -p nvgsp-native615 --all-targets -- -D warnings` -> clean.
- No dependencies, no `unsafe` (`#![forbid(unsafe_code)]`), `no_std`, no
  allocation, no MMIO, no DMA, no IOKit, no RPC.

The crate answers, for one observed input, *what would the C++ decide and what
code would it return*. The shim owns the lock, the register reads/writes, the
DMA buffers and the RPC transport; it passes their results in as plain values
(`CancelRegs`, `FaultQueueHeader`, `Observation`, `AllocEnv`, ...).

---

## 1. Source map

| Source | Lines | Rust | Status |
|---|---|---|---|
| `NVGspIsolation615.inc` `nativeClient615` (slot claim, owner, rollback) | 551-627 | `slot::SlotTable` | full |
| `nativeClient615CallerMemory` | 629-638 | `slot::SlotTable::owned_slot` + `ClientSlot::buffer_live` | decision only |
| `nativeClient615Close` | 640-668 | `slot::SlotTable::{close_begin,close_finish}` | full |
| `nativeClient615Dispatch615` preconditions | 675-761 | `gate::dispatch_gate`, `slot::ClientSlot::dispatchable` | preconditions only |
| `nativeClientMemory615` op 0/1 VA plan | 1066-1209 | `vas::alloc_plan` | plan only |
| `recoverOwnedFault615` attribution/cancel/hang policy | 1371-1508 | `fault::FaultTracker::{attributed_cancel,attributed_burst}`, `gate::recovery_gate` | policy full |
| `nativeIsolation615` op gates (6, 8-17) | 1-241 | `gate::{isolation_gate,teardown_gate,video_gate,cancel_gate,recovery_gate,owned_recovery_gate}` | full |
| `runClientGr615` phase/step machine | 1049 lines | `stage::{Stage,ClientPhase,PhaseMachine}` | full for stages/preconditions |
| `runClientGr615` RPC/MMIO bodies | 1-1049 | - | deferred (shim) |
| `nativeRuntime615` observation and staleness | 7-76 | `gate::{Observation,ObservationVerdict}`, `RuntimeGates::runtime_needs_invalidation` | full |
| `initializeNative615` stage ladder | 78-360 | `stage::BootstrapStage` | codes only |
| `nativeCompute615` counters/fence expectations | 362-486 | `ExpectedObservation` | observation only |
| `NVGspFault615.inc` non-replayable registration preflight | 4-81 | `fault::{non_replayable_plan,FaultQueueHeader}` | sizing/validation |
| `NVGspFault615.inc` replayable registration | 85-118 | `fault::replayable_plan` | sizing |
| `NVGspFault615.inc` snapshot | 120-167 | `fault::{FaultQueueHeader::pending,decode_record}` | full |
| `NVGspControl.cpp` `noteGpuBusy`/`nativeControl615` | 4490-4539 | `boost::{boost_allowed,boost_transmits}` | full |
| `NVGspControl.cpp` `clockSample615` | 4541-4586 | `boost::{decode_clock_samples,interpret_clock_reply}` | full |
| `NVGspControl.cpp` `boostCallout` | 4588-4608 | `boost::boost_request` | native path |
| `NVGspControl.cpp` MMU notice handling | 8417-8442 | `fault::FaultTracker::on_notice` | full |
| `NVGspControl.cpp` RC handling | 8582-8636 | `fault::FaultTracker::on_rc` | full |
| `NVGspControl.cpp` `kMmuFaultQueued` counter | 8725-8734 | `FaultTracker::queued_event` | full |
| `NVGspControl.hpp` slot fields/gates | 552-603 | `slot::*`, `gate::RuntimeGates` | full |
| `NVGspControl.hpp` fault counters | 726-734 | `fault::FaultTracker` | full |
| `NVGspFault615.hpp` record/queue/plans | 1-169 | `fault::*` | full |
| `NVGspClientGr615.hpp` layout/constants/PTE page rule | 1-175 | `vas::*`, `slot::*` | full |
| `NVGspExternalVas615.hpp` owned tree | 1-95 | `vas::{external_tree_tables,external_tree_bytes,external_layout}` | full |
| `NVGspMmu615.hpp` VID/SYS PTE | 1-27 | `vas::{encode_vid,encode_sys}` | full |
| `NVGspLifecycle615.hpp` `MemoryParams615`/`VaspaceParams615` | 22-48 | `vas::WindowParams` | field mapping |
| `NVGspVideo.hpp` `videoEngine` table | 23-55 | `slot::{VideoEngine,video_engine}` | full |
| `NVGspGrBlob615.hpp` layout inputs | 8-55 | `vas::GrLayoutInput` | inputs only |

### Coverage numbers

Measured with `Get-Content <file> | Measure-Object -Line`:

| File | Total lines | Read | Ported (decision/validation) |
|---|---:|---:|---:|
| `NVGspIsolation615.inc` | 3011 | 815 | ~610 |
| `NVGspClientGr615.inc` | 1049 | 1049 | ~300 |
| `NVGspNative615.inc` | 486 | 486 | ~135 |
| `NVGspFault615.inc` | 167 | 167 | ~120 |
| `NVGspControl.cpp` | 18174 | 560 | ~170 |
| `NVGspControl.hpp` | 1194 | 120 | ~55 |
| `NVGspFault615.hpp` | 169 | 169 | 169 |
| `NVGspClientGr615.hpp` | 176 | 176 | ~145 |
| `NVGspExternalVas615.hpp` | 95 | 95 | 95 |
| `NVGspMmu615.hpp` | 27 | 27 | 27 |
| `NVGspLifecycle615.hpp` | 161 | 120 | ~30 |
| `NVGspVideo.hpp` | 216 | 70 | ~20 |
| `NVGspGrBlob615.hpp` | 89 | 89 | ~30 |
| **Total** | **25 014** | **3943** | **~1906** |

"Read" is the union of the line ranges actually opened in this pass (not the
whole file); "ported" counts only lines whose logic is reproduced as code.
RPC marshalling, register programming, DMA and property publication are not
counted even where the surrounding function was read.

---

## 2. Slot lifecycle (16 slots)

`slot::SlotTable` reproduces `nativeClient615` operations 0/1/2/3 and
`nativeClient615Close`:

1. **Create** (`operation 0` plain, `3` caller-buffer):
   - a connection that already owns a slot gets `kIOReturnBusy` (one slot per
     connection);
   - the scan skips a slot with an owner **or a buffer owner**;
   - `client615Owners_`/`client615BufferOwners_` are claimed before the
     unlocked transaction; `CreateGrant` reports the slot and whether a
     verified record was cleared;
   - a verified record is `attempted && tornDown && stage 13 && status 0 &&
     !live`, and is not cleared when the runtime is busy inside that very slot
     (`busy_slot` argument).
2. **Rollback** (`abort_create`): on a failed create the owner is always
   dropped (the client is not live), but the buffer owner is dropped only when
   `!g.attempted` — a setup that reached the GPU keeps the caller pages mapped
   until the connection closes.
3. **Teardown** (`operation 1`, also close): `begin_teardown` sets
   `tornDown=true, live=false, scheduled=false`; `finish_teardown(success)`
   releases the owner and clears the GR record only for stage 13 + status 0
   (the source's `bzero(&g)` condition). Failure leaves the owner bound.
4. **Close-while-open**: `close_finish` releases a caller buffer only when
   `buffer_owner == owner && slot.owner != owner`. A failed teardown keeps
   both equal, so `orphaned=true` and every buffer stays pinned — the exact
   condition that made 0.180.108/109 panic when reversed.
5. **Query** (`operation 2`) returns stage/status/live and takes no runtime
   gate; a missing slot is `kIOReturnNotFound`.
6. **Video binding** (`operations 4/5`): engine must be 0 (NVDEC0) or 1
   (NVENC0); before the channel exists the engine may still change, after it is
   fixed; `pbWords > 0x1fffff` is stored as 0; the first NVENC0 submit sets
   `bring_up`.
7. **Reservations**: `Reservations::reuse` requires the free bit, the same
   reservation size and the same GPU epoch; `record` rejects a stale
   generation, a size mismatch and collision with root's GR physical address
   (`kIOReturnOffline`). Verified teardown returns the reservation to the free
   list only when the physical still matches.

## 3. Client GR phase machine

`stage::Stage` keeps the source's numeric codes (1-18), because they are
published as `NVGspControl-client615-stage` and stage 13 is the reuse key.

| Phase | Steps | Terminal |
|---|---|---|
| 0 setup | 1,2,3,4,5,6,7,8 | 8 |
| 1 teardown | 9,10,11,12,13 | 13 |
| 2 cancel | 14,15 (15 twice) | 15 |
| 3 post-cancel recovery | 9,10,11,12,13 | 13 |
| 4 owned cancel | 14,15 | 15 |
| 5 hang reset | 16,17,18 | 18 |
| 6 video open | none (`nvdecStage` 1-7) | - |
| 7 video submit | none | - |

`PhaseMachine::step` rejects skips, backwards moves and every repeat except
phase 2's second `step(15)`. `fail(status)` stops the machine;
`pinned()` is stage 17 after a failure (the old channel is partly freed, so the
client may not be torn down normally afterwards). `BootstrapStage` keeps the
separate `initializeNative615` ladder 1-11; `native615Stage_` 12/13 are the
compute busy/done values and are not part of that ladder.

## 4. Fault handling

### Records and buffers

- `decode_record` accepts exactly 32 bytes with valid bit 31 set; a 64-byte GMC
  notification is rejected. The field layout is the pinned `clc369.h` one.
- `non_replayable_plan` = `bytes/32 - 1` usable entries (the circular queue
  wastes one), 64 bytes to 3000 pages, no metadata.
- `replayable_plan` = pages for up to 256 entries, no metadata.
- `FaultQueueHeader::validate`: `capacity == nonReplayableBytes/32`,
  `msgSize == 32`, both pointers NULL, `capacity > 1`, `get/put < capacity`;
  `pending = (put + capacity - get) % capacity`.

### RC vs notice pairing (`FaultTracker`)

| Event | Condition | Effect |
|---|---|---|
| notice | credit exists, no other fault, `now <= absorbUntil` | consume credit, `mmuFaultEvents++`, pending untouched |
| notice | otherwise | clear credit, `noticesUnpaired++`, `pending=true`, `mmuFaultEvents++` |
| RC type != 31 | - | counted/logged only |
| RC type 31, no owned channel | - | `otherMmuFault=true`, credit cleared, one unpaired notice consumed, `pending=true` |
| RC type 31, owned channel | `noticesUnpaired>0` | consume one; when it was the last and nothing else faulted, `pending=false` |
| RC type 31, owned channel | no notice and no credit and no other fault | set one 2 s credit (`nvdecRcUnpaired=1`) |
| boot/reset | - | pairing cleared; counters cleared only by `reset()` |

A stale credit never absorbs a later notice; a foreign fault permanently
poisons the epoch (`otherMmuFault`), so an owned RC cannot clear it.

### Attribution predicates

- `attributed_cancel` (isolation op 15): exactly **one** RC since boot, engine
  1, type 31, chid equals `token & 0xffff`, fault page equals
  `(va + bytes - 0x10000) & !0xfff`, and the client is negative+external.
- `attributed_burst` (owned recovery): 1..=8 RCs since the submission, every
  one on this client's channel, last is engine 1/type 31, and pending is set.

### Cancel/ack

`plan_external_cancel` (phase 2): published size bit, 1..=8 pending, entries
fit the registered replay buffer, every record this client's instance and
valid. `plan_owned_cancel` (phase 4): any non-zero pending; zero is
`NoPending` — the source treats it as a hang and tears down instead.
`advance_cancel_get` applies the post-fence PUT, accepts at most
`entries - pending - 1` late records, validates each, and returns the GET
target; the shim then writes GET, waits `CANCEL_SETTLE_NS` (500 ms) and marks
the client cancelled.

Owned write classification uses the pinned types: read-only violation 6 for
mode 2, PDE 0 for mode 5, `accessType == VIRTUAL_WRITE`, `replayable == false`.

## 5. Clock samples and boost

- `decode_clock_samples` mirrors `clockSample615`: tail at 0, count at 12
  (clamped to 250), entries of 24 bytes from 24, GPC at +8, DRAM at +12,
  active mask at +20. `u32::MAX` is excluded from the maximum but still shown
  as the last GPC.
- `interpret_clock_reply` selects transport error, `BadMessageID`, RPC result
  or header status, and decodes only when the reply header is successful.
- `boost_request(pinned)` = `{mode 2, 3 s, 0x20800a9a}` or
  `{mode 3, 0xffffffff, 0x20800a9b}`; PSTATE is `0x20802068`.
- `RuntimeGates::native_control_ready` is the exact `nativeControl615`
  predicate: ready, not busy, GMC ready, phase 27, no fault/late/active/RPC,
  no reset, not sleeping, `sequence >= 3`, proven NAK. **It does not test
  `stopping`** (the source omits it); that difference is asserted by a test.
- `clock_sample_ready` adds `faultAttempted` because the request reuses the
  fault buffers.
- `boost_allowed` rate-limits to one request per second and allows an
  immediate retry after a refusal (`lastAbs == 0`).

## 6. VAS / PTE plans

- `validate_window` is `window()`: lifecycle owner, DMA type, exact size,
  `limit == size-1`, VA inside `[base, base+size)`, range fits, alignment,
  below 2^40.
- `external_layout` builds the fixed client layout: ring at `grVa - 4 KiB`,
  maintenance ring one page lower, caller window 2 MiB-aligned after the GR
  scratch, 16 GiB allocation window + 12 GiB wrap window, owned tree over
  `[maintVa, hi)`. It validates the PD2 span, the 64-PD1-slot bound, the 49-bit
  limit, the VAS bounds, the 72 MiB tree reserve and the tree's physical range.
- `plan_map_run` caps each leaf write at 256 pages, at the remaining 512
  entries of the leaf, and at the 10 240 recorded-leaf budget.
- `plan_query_region` validates the five 4 KiB query entries (level 8, count 0,
  exactly one match, power-of-two coverage, heap bounds) and returns the leaf,
  the table size and the page count for the current run.
- `alloc_plan` is the `nativeClientMemory615` first-fit: kind in bits 63:56
  (bit 4 = cacheable), 4 KiB rounding, 512 MiB cap, free-slot scan, 64 KiB
  alignment, overlap resolution in ascending slot order, NVDEC ring avoidance,
  `leafChunks + bytes>>21 + 2 <= 10240`, window bound, 2 MiB VRAM rounding.
- PTE encoding keeps the pinned bits: VID valid/aperture 0/privilege 5/
  read-only 6/address 32:8/kind 63:56; SYS aperture 2, VOL bit 3 clear when
  cached, read-only 6. Only kinds 0..7 are accepted.

---

## 7. Tests (89)

| File | Tests | Covers |
|---|---:|---|
| `src/*` unit tests | 13 | PTE round-trip, tree sizing, errors, a first alloc, phase/stage basics, gate basics |
| `tests/phases.rs` | 10 | golden step table per phase, terminals, drive to success, skip/backwards reject, repeated 15, stage-17 pin, bootstrap codes |
| `tests/slots.rs` | 15 | 16-slot exhaustion, per-owner busy, select/busy exclusivity, verified/unverified reuse, defensive reset, busy-slot pin, caller-buffer pin until close, close-while-open orphan, rollback, release_all, generation/collision, reserve arithmetic, video bind/submit |
| `tests/faults.rs` | 21 | record decode/fields, malformed sizes/valid bit/64-byte rejection, queue validation, buffer plans, notice/RC pairing table, stale credit, unattributed poisoning, two notices, burst rules, strict cancel attribution, cancel plans/register masking/GET advance, owned write classification |
| `tests/boost.rs` | 7 | clock decode golden/clamp/size, status selection, boost request modes, 14-row gate truth table, rate limit, submit flags |
| `tests/gates.rs` | 9 | generation mismatch across gates, sequence proof, idempotent teardown, cancel stage 7, recovery attribution, owned recovery golden, refused-slot locality, observation compare |
| `tests/vas.rs` | 14 | window accept/reject table, external layout golden and errors, map-run caps, query validation, first-fit alloc/reuse/ring/limits, kind bits, VRAM rounding, all PTE kinds, tree limits |

## 8. Deferred

1. `runIsolation615` (isolation lines 243-549): the 20-object ledger, PTE
   write order, release order and faultable/non-faultable VAS split are not
   modelled; only admission and stage/status rules are.
2. `nativeClientWrap615` (1214-1369) and the wrap window first-fit: pinned
   pages, `kClientWraps615`, `wrapLive` bitmap.
3. `nativeClientSubmit615` body (1510-1638) and `clientWaitIdle615`: fence
   arithmetic, async completion, client channel RC handling. Only the
   `flags & ~3` rule and the boost trigger are ported.
4. `detileRelease615` / `nativeDetile615` / display paths (2350-3011).
5. RPC encode/decode and reply validation: already ported in `nvgsp-gsp`
   (`buildControl615`, `decodeAlloc615`, `lifecyclePayload615`, ...); not
   duplicated here.
6. `promoteClientGrBlob615` / `buildFalconPromote*` / `ChannelAlloc615`
   validation: the 560-byte promote blob and 12-entry limits are not checked
   here; only the phase that calls them is sequenced.
7. `mmuSubmit615`, `mmuZero615`, `mmuCopyVa615`, maintenance-channel build:
   only `MEM_OP_PDB_ALL`/`MEM_OP_REPLAY_CANCEL_GLOBAL` and the cancel order are
   modelled.
8. VRAM heap: `vramHeap_.fit/insert/remove`, `vramDemote615`, `moveSlot615`,
   `promoteOne615`, `diagnosticVramReserve` generations. `AllocEnv` is supplied
   by the caller; the plan does not prove free-heap membership.
9. `recoverOwnedFault615`'s actual rebuild/teardown sequence (runClientGr615
   phases 3/4/5 side effects): policy gates ported, call ordering left to the
   shim that holds the lock and busy flag.
10. `boostCallout`'s legacy `userRpc` control-record path and the nvram pin
    flags' initialization; only the native path and request encoding are here.
11. Property keys/format (`setProperty`) and `rcAtStage` publication: keys are
    named in comments, no property encoder is provided.
12. `nativeCompute615` full compute flow (scratch offsets, QMD, packet,
    deadlines); only the expected fence/counter/PTE observation is modelled.
13. Absolute-time deadlines (`clock_interval_to_deadline`, `IOSleep`) are
    policy constants; no timer is implemented.
14. Layer-2 details below the decisions: IOMMU/SMMU, BAR0 mapping, doorbells,
    interrupts, and GC6/GC7 power transitions.

## 9. Non-goals

No source file was modified. The crate deliberately has no `std`, no
dependencies, no floating point, no allocation and no `unsafe`, so it can be
linked into the kernel-side staticlib and tested on the Windows host.
