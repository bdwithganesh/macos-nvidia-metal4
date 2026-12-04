# PORT-nv-ffi-mm: the C ABI layer for `nvgsp-mem`, `nvgsp-va` and `nvgsp-fifo`

Status: 2026-11-28. Complete for the three headers in this lane, with one
deferred declaration and one documented caveat.

| Header | Crate | Declared | Exported | Missing | Caveats |
|---|---|---:|---:|---:|---:|
| `shims/include/nv_gsp_mem.h` | `nvgsp-mem` | 30 | 30 | 0 | 0 |
| `shims/include/nv_gsp_va.h` | `nvgsp-va` | 27 | 26 | 1 | 1 |
| `shims/include/nv_gsp_fifo.h` | `nvgsp-fifo` | 31 | 31 | 0 | 0 |
| **total** | | **88** | **87** | **1** | **1** |

`nv_gsp_va_owns_range` is deferred (§4.3); `nv_gsp_va_arena_unbind_owner` is
implemented with the range semantics the header declares (§4.2). The
machine-readable ledger is `crates/nv-ffi-mm/src/inventory.rs`, and
`tests/header_agreement.rs` fails if the headers, the inventory or the exported
symbol table disagree by even one name.

Nothing in this document is a readiness claim for the driver. It describes what
this crate compiles and what was executed on the Windows host. The macOS link
and a C smoke test were **not** run here.

---

## 1. The crate

```
crates/nv-ffi-mm/
  Cargo.toml              crate-type = ["staticlib", "rlib"], lib name `nv_ffi_mm`
  src/lib.rs              crate docs, scope table, ABI rules
  src/common.rs           nv_abi / nv_span, nv_status, crate ids, header helpers
  src/mem.rs              nv_gsp_mem.h (30 exports)
  src/va.rs               nv_gsp_va.h (26 exports, 1 deferred)
  src/fifo.rs             nv_gsp_fifo.h (31 exports)
  src/inventory.rs        declaration/export ledger (machine readable)
  tests/support/mod.rs    extern "C" declarations + name→address table
  tests/header_agreement.rs
  tests/abi_calls.rs
  tests/determinism.rs
```

The crate is `std` (the three dependencies build with their default `std`
feature, as the lane brief requires) and keeps `#![forbid(unsafe_op_in_unsafe_fn)]`.
The only allocations are:

* bounded conversions of caller arrays in `mem` (`Vec<VramObject>` /
  `Vec<bool>`, at most `kMaxMem` = 65534 elements);
* one `Vec<ArenaRemapEntry>` in `va::apply_remap` and
  `va::plan_owner_remap`, bounded by `ARENA_PAGES * LPT_ENTRIES` = 524288
  entries (the largest journal one arena can ever produce);
* `Box` for the opaque handles.

No allocation happens on a path that can report success for work it did not do.

### 1.1 `unsafe` discipline

Every `unsafe` block in `src/` carries a `// SAFETY:` comment (158 blocks, 158
comments; the check is `grep -c "unsafe {"` vs `grep -c "// SAFETY:"`). Rules:

* a pointer is null-checked before any reference or slice is formed;
* a slice length is validated against `isize::MAX / size_of::<T>()` and against
  the ABI's own table bound before `from_raw_parts`;
* an empty caller array never forms a slice from its (allowed) null pointer;
* output structs with an `nv_abi` header are size-checked before a field is
  written (`NV_ERR_ABI`);
* handles are only dereferenced inside the call that owns them, and a ring that
  a scheduler borrows refuses `_destroy` (`NV_ERR_STATE`).

### 1.2 Panics

There is no `unwrap`, `expect`, `panic!`, `assert!` or slice indexing on a
caller-controlled length in `src/`. Copperations that can fail return
`nv_status`. The exports are plain `extern "C"` functions, for which Rust
inserts the abort-on-unwind shim, so even an unforeseen panic cannot unwind into
C; `[profile.release]` also sets `panic = "abort"`.

---

## 2. `nvgsp-mem` — 30 declared, 30 exported

| Header declaration | Crate call | Notes |
|---|---|---|
| `abi_info`, `function_count` | — | count is the 30 header declarations |
| `heap_create` / `heap_destroy` | `VramHeap::<512>::new` + `Box` | CAP is `NV_GSP_MEM_HEAP_CAP` |
| `heap_insert` / `heap_remove` | `insert` / `remove` | full → `NV_ERR_FULL`, overlap → `NV_ERR_BAD_ARGUMENT`, missing → `NV_ERR_NOT_FOUND` |
| `heap_fit` | `fit` | bad geometry/alignment → `NV_ERR_BAD_ARGUMENT`, no room → `NV_ERR_NOT_FOUND` |
| `heap_dump` | `ranges()` | copies `min(cap, n)`; `out_count` is always the total |
| `plan_alloc` | `plan_alloc` | `domain` output is the stored domain (0 VRAM / 1 SYS); domain 2 → VRAM + `cpu = 1` |
| `plan_user_mem` | `plan_user_mem` | |
| `heap_end` / `heap_bytes` | `heap_end` / `heap_bytes` | `heap_end` maps the crate's `None` (zero/`u64::MAX` limit) to `NV_ERR_RANGE` |
| `window_end` | `vram_cpu_window_end` | |
| `placement_order` | `placement_order` | truncating copy, total count returned |
| `handle_for_slot` | `handle_for_slot` | slot ≥ `kMaxMem` → `NV_ERR_RANGE` |
| `first_free_slot` | `first_free_slot` | bytes → `bool`; `count > kMaxMem` → `NV_ERR_RANGE` |
| `clock_create` / `_destroy` / `_tick` | `EvictionClock` | |
| `owners_create` / `_destroy` | `OwnerUseTable` | |
| `owner_note` | `note_use` | owner 0 is the crate's no-owner sentinel: successful no-op |
| `owner_stamp` | `stamp` | 0 for a never-noted owner |
| `select_victim` | `select_victim` | no candidate → `NV_ERR_NOT_FOUND` |
| `evict_one` | `evict_one` | callback non-zero = success; result 0/1/2; `client` is written back on failure |
| `plan_save` | `plan_save` | cap too small → `NV_ERR_NO_SPACE` after filling what fits; `CapExceeded` → `NV_ERR_NO_SPACE`; `InvalidObject` → `NV_ERR_BAD_ARGUMENT` |
| `clear_saved` | `clear_saved` | writes only `saved_chunks` back |
| `plan_restore` | `plan_restore` twice | `out_ready` = all-or-nothing S3 answer, `out_skipped` = post-reset count |
| `diagnostic_size` | `diagnostic_vram_size_615` | argument rejections → `NV_ERR_BAD_ARGUMENT`, budget → `NV_ERR_NO_SPACE` |
| `diagnostic_bounds` | `diagnostic_vram_bounds_615` | no qualifying region → `NV_ERR_NOT_FOUND` |

Array conversion: `nv_gsp_mem_object` ↔ `VramObject`. `owner == 0` →
`OwnerId::NONE`, `saved_chunks == 0xFFFFFFFF` → `None`, `domain` 0/1/2 →
`Vram`/`Sys`/`Wired` (the header enumerates WIRED as 2; the crate uses the
`GpuMem` stored domain). An unknown domain byte is `NV_ERR_BAD_ARGUMENT`. Every
element's `hdr.size` is checked; a short header is `NV_ERR_ABI`.

Write-back is field-scoped: `evict_one` writes only `client`, `clear_saved` only
`saved_chunks`, so the caller's headers and unrelated fields are never touched.

---

## 3. `nvgsp-fifo` — 31 declared, 31 exported

| Header declaration | Crate call | Notes |
|---|---|---|
| `abi_info`, `function_count` | — | 31 declarations |
| `entry_encode` | `Segment::validate` + `GpEntry::encode` | an invalid segment is `NV_ERR_BAD_ARGUMENT` (the C call sites validate first) |
| `entry_decode` | `GpEntry::decode` | reserved bits ignored, as in the crate |
| `segment_valid` | `Segment::is_valid` | 1/0 |
| `tail_sem` | `SemRelease::words` | `wfi == 0` selects the `0x00000001` release word |
| `tail_stamp` | `GpuStamp::words` | always WFI, like the source |
| `tail_segment` | `segment_tail` | `out = NULL` is the size query (`NV_OK`); a non-null too-small array is `NV_ERR_NO_SPACE` |
| `ring_create` | `Ring::new` | `role` 0 GR / 1 CE; other values `NV_ERR_BAD_ARGUMENT` |
| `ring_destroy` | `Box::from_raw` | a ring borrowed by a scheduler → `NV_ERR_STATE` |
| `ring_plan_host` | `plan_host_submit` | `NoSpace` → `NV_ERR_NO_SPACE` |
| `ring_begin_host` | `begin_host_submit` | |
| `ring_commit_host` | `commit_host_submit` | slot overflow → `NV_ERR_NO_SPACE` |
| `ring_build_host` | `build_host_batch` | tail dwords, tail VA and GP entry |
| `ring_plan_segments` | `plan_segments` | count outside 1..=64 → `NV_ERR_BAD_ARGUMENT` |
| `ring_commit_segments` | `commit_segments` | |
| `ring_build_segments` | `build_segment_batch` | flattened into the header's fixed arrays; prologue + segments + tail |
| `fence_reached` | `fence_reached` | 1/0 |
| `scheduler_create` | `RingScheduler::new` | borrows the ring handles, see §3.1 |
| `scheduler_destroy` | `Box::from_raw` | clears the borrow marker |
| `scheduler_reset` | `apply_reset` | |
| `scheduler_wait` | `wait_fence` | `NoRing`/`RingGone` → `NV_ERR_NOT_READY`; `note` 0 none / 1 note / 2 transition |
| `scheduler_recoveries` | `take_recoveries` | cap too small → `NV_ERR_NO_SPACE` **without draining** |
| `scheduler_sync` | `sync_ring_seq` | `out_resynced` 1 when either ring was re-read |
| `stamp_queue_create` / `_destroy` | `StampQueue` | |
| `stamp_push` | `push` | full → `NV_ERR_FULL` |
| `stamp_entry` | `entry` | only absolute positions in the live window `[head, head+len)`; stale → `NV_ERR_NOT_FOUND` |
| `stamp_reset` | `reset` | |
| `stamp_advance` | `advance` | `pending` = queue length after the pass |
| `stamp_mode` | `select_stamp_mode` | 0 none / 1 GPU / 2 CPU |

### 3.1 Ring / scheduler ownership (answers Q9 in `docs/SHIMS.md`)

The header exposes `nv_gsp_fifo_ring` and `nv_gsp_fifo_scheduler` as separate
handles, while `RingScheduler` owns its two `Ring` values. The wrapper keeps the
rings in the caller's handles and moves them into the scheduler for the duration
of each call that touches ring state, then moves them back:

```
scheduler_wait / scheduler_sync:
    ring handle --take--> scheduler --give back--> ring handle
```

The `Ring` value itself is moved, not cloned, so the two views cannot diverge
and no `Vec` is allocated per call. Consequences:

* the ring handles passed to `scheduler_create` must stay alive until
  `scheduler_destroy`; a scheduler must not outlive its rings;
* `ring_destroy` on a borrowed ring returns `NV_ERR_STATE`, and a ring can be
  given to only one scheduler (a second `scheduler_create` returns
  `NV_ERR_STATE`);
* the same ring must not be used concurrently from two threads while a
  scheduler call is in flight — this matches the single `lock_` the kext holds
  around `waitFence`;
* between scheduler calls the rings are back in their handles, so
  `nv_gsp_fifo_ring_*` keeps working unchanged.

`scheduler_wait` returns `advance_stamps = 1` for the GR engine, i.e. it tells
the caller to run `stampAdvanceLocked`, exactly like the C++ does inside the
same lock. The wrapper does **not** run the stamp queue from inside the wait:
that ordering stays with the shim (Q9 is answered "the shim keeps the two
objects and the ordering").

### 3.2 Time and callbacks

`nv_gsp_fifo_wait_io` must supply all four callbacks. `wait_sem` is bounded by
its iteration count, but `wait_fence_sleep` terminates on the clock, so a NULL
`delay_us`/`sleep_us` could spin forever; a missing callback is
`NV_ERR_BAD_ARGUMENT` at the entry point instead. A failed `read_sem` is the
MMIO-error arm (`FenceRead::MmioError`); the header has no "ring disappeared"
channel.

`nv_gsp_fifo_stamp_io.state_for` codes 0..=3 map to the crate's four states; an
out-of-range code is treated as `Unreadable`, which stops the queue rather than
letting a stamp overtake work that has not landed.

---

## 4. `nvgsp-va` — 27 declared, 26 exported

| Header declaration | Crate call | Notes |
|---|---|---|
| `abi_info`, `function_count` | — | 27 declarations, 26 exports |
| `arena_create` / `destroy` | `ArenaMap::new` + `Box` | |
| `arena_init` | `init` | `false` → `NV_ERR_IO` |
| `arena_release` | `release` | |
| `arena_bind` | `bind` | pre-validates range/alignment/owner/49-bit address; `false` afterwards → `NV_ERR_IO` |
| `arena_unbind` | `unbind` | |
| `arena_unbind_owner` | `owner_at` + `unbind` per 64 KiB page | caveat §4.2 |
| `arena_owner` | `owner_at_how` | outside the arena → `NV_ERR_RANGE` |
| `arena_stats` | `tables` / `lpt_count` / `lpt_slots_used` / `sparse` | |
| `arena_lpt_slot` | `lpt_slot` | not in LPT mode → `NV_ERR_NOT_FOUND` |
| `arena_pd0` | `own_pd0_address` | |
| `arena_chunk` | `chunk_phys` | unallocated → `NV_ERR_NOT_FOUND`, index ≥ 2 → `NV_ERR_RANGE` |
| `plan_owner_remap` | `plan_owner_remap` twice | two-call protocol: `out=NULL, cap=0` → `NV_ERR_NO_SPACE` + `*out_count` |
| `apply_remap` | `apply_arena_remap` | always `NV_OK`; `out_result` is 0 success / 1 stale / 2 rolled back / 3 rollback failed |
| `owns_range` | — | **deferred**, §4.3 |
| `region_of`, `entry_index`, `region_va` | same | `entry_index` is pure bit math, like the C++ `entry()` |
| `pd0_address`, `pd1_pde`, `pte_address` | same | |
| `vram_window` | `vram_window_plan` | failure is split: bad fb → `NV_ERR_BAD_ARGUMENT`, > 64 tables → `NV_ERR_RANGE`, scratch too small → `NV_ERR_NO_SPACE` |
| `shared_window` | `shared_window_plan` | 0 chunks → `NV_ERR_BAD_ARGUMENT`, > 32 → `NV_ERR_RANGE`, scratch too small → `NV_ERR_NO_SPACE` |
| `shared_pte`, `shared_pde` | same | zero/unaligned → `NV_ERR_BAD_ARGUMENT`, beyond 49 bits → `NV_ERR_RANGE` |

### 4.1 Backend validation

`nv_gsp_va_backend` is exactly `PageTableBackend`. Every call that takes a
backend requires all five callbacks to be non-NULL and returns
`NV_ERR_BAD_ARGUMENT` otherwise. Without that check a partially filled table
would fail inside a method that can only return `false`, and the wrapper would
report `NV_ERR_IO` (a hardware failure) for a caller mistake.

`nv_gsp_va_backend` fields are `Option<unsafe extern "C" fn(..)>`, which is
pointer-sized thanks to the null-pointer optimization.

### 4.2 Caveat: `nv_gsp_va_arena_unbind_owner`

The header declares a **range**:

```c
NV_API int32_t nv_gsp_va_arena_unbind_owner(nv_gsp_va_arena *arena,
                                            nv_gsp_va_backend *backend,
                                            uint64_t va, uint64_t bytes,
                                            uint16_t owner);
```

`ArenaMap::unbind_owner` (and the C++ `unbindOwner`) unmaps **every** mapping of
the owner in the whole arena. The wrapper implements the declared operation by
walking the range in 64 KiB pages and calling the crate's `unbind` for the pages
whose `owner_at` tag matches:

* the range must satisfy the same `range_ok` rule as `bind`/`unbind`
  (64 KiB aligned, inside the arena);
* owner 0 is a successful no-op (the crate's "no tag" sentinel);
* a 2 MiB PTE that is only partly in the range is split into an LPT first,
  which is what `unbind` does for any partial unmap, so the pages outside the
  range keep their translation;
* the cost is one `owner_at` per 64 KiB page.

This is the only interpretation that is both range-scoped (as declared) and
built solely from crate primitives. A shim that wants the C++ whole-arena
semantics can pass `[NV_GSP_VA_BASE, NV_GSP_VA_END)`; the result is then
identical to `ArenaMap::unbind_owner` (with one extra `owner_at` per page).

### 4.3 Deferred: `nv_gsp_va_owns_range`

```c
NV_API int32_t nv_gsp_va_owns_range(uint16_t owner, uint64_t va, uint64_t bytes);
```

`arena_owns_range(map, owner, va, bytes, object_owner)` needs two things the
declaration does not pass:

1. the **arena handle**, to read every 4 KiB page's owner tag; and
2. the **object-tag → owner table** (`object_owner`), because a tag being
   present is not enough — the tag must name a live object owned by `owner`.

The only way to satisfy the signature would be process-global state (a "current
arena" and a "current object table"). With one arena per client that state is
wrong for every second client, and a `true`/`false` answer built on it would be
a fake success. The symbol is therefore **not exported**; the inventory marks it
`Missing` and the tests assert that this list is exactly
`["nv_gsp_va_owns_range"]`.

Unblocking options (additive, no v1 break):

* `nv_gsp_va_owns_range_in(nv_gsp_va_arena *arena, const nv_gsp_va_owner_map *owners, uint16_t owner, uint64_t va, uint64_t bytes)`, with a callback table for the tag lookup; or
* a v2 symbol that takes an `nv_gsp_va_arena *` plus a `uint64_t (*owner_of)(void *ctx, uint16_t tag)` callback, preserving `nv_gsp_va_owns_range` as a wrapper over the caller's default arena.

Until then the shim must keep `arenaOwnsRangeLocked` on the C++ side (it walks
its own `GpuMem[]`), which is exactly what `docs/SHIMS.md` §3.4 assigns to the
glue.

---

## 5. Error mapping

| `nv_status` | Used for |
|---|---|
| `NV_OK` (0) | success; `apply_remap` also returns it for stale/rollback outcomes (the result code says which) |
| `NV_ERR_BAD_ARGUMENT` (-1) | NULL required pointer, invalid enum/domain/role, zero size, unaligned address, non-power-of-two alignment, missing callback, invalid segment, short journal array |
| `NV_ERR_UNSUPPORTED` (-3) | `plan_alloc` domain 2 without a CPU window |
| `NV_ERR_NO_SPACE` (-4) | quota/cap rejection, planned array too small, stamp-plan truncation, `plan_owner_remap` size query |
| `NV_ERR_NOT_READY` (-5) | `scheduler_wait` with no ring / ring torn down |
| `NV_ERR_IO` (-8) | a VA backend callback returned failure |
| `NV_ERR_RANGE` (-10) | address outside arena/window/limit, region/chunk index out of range, `heap_end` wrap, object/slot count above `kMaxMem` |
| `NV_ERR_NOT_FOUND` (-11) | no fit, no victim, no LPT slot, no chunk, no free slot, no diagnostic bounds, stale stamp entry |
| `NV_ERR_STATE` (-12) | ring borrowed by a scheduler (`ring_destroy`, second scheduler) |
| `NV_ERR_ABI` (-13) | `hdr.size` smaller than the v1 struct |
| `NV_ERR_FULL` (-17) | heap at `CAP`, stamp queue at 4096 |

`NV_ERR_TRUNCATED`, `NV_ERR_BUSY`, `NV_ERR_NO_MEMORY`, `NV_ERR_CHECKSUM`,
`NV_ERR_HW`, `NV_ERR_TIMEOUT`, `NV_ERR_PERMISSION` and `NV_ERR_AGAIN` are not
produced by this layer: the crates either cannot fail that way or report the
condition as a value (`FenceOutcome.reached`, `AdvanceReport`).

## 6. Build and test

Host: Windows 11 Pro x86_64, `rustc 1.100.0`, edition 2024.

```
cd D:\macos-all-drivers-rust
cargo test -p nv-ffi-mm            # 33 tests, 0 failed
cargo build -p nv-ffi-mm --release # target/release/nv_ffi_mm.lib (13,480,482 bytes)
```

Executed 2026-11-28:

```
running 20 tests   (tests/abi_calls.rs)      ok. 20 passed; 0 failed
running 5 tests    (tests/determinism.rs)    ok. 5 passed; 0 failed
running 8 tests    (tests/header_agreement.rs) ok. 8 passed; 0 failed
```

What the tests cover:

1. **Header agreement** — a text scan of the three headers' `NV_API` lines,
   compared name for name with `inventory::INVENTORY`; `*_function_count()`
   compared with the scan; the generated symbol-address table compared with the
   implemented entries (so a lost or extra export fails); the exact missing
   list; the caveat count; and the fixed struct sizes implied by the header
   field lists (64/32/40/…/1160 bytes).
2. **Every export called through hand-written `extern "C"` declarations** with
   valid and invalid inputs. The VA tests use a real in-memory PRAMIN backend
   (word store + LPT chunk allocator + fault injection), so `bind`, the
   LPT split, `unbind_owner`, `plan_owner_remap` and all four
   `apply_remap` outcomes execute the crate's page-table code. The FIFO tests
   drive a real ring (plan/begin/build/commit), a scheduler with a virtual
   clock (reached wait, missed wait, 5 s hang transition, recovery drain,
   `sync_ring_seq`) and the stamp queue (`advance`, `pending`, full → `FULL`).
3. **Determinism** — the same call sequence twice, field for field; the heap
   dump is also compared between ascending and descending insertion orders to
   show that the sorted index (not the call order) decides the output.

Not executed here: the macOS `staticlib` link, a C/ObjC smoke test against
`shims/include/*.h`, and anything on real hardware. Those belong to the kext
lane.

## 7. Known limits

* `nv_gsp_va_owns_range` has no export (§4.3).
* `nv_gsp_va_arena_unbind_owner` implements range semantics, not the C++
  whole-arena `unbindOwner` (§4.2).
* `nv_gsp_fifo_ring_create` exposes the two shared roles (GR/CE) only; the
  header's `nv_gsp_fifo_role` has no client-channel arm, so the crate's
  `RingRole::Client` is not reachable through this ABI.
* `nv_gsp_fifo_stamp_entry` serves only live positions; the C++ array read
  would return stale bytes, which this wrapper refuses to do.
* `nv_gsp_mem_plan_save` reports a truncated array with `NV_ERR_NO_SPACE` and
  `out_plan.count` = entries written; the caller grows the array using
  `total_bytes` and the failing call's `count` as the lower bound.  On
  `NV_ERR_NO_SPACE` from the `cap_bytes` gate, or on `NV_ERR_BAD_ARGUMENT` from
  a zero-size object, `out_plan` is left untouched: no plan exists.
* The header has no setter for `ArenaMap::sparse`, so
  `nv_gsp_va_arena_stats.out_sparse` is always 0 through this ABI.
* `nv_gsp_fifo_scheduler_wait` maps both `NoteKind::Reached` and
  `NoteKind::Missed` to the header's "1 = note"; the `recovery` field
  distinguishes the hung transition (which is also `note = 2`).
* Destroying an opaque handle twice, or using one after `_destroy`, is a C
  contract violation the wrapper cannot detect. Ring/scheduler ordering is
  guarded (`NV_ERR_STATE`) because it is detectable.
