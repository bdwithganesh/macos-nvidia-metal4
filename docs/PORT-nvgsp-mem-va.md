# Port: `nvgsp-mem` and `nvgsp-va`

Status: both crates build and test on the Windows host with zero dependencies and
no `unsafe` (`#![forbid(unsafe_code)]`). This document is the lane's mapping and
coverage record; `docs/COVERAGE.md` is left for the lane owner to update because
this lane may only touch its own crates and this file.

Source root: `C:\hw\src\drivers\nvidia-metal-drivers-macos`.

## Files read

| File | Lines read | What was taken |
|---|---:|---|
| `NVGspCore/NVGspVramHeap.hpp` | 1-74 | `VramHeap<Cap>`: `lowerBound`, `fit`, `insert`, `remove`, `clear`, `count` |
| `NVGspCore/NVGspEvict.hpp` | 1-139 | 2 MiB chunk constant, batch size, `evictChunks`; CE builders read but not ported |
| `NVGspCore/NVGspDiagnosticVram615.hpp` | 1-44 | 615 constants, `diagnosticVramSize615`, `diagnosticVramBounds615` |
| `NVGspCore/NVGspGmcConfig.hpp` | 8-18 | `GmcFbRegion` / `GmcStaticConfig` field layout used by the bounds rule |
| `NVGspCore/NVGspArenaMap.hpp` | 1-414 | `ArenaMap`: constants, `init`/`release`, `bind`, `unbind`, `unbindOwner`, `ownerAt`, `planOwnerRemap`, LPT/chunk/slot management |
| `NVGspCore/NVGspArenaPages.hpp` | 1-64 | arena VA constants, `arenaRange`, `arenaPageVa` (mark/nextRun read, not ported) |
| `NVGspCore/NVGspResidency.hpp` | 1-118 | `ResidencyBacking`, `ResidencyTranslation`, `ArenaRemapEntry/Result`, `applyArenaRemap` |
| `NVGspControl/NVGspControl.cpp` | 1816-1824, 2892-2986, 3018-3306, 3445-3512, 3515-3634, 3656-3750, 3947-4184, 4211-4253, 4417-4466 | placement windows, arena setup/PD1, ownership predicate, `memAlloc*`, save/restore, eviction, `memFree`, `vaBindObject` |
| `NVGspControl/NVGspControl.hpp` | 719-720, 761-795, 817-829, 830-889 | `kShmChunks`, `GpuMem`, quota constants, arena context fields, owner-use table |

## `nvgsp-mem` mapping

| C++ | Rust | Status |
|---|---|---|
| `VramHeap<Cap>::lowerBound` | `heap::VramHeap::lower_bound` | ported |
| `VramHeap<Cap>::fit(start,end,bytes,out,align)` | `heap::VramHeap::fit` | ported, including the `align` power-of-two and `cand > UINT64_MAX - align` guards |
| `VramHeap<Cap>::insert` | `heap::VramHeap::insert` | ported: sorted insert, no coalescing, adjacent allowed, overlap/overflow/full rejected |
| `VramHeap<Cap>::remove` | `heap::VramHeap::remove` | ported: keyed by start address only |
| `kDiagnosticVramAlignment615/MaxRequest/Budget/Slots` | `diagnostic::DIAGNOSTIC_*` | ported |
| `diagnosticVramSize615` | `diagnostic::diagnostic_vram_size_615` | ported, returns `Option<u64>` |
| `diagnosticVramBounds615` | `diagnostic::diagnostic_vram_bounds_615` | ported, including `seen & 55`, tag/reserved/flags filters, low 1 GiB clamp, 64 MiB top margin, widest-wins/first-on-tie |
| `kEvictChunkBytes`, `kEvictBatchCopies` | `evict::EVICT_CHUNK_BYTES`, `EVICT_BATCH_COPIES` | ported |
| `evictChunks` | `evict::evict_chunks` | ported (zero/wrap/>`u32::MAX` rejected) |
| `evictObjectLocked`'s `m.bytes >> 21` | `evict::object_chunks` | ported (truncating cast retained) |
| `saveVramLocked` selection + `kSaveCap` | `evict::plan_save` | policy ported (filters, 4 GiB cap, per-object chunk counts); CE/descriptor steps not ported |
| `restoreVramLocked` readiness + skip mode | `evict::plan_restore` | policy ported |
| `freeSavedVramLocked` | `evict::clear_saved` | ported |
| `GpuMem` policy fields | `policy::VramObject` | ported as a policy view |
| `noteUseLocked` / `ownerStampLocked` | `policy::OwnerUseTable::{note_use, stamp}` + `EvictionClock` | ported: 32 slots, recycle lowest stamp, first-found owner wins |
| `evictOneLocked` victim order | `policy::select_victim` | ported: other owners first, lower owner stamp, lower object stamp, `>=` keeps current best, exclusions |
| failed `evictObjectLocked` -> `client=false` | `policy::evict_one` -> `EvictOne::Failed` | ported |
| `memAlloc` success stamping | `policy::note_allocated` | ported |
| `kMaxMem`, `kMaxAllocBytes`, `kMaxSysAllocBytes`, `kMaxWiredBytesPerClient`, `kMaxVramBytesPerClient`, `kMaxObjectsPerClient` | `quota::MAX_OBJECTS`, `MAX_ALLOC_BYTES`, `MAX_SYS_ALLOC_BYTES`, `MAX_WIRED_BYTES_PER_CLIENT`, `MAX_VRAM_BYTES_PER_CLIENT`, `MAX_OBJECTS_PER_CLIENT` | ported |
| `memAlloc` / `memAllocLocked` argument + quota gate | `quota::plan_alloc` | ported, in C++ check order (call limits, 2 MiB rounding, domain 1 bound, count/wired/VRAM quotas, domain 2 window) |
| `userMemBind` quota gate | `quota::plan_user_mem` | ported (1 GiB, 4 KiB alignment, 16384 objects, 4 GiB wired, raw byte count) |
| `vramCpuWindowEnd` | `quota::vram_cpu_window_end` | ported |
| heap end / `memInfo` heap bytes | `quota::heap_end`, `quota::heap_bytes` | ported; pre-init wrapping inputs return `None`/0 instead of the C++ wrap |
| `memAllocLocked` placement order | `quota::placement_order` | ported: above the CPU window first, then `[1 GiB, heapEnd)`; CPU objects only inside the window |
| handle = free slot + 1, 0xFFFF reserved | `quota::handle_for_slot`, `first_free_slot` | ported |
| `noteUseLocked` object stamp | `policy::VramObject::stamp` + `note_allocated` | ported |

## `nvgsp-va` mapping

| C++ | Rust | Status |
|---|---|---|
| `kArenaBase/End/PageBytes/Pages/RawOwner` | `geometry::ARENA_*`, `RAW_OWNER` | ported |
| `kBigPageBytes`, `kLpt*`, `kPteAddrMask`, `kArenaTablesBytes`, `kSpt*` constants | `geometry::BIG_PAGE_BYTES`, `LPT_*`, `PTE_ADDR_MASK`, `ARENA_TABLES_BYTES` (SPT constants omitted) | ported except SPT |
| `pteAddress`, `pdeVram` | `geometry::pte_address`, `pde_vram` | ported |
| `arenaRange`, `arenaPageVa` | `geometry::arena_range`, `arena_page_va` | ported |
| `ArenaMap::init` | `arena::ArenaMap::init` | ported (zero + optional sparse `fill16`) |
| `ArenaMap::release` | `arena::ArenaMap::release` | ported at the table/state level; owner arrays are freed by `Drop` |
| `ArenaMap::emptyPd0/emptyLpt` | `arena::ArenaMap::{empty_pd0, empty_lpt}` | ported |
| `ArenaMap::bind` | `arena::ArenaMap::bind` | ported for 2 MiB PTEs and 64 KiB LPTs, including split and rebind-over-own-mapping |
| `ArenaMap::unbind` | `arena::ArenaMap::unbind` | ported (2 MiB / LPT paths) |
| `ArenaMap::unbindOwner` | `arena::ArenaMap::unbind_owner` | ported |
| `ArenaMap::ownerAt(va, &how)` | `arena::ArenaMap::owner_at_how` / `owner_at` | ported; kinds 1/2 only (3 = SPT not ported) |
| `ArenaMap::planOwnerRemap` | `arena::ArenaMap::plan_owner_remap` | ported: count-only then journal, aliases by physical offset, holes/other owners untouched, stale VALID rejected |
| `ensureLpt` / `maybeFreeLpt` / slot bitmap | `arena` private helpers | ported |
| `ResidencyBacking` | `remap::ResidencyBacking` | ported (`valid`, `offset`, `address`) |
| `ResidencyTranslation` | `remap::ResidencyTranslation` + `Translation` | ported |
| `ArenaRemapEntry/Result`, `applyArenaRemap` | `remap::{ArenaRemapEntry, ArenaRemapResult, apply_arena_remap}` | ported, including rollback of the failed write and `RollbackFailed` |
| `arenaOwnsRangeLocked` | `ownership::arena_owns_range` | ported; object table lookup injected as a closure |
| `arenaWritePd1Locked` PDE | `geometry::pd1_pde` | encoding ported; drain/TLB/PRAMIN writes not ported |
| `installVramWindow` geometry | `windows::vram_window_plan` | table count/offsets/PD1 index ported; per-table PTE run (PRAMIN `0x200` template) not ported |
| `installSharedWindow` geometry and encodings | `windows::{shared_window_plan, shared_window_pte, shared_window_pde}` | ported |
| `kShmChunks` | `windows::SHARED_WINDOW_MAX_CHUNKS` | ported |

## Semantics pinned by golden tests

* `fit` returns the lowest aligned free address and reproduces the C++
  alignment sweep around existing ranges; the property test compares it against
  a brute-force scan of every aligned candidate in a bounded address space.
* `insert` does not coalesce, accepts adjacent ranges, rejects overlaps by both
  neighbours, duplicate starts, zero lengths, full capacity and wrapping ends.
* Diagnostic reservations: 4 KiB-aligned request, 2 MiB rounding, 128 MiB/call,
  40 slots, 1280 MiB budget, `seen & 55`, low 1 GiB exclusion, 64 MiB top margin,
  widest region wins, first region on a tie.
* Quotas: exactly 4 GiB/call, 2 GiB domain 1/call, 12 GiB VRAM/client,
  4 GiB wired/client, 16384 objects; the boundaries are allowed and one chunk
  over is rejected.
* Eviction: requester's own objects last; lower owner LRU stamp wins; lower
  object stamp breaks a tie; equal stamps keep the earlier slot; CPU, presented,
  saved, non-client, SYS/wired and the presented handle are excluded; a failed
  eviction is set aside (`client = false`) and never retried.
* Page tables: PD0 2 MiB PTE `(phys >> 4) | VALID | kind << 56 | aperture`,
  LPT PDE `(table >> 4) | 2`, sparse `0x8`, faulting empty `0x20`, LPT slot
  address `chunk + slot*256`, PD1 PDE `((tables + slot*4096) >> 12) << 8 | 2`.
* Remap: journal entries are produced in region/entry order; apply validates
  every `before` first (Stale writes nothing), a failed write rolls back every
  attempted entry including the failed one, and a failed rollback write returns
  `RollbackFailed`; a forward and reverse remap restores the original PTEs.
* Ownership predicate: every touched 4 KiB page must have a non-zero,
  non-raw tag no larger than 65534 and the tag's object must belong to the
  caller; holes, raw binds, other clients and out-of-arena ranges fail.

## Tests

`cargo test -p nvgsp-mem -p nvgsp-va` (run from `D:\macos-all-drivers-rust`).

| File | Tests | Covers |
|---|---:|---|
| `crates/nvgsp-mem/tests/heap_tests.rs` | 9 | lowerBound/insert/remove/fit golden cases, capacity, 4000-step model property vs brute force |
| `crates/nvgsp-mem/tests/diagnostic_tests.rs` | 8 | size boundaries, bounds selection/filters/clamps/tie-break |
| `crates/nvgsp-mem/tests/quota_tests.rs` | 11 | per-call and per-client boundaries, wired path, handles, heap/window/placement |
| `crates/nvgsp-mem/tests/policy_tests.rs` | 6 | 32-slot LRU, victim ordering/exclusions, set-aside retry |
| `crates/nvgsp-mem/tests/evict_tests.rs` | 6 | chunk math, save selection/cap, restore skip/readiness |
| `crates/nvgsp-va/tests/arena_tests.rs` | 16 | constant/encoding golden cases, bind/split/unbind/unbindOwner, sparse/fault, PD1/windows, ownership predicate, remap count/journal/apply/rollback, 1500-step random model property, reverse remap |

Total: 56 tests. No external crates, no `unsafe`, deterministic seeds.

## Coverage numbers

Counted by hand over the function spans actually read; this is source-port
coverage, not `llvm-cov` instrumentation.

| Crate | Source files | Lines read (spans) | Lines ported (spans) | Ported/read |
|---|---|---:|---:|---:|
| `nvgsp-mem` | `NVGspVramHeap.hpp`, `NVGspEvict.hpp`, `NVGspDiagnosticVram615.hpp`, `NVGspGmcConfig.hpp` (struct), mem spans of `NVGspControl.cpp`, mem fields of `NVGspControl.hpp` | ~879 | ~630 | ~72% |
| `nvgsp-va` | `NVGspArenaMap.hpp`, `NVGspArenaPages.hpp`, `NVGspResidency.hpp`, arena/window spans of `NVGspControl.cpp`, arena fields of `NVGspControl.hpp` | ~1092 | ~549 | ~50% |
| **lane total** | | **~1971** | **~1179** | **~60%** |

The unported remainder is almost entirely hardware seams and the 4 KiB SPT path,
listed below; no policy or encoding branch was skipped silently.

## Deliberately not ported / hardware boundaries

1. **CE method streams.** `buildEvictBatch`, `buildPhysFill`, `ceMethod`,
   `kCe*` constants: command-builder work for a FIFO/CE lane, not memory policy.
2. **Eviction effects.** `drainEnginesLocked`, `ceCopyBatchLocked`,
   `tlbInvalidate`, descriptor allocation and the "keep both copies after a
   rollback failure" leak decision stay in the kext; this crate only selects the
   victim and plans the save/restore set.
3. **PRAMIN / IOKit backend.** `ArenaBackend` (`praminPteAccess`,
   `praminZeroRange`, `praminWriteWords`, `IOMalloc/IOFree`,
   `memAllocLocked` for LPT chunks) is the `PageTableBackend` trait.
   `arenaWritePd1Locked`'s PRAMIN writes and the TLB flush are out of scope; only
   its PDE encoding is ported.
4. **4 KiB SPT path.** `bindPages`, `ensureSpt`, `maybeFreeSpt`, `sptEntry`,
   SPT owner arrays, and the `how == 3` diagnostic. This binds wired user pages
   (`userMemBind`, domain 3); it is a separate hardware/host-memory port.
5. **`installVramWindow` PTE run.** `praminWritePteRun` with `templateBits 0x200`
   (`NVGspControl.cpp:210-255, 2918`) is a PRAMIN window detail; the geometry
   (page/table counts, table offsets, PD1[256..319]) is ported, the PTE value is
   not guessed.
6. **Object table and lifetime.** `GpuMem` storage, handle-table slot zeroing,
   `memFree`/`memFreeAll`/`memAdopt`, present-stop, `IOBufferMemoryDescriptor`
   ownership, zero-on-alloc paths (`zeroVram`, PRAMIN zero, CE fill) and the
   client registry remain kext responsibilities.
7. **Arena context pool.** `arenaForLocked`, `arenaReleaseLocked`,
   `arenaDropAllLocked`, `arenaSwitchLocked`, `arenaFlushIfLiveLocked`,
   `explainFaultLocked` and the 64-slot pool are kext lifecycle; the page-table
   logic they drive is ported.
8. **`memAlloc` zeroing policy.** The 0.147.1/0.180.12 zero-or-fail rule is
   hardware (BAR1/PRAMIN/CE) and is not modelled here.

## Deliberate API deviations

* `heap_end` / `vram_cpu_window_end` return `None`/0 for inputs where the C++
  unsigned arithmetic would wrap (`fbFreeLimit_ == 0` or `u64::MAX`). The kext
  only calls them after GMC init.
* `evict_one` reports `Failed(slot)` instead of returning `true` with the
  slot's `client` cleared, so the caller can distinguish retry from success.
  `evictOneLocked`'s retry loop (64 tries) belongs to the caller.
* `OwnerId(0)` means "no owner"; `note_use(OwnerId(0))` is ignored because a
  null owner cannot exist in the kext.
* `apply_arena_remap` takes a slice; the C++ null-entries-with-count>0 case
  (returns `Stale`) is not representable and is treated as empty.
* `diagnostic_vram_size_615` returns `Option<u64>`; `0` was the C++ failure
  sentinel, which cannot collide with a valid 2 MiB-rounded size.
