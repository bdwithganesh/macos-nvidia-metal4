# PORT: nvk-macos-glue

macOS-specific NVK glue: the NVGspControl kernel ABI, the two presentation
backends (`VK_KHR_display` zero-copy scan-out and the `VK_EXT_metal_surface`
CALayer/IOSurface path), the macOS extension/feature delta, and the
`CAMetalLayer`/`NSWindow` lifetime rules.

- Crate: `crates/nvk-macos-glue`
- Sources (read-only): `C:\hw\src\drivers\nvidia-metal-drivers-macos\nvk-macos`
  (12 files, **7,271 non-blank lines** as exported; the patch embeds copies of
  the new files, so its hunks are counted once in the total but not double
  counted in §2)
- Host: Windows 11 Pro x86_64, rustc 1.100.0, edition 2024
- Verification: `cargo test -p nvk-macos-glue` — **102 tests, 0 failed**
  (37 unit + 64 integration + 1 doctest); `cargo clippy --all-targets` is clean
  for the crate (only the workspace's pre-existing unused-dependency warnings)
- No Vulkan headers, no Mesa, no IOKit/Metal linkage, no `unsafe`.
- Boundaries are traits: `abi::KextUserClient` (one `IOConnectCallMethod`),
  `layer::LayerContents` (CALayer/IOSurface) and `wsi::WsiPlatform` (the
  Vulkan surface-query set), implemented by `DisplayBackend` and
  `LayerBackend`.

The port is the glue logic only. Mesa-internal patch hunks (queue submission
merge, NAK/tessellation changes, NIR query kernel, loader wiring) are listed as
deferred in §3 and are deliberately not re-implemented.

---

## 1. Source map

Line numbers refer to the 2026-11-28 export in `C:\hw\src`.

### 1.1 Files

| File | Lines | Role in the port |
|---|---:|---|
| `nvkmd_macos.c` | 1,425 | NVGspControl user client: memory/VA/exec/fence/present, device-lost diagnostics |
| `nvk_macos_wsi.c` | 551 | `VK_KHR_display` surface + zero-copy VRAM scan-out swapchain |
| `nvk_macos_layer_wsi.c` | 488 | `VK_EXT_metal_surface` windowed swapchain, present thread, IOSurface rotation |
| `nvk_macos_layer.m` | 40 | CALayer size (`bounds × contentsScale`) and `setContents` |
| `nvkmd_macos_submit.h` | 32 | 64-segment batching + chain validation helpers |
| `libdrm_stubs.c` | 35 | Linker-only DRM stubs (no logic; not ported) |
| `mesa-26.0.8-macos-nvk.patch` | 3,910 | The Mesa-side delta (extension tables, feature gating, build, hooks) |
| `vkcopy.c` | 254 | Transfer-queue test app (behavioural reference only) |
| `vkpresent.c` | 233 | Display present test app (behavioural reference only) |
| `vkwindow.m` | 229 | Window/layer rules used by the lifetime model |
| `README.md` | 42 | Context/evidence, not logic |
| `dgc/nvkmd_macos_submit.h` | 32 | Byte-identical duplicate of the header |

Line references in the tables below are file lines (blank lines included).

### 1.2 Kernel ABI (`nvkmd_macos.c`, `nvkmd_macos_submit.h`)

| Source | Rust | Status |
|---|---|---|
| selector table `:5-24` | `abi::{Selector, Selector::ALL}` | full (14 selectors incl. unused 17) |
| `:76-103` pdev fields | `abi::{KextAbi, properties::*}` + `extensions::KextEnv` | full |
| `:105-176` dev/ctx/slab structs | layout constants in `abi`/`submit`; the C structs themselves stay in the shim | layout only |
| `:227-252` fence wait + 5 s chunking | `abi::Request::FenceWait`, `Kext::fence_wait_once`, `WAIT_CHUNK_US` | full |
| `:254-261` BAR0 peek | `Kext::peek`, `PTIMER_*` | full |
| `:263-275` memInfo | `Request::MemInfo`, `Kext::mem_info` | full |
| `:277-302` VA bind/unbind + legacy fallback | `Request::{VaBind, VaUnbind}`, `Kext::{va_bind, va_unbind}`, `legacy_unbind_pages` | full |
| `:306-502` binary/timeline sync | not in this crate — `vk_sync` semantics are Mesa's; the kext-facing fence mapping is `WaitError` | deferred (§3) |
| `:504-568` mem free/map/unmap | `Request::MemFree`, `abi::{map_type, MapOptions}` | full for ABI; `IOConnectMapMemory64` stays in the shim |
| `:572-620` `macos_va_bind_mem` | `abi::bind_window` + `Request::VaBindObject` | full |
| `:622-635` unbind rounding | `abi::unbind_range` | full |
| `:637-657` VA free/leak policy | `bind_window` reservation clamp | partial: leak-on-failed-unbind is documented, heap ownership stays in the shim |
| `:681-693` acquire words | `submit::acquire_words` | full (golden vector) |
| `:695-724` acquire push slots | `submit::{pack_acquires, acquire_slot, max_acquires_per_slot}` | full |
| `:726-758` cross-engine wait placement | `submit::wait_placement` | full decision table |
| `:760-809` selector-21 exec + batching | `submit::{exec_chains_valid, exec_batch_count, ExecEntry}`, `Request::ExecSegments` | full |
| `:811-834` signal attach | `vk_sync` seq attach stays in the Mesa sync type; the port only carries the sync engine/seq split | deferred |
| `:881-931` VA arena | `abi::{ARENA_BASE, REPLAY_BASE, ARENA_END, bind_window}` | full constants/policy |
| `:933-1143` suballocation | `abi::{suballoc_layout, SUB_MAX, SUB_ALIGN, SLAB_TAG}` | policy only (allocator stays in Mesa) |
| `:1145-1152` tiled mem | `CreateError` path only | not applicable (returns `VK_ERROR_FEATURE_NOT_PRESENT` in C) |
| `:1154-1173` context engine choice | `submit::gr_state_owner`, `extensions::{dgc_available, queue_families}` | full |
| `:1175-1193` PTIMER | `abi::ptimer_from_samples` | full |
| `:1220-1228` `nvkmd_macos_has_dgc` | `extensions::dgc_available` | full |
| `:1232-1265` present / presentStop | `abi::{PresentParams, Request::Present, Kext::present, Kext::present_stop}`, `wsi::PresentCall` | full |
| `:1271-1342` device-lost diagnostics | `abi::{properties, xid_description}` | data only; printing stays in the shim |
| `:1411-1520` pdev bring-up | `abi::{KextAbi, properties, map_type}`, `extensions::KextEnv` | gating/decoding full |
| `nvkmd_macos_submit.h:5-35` | `submit::{ExecEntry, exec_chains_valid, exec_batch_count}` | full |

Request layouts (scalar words are `u64`; struct payloads are little-endian):

| Selector | Args | Reply |
|---|---|---|
| 8 peek | `[offset, count]` (16 B) | 4-byte struct (`size == 4` checked) |
| 18 / 29 fence wait | `[seq, min(timeout_us, 5 000 000)]` (16 B) | one word |
| 20 vaBind | `[va, phys, bytes, flags]` (32 B) | — |
| 21 exec | scalar `[engine]`; N × `{u64 va, u32 dwords, u32 flags}` (16 B each) | one word (seq) |
| 22 memAlloc | `[bytes, domain]` (16 B) | `{handle, phys}` (2 words) |
| 23 memFree | `[handle]` (8 B) | — |
| 24 vaBindObject | `[handle, va, kind, mem_off, range]` (40 B) | — |
| 25 vaUnbind | `[va, bytes]` (16 B) | — |
| 26 memInfo | — | `{heap, vram_used, sys_used}` (3 words) |
| 27 present | `[handle, offset, pitch, width, height, format]` (48 B) | — |
| 28 presentStop | — | — |
| 36 ctx state | — | one word (`!= 0` = another client submitted) |

Version gates derived from the single `NVGspControl-abi` integer:
`>=109` memInfo (unbind falls back to per-page selector 20 when selector 25 is
unsupported), `>=110` present/presentStop, `>=112` CE ring + selector 29,
`>=114` 64 KiB bind granule, `>=123` CPU-visible VRAM + fence-semaphore VAs,
`>=145` selector 36. Scalar slots are `u64` even where the C struct fields are
32-bit.

`IOConnectMapMemory64` type selection: `handle < 0x1000 ? 0x1000 | handle :
0x40000000 | handle`; BAR1 mappings add `kIOMapWriteCombineCache`, system
mappings do not (`:539-541`).

### 1.3 Display WSI (`nvk_macos_wsi.c`)

| Source | Rust |
|---|---|
| `:39-45` 3840×2160 @ 60 000 mHz, 597×336 mm | `display::{DISPLAY_*, DISPLAY_PHYSICAL_*_MM}` |
| `:63-84` format table | `display::{DISPLAY_FORMAT_TABLE, wnd_format}` |
| `:88-133` display/plane properties | `display::{DISPLAY_MODE, display_plane_capabilities}` |
| `:135-168` mode properties/create | `display::validate_display_mode` |
| `:170-189` plane caps | `display::PlaneCapabilities` |
| `:191-218` plane surface | checked by `wsi` callers; extent fixed in `display::*` |
| `:222-228` surface support | `display::display_surface_supports` |
| `:230-287` capabilities | `display::{display_capabilities, SurfaceCapabilities}` |
| `:289-341` formats/present modes/rects | `display::{display_surface_formats, DISPLAY_PRESENT_MODES}`, `wsi::display_present_rect` |
| `:345-359` swapchain struct | `display::DisplaySwapchain` |
| `:361-384` image lookup / on-screen | `DisplaySwapchain::{is_busy, is_on_screen, try_acquire}` |
| `:386-409` acquire | `DisplaySwapchain::{acquire_step, acquire}`, `AcquireStep` |
| `:411-442` queue present | `DisplaySwapchain::present` |
| `:444-449` wait-for-present | `wsi_swapchain_wait_for_present_semaphore` — Mesa, deferred |
| `:451-468` destroy | `DisplaySwapchain::destroy` → `DisplayDestroyReport` |
| `:470-510` VRAM image memory | not modelled (Mesa `wsi_image` allocation); `MemoryKind::Vram` precondition checked |
| `:512-582` create swapchain | `DisplaySwapchain::new`, `DisplaySwapchainCreate`, `Blit` |
| `:586-614` WSI init/finish | `extensions` surface tables; slot ownership stays in Mesa |

State rules reproduced:

- `num_images = max(minImageCount, 3)`; the C code does **not** clamp to the
  advertised `maxImageCount` of 8 (validation does). Tested as-is.
- `shown[0]` = latched, `shown[1]` = flip pending, `-1` = none. Neither is
  acquirable. A successful selector-27 call shifts `shown[0] = shown[1]` then
  `shown[1] = index`, because the kext accepts one flip per vblank.
- Acquire scans from image 0 each attempt; `timeout == 0` → `VK_NOT_READY`,
  finite deadline → `VK_TIMEOUT`, otherwise `os_time_sleep(100)` µs and retry.
- Present releases the image (`busy_on_host = false`) **before** the fence wait,
  so a failed wait/rejected flip leaves it acquirable and leaves the shown slots
  untouched.
- System-memory images are refused (`VK_ERROR_SURFACE_LOST_KHR`); kext
  `kIOReturnBadArgument` → `VK_ERROR_OUT_OF_DATE_KHR`; anything else →
  `VK_ERROR_SURFACE_LOST_KHR`.
- Destroy with anything presented must call selector 28 before the images are
  freed.

### 1.4 Layer WSI (`nvk_macos_layer_wsi.c`, `nvk_macos_layer.m`)

| Source | Rust |
|---|---|
| `:45-46` 16 666 667 ns frame, max 8 images | `wsi::LAYER_FRAME_NS`, `layer::LAYER_MAX_IMAGES` |
| `:53-66` BGRA UNORM/SRGB only | `layer::{LAYER_FORMATS, layer_format_supported}` |
| `:68-75` `bounds × contentsScale`, `MAX2(w,1)` | `layer::{layer_pixels, layer_extent}` |
| `:79-140` capabilities | `layer::layer_capabilities` |
| `:142-186` formats/present modes | `layer::{layer_surface_formats, LAYER_PRESENT_MODES}` |
| `:201-222` swapchain struct | `layer::LayerSwapchain` |
| `:224-247` IOSurface create (BGRA, 4 B/px) | `IosurfaceId` + shim; policy in `layer` |
| `:249-286` get image / release / acquire | `LayerSwapchain::acquire`, `wsi::layer_acquire_from_queue` |
| `:288-333` show image (fence, ring, FIFO, contents) | `LayerSwapchain::{present_step, choose_surface}`, `wsi::fifo_sleep_us` |
| `:335-354` present thread | `present_step` state machine + `StepOutcome` |
| `:356-372` queue present + resize check | `LayerSwapchain::queue_present` |
| `:374-379` wait-for-present | Mesa helper, deferred |
| `:381-404` destroy | `LayerSwapchain::destroy` → `LayerDestroyReport` |
| `:406-500` create swapchain | `LayerSwapchain::new`, `LayerSwapchainCreate` |
| `:504-536` init/finish | slot swap stays in Mesa; `LayerBackend`/`WsiPlatform` model the surface side |
| `nvk_macos_layer.m:14-25` size | `layer::layer_pixels` |
| `nvk_macos_layer.m:27-43` set contents | `LayerContents::set_contents` + `LAYER_CONTENTS_GRAVITY` |

State rules reproduced:

- `num_images = clamp(minImageCount, 2, 8)`, `surface_count = num_images + 1`;
  the extra IOSurface avoids overwriting the one WindowServer may composite.
- Acquire pulls from the returned-image queue; `UINT32_MAX` is the stop marker
  and is pushed back before reporting the thread's error (or out-of-date).
- Present enqueues, then compares the drawable size with the swapchain extent:
  a change returns `VK_SUBOPTIMAL_KHR` **and still presents**.
- The IOSurface ring walks `next_surface` circularly, skipping surfaces
  WindowServer is using; if all are busy it reuses the oldest (may tear once).
- FIFO is emulated at 60 Hz; the first present never sleeps (`last=0`), later
  ones sleep `(last + 16 666 667 − now) / 1000` µs. IMMEDIATE never sleeps.
- A failed fence wait records the status, pushes the stop marker into the
  acquire queue and exits the thread; every later acquire returns the error.
- Destroy pushes the stop marker, and the thread still shows the frames already
  queued before joining. The layer keeps its own reference to the last
  IOSurface, so the swapchain releases its own references only.

### 1.5 Extension/feature gating (`mesa-26.0.8-macos-nvk.patch`)

| Patch lines | Hunk | Rust |
|---:|---|---|
| 226-328 | `nvk_instance.c` Apple block | `extensions::{MACOS_EXTENSION_GATES, enabled_instance_extensions}` |
| 1559-1725 | `nvk_physical_device.c` `NVK_HAS_DMA_BUF` / `NVK_HAS_DGC` / `NVK_HAS_SPARSE` | `extensions::{macos_features, dgc_available, queue_families}` |
| 1726-1740 | `nvk_physical_device.h` WSI platform | `extensions::has_wsi_platform` |
| 207-225 | `nvk_image.c` sparse image rejection | `extensions::image_format_rejected` |
| 1542-1558 | `nvk_mem_arena.h` 2 MiB minimum | `extensions::NVK_MEM_ARENA_MIN_SIZE*` |
| 189-206 | `nvk_device.c` no syncobj payload copy | `extensions::has_drm_syncobj_copy_payloads` |
| 3878-3895 | `wsi_common_headless.c` CPU images on Apple | `extensions::wsi_requires_host_cached` |
| 3896-3910 | `wsi_common.c` HOST_CACHED request | `extensions::{wsi_memory_properties, wsi_requires_host_cached}` |

The complete gate table is six entries: `VK_KHR_display` (on),
`VK_EXT_metal_surface` (compile-time conditional), `VK_EXT_headless_surface`
(on), `VK_KHR_external_memory_fd` (off), `VK_EXT_external_memory_dma_buf`
(off), `VK_EXT_device_generated_commands` (needs the selector-21 NO_PREFETCH
flag **and** `NVK_MACOS_DGC=1`). Tested against explicit golden lists for both
the enabled and disabled side.

Every sparse feature is forced off, `sparseAddressSpaceSize` is 0, the sparse
queue bits disappear, and `dynamicGeneratedPipelineLayout` follows the DGC
extension rather than the raw class check.

### 1.6 Handle/lifetime rules (`nvk_macos_layer.m`, `vkwindow.m`)

- The layer is whatever `pLayer` held; only `bounds`, `contentsScale` and
  `contents` are used. The C glue stores the pointer without retaining it.
- `view.wantsLayer = YES`; `makeBackingLayer` returns `CAMetalLayer`; the
  surface is created after `makeKeyAndOrderFront:`; closing the last window
  terminates the app.
- Port: opaque 8-aligned tokens from a `LayerRegistry`, `LayerSurface` only
  constructible from a live layer, `WindowModel` owns the layer and destroys it
  on close, and every use after destruction becomes
  `PresentError::LayerDestroyed` / `AcquireError::InvalidState` instead of a
  dangling Objective-C pointer.

---

## 2. Coverage

| Area | Source lines read | Modelled | Notes |
|---|---:|---|---|
| Kept ABI / submit shaping (`nvkmd_macos.c` + header) | 1,457 | ~700 | selectors, layouts, decoding, gates, bind window, batching, acquire words |
| Display WSI | 551 | 551 | full state machine; Mesa image allocation + `wait_for_present` outside |
| Layer WSI + CALayer | 528 | 528 | full queue/thread state model; CF/IOSurface calls behind `LayerContents` |
| Test apps | 716 | 0 | read for expected behaviour (present loop, resize, transfer-queue usage) |
| `libdrm_stubs.c` | 35 | 0 | linker stubs, no logic |
| `README.md` + duplicate submit header | 74 | 0 | no logic |
| Patch: unique Mesa-side hunks (~1,133 of 3,910; the rest embeds the new files already counted) | 3,910 | 8 hunks | extension/feature delta ported; Mesa internals deferred (§3) |
| **Total read** | **7,271** | | Rust: 3,375 lines `src/` + 1,618 lines tests |

Coverage ledger row (suggested; `docs/COVERAGE.md` is outside this lane's write
scope):

```text
| nvk-macos-glue | `vk-macos/` (10 code files + patch) | 7271 | 3375 | 102 | **ported**: NVGspControl selectors/layouts/gates, display + layer swapchain state machines, CALayer lifetime, extension/feature delta; Mesa queue/shader/NAK hunks deferred |
```

### Test map

| File | Tests | Covers |
|---|---:|---|
| `tests/abi_layout.rs` | 18 | selector numbers, per-request scalar/struct sizes, exec segment bytes, present payload, clamp, replies, error mapping, ABI gates |
| `tests/display_swapchain.rs` | 9 | caps/formats, create rules, triple-buffer golden cycle, timeout steps, failed-present ordering, destroy report |
| `tests/layer_swapchain.rs` | 12 | caps/formats, image clamp, acquire order, FIFO pacing, resize → suboptimal, IOSurface rotation/fallback, fence failure, destroy drain, dead layer |
| `tests/present_mode.rs` | 8 | per-backend mode mapping, FIFO fallback, vsync, pacing math, kext result mapping, stop marker, `WsiPlatform` over both backends |
| `tests/extensions.rs` | 10 | enabled/disabled golden lists, DGC conditions, gate-table completeness, sparse features, image flags, queue families, constants |
| `tests/handles.rs` | 7 | malformed tokens, unknown/destroyed/duplicate, platform mismatch, window ownership/close, swapchain vs dead layer |
| in-module units | 37 | arithmetic, chain validation, selector/property maps, bind window, unbind range, ptimer, registry basics |
| doctest | 1 | end-to-end display acquire/present |

---

## 3. Deferred (Mesa patch hunks and non-glue)

These are **not** re-implemented here; each needs Mesa's own types or the
runtime, and inventing them would be a fabricated port.

| Patch lines | Hunk | Why deferred |
|---:|---|---|
| 1-25, 107-188 | `meson.build`, `src/nouveau/vulkan/meson.build` | Build system (NAK-only, framework link flags, nvkcl stub) |
| 26-106 | `nak/from_nir.rs`, `nak_nir.c`, `nak_private.h` | Compiler internals (tessellation/globaltimer) |
| 1741-1938 | `nvk_queue.c/.h` | Mesa submission merge (`macos_pending_pushes`), owned by Mesa queue code |
| 1939-2062 | `nvk_shader.c/.h` | Tessellation params, shader cache blob layout |
| 2122-2220 | `nvkcl_stub/nvkcl.h` | NIR query-pool kernel |
| 3834-3877 | `vk_image.c/.h` | DRM-format-modifier guards (`DETECT_OS_APPLE`) |
| 3785-3833 | `nvkmd.c/.h` | One-line backend dispatch + `nvkmd_macos_ctx_state_lost` declaration |
| 2063-2121 | `nvk_wsi.c` | Calls `nvk_macos_*_wsi_init/finish`; slot ownership remains in Mesa |
| 2221-2262 | `libdrm_stubs.c` | Linker stubs returning `-ENODEV` (no decision logic) |
| 1559-1725 | `nvk_physical_device.c` base tables | Only the macOS **delta** is ported; the full `VkExtensionProperties` base list needs the Mesa tree |
| 2263-3743 | `nvkmd_macos.c` sync machinery (`:306-502`) | `vk_sync` binary/timeline wrapper and WAIT_ANY scheduling are Mesa `vk_sync` consumers; only the kext-facing decisions are ported |
| — | Mesa `wsi_common` queue/`wait_for_present` | Bounded queue is modelled from its use; condvar/threading internals are Mesa's |

Not modelled at all (documented, out of scope): Mesa `wsi_image` allocation,
`vkCreateMetalSurfaceEXT` itself (lives in `wsi_common_metal.c`, outside the
source directory), and mode setting (the source explicitly leaves that to the
kext).

---

## 4. Source/port disagreements and hardening

1. **Fence-semaphore VA gate.** The comment says kext 0.128.0; the code gates
   on `abi >= 123` (`nvkmd_macos.c:1496-1501`). The port follows the code and
   tests the discrepancy explicitly.
2. **`num_images` upper bound (display).** Capabilities advertise
   `maxImageCount = 8`, but create only does `MAX2(minImageCount, 3)`. The port
   keeps that behaviour and tests `minImageCount = 9 → 9 images`.
3. **60 Hz is hard-coded for the layer backend.** FIFO pacing uses
   `NVK_MACOS_LAYER_FRAME_NS = 16 666 667`, not the panel's refresh; the display
   backend instead relies on the kext's one-flip-per-vblank throttle.
4. **Present-thread errors.** C stores a raw `VkResult`; the port stores a
   `PresentError` and maps it to `AcquireError` for later acquire calls
   (`FenceWaitFailed`/`SurfaceLost` → `DeviceLost`, `LayerDestroyed` →
   `InvalidState`).
5. **Asserts become errors.** Out-of-range image indices, queue overflow and a
   destroyed swapchain are `assert()`/UB in C; the port returns
   `InvalidImage`/`InvalidState` so tests can pin them.
6. **Handle validation is stricter than C.** `nvk_macos_layer.m` does a
   `__bridge` cast with no checks. The port rejects nil/misaligned tokens and
   makes use-after-free of a layer a typed error. This is deliberate
   hardening, not source behaviour; `LayerSwapchain::new` still does **not**
   validate (faithful to the C create path).
7. **Zero-sized drawable.** `IOSurfaceCreate` cannot size a 0×0 surface; the
   port reports `CreateError::ZeroExtent` instead of a null-pointer path.
8. **`map_type` threshold.** `handle < 0x1000` is a source detail, not a
   documented kext contract; it is kept and tested as-is.
9. **BAR0 peek size check.** The C checks the IOKit out-size is 4; the trait
   fixes the request's out-struct size, so only the call status can vary. The
   port keeps the length check but the test documents the limitation.
10. **`NVK_HAS_DGC`/`NVK_HAS_SPARSE` macros** are defined by the patch inside
    `nvk_physical_device.c`; the port exposes them as policy functions with an
    explicit class boolean instead of hiding the device table.

---

## 5. Unresolved / next

- **No hardware validation.** Everything here is host-tested logic; the actual
  `IOConnectCallMethod`, `IOSurfaceCreate/Lock`, `CATransaction` and CALayer
  calls live in a shim that does not exist yet in this workspace.
- **Shim work item:** implement `KextUserClient` over `IOConnectCallMethod`
  (scalar/struct packing as encoded here), `LayerContents` over
  `nvk_macos_layer.m`, and a display presenter over selectors 27/28.
- **Base extension list is not verified.** The completeness test covers the
  macOS delta (six gates), not the full NVK `VkExtensionProperties` table,
  which needs the Mesa 26.0.8 tree.
- **Threading.** The present thread is a deterministic state machine; the
  atomic status handshake, condvar wakeups and `thrd_join` ordering are
  represented by `StepOutcome`/`destroy` reports, not real threads.
- **Vblank timing.** Display pacing trusts the kext's flip throttle; no vblank
  timestamp/interval accounting is modelled.
- **Fence semantics across rings.** `wait_placement` decides GPU acquire vs CPU
  wait, but the actual `vk_sync` ordering and wait-any scheduling remain in
  Mesa's `nvk_queue.c` (deferred).
- **`vkCreateMetalSurfaceEXT`** and Mesa's `wsi_common` image allocation are
  outside this source directory; only their inputs/outputs are modelled.
