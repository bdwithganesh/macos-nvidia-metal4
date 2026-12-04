# SHIMS: the C ABI between the Rust crates and Apple's plug-in surfaces

Status: specification, 2026-11-28. Nothing in this document has been linked or
run. The C headers in `shims/include/` are the normative declaration; this file
records the mapping, ownership rules, the Apple-side entry points (copied from
the C/C++/ObjC sources, with file and line) and the questions that could not be
answered from the sources available on this host.

Read with:

* `ARCHITECTURE.md` — why the shim layer exists (D2).
* `shims/README.md` — build note: profiles, symbol visibility, `no_std` status.
* `shims/kext/README.md` — replacement order and what cannot move.
* `shims/objc/README.md` — Metal and VideoToolbox shell shapes.

---

## 1. Why this split, in one table

| Apple contract | Rust cannot provide | So the shim owns | Rust owns |
|---|---|---|---|
| `OSObject`/`IOService` C++ classes, `libkmod.a`, kext signing | metaclass, `OSMetaClass` allocation, `KMOD_EXPLICIT_DECL` | object graph, locking, DMA, MMIO, time | decisions, codecs, parsers, planners |
| `MTLDevice` Objective-C protocol | ObjC dispatch, `NSPrincipalClass`, private `MTLIOAccelDevice` | protocol methods, resource objects, IOConnect calls | family/capability policy, metallib parsing, method words |
| `VTVideoDecoderSPI` C vtable | `CMDerivedObjectCreate`, CoreMedia object model | the CM object, pixel-buffer pool, kernel submit | slice parsing, DPB, picture setup, pushbuffer |
| `vk_icd` C ABI | — (C ABI is portable) | ICD entry points | everything else |

The shim is entry points, object lifetime and calls into Rust. It is not a
second implementation.

---

## 2. ABI conventions

### 2.1 Versioned structs

Every config/result struct that can grow begins with `nv_abi`. Fixed-layout value types (`nv_range`, `nv_span`, a single decision record) are frozen and carry no header:

```c
typedef struct nv_abi {
    uint32_t size;          /* in: sizeof(the struct) */
    uint16_t abi_version;   /* out: NV_ABI_VERSION */
    uint16_t flags;
    uint32_t crate_id;
    uint32_t crate_version; /* major<<16 | minor<<8 | patch */
} nv_abi;
```

Rules:

1. For a struct with a header, the caller sets `hdr.size` (use `NV_ABI_INIT(&s)`), then calls.
2. The callee never reads past `hdr.size`; a size below the version-1 prefix
   returns `NV_ERR_ABI`.
3. Additive growth only. Reordering or changing a field's width is a new
   `NV_ABI_VERSION` and a new symbol name, never a silent reinterpretation.
4. `hdr.size` is written back as the size the callee understood, so a newer
   shim can detect an older Rust build.

### 2.2 Handles

Stateful crates expose opaque handles:

| Handle | Crate | Owns |
|---|---|---|
| `nv_gsp_mem_heap` | nvgsp-mem | `VramHeap<NV_GSP_MEM_HEAP_CAP>` free-range table |
| `nv_gsp_mem_clock` | nvgsp-mem | `EvictionClock` |
| `nv_gsp_mem_owners` | nvgsp-mem | `OwnerUseTable` (32 slots) |
| `nv_gsp_va_arena` | nvgsp-va | `ArenaMap` (16384 page owners + LPT owners) |
| `nv_gsp_fifo_ring` | nvgsp-fifo | `Ring` (pushbuffer cursor, sequence) |
| `nv_gsp_fifo_scheduler` | nvgsp-fifo | `RingScheduler` (GR+CE rings, stall state, captures) |
| `nv_gsp_fifo_stamp_queue` | nvgsp-fifo | `StampQueue` (4096 entries) |
| `nv_gsp_video_h264` / `_hevc` | nvgsp-video | decoder state + derived `Layout` |
| `nv_gsp_video_encoder` | nvgsp-video | NVC9B7 `Layout` + `Config` |
| `nv_mtl_air_metallib` | nvmtl-air | `Metallib<'a>` (`Vec<Function>` + names) |
| `nv_accel_flip_queue` | nvaccel | `FlipQueue` (pending flip, skip/empty counters) |
| `nv_accel_presenter` | nvaccel | `Presenter` (`PacingStats` + `FlipQueue` + CE policy) |
| `nv_accel_stamp_book` | nvaccel | `StampBook` |
| `nv_display_head` | nvdisplay-native | `Info` + `ScaledTable` + path/boot |
| `nv_display_hotplug` | nvdisplay-native | `HotplugMachine` |
| `nv_display_cursor` | nvdisplay-native | `CursorPolicy` |

Handles are created by `*_create` and freed by `*_destroy` (or `*_release` for
the arena, which keeps the handle). NULL is never a valid handle; a NULL
argument returns `NV_ERR_BAD_ARGUMENT`. A handle is not thread-safe unless the
header says so; the kext serialises calls with its existing lock, matching the
C++ (`lock_`, `stampCancelLock_`, `submitLock_`).

### 2.3 Ownership

| Kind | Rule |
|---|---|
| Input bytes (`nv_cbuf`) | Borrowed for the call only. The callee never retains it. |
| `nv_mtl_air_metallib` | Exception: the module spans borrow the container, so the container must outlive the handle. Stated in `nv_mtl_air.h`. |
| Output bytes (`nv_buf`) | Caller-owned, caller-sized. Never reallocated. `NV_ERR_NO_SPACE` with the required size in an out-param where the header says so. |
| Returned ranges (`nv_range`) | Offsets relative to the buffer the caller passed, or a base named in the comment. Never host pointers. |
| Returned spans (`nv_span`) | Absolute physical/GPU addresses for results (heap fit, signature, surface). |
| Strings | Fixed-size `char[]` with NUL, or caller buffer + capacity. No `char *` ownership transfer. |
| Handles | Rust-owned. The shim never frees with `free()`/`IOFree`. |

### 2.4 Errors

Stable `nv_status` values (`shims/include/nv_common.h`). Positive returns are
counts or byte lengths; zero is success only where the function documents it.

| nv_status | Value | Typical source condition | IOReturn mapping |
|---|---:|---|---|
| `NV_OK` | 0 | success | `kIOReturnSuccess` |
| `NV_ERR_BAD_ARGUMENT` | -1 | null pointer, bad enum, size 0 | `kIOReturnBadArgument` |
| `NV_ERR_TRUNCATED` | -2 | parser input shorter than the header | `kIOReturnBadArgument` |
| `NV_ERR_UNSUPPORTED` | -3 | valid but unimplemented path | `kIOReturnUnsupported` |
| `NV_ERR_NO_SPACE` | -4 | output buffer too small / ring full | `kIOReturnNoSpace` |
| `NV_ERR_NOT_READY` | -5 | runtime not booted, queue not linked | `kIOReturnNotReady` |
| `NV_ERR_BUSY` | -6 | another client holds the runtime | `kIOReturnBusy` |
| `NV_ERR_NO_MEMORY` | -7 | allocation refusal (quota, reservation) | `kIOReturnNoResources` |
| `NV_ERR_IO` | -8 | transport/MMIO failure | `kIOReturnIOError` |
| `NV_ERR_CHECKSUM` | -9 | EDID/package checksum | `kIOReturnBadArgument` |
| `NV_ERR_RANGE` | -10 | address/length outside the allowed window | `kIOReturnBadArgument` |
| `NV_ERR_NOT_FOUND` | -11 | no component/function/victim | `kIOReturnNotFound` |
| `NV_ERR_STATE` | -12 | call sequence violated | `kIOReturnNotPermitted` |
| `NV_ERR_ABI` | -13 | `hdr.size`/version mismatch | `kIOReturnUnsupported` |
| `NV_ERR_HW` | -14 | GPU reported a fault | `kIOReturnIOError` |
| `NV_ERR_TIMEOUT` | -15 | fence/stall deadline | `kIOReturnTimeout` |
| `NV_ERR_PERMISSION` | -16 | non-admin selector / root receipt | `kIOReturnNotPrivileged` |
| `NV_ERR_FULL` | -17 | stamp queue / registry table full | `kIOReturnNoResources` |
| `NV_ERR_AGAIN` | -18 | transient, retry (hotplug, AUX) | `kIOReturnNotReady` |

`kIOReturnNotFound` and `kIOReturnTimeout` are the two values the project's own
code already uses; the rest are the standard `IOReturn.h` constants. The kext
mapping lives in one `static inline IOReturn nv_to_ioreturn(int32_t)` in the
shim, not in Rust.

Rust-side typed errors keep their own identity. `nvgsp-video` is the one crate
that exposes a C-code mapping (`Error::c_code()`), surfaced as
`nv_gsp_video_error_code()`.

### 2.5 Callbacks and blocking

Rust never sleeps, locks or touches hardware. Two callback shapes appear:

* **Port tables** — the kext's object (`nv_accel_port`, `nv_gsp_va_backend`,
  `nv_hda_mmio`, `nv_net_mmio`, `nv_usb_bus`, `nv_display_gamma_store`).
  Callbacks run on the caller's thread, with the caller's locks held exactly as
  in the C++.
* **Wait I/O** — `nv_gsp_fifo_wait_io` (`now_us`, `read_sem`, `sleep_us`) and
  `nv_gsp_fifo_stamp_io` (`state_for`, `write_stamp`). Rust drives the loop and
  decides; the shim performs the register read and the sleep.

A callback returning non-zero means success unless the header says otherwise
(`state_for` returns a state code, `agdc_override` returns an `nv_status`).

### 2.6 Panic and allocation

* `panic = "abort"` is a hard requirement. No `catch_unwind` may appear at the
  boundary.
* Every wrapper validates lengths with `checked_*` before creating a slice.
  No `unwrap`, no indexing that a header-declared size does not bound.
* Entry points either allocate nothing, or allocate through Rust's global
  allocator. Only `nvgsp-gsp` and `nvmtl-air` can allocate inside the crate
  (`extern crate alloc`); in a kext that requires a `#[global_allocator]`, which
  is not provided today (see `shims/README.md` §3).

---

## 3. Crate-by-crate surface

Each subsection lists: the header, the crate, the exact Apple-side entry point
(copied from source), the handles, the exact exported names (the prototypes are
in the header), and the logic/glue split.

### 3.1 `nvgsp-fw` → `shims/include/nv_gsp_fw.h`

**Apple side.** `NVGspControl : IOService` (`NVGspControl.hpp:39`) —
`start(IOService *provider)`, `stagePackage(const void *bytes, size_t length)`,
`executeBoot()`, `pollStatus()`. The kext owns the package mapping
(`kNVGspPackageBytes`), the DMA buffers (`GspStaging::stage`,
`BooterStaging::stage`, `FwsecStaging::stage`) and every register write.

**Handles.** None. All figures are returned as values (`nv_gsp_fw_package`,
`nv_gsp_fw_booter`, `nv_gsp_fw_fwsec`, `nv_gsp_fw_vbios_fwsec`) or `nv_range`s
into the caller's buffer.

**Functions (21).**

```
nv_gsp_fw_abi_info
nv_gsp_fw_function_count
nv_gsp_fw_package_parse
nv_gsp_fw_package_component
nv_gsp_fw_booter_parse
nv_gsp_fw_booter_signature
nv_gsp_fw_fwsec_parse
nv_gsp_fw_fwsec_signature
nv_gsp_fw_fwsec_patch_frts
nv_gsp_fw_vbios_fwsec_parse
nv_gsp_fw_sequencer_validate
nv_gsp_fw_sequencer_instruction
nv_gsp_fw_gmc_build_init
nv_gsp_fw_gmc_parse_response
nv_gsp_fw_gmc_mmu_notice
nv_gsp_fw_wpr_build_meta
nv_gsp_fw_wpr_plan_fb
nv_gsp_fw_wpr_radix_layout
nv_gsp_fw_initargs_build
nv_gsp_fw_staging_check
nv_gsp_fw_unload_blob
```

**Notes.** `PackageHeader`/`PackageEntry`/`FwsecDescV3`/`WprMeta` are mirrored
field-for-field because the crate asserts their `size_of`/`offset_of`.
`nv_gsp_fw_booter` flattens `FalconLayout` rather than embedding it, so a future
`#[repr(C)]` on the Rust struct cannot silently change the C layout.
`nv_gsp_fw_unload_blob` returns the build-time `UNLOAD_AD10X` (user-supplied via `NVGSP_BOOTER_UNLOAD`, `NV_ERR_NOT_FOUND` when absent); it is a `nv_cbuf` pointing into
the staticlib's `.rodata`, valid for the process lifetime.

| Logic in Rust | Glue in shim |
|---|---|
| package header/entry decode, component lookup, bounds checks | mapping the admin package bytes |
| booter wrapper/HS/layout parse, signature selection by fuse | staging DMA, `syncToDevice`, register writes |
| FWSEC V3 parse, FRTS image patch, signature selection | `FwsecStaging::stage` allocation and programming |
| VBIOS PCIR/BIT/Falcon-table walk | ROM mapping (`IOMemoryMap`) |
| sequencer message decode/validate (not execution) | the polling loop, delays, `sequent` register access |
| GMC init record build (NVKV writer), response/notice decode | `userRpc` transport and the MCTP envelope send |
| WPR meta build, FB layout, radix geometry | WPR register programming, DMA allocation |
| GSP arguments image build (184 B) | queue page-table allocation and BAR programming |
| staging size checks (`BooterStageFailure` codes) | the actual allocate/sync steps that produce those failures |

### 3.2 `nvgsp-gsp` → `shims/include/nv_gsp_control.h`

**Apple side.** Same kext: `NVGspControl::callPlatformFunction`
(`NVGspControl.cpp:2157`) for the display/cursor/stamp names, and
`IOAccelNVGspUserClient::externalMethod(uint32_t selector,
IOExternalMethodArguments *, IOExternalMethodDispatch *, OSObject *, void *)`
(`NVGspControlUserClient.cpp:390`). The selector table is
`methods[]` at `:403-455` (0 commit … 50 nativeDiag615); the Rust functions back
selectors 5/6/17/18 (submit, fence), 11 (rpc), 22/23/26/38 (memory), 20/24/25
(VA), 30/31 (video), 42–48 (native615), 49/50 (display/diag).

**Handles.** None. `CommandQueue` state is a plain `write` index the shim owns;
`RpcSequencer` is a `uint32_t` counter.

**Functions (22).**

```
nv_gsp_control_abi_info
nv_gsp_control_function_count
nv_gsp_control_build
nv_gsp_control_decode_reply
nv_gsp_control_msgq_write
nv_gsp_control_msgq_parse
nv_gsp_control_status_view
nv_gsp_control_enqueue_plan
nv_gsp_control_queue_plan
nv_gsp_control_queue_write
nv_gsp_control_status_entry
nv_gsp_control_publish_status_read
nv_gsp_control_record_build_rpc
nv_gsp_control_record_build_control
nv_gsp_control_element_parse
nv_gsp_control_registry_build
nv_gsp_control_registry_nvkv
nv_gsp_control_sequence_next
nv_gsp_control_init_queue_reset
nv_gsp_control_aux_read
nv_gsp_control_aux_reply_decode
nv_gsp_control_diagnostic_request
```

**Notes.** `nv_gsp_control_build` uses `build_control_into`, so the crate's
`userRpcImpl` 3900-byte limit is **not** applied (the crate documents that
difference); the shim must apply it, exactly as `NVGspControl.cpp:2703` does.
`_registry_build` and `_record_build_*` allocate inside the crate and copy out;
`NV_ERR_NO_SPACE` carries the required length in `out_written`.

| Logic in Rust | Glue in shim |
|---|---|
| 40-byte control header encode/decode, reply precedence | `userRpcImpl` lock, 6 s poll, late-reply state |
| msgq v2 header, element admission, slot math, status read publish | doorbell writes, `IOMemoryMap` of the shared block |
| RPC record framing (32-byte header, signature, sequence) | `queueRpc` enqueue and `pollStatusLocked` thread |
| registry `key=value;` parse, NVKV encode | mapping the registry blob from NVRAM/plist |
| init queue reset window predicate | the actual reset MMIO and timing |
| DP AUX params/reply codec | `NV0073_CTRL_CMD_DP_AUXCH_CTRL` transport |
| diagnostic request whitelist predicate | the RPC send and lifecycle handles |

### 3.3 `nvgsp-mem` → `shims/include/nv_gsp_mem.h`

**Apple side.** `NVGspControl::memAlloc`/`memFree` (`NVGspControl.hpp`, user
client selectors 22/23), `memInfo` (26), `memAdopt` (38),
`diagnosticVramReserve` (41). The kext owns every `IOMemoryDescriptor`, the
VRAM base and the BAR1 window.

**Handles.** `nv_gsp_mem_heap`, `nv_gsp_mem_clock`, `nv_gsp_mem_owners`.

**Functions (30).**

```
nv_gsp_mem_abi_info
nv_gsp_mem_function_count
nv_gsp_mem_heap_create
nv_gsp_mem_heap_destroy
nv_gsp_mem_heap_insert
nv_gsp_mem_heap_remove
nv_gsp_mem_heap_fit
nv_gsp_mem_heap_dump
nv_gsp_mem_plan_alloc
nv_gsp_mem_plan_user_mem
nv_gsp_mem_heap_end
nv_gsp_mem_heap_bytes
nv_gsp_mem_window_end
nv_gsp_mem_placement_order
nv_gsp_mem_handle_for_slot
nv_gsp_mem_first_free_slot
nv_gsp_mem_clock_create
nv_gsp_mem_clock_destroy
nv_gsp_mem_clock_tick
nv_gsp_mem_owners_create
nv_gsp_mem_owners_destroy
nv_gsp_mem_owner_note
nv_gsp_mem_owner_stamp
nv_gsp_mem_select_victim
nv_gsp_mem_evict_one
nv_gsp_mem_plan_save
nv_gsp_mem_clear_saved
nv_gsp_mem_plan_restore
nv_gsp_mem_diagnostic_size
nv_gsp_mem_diagnostic_bounds
```

**Notes.** `VramHeap<CAP>` is a compile-time capacity; this ABI fixes
`NV_GSP_MEM_HEAP_CAP = 512`. A different cap needs a new symbol (Q11).
`nv_gsp_mem_object` mirrors `VramObject` including `saved_chunks` (use
`0xFFFFFFFF` for `None`); the shim converts to/from its `GpuMem[]`.
`evict_one` takes `nv_gsp_mem_evict_fn`; the callback performs the CE copy and
returns non-zero on success, and the Rust side clears `client` on failure
exactly like `evictOneLocked`.

| Logic in Rust | Glue in shim |
|---|---|
| sorted first-fit heap, quota checks, 2 MiB rounding, domain-2 window | `IOBufferMemoryDescriptor` allocation and mapping |
| per-client usage aggregation, eviction victim order, owner stamps | the CE copy that moves a victim, TLB flush |
| save/restore selection and the 4 GiB cap | the S3 copies themselves |
| diagnostic reservation bounds/size rules | the reserved VRAM object and its generation |
| handle/slot arithmetic | `GpuMem[]` slot table and lifetime |

### 3.4 `nvgsp-va` → `shims/include/nv_gsp_va.h`

**Apple side.** `NVGspControl::vaBind`/`vaBindObject`/`vaUnbind` (selectors
20/24/25) and the PD0/PD1/LPT setup in `start()`. PRAMIN reads/writes, PD1
programming, TLB flushes and engine drains stay in C++.

**Handles.** `nv_gsp_va_arena`; `nv_gsp_va_backend` is a callback table.

**Functions (27).**

```
nv_gsp_va_abi_info
nv_gsp_va_function_count
nv_gsp_va_arena_create
nv_gsp_va_arena_destroy
nv_gsp_va_arena_init
nv_gsp_va_arena_release
nv_gsp_va_arena_bind
nv_gsp_va_arena_unbind
nv_gsp_va_arena_unbind_owner
nv_gsp_va_arena_owner
nv_gsp_va_arena_stats
nv_gsp_va_arena_lpt_slot
nv_gsp_va_arena_pd0
nv_gsp_va_arena_chunk
nv_gsp_va_plan_owner_remap
nv_gsp_va_apply_remap
nv_gsp_va_owns_range
nv_gsp_va_region_of
nv_gsp_va_entry_index
nv_gsp_va_region_va
nv_gsp_va_pd0_address
nv_gsp_va_pd1_pde
nv_gsp_va_pte_address
nv_gsp_va_vram_window
nv_gsp_va_shared_window
nv_gsp_va_shared_pte
nv_gsp_va_shared_pde
```

**Notes.** `nv_gsp_va_backend` is exactly `PageTableBackend` (`read64`,
`write64`, `zero`, `fill16`, `alloc_chunk`). `plan_owner_remap` is a two-call
protocol: pass `out = NULL, cap = 0` to get `*out_count`, then call again with
that many entries — the C++ allocates the journal the same way
(`journal = None` first).

| Logic in Rust | Glue in shim |
|---|---|
| PD0/LPT planning, owner tags, split/merge of 2 MiB mappings | PRAMIN 8-byte access, PD1 writes |
| remap journal build and rollback policy | the writes, then the TLB flush and engine drain |
| window geometry (PD1 first slot, table base/bytes) | scratch VRAM allocation and PD1 programming |
| range-ownership predicate, VA geometry helpers | the actual VA space bookkeeping |

### 3.5 `nvgsp-fifo` → `shims/include/nv_gsp_fifo.h`

**Apple side.** `NVGspControl::submitGr`/`submitGrAsync`/`waitGrFence`/
`waitFence` (`NVGspControl.hpp:57-68`), `flipWindow`, and the user-client
selectors 5/6/17/18/21/29/31. `NVAccelerator` calls `nvgsp-stamp-register`,
`nvgsp-stamp-poll`, `nvgsp-ring-progress`.

**Handles.** `nv_gsp_fifo_ring`, `nv_gsp_fifo_scheduler`,
`nv_gsp_fifo_stamp_queue`; `nv_gsp_fifo_wait_io` and `nv_gsp_fifo_stamp_io` are
callback tables.

**Functions (31).**

```
nv_gsp_fifo_abi_info
nv_gsp_fifo_function_count
nv_gsp_fifo_entry_encode
nv_gsp_fifo_entry_decode
nv_gsp_fifo_segment_valid
nv_gsp_fifo_tail_sem
nv_gsp_fifo_tail_stamp
nv_gsp_fifo_tail_segment
nv_gsp_fifo_ring_create
nv_gsp_fifo_ring_destroy
nv_gsp_fifo_ring_plan_host
nv_gsp_fifo_ring_begin_host
nv_gsp_fifo_ring_commit_host
nv_gsp_fifo_ring_build_host
nv_gsp_fifo_ring_plan_segments
nv_gsp_fifo_ring_commit_segments
nv_gsp_fifo_ring_build_segments
nv_gsp_fifo_fence_reached
nv_gsp_fifo_scheduler_create
nv_gsp_fifo_scheduler_destroy
nv_gsp_fifo_scheduler_reset
nv_gsp_fifo_scheduler_wait
nv_gsp_fifo_scheduler_recoveries
nv_gsp_fifo_scheduler_sync
nv_gsp_fifo_stamp_queue_create
nv_gsp_fifo_stamp_queue_destroy
nv_gsp_fifo_stamp_push
nv_gsp_fifo_stamp_entry
nv_gsp_fifo_stamp_reset
nv_gsp_fifo_stamp_advance
nv_gsp_fifo_stamp_mode
```

**Notes.** `nv_gsp_fifo_segment_batch` flattens two `Vec`s
(`tail_words`, `entries`) into fixed arrays bounded by
`EXEC_MAX_SEGMENTS + 2`; the wrapper returns `NV_ERR_NO_SPACE` rather than
truncating. `scheduler_wait` drives `RingScheduler::wait_fence`, whose `engine
== 0` path also needs `stampAdvanceLocked` in C++; whether the wrapper owns both
the scheduler and the stamp queue is Q9.

| Logic in Rust | Glue in shim |
|---|---|
| GPFIFO entry encode/decode, segment validation | PUT/GET register writes, doorbell |
| PB slot accounting, wrap, outstanding, drain/wrap decision | `IOSleep`, `IOLock`, interrupt masking |
| fence wait policy, stall tracker, hang recovery, capture | semaphore reads and the sleep itself (callbacks) |
| CPU stamp queue order, release selection | the GPU stamp write / `stampAdvance` MMIO |
| stamp mode selection | client-channel liveness, queue length accounting |

### 3.6 `nvgsp-display` → `shims/include/nv_gsp_display.h`

**Apple side.** `NVDisplay : IOFramebuffer` (`NVDisplay.cpp:108-302`):
`getDisplayModeCount`, `getDisplayModes`, `getInformationForDisplayMode`,
`getTimingInfoForDisplayMode`, `getPixelInformation`, `setDisplayMode`,
`setGammaTable`, `setCursorImage`, `setCursorState`, `getDDCBlock`; plus
`NVGspControl::callPlatformFunction` names `nvgsp-set-mode`, `nvgsp-scaled-mode`,
`nvgsp-gamma-set`, `nvgsp-gamma-status`, `nvgsp-olut`, `nvgsp-cursor*`,
`nvgsp-dpms`.

**Handles.** None.

**Functions (32).**

```
nv_gsp_display_abi_info
nv_gsp_display_function_count
nv_gsp_display_edid_parse
nv_gsp_display_edid_timing
nv_gsp_display_edid_refresh
nv_gsp_display_edid_dtd
nv_gsp_display_edid_vic
nv_gsp_display_edid_have
nv_gsp_display_mode_validate
nv_gsp_display_mode_from_edid
nv_gsp_display_mode_vpll
nv_gsp_display_surface_valid
nv_gsp_display_surface_fits
nv_gsp_display_gamma_identity
nv_gsp_display_gamma_from_planes
nv_gsp_display_gamma_bytes
nv_gsp_display_gamma_surface
nv_gsp_display_cursor_pack
nv_gsp_display_cursor_control
nv_gsp_display_cursor_move
nv_gsp_display_dp_lanes
nv_gsp_display_dp_edid_plan
nv_gsp_display_aux_dpcd_read
nv_gsp_display_aux_dpcd_write
nv_gsp_display_aux_edid_offset
nv_gsp_display_aux_edid_read
nv_gsp_display_aux_set_data
nv_gsp_display_mode_method
nv_gsp_display_stream
nv_gsp_display_imp
nv_gsp_display_ramht_hash
nv_gsp_display_ramht_ctxdma
```

**Notes.** `nv_gsp_display_edid_parse` returns a value copy of `Info` (about
1.3 KiB) with all 32 timings. `mode_method` returns `NV_ERR_NOT_FOUND` when the
crate returns `None` (the snapshot value must be left untouched).
`aux_*` build the 48-byte params block only; the AUX transaction is the shim's.

| Logic in Rust | Glue in shim |
|---|---|
| EDID base/CTA/DTD/VIC parse, name, range descriptor | DP AUX / DDC reads and retries |
| 10-word mode validation, VPLL, blanking symbols, surface validation | the method stream write (`modesetHead0`) |
| OLUT/ILUT word layout, gamma quantiser, surface address | `vramAccess`, ctxdma/RAMHT programming, readback |
| cursor packing, control/move words, buffer offsets | cursor PIO, `CONTROL_CURSOR` writes, RAMHT slot |
| method-value selection per offset | the actual register writes at `0x688000 + offset` |

### 3.7 `nvgsp-video` → `shims/include/nv_gsp_video.h`

**Apple side.** Two surfaces:

* kernel: `NVGspControl::videoOpen`, `videoSetup`, `videoRing`, `videoMarkDeadLocked`,
  `videoRunlistDiagLocked` (`NVGspControl.hpp:80, 1038-1039, 1077-1078`), user-client
  selectors 30/31.
* user: `NVVTDecoder` — `CMFactoryFunction NVVT_H264_CreateInstance`, the
  `CMBaseClass`/`VTVideoDecoderClass` vtable (`NVVTDecoder.cpp:460-474`).

**Handles.** `nv_gsp_video_h264`, `nv_gsp_video_hevc`,
`nv_gsp_video_encoder`; `nv_gsp_video_addrs` carries the DMA addresses.

**Functions (30).**

```
nv_gsp_video_abi_info
nv_gsp_video_function_count
nv_gsp_video_error_code
nv_gsp_video_h264_create
nv_gsp_video_h264_destroy
nv_gsp_video_h264_param_nal
nv_gsp_video_h264_set_addrs
nv_gsp_video_h264_push_frame
nv_gsp_video_h264_end
nv_gsp_video_h264_depth
nv_gsp_video_hevc_create
nv_gsp_video_hevc_destroy
nv_gsp_video_hevc_param_nal
nv_gsp_video_hevc_set_addrs
nv_gsp_video_hevc_push_frame
nv_gsp_video_hevc_end
nv_gsp_video_hevc_depth
nv_gsp_video_engine_descriptor
nv_gsp_video_channel_params
nv_gsp_video_falcon_promote
nv_gsp_video_object_params
nv_gsp_video_find_runlist
nv_gsp_video_chram_entry
nv_gsp_video_runlist_token
nv_gsp_video_sem_release
nv_gsp_video_encoder_create
nv_gsp_video_encoder_destroy
nv_gsp_video_encoder_configure
nv_gsp_video_encoder_push
nv_gsp_video_encoder_result
```

**Notes.** `push_frame` is a composition the C++ also performs
(`begin` → `Stream::begin/slice/end` → `push`) because the stream writes into
the caller's DMA block at `NVDEC_IN_SETUP/SLICES/BITSTREAM`. The wrapper keeps
`H264Decoder`/`HevcDecoder` and the `Layout` derived from the active SPS, so the
C side never passes a layout. `nv_gsp_video_encoder_*` wraps `layout_init`,
`setup_init`, `headers`, `push`, `result`; the NVC9B7 surface copy
(`pack`) is caller-driven.

| Logic in Rust | Glue in shim |
|---|---|
| SPS/PPS/slice parse, DPB/POC/output order | the bitstream DMA copy |
| picture setup, scaling/tile tables, pushbuffer words | the GR/NVDEC submission (selectors 45/48) |
| encoder SPS/PPS/setup/push/status decode | the surface pack and the fence poll |
| falcon promote/channel alloc/runlist payloads | RM RPCs and VRAM/USERD allocation |
| engine/chid/handle constants | the actual channel open and runlist schedule |

### 3.8 `nvmtl-air` → `shims/include/nv_mtl_air.h`

**Apple side.** `NVMTLCompiler.m` (`nvSaveMetallib`, `nvSaveAir`,
`nvExtractLinkedAir`, `:1230-1257`) and `NVMTLDevice.m` (`nvNoteMetallib`,
`nvAirFor:`); the Metal bundle's `-newLibraryWithData:error:` /
`-newLibraryWithFile:error:` are the callers.

**Handles.** `nv_mtl_air_metallib` (borrows the container).

**Functions (10).**

```
nv_mtl_air_abi_info
nv_mtl_air_function_count
nv_mtl_air_is_bitcode
nv_mtl_air_unwrap_bitcode
nv_mtl_air_cacheable
nv_mtl_air_metallib_create
nv_mtl_air_metallib_destroy
nv_mtl_air_metallib_count
nv_mtl_air_metallib_function
nv_mtl_air_find_linked
```

**Notes.** `find_linked` needs the inner-function predicate from
`air_read`/`airir.c`, which is not ported; the shim passes
`nv_mtl_air_defines_fn`, keeping the C order (fast reject → parse → first
module defining the name).

| Logic in Rust | Glue in shim |
|---|---|
| fat/universal table, MTLB header, function list, tags | the file read and the cache directory |
| bitcode wrapper header | writing `link-<pid>-<name>.air` |
| cacheability gates for `nvSaveMetallib`/`nvSaveAir` | `NSData`/file I/O |
| linked-module walk | `air_read` + `strcmp` over inner names (callback) |

### 3.9 `nvmtl-caps` → `shims/include/nv_mtl_caps.h`

**Apple side.** `-[NVMTLDevice supportsFamily:]` and `nvCapabilityRecord`
(`NVMTLDevice.m:256-281, 6025, 6110-6128`) plus `NVMTL4.m:103-119` for the gate
inputs. The environment/NVRAM reads stay in ObjC; Rust gets the values.

**Handles.** None.

**Functions (11).**

```
nv_mtl_caps_abi_info
nv_mtl_caps_function_count
nv_mtl_caps_decide
nv_mtl_caps_decide_process
nv_mtl_caps_supports_family
nv_mtl_caps_resolve
nv_mtl_caps_working_set
nv_mtl_caps_family_name
nv_mtl_caps_env_flag
nv_mtl_caps_feature_profile
nv_mtl_caps_receipt_honored
```

**Notes.** `AdvertisedFamilies` is an 8-bit mask; the C struct exposes the mask
and a count, and `supports_family` decodes a raw `MTLGPUFamily` value. Apple
families 1001..1009 cannot be represented by construction.

| Logic in Rust | Glue in shim |
|---|---|
| baseline advertisement, Metal3/Metal4 gates, mesh tri-state | `getenv`, NVRAM property reads |
| receipt (`nvmtl-metal3`/`nvmtl-metal4`) honour rules | file stat (owner/mode) and property read |
| capability record (tiers, limits, refusals) | turning the record into `NSNumber`/`NSDictionary` |
| working-set arithmetic | `VRAM,totalMB` property read |

### 3.10 `nvaccel` → `shims/include/nv_accel.h`

**Apple side.** `NVAccelerator : IOGraphicsAccelerator2`
(`NVAccelerator.cpp:1407-1514`): `probe`, `start`, `stop`, `free`,
`newUserClient(task*, void*, unsigned int, IOUserClient**)`, `getStampMemory`,
`newEventMachine`, `createUserGPUTask`, `createKernelGPUTask`,
`populateAccelConfig`, `configureDevice`, `teardownDevice`,
`newDisplayMachine`, `newDisplayPipe`, `newSysMemory`, `newVidMemory`,
`newResource`, `newMemoryMap`, `newCommandQueue`, `setProperty`.
`NVGraphicsDeviceControl : AppleGraphicsDeviceControl` —
`vendor_doDeviceAttribute(unsigned int attr, unsigned long *in, unsigned long
inSize, unsigned long *out, unsigned long *outSize)`
(`NVAccelerator.cpp:1242`). `NVAccelDisplayMachine : IOAccelDisplayMachine`,
`NVAccelDisplayPipe : IOAccelDisplayPipe`.

**Handles.** `nv_accel_launch`, `nv_accel_crash_guard`,
`nv_accel_flip_queue`, `nv_accel_stamp_book`; `nv_accel_port` is
the 16-callback table (exactly `ports::AcceleratorPort`).

**Functions (42).**

```
nv_accel_abi_info
nv_accel_function_count
nv_accel_start
nv_accel_launch_create
nv_accel_launch_destroy
nv_accel_launch_step
nv_accel_launch_on_go
nv_accel_launch_failure
nv_accel_crash_create
nv_accel_crash_destroy
nv_accel_crash_boot
nv_accel_crash_arm
nv_accel_crash_disarm
nv_accel_crash_armed
nv_accel_agdc_size
nv_accel_agdc_vendor_info
nv_accel_agdc_gpu_capability
nv_accel_agdc_flag_word
nv_accel_agdc_framebuffers
nv_accel_agdc_fb_flag
nv_accel_agdc_711
nv_accel_prop_lookup
nv_accel_publish_start
nv_accel_queue_create
nv_accel_queue_destroy
nv_accel_queue_submit
nv_accel_queue_take
nv_accel_queue_pending
nv_accel_presenter_create
nv_accel_presenter_destroy
nv_accel_presenter_note
nv_accel_presenter_pending
nv_accel_presenter_report
nv_accel_presenter_rings
nv_accel_presenter_publish
nv_accel_stamp_create
nv_accel_stamp_destroy
nv_accel_stamp_begin
nv_accel_stamp_record
nv_accel_stamp_observe
nv_accel_stamp_retire
nv_accel_stamp_watchdog
```

**Notes.** `nv_accel_start` performs the `start()` order through the port; the
shim calls it with `locks_ok` and `stamp_buffer_ok` already determined, and gets
`StartOutcome` back (0 started, 1 no locks, 2 no stamp memory, 3 family failed).
`agdc_size` returns the byte count per attribute (0x2c/0xb0/0x196c/0xdc/0xc), so
the shim can size its stack buffer before `agdc_*`.

| Logic in Rust | Glue in shim |
|---|---|
| start order, native-stamp admission, crash guard, boot-hold release | `IOGraphicsAccelerator2::start`, property publication |
| AGDC attribute bytes (0x1/0x3/0x711/0x921/0x925/0x980/0x2001) | `vendor_doDeviceAttribute` dispatch and overrides |
| flip pacing/classification, 256-entry rings, CE retry policy | the actual `submitFlip` and vblank callbacks |
| stamp accept/cancel/retire order, watchdog | `nvgsp-submit-stamp`, `nvgsp-stamp-poll` calls |
| property key/type table | `setProperty`/`removeProperty` |

### 3.11 `nvdisplay-native` → `shims/include/nv_display.h`

**Apple side.** `NVDisplay : IOFramebuffer` and `NVDA : NVDisplay`
(`NVDisplay.cpp:108, 312`): `probe`, `start`, `stop`, `free`,
`enableController`, `getDisplayModeCount`, `getDisplayModes`,
`getInformationForDisplayMode`, `getTimingInfoForDisplayMode`,
`getPixelInformation`, `getCurrentDisplayMode`, `setDisplayMode`,
`validateDetailedTiming`, `setDetailedTimings`, `setGammaTable`,
`setCursorImage`, `setCursorState`, `getDDCBlock`,
`registerForInterruptType`, `unregisterInterrupt`, `setInterruptState`,
`handleEvent` (used inside `nvSetPowerState`).

**Handles.** `nv_display_head`, `nv_display_hotplug`, `nv_display_cursor`;
`nv_display_gamma_store` is a callback table.

**Functions (32).**

```
nv_display_abi_info
nv_display_function_count
nv_display_edid_parse
nv_display_head_create
nv_display_head_destroy
nv_display_head_replace_edid
nv_display_head_mode_count
nv_display_head_fill_modes
nv_display_head_mode_info
nv_display_head_timing_info
nv_display_head_pixel_info
nv_display_head_default
nv_display_head_set_mode
nv_display_head_validate_timing
nv_display_head_add_scaled
nv_display_head_scaled_needed
nv_display_probe_decide
nv_display_probe_scores
nv_display_refresh_override
nv_display_gamma_os
nv_display_gamma_identity
nv_display_gamma_program
nv_display_hotplug_create
nv_display_hotplug_destroy
nv_display_hotplug_step
nv_display_cursor_create
nv_display_cursor_destroy
nv_display_cursor_probe
nv_display_cursor_image
nv_display_cursor_state
nv_display_surface_fits
nv_display_surface_bytes
```

**Notes.** `head_create` copies the EDID into the handle and keeps the boot
raster/path; `set_mode` takes the shim's `fCurMode` because the crate's
`ModeEnv.current_mode` is an input. `set_mode` returns `Unchanged` / `Scaled`
(width,height) / `Program` (10-word timing), matching `SetModePlan`.

| Logic in Rust | Glue in shim |
|---|---|
| mode table, default mode, EDID→mode mapping, scaled validation | `IODisplayModeInformation`/`IODetailedTimingInformationV2` filling |
| hotplug state machine (absent samples, retries, EDID re-read) | `nvgsp-hotplug-register`, AUX polls, `handleEvent` |
| gamma table → LUT words, identity check, readback compare | `vramAccess` LUT read/write |
| cursor policy (size clamp, pack, visibility) | `nvgsp-cursor-image/move/show` |
| probe/fallback decision, probe scores | personalities, `IOFramebuffer` attach, GOP fallback |
| surface/aperture fit checks | `getApertureRange`, `createMappingInTask` |

### 3.16 Crates that appeared after this lane's input list

`crates/` now also contains two crates that were not in the file list this
specification started from (`docs/PORT-nvprobe.md` and `docs/PORT-nvvt.md` were
written by their lanes while this document was being produced):

| Crate | Source | Role | Status here |
|---|---|---|---|
| `nvprobe` | `NVFBProbe/NVFBProbe.cpp`, `NVMSIProbe/NVMSIProbe.cpp` | read-only PCI/BAR/Falcon/capability/ROM/NVRAM diagnostics | **no header in this pass** |
| `nvvt` | `NVVTDecoder/` + `nvgsp-video` | the VideoToolbox plug-in object (`session::Object`, `Session`, `handoff::Engine`, `traits::{VtSession, FormatDescription, SampleBuffer, PixelBuffer, Clock}`) | **no header in this pass** |

Why they are not specified yet: both are trait-heavy (`ProbeHardware`,
`VtSession`, `Engine`, `PixelBuffer`), so their C ABI is a callback-table design
that needs its own review; rushing it would repeat the mistakes this pass just
corrected in `nv_accel.h` and `nv_display.h`. The ObjC shell in
`shims/objc/README.md` already names the `nvvt` object boundaries, and the
kernel/kext split for `nvprobe` is the same `IOService::start` story as
`nv_gsp_fw` (read registers, publish properties). Tracked as Q13.

---

## 4. Ownership matrix (all crates)

| Object | Created by | Freed by | May outlive the call? | Crosses threads? |
|---|---|---|---|---|
| `nv_gsp_mem_heap` | `_heap_create` | `_heap_destroy` | yes | no (caller locks) |
| `nv_gsp_mem_clock`/`_owners` | `_create` | `_destroy` | yes | no |
| `nv_gsp_va_arena` | `_arena_create` | `_arena_destroy` | yes | no |
| `nv_gsp_fifo_ring` | `_ring_create` | `_ring_destroy` | yes | no |
| `nv_gsp_fifo_scheduler` | `_scheduler_create` | `_scheduler_destroy` | yes | no |
| `nv_gsp_fifo_stamp_queue` | `_stamp_queue_create` | `_stamp_queue_destroy` | yes | no |
| `nv_gsp_video_h264/_hevc` | `_create` | `_destroy` | yes (session) | one VT session thread |
| `nv_gsp_video_encoder` | `_create` | `_destroy` | yes | no |
| `nv_mtl_air_metallib` | `_metallib_create` | `_metallib_destroy` | yes, container must outlive | no |
| `nv_accel_flip_queue` | `_queue_create` | `_queue_destroy` | yes | no (accelerator lock) |
| `nv_accel_presenter` | `_presenter_create` | `_presenter_destroy` | yes | no |
| `nv_accel_stamp_book` | `_stamp_create` | `_stamp_destroy` | yes | no |
| `nv_accel_launch` | `_launch_create` | `_launch_destroy` | yes | no |
| `nv_accel_crash_guard` | `_crash_create` | `_crash_destroy` | yes | no |
| `nv_display_head` | `_head_create` | `_head_destroy` | yes | no (framebuffer lock) |
| `nv_display_hotplug` | `_hotplug_create` | `_hotplug_destroy` | yes | no |
| `nv_display_cursor` | `_cursor_create` | `_cursor_destroy` | yes | no |

Every "no" is the same contract as the C++ it replaces: the kext holds its
`IOLock` around the call, and Rust does not start threads.

---

## 5. Cross-crate call flows

**A. `memAlloc` (user client selector 22).**
`nv_gsp_mem_plan_alloc` (quota/rounding/window) → `nv_gsp_mem_heap_fit`
(placement) → shim allocates `IOBufferMemoryDescriptor` and inserts the range →
`nv_gsp_va_arena_bind` (PTE plan + backend writes) → return `{slot, VA, bytes}`.
On failure: `nv_gsp_mem_select_victim`/`evict_one` → CE copy in the shim → retry.

**B. `setDisplayMode` (`NVDisplay::setDisplayMode`).**
`nv_display_head_set_mode` (plan) → `Program`: `nv_gsp_display_mode_validate`
(10-word timing) + `nv_gsp_display_mode_method` per offset → shim writes the
method stream → `nv_gsp_display_gamma_*` if the OLUT changes → hotplug/mode
bookkeeping stays in the shim.

**C. Decode frame (`NVVTDecoder::decodeFrame`).**
`nv_gsp_video_h264_push_frame` (parse + DPB + setup + pushbuffer) → shim sends
selector 45 with the words → polls `NVDEC_IN_SEM` → `emitSurface` (C++ detile)
→ `VTDecoderSessionEmitDecodedFrame`.

---

## 6. Build note (summary)

Full text in `shims/README.md`. The load-bearing facts:

* `panic = "abort"` is already in `[profile.release]`; a kext build must also
  pass `-C panic=abort` because the dev profile unwinds.
* No crate declares `crate-type = ["staticlib"]` and this lane must not change
  `Cargo.toml`. A wrapper crate (`nv-ffi`) is the intended home for the
  `extern "C"` bodies.
* Every crate except `nvgsp-gsp` has `#![forbid(unsafe_code)]` (that one has no lint either way), so an FFI module cannot live inside
  them; it belongs in the wrapper crate, which is the only `unsafe` holder.
* Verified `no_std` status: `nvgsp-fw`, `nvgsp-gsp`, `nvmtl-air` are
  `#![no_std]`; `nvgsp-display`, `nvgsp-video`, `nvdisplay-native` are
  `no_std` outside tests. `nvgsp-mem`, `nvgsp-va`, `nvgsp-fifo` are now
  `no_std` + `alloc` with a default `std` feature (cargo check
  `--no-default-features` passes for all three; see `docs/PORT-nostd.md`).
  `nvmtl-caps` and `nvaccel` still build with
  `std`.
* `nvgsp-gsp` and `nvmtl-air` use `extern crate alloc`; a kext staticlib needs a
  `#[global_allocator]` for them. The user-space bundle does not.
* Naming: `#[no_mangle] pub extern "C" fn nv_<crate>_<object>_<verb>`.
  `shims/templates/ffi_skeleton.rs` shows the pattern.
* Symbols are global in a staticlib. Call each crate's `*_function_count()` once
  from the shim as a link smoke test, because LTO/archive-member selection can
  otherwise drop an unused entry point.

---

## 7. Unresolved questions

### Apple APIs (could not be verified from the sources on this host)

**Q1. `IOAcceleratorFamily2` event/fence machine offsets.**
`NVAccelerator.cpp:1476-1478` reads the event machine at
`IOGraphicsAccelerator2 + 0x380` and `:704` reads
`IOAccelEventMachine2` from `accel_ + 0x380`; a fence machine is at `+0x390`
(`PORT-nvaccel.md:189-191`). Question: does the KDK used for the target macOS
expose a declared accessor (`getEventMachine()` or a member) for these, or must
the shim keep the raw offsets? We cannot answer without the KDK headers.

**Q2. `IOAccelDisplayPipeTransaction2` field offsets.**
`NVAccelerator.cpp:252-260` uses `+0x38` (gamma table pointer), `+0x48`
(dirty/colour bits) and `+0x60` (the `IOAccelEvent` a transaction waits on).
Question: are these fields declared in any KDK header for the deployment
version, and if so under which names? If not, the shim keeps the offset
arithmetic and the Rust side must never see these structs.

**Q3. `IOAccelSysMemory::withMemoryDescriptor` symbol.**
`NVAccelerator.cpp:249-251` calls it through an `__asm` mangled symbol
(`__ZN16IOAccelSysMemory20withMemoryDescriptorEP22IOGraphicsAccelerator2P16IOAccelResource2P18IOMemoryDescriptor`).
Question: is that symbol present with that mangling in the deployment KDK, or
does the supported path go through `IOAccelSysMemory::initWithMemoryDescriptor`?
The shim's link will fail loudly if the mangling is wrong; the Rust side is not
affected.

**Q4. `MTLGPUFamilyMetal4` (raw 5002).**
`nvmtl-caps` uses raw values (`family.rs:23-42`). Question: which SDK declares
`MTLGPUFamilyMetal4`, and does `-[MTLDevice supportsFamily:]` accept the raw
5002 on the deployment OS where the enum may be absent? Until confirmed, the
ObjC shell must compare raws itself rather than pass an enum it cannot name.

**Q5. Private `MTLIOAccelDevice` still present.**
`NVMTLDriver/build.sh` links with `-undefined dynamic_lookup` because
`MTLIOAccelDevice` is not in `Metal.tbd`; `NVMTLDevice.m:1-9` says subclassing
it is what breaks the `_MTLDevice`/`MTLIOAccelDevice` tail-call loop. Question:
does the deployment Metal.framework still export the private class and
`-initWithAcceleratorPort:`, or must the shell move to a different private entry
(`MTLIOAccelService`/`MTLDevice` factory)? This decides whether the ObjC shell
can keep its current base class.

**Q6. `VTVideoDecoderClass` class version.**
`NVVTDecoder/spi/VTVideoDecoderSPI.h` defines versions 1..3 and
`NVVTDecoder.cpp:464-467` initialises version 1 with two functions and eight
NULLs. Question: does the deployment VideoToolbox still accept class version 1
with that exact slot count, or does it require version 2/3 fields (e.g.
`canAcceptFormatDescription`, `finishDelayedFrames`)? The in-tree SPI header is
a copy, not the SDK's.

**Q7. CoreMedia plug-in signing.**
`NVVTDecoder.cpp:476` and `NVMTLDevice.m:6131-6135` state that
`/Library/Video/Plug-Ins` bundles load only when Apple-signed. Question: on the
target build, is the in-process `VTRegisterVideoDecoderWithInfo` path still the
only supported route for a locally signed bundle, or has the check changed? The
source's workaround stays regardless; the question is only whether the bundle
path can ever be used.

### Engineering questions (not Apple APIs)

**Q8. Where does the `extern "C"` wrapper live?**
No crate can host it (all but `nvgsp-gsp` forbid `unsafe`, and that one is still a pure crate) and this lane may not change
`Cargo.toml`. Proposal: a new `crates/nv-ffi` with `crate-type =
["staticlib"]`, one module per header, `unsafe` allowed only there. Needs the
crate owner's approval.

**Q9. Ring/stamp ownership in `nvgsp-fifo`.**
`RingScheduler::wait_fence`'s engine-0 path expects the caller to run
`stampAdvanceLocked` (the C++ does it inside the same lock). The header exposes
`scheduler_*` and `stamp_*` as separate handles. Question for the kext lane:
should the wrapper own both and perform the advance inside `scheduler_wait`, or
does the shim keep the two objects and the ordering? The C++ ordering
(`NVGspControl.cpp:7418-7477`) must not change.

**Q10. Vulkan ICD (`nvk-macos`) has no header.**
`ARCHITECTURE.md` lists a Vulkan ICD lane, but `nvk-macos` is not among the
crates this lane was given and has no `PORT-*.md`. Question: does it need its
own `nv_vk.h` (the `vk_icd` C ABI is already C, so the shim is thinner), or is
it out of scope for this deliverable?

**Q11. `nv_gsp_mem` heap capacity.**
`VramHeap<CAP>` needs a compile-time cap; the header fixes 512 free ranges.
Question: what is the largest free-range count the shipped `NVGspControl`
produces (number of `GpuMem` slots minus reserved), so the cap is not a guess?

**Q13. `nvprobe` and `nvvt` headers.**
Both crates exist in `crates/` but were not in this lane's input list, and both
need callback-table headers (see §3.16). Question: are they part of this
deliverable (then `nv_probe.h` and `nv_vt.h` follow the same conventions), or do
their owning lanes specify their own ABI? Until answered, the ObjC VT shell has
two candidate call paths (`nvgsp-video` directly, or `nvvt`), and this document
should not pretend they are interchangeable: `nvvt` owns the CM object state
machine, `nvgsp-video` owns the codec.

---

## 8. Verification log

Read for this document (2026-11-28):

  `docs/PORT-{nvaccel,nvdisplay-native,nvmtl-air,nvmtl-caps}.md`
  (mapping and shim-boundary sections).
* Every `crates/*/src/lib.rs` plus the modules whose public items appear in a
  header (`control.rs`, `msgq.rs`, `registry.rs`, `diagnostic.rs`, `heap.rs`,
  `quota.rs`, `policy.rs`, `evict.rs`, `arena.rs`, `windows.rs`, `remap.rs`,
  `ring.rs`, `fence.rs`, `stamp.rs`, `exec.rs`, `tail.rs`, `edid.rs`, `mode.rs`,
  `gamma.rs`, `cursor.rs`, `dp.rs`, `params.rs`, `ramht.rs`, `metallib.rs`,
  `lookup.rs`, `gates.rs`, `decision.rs`, `capabilities.rs`, `gate.rs`,
  `agdc.rs`, `flip.rs`, `ports.rs`, `props.rs`, `modes.rs`, `fallback.rs`,
  `hotplug.rs`, `surface.rs`, `telemetry.rs`, `sensors.rs`, `smc.rs`, `perf.rs`,
  `x86pp.rs`, `ring.rs`/`stream.rs`/`codec.rs` (audio), `mmio.rs`/`rtl8126`,
  `xhci.rs`/`usb4`).
* C/C++ entry points: `NVGspControl.hpp/.cpp` (start, callPlatformFunction,
  selector table), `NVGspControlUserClient.cpp` (`externalMethod`,
  `methods[]`), `NVAccelerator.cpp` (classes, overrides, AGDC), `NVDisplay.cpp`
  (class + overrides), `NVMTLDriver/Info.plist`, `NVMTLDevice.m` (class,
  `initWithAcceleratorPort:`, `class_addProtocol`, `nvVideoRegister`),
  `NVVTDecoder/Info.plist`, `NVVTDecoder.cpp` (vtable, factory, registration),
  `NVVTDecoder/spi/{CMBaseObjectSPI,VTVideoDecoderSPI}.h`, `build.sh` files,
  `module.cpp` files.

Not verified: kext linking with a Rust staticlib on this Xcode, the KDK private
APIs in Q1–Q3, the deployment Metal/VideoToolbox behaviour in Q4–Q7. No
readiness claim is made for any function in this document; the crates' own
`PORT-*.md` files carry the per-function status, and `docs/COVERAGE.md` carries
the measured numbers.