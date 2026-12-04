# PORT: `nv-ffi-kext` allocator-free subset of `nvgsp-mem`, `nvgsp-va`, `nvgsp-fifo`

Status: **verified on 2026-11-28** on Windows 11 Pro (host), rustc 1.100.0,
edition 2024. The host tests and the release staticlib build pass. The macOS
kext link itself is **not** run here (see section 8).

- Crate: `crates/nv-ffi-kext` (`#![no_std]` except `cfg(test)`, no allocation).
- Headers (read-only): `shims/include/nv_gsp_mem.h` (30 declarations),
  `nv_gsp_va.h` (27), `nv_gsp_fifo.h` (31).
- Dependencies: `nvgsp-fw`, `nvgsp-mem`, `nvgsp-va`, `nvgsp-fifo`, the three
  new ones with `default-features = false` (no `std`).
- Kext script: `shims/kext/build-macos.sh` is unchanged. It still builds
  `-p nv-ffi-kext --release` and links `target/release/libnv_ffi_kext.a`
  (the `staticlib` crate type is still present; `rlib` was added only so the
  host test harness can be built from the same source).

---

## 1. Result

| Header | Declarations | Implemented here | Deferred | `*_function_count()` |
|---|---:|---:|---:|---:|
| `nv_gsp_fw.h` | 21 (user-space) / 3 kext | 3 | 0 | 3 |
| `nv_gsp_mem.h` | 30 | **30** | **0** | 30 |
| `nv_gsp_va.h` | 27 | **13** | **14** | 13 |
| `nv_gsp_fifo.h` | 31 | **25** | **6** | 25 |
| **total** | — | **71** | **20** | — |

`nv_*_function_count()` reports the number of symbols **this build provides**,
not the header declaration count. That matches the pre-existing kext
`nv_gsp_fw_function_count()` (3), and differs from the user-space `nv-ffi`
counts (21/30/27/31, `docs/SHIMS.md`).

Evidence (host, from the workspace root):

```text
cargo test  -p nv-ffi-kext            -> 45 passed; 0 failed
cargo build -p nv-ffi-kext --release  -> Finished
llvm-nm --defined-only target/release/nv_ffi_kext.lib | grep nv_gsp
  -> 71 symbols (3 fw + 30 mem + 13 va + 25 fifo)
```

`cargo build -p nv-ffi-kext` **without** `--release` fails with "unwinding
panics are not supported without std". That is pre-existing for this crate: a
`no_std` `staticlib` needs `panic = "abort"`, which only the workspace release
profile sets. It is why the kext script uses `--release` and why `[lib]
doctest = false` is set (otherwise `cargo test` would also build the non-test
library for doctests).

---

## 2. How the subset is allocator-free

Three techniques, in this order of preference:

1. **Call the crate directly.** Every scalar planner, codec, geometry helper
   and word builder is a direct call (`plan_alloc`, `heap_end`, `region_of`,
   `pd0_address`, `vram_window_plan`, `GpEntry::encode`, `SemRelease::words`,
   `fence_reached`, `select_stamp_mode`, …).
2. **Write lists into the caller's array.** `heap_dump`, `placement_order`,
   `plan_save`, `tail_segment`, `ring_build_host`, `ring_build_segments` never
   build a `Vec`; they fill the C output and report the required count. The
   caller calls twice when its `cap` is short (same protocol `SHIMS.md` already
   documents for `plan_owner_remap`).
3. **Static instances instead of `Box`.** The opaque handles are the addresses
   of `StaticCell<T>` statics (`src/static_cell.rs`):
   `nv_gsp_mem_heap` → `VramHeap<512>`, `nv_gsp_mem_clock` → `EvictionClock`,
   `nv_gsp_mem_owners` → `OwnerUseTable`, `nv_gsp_fifo_ring` → a 4-slot
   `RingState` pool, `nv_gsp_fifo_stamp_queue` → the 4096-entry stamp queue.
   These are the objects the driver has exactly one (or two rings) of, and the
   memory header itself pins the capacity: "This ABI fixes CAP at
   `NV_GSP_MEM_HEAP_CAP`; the wrapper instantiates that one value."

### Contract of a static handle

- `*_create` (re)initialises the instance and returns its address. A second
  `create` on the same instance **resets** it.
- `*_destroy` marks it dead. Operations on a dead handle return `NV_ERR_STATE`,
  never a fake success; `destroy` itself is idempotent and returns `NV_OK`.
- Foreign pointers are rejected by address comparison before any dereference.
- A handle is **not** a general-purpose object: two independent heaps, clocks,
  owner tables or stamp queues cannot exist in one link unit. The kext has one
  of each; that is the supported usage.
- The caller must serialise calls under the same lock it used for the C++
  `memAllocLocked` / `submitRing` paths. The `&mut` borrow never outlives one
  export.

### BSS cost

About **89 KiB** of zero-initialised data: 8.0 KiB `VramHeap<512>`, 80 KiB
stamp queue, 0.75 KiB owner table, 8 B clock, 0.2 KiB ring pool.

### The global allocator

`nvgsp-mem/va/fifo` declare `extern crate alloc` in their `no_std` builds
(`docs/PORT-nostd.md`), so rustc requires a `#[global_allocator]` in the final
artifact. This crate defines a **refusing** allocator (`RefusingAllocator`):
every request returns NULL, so an accidental allocation takes the alloc-error
path, panics, and the kext panic handler aborts with a message. It is not a
memory allocator and must be replaced (with an `IOMalloc`-backed one) before
any kext path allocates.

`llvm-nm` on the release staticlib shows the archive both defines and
references `__rust_alloc` / `__rust_realloc` / `__rust_alloc_zeroed` /
`__rust_alloc_error_handler`: the references come from the dependency rlibs'
unused `Vec` code, the definitions come from `RefusingAllocator`. The final
link therefore resolves them internally; no export reaches them.

---

## 3. `nv_gsp_mem.h`: 30 / 30 implemented

The three handles are static instances (section 2). The heap is initialised by
zeroing, because the all-zero `VramHeap` is the empty state (`count == 0`),
which keeps an 8 KiB temporary off the 16 KiB kernel stack; the empty-state
behaviour is pinned by `zeroed_heap_starts_empty` and by the fit comparison
against `VramHeap::new()`. The clock and owner table use their `new()`
constructors (8 B and 768 B).

| Function | Crate item | Notes |
|---|---|---|
| `abi_info` | — | `NV_ERR_ABI` if `hdr.size < 16` |
| `function_count` | — | 30 |
| `heap_create` | `VramHeap<512>::new` (zeroed) | singleton; resets |
| `heap_destroy` | `clear` + dead flag | idempotent |
| `heap_insert` | `insert` | zero → `BAD_ARGUMENT`, full → `FULL`, wrap → `RANGE`, overlap → `STATE` |
| `heap_remove` | `remove` | `NOT_FOUND` when no range starts at `phys` |
| `heap_fit` | `fit` | bad align → `BAD_ARGUMENT`; no fit → `NO_SPACE` |
| `heap_dump` | `ranges` | returns total; `*out_count` = written (≤ cap) |
| `plan_alloc` | `plan_alloc` | `BadArgument→BAD_ARGUMENT`, `NoResources→NO_MEMORY`, `Unsupported→UNSUPPORTED`; domain 2 → stored domain 0 + `cpu = 1` |
| `plan_user_mem` | `plan_user_mem` | same status map |
| `heap_end` | `heap_end` | `RANGE` for a wrapping framebuffer limit |
| `heap_bytes` | `heap_bytes` | always `NV_OK` |
| `window_end` | `vram_cpu_window_end` | 0 means "no CPU window" |
| `placement_order` | `placement_order` logic | returns total; `*out_count` = written (≤ 2) |
| `handle_for_slot` | `handle_for_slot` | `RANGE` at/above `MAX_OBJECTS` |
| `first_free_slot` | scan over `u8` | the crate takes `&[bool]`; reinterpreting arbitrary `u8` as `bool` is UB, so the one-line scan is reproduced. None free → `FULL` |
| `clock_create/destroy/tick` | `EvictionClock` | singleton |
| `owners_create/destroy` | `OwnerUseTable` | singleton |
| `owner_note` | `OwnerUseTable::note_use` | requires both live handles |
| `owner_stamp` | `OwnerUseTable::stamp` | 0 when never noted |
| `select_victim` | `select_victim` policy | direct loop over `nv_gsp_mem_object[]`; slot or `NOT_FOUND` |
| `evict_one` | `evict_one` policy | callback + `client = 0` on failure; `out_result` 0/1/2 |
| `plan_save` | `plan_save` policy + `evict_chunks` | caller array; returns total selected; cap errors keep `NO_SPACE` |
| `clear_saved` | `clear_saved` | writes `0xFFFFFFFF` |
| `plan_restore` | `plan_restore` policy | counts ready/skipped; any skipped → `NOT_READY` |
| `diagnostic_size` | `diagnostic_vram_size_615` | 40-slot table → `FULL`, other refusals → `NO_SPACE` |
| `diagnostic_bounds` | `diagnostic_vram_bounds_615` | copies the 16 regions after checking `hdr.size` |

Why `select_victim` / `evict_one` / `plan_save` are loops over the C array
instead of calls: `nvgsp-mem` takes `&[VramObject]`, whose layout (16-byte
`Option<OwnerId>`, enum `MemoryDomain`, …) is not `nv_gsp_mem_object`. Building
that slice would need a 65534-entry allocation. The loops are line-for-line
ports of `policy.rs` / `evict.rs` and every branch is compared with the crate
in the tests (`select_victim_matches_the_crate`, `plan_save_matches_the_crate`,
`plan_restore`, `evict_one_calls_back_and_sets_aside_on_failure`).

---

## 4. `nv_gsp_va.h`: 13 implemented, 14 deferred

Implemented:

| Function | Crate item |
|---|---|
| `abi_info`, `function_count` | — (13) |
| `apply_remap` | `apply_arena_remap` policy, driven through the C backend; result 0/1/2/3 in `*out_result` |
| `region_of`, `entry_index`, `region_va` | `geometry::{region_of, entry_index, region_va}` |
| `pd0_address`, `pd1_pde`, `pte_address` | `geometry::{pd0_address, pd1_pde, pte_address}` |
| `vram_window`, `shared_window` | `windows::{vram_window_plan, shared_window_plan}` |
| `shared_pte`, `shared_pde` | `windows::{shared_window_pte, shared_window_pde}` |

Field mapping for `nv_gsp_va_window_plan`: VRAM window → `chunks = 0`;
shared window → `pages = chunks`, `tables = 1`, `chunks = chunks`.

`apply_remap` cannot reuse `apply_arena_remap` directly: its input is
`&[ArenaRemapEntry]` (`repr(Rust)`, 3 × `u64`), and reinterpreting the C array
is UB while copying it needs an allocation. The 20-line validate/write/rollback
loop is reproduced over `nv_gsp_va_remap_entry[]`, with the five callbacks
adapted to `PageTableBackend`. Tests compare all four outcomes (success, stale,
rolled back, rollback failed) against the crate on the same mock backend.

Deferred, exact names (14):

```text
nv_gsp_va_arena_create        nv_gsp_va_arena_destroy
nv_gsp_va_arena_init          nv_gsp_va_arena_release
nv_gsp_va_arena_bind          nv_gsp_va_arena_unbind
nv_gsp_va_arena_unbind_owner  nv_gsp_va_arena_owner
nv_gsp_va_arena_stats         nv_gsp_va_arena_lpt_slot
nv_gsp_va_arena_pd0           nv_gsp_va_arena_chunk
nv_gsp_va_plan_owner_remap    nv_gsp_va_owns_range
```

Reasons:

- `arena_create` needs three boxed arrays (`page` and `lpt` are 16384 × `u16`
  each, `used` is 512 × `u32`) plus up to two boxed LPT owner arrays
  (`ArenaMap` in `arena.rs`) — about 66 KiB per client, up to ~130 KiB with
  both owner arrays, and there are many clients. It cannot be a static
  singleton. Every `arena_*` function takes that handle, so all twelve are
  deferred together.
- `plan_owner_remap` needs a live `ArenaMap` and a `Vec`-free journal build;
  the two-call protocol is already documented in `SHIMS.md` and should be
  implemented with the arena handle.
- `owns_range` is **not implementable with this signature**: `arena_owns_range`
  needs `&ArenaMap` (per-page owner tags) and an object-tag → owner lookup, and
  the header passes neither. This is a header defect for a later lane, not a
  missing allocator.

---

## 5. `nv_gsp_fifo.h`: 25 implemented, 6 deferred

### 5.1 Direct calls (10)

`abi_info`, `function_count` (25), `entry_encode`, `entry_decode`,
`segment_valid`, `tail_sem`, `tail_stamp`, `tail_segment`, `fence_reached`,
`stamp_mode`.

- `entry_encode` does **not** validate; the crate's `GpEntry::encode` has the
  same contract ("call `segment_valid` first, as the C++ does").
- `tail_segment` is the only builder that would need a `Vec` in the crate
  (`segment_tail`); it assembles the same word sequence from
  `IMMD_SET_REFERENCE`, `GpuStamp::words` and `SemRelease::words`. All 8
  coherence × WFI × stamp combinations are compared with `segment_tail`.
- `tail_segment` is a two-call function: `*out_count` always receives the
  required word count (≤ 15); on `NO_SPACE` nothing was written.

### 5.2 Ring (9)

`ring_create/destroy/plan_host/begin_host/commit_host/build_host/
plan_segments/commit_segments/build_segments`.

`nvgsp_fifo::Ring` owns a `Gpifo` with `Vec<GpEntry>` (512 entries), so
`Ring::new` cannot run here and the crate type is not used. The exported subset
only reads/writes the scalar ring state (`pb_bytes`, `pb_off`, `seq`,
`outstanding`, role), so the wrapper keeps exactly that state in a 4-slot
static pool and reproduces `plan_host_submit`, `build_host_batch`,
`plan_segments`, `build_segment_batch`. The header exposes **no** GPFIFO
accessor, so no `GpEntry` array is needed by this ABI.

Decisions forced by the header:

- The header has `plan_host`/`plan_segments` but **no** `finish_*` call. In the
  crate, `finish_host_plan` applies the drain/wrap reset *before*
  `commit_host_submit`. `nv_gsp_fifo_ring_commit_host` therefore recomputes the
  same plan from the unchanged state and applies finish + commit. The shim must
  not mutate the ring between plan and commit (the hardware fence wait does
  not). Same for `commit_segments`.
- `nv_gsp_fifo_segment_batch` has no `outstanding_add` field; `commit_segments`
  adds `count + 1 + coherent` itself.
- `role` is 0 (GR, `SharedGr`) or 1 (CE, `SharedCe`); the crate's per-client
  `RingRole::Client` has no representation in the header.

Tests replay the same 11-step host sequence (including a wrap and an oversized
payload) and the segment sequence on `nvgsp_fifo::Ring` and compare
`pb_off`/`outstanding`/`seq` after every step, plus plan fields and every
batch word/entry.

### 5.3 Stamp queue (6)

`stamp_queue_create/destroy/push/entry/reset/advance`.

`nvgsp_fifo::StampQueue` owns `Vec<PendingStamp>` (4096 × 20 B). The wrapper
keeps the same state in one static instance of 80 KiB, initialised by zeroing
(`PendingStamp::default()` is all zero). `advance` is the same oldest-first
loop with the C `stamp_io` table adapted to `StampFence`/`StampSink`. Tests
compare report fields, write order, queue length and the monotonic clamp with
the crate on the same stamp/fence script.

`nv_gsp_fifo_stamp_report.pending` is defined here as `tail - head` after the
pass (entries still queued). The crate's `AdvanceReport.delivered` is the same
as `moved` and is not repeated in the C struct. `state_for` codes outside
0..3 are treated as `NoRing` (stop), never guessed.

Deferred, exact names (6):

```text
nv_gsp_fifo_scheduler_create      nv_gsp_fifo_scheduler_destroy
nv_gsp_fifo_scheduler_reset       nv_gsp_fifo_scheduler_wait
nv_gsp_fifo_scheduler_recoveries  nv_gsp_fifo_scheduler_sync
```

Reason: `RingScheduler` owns `Box`ed state and `take_recoveries` returns a
`Vec`; the waiter also needs the two ring handles plus a `wait_io` table. This
is one object per VAS with a `Vec` of recoveries, not a fixed singleton. The
user-space `nv-ffi` lane can implement it once it has the allocator it already
links.

---

## 6. ABI rules applied to every export

- Null required pointers → `NV_ERR_BAD_ARGUMENT` before any dereference.
- Every output struct that starts with `nv_abi` is checked with
  `hdr.size >= sizeof(struct)` and returns `NV_ERR_ABI` when short (rule 3).
  It is then written with `hdr.size = sizeof` the callee understood.
- Every `const` input that starts with `nv_abi` (`nv_gsp_mem_object` array
  elements, `nv_gsp_mem_static_config`) is header-checked **per element**
  before its fields are read.
- Out arrays with a `cap` follow one rule: write `min(cap, required)`, set
  `*out_count` to the number written, and return the required total. `cap = 0`
  with `out = NULL` is the sizing call. `tail_segment` is the documented
  exception (it returns the required count in `*out_count` and writes nothing
  on `NO_SPACE`).
- Negative returns are `nv_status`; non-negative returns are counts or slot
  indices. `select_victim` returns the slot index (0 is valid) or
  `NV_ERR_NOT_FOUND`.
- No export reports success for a path it did not model.

## 7. Header inconsistencies found (and the choice made)

1. **`nv_gsp_mem_domain`**: the enum assigns 2 to `WIRED`, but
   `plan_alloc`'s `domain` argument 2 means *CPU-window VRAM* (stored as
   domain 0 + `cpu`, exactly as `quota.rs` does; the header's own `cpu`
   comment says "domain 2: inside the BAR1 window"). `plan_alloc` therefore
   passes 2 straight to the crate and reports stored domain 0 with `cpu = 1`.
   Object arrays use the literal enum: 0 VRAM, 1 SYS, 2 WIRED; only domain 0
   is a VRAM/save/evict candidate. The crate's wired domain is 3 internally
   and has no array representation.
2. **`nv_gsp_va_owns_range`** cannot be implemented (no arena, no object
   lookup). See section 4.
3. **`plan_restore`**: the crate has an optional "skip instead of fail" mode;
   the C signature always has `out_skipped`/`out_ready`. This build always
   uses skip-counting and returns `NV_ERR_NOT_READY` when any live domain-0
   object lacks a matching copy, so the S3 all-or-nothing caller still sees a
   failure.
4. **No `finish_*` ring calls** — recomputation documented in 5.2.
5. **`segment_batch` has no `outstanding_add`** — recomputed by
   `commit_segments`.
6. **`first_free_slot` takes `uint8_t *`** while the crate takes `&[bool]`;
   the scan is reproduced rather than casting (invalid `bool` bytes are UB).

## 8. What is not verified here

1. **The macOS kext link was not run** (the lane says "do not run it"). The
   script is unchanged and still consumes the same archive name; the release
   staticlib builds on the host with the same crate graph. macOS symbol
   resolution, `libkmod` interaction and load-time binding remain unverified.
2. **The host target still ships `std`.** `cargo check -p nv-ffi-kext
   --release` proves the crate-level `no_std` build (the `no_std` attribute
   removes the `std` prelude), not an `x86_64-apple-darwin` build without a
   std sysroot.
3. **No hardware and no concurrency testing.** The static handles assume the
   caller's lock; concurrent calls are a contract violation, not a supported
   mode.
4. **The stamp queue is a singleton.** A second `stamp_queue_create` resets
   the first; the driver has one queue.
5. **`select_victim`/`evict_one`/`plan_save`/`plan_restore` are reimplemented
   over the C array**, not direct crate calls. Equivalence is tested, but a
   future change in `policy.rs`/`evict.rs` must be mirrored here.

## 9. Reproduce

From `D:\macos-all-drivers-rust`:

```powershell
cargo test  -p nv-ffi-kext
cargo build -p nv-ffi-kext --release
cargo clippy -p nv-ffi-kext --release   # one pre-existing c-string style warning
```

The 45 tests are split as: 19 `mem`, 11 `va`, 15 `fifo`. They all call the
`extern "C"` exports (not the internal helpers) and compare the result with
the `nvgsp-*` crate on the same input; the ring/stamp tests replay whole
sequences and compare state after every step.
