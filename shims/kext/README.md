# Kernel-side shim: replacement order and hard limits

This directory documents how the four NVIDIA kexts in
`C:\hw\src\drivers\nvidia-metal-drivers-macos` would call the Rust crates. No
source here is buildable yet: the `extern "C"` wrappers over the pure crates do
not exist (see `docs/SHIMS.md` §7 and question Q8). The headers in
`shims/include/` are the contract those wrappers must satisfy.

## What the kext keeps (cannot move)

| Piece | Why |
|---|---|
| `OSObject` / `IOService` / `IOUserClient` / `IOFramebuffer` / `IOGraphicsAccelerator2` / `IOAccelDisplayPipe` base classes | C++ vtable + `libkmod.a` ABI. Rust has no `OSMetaClass` and cannot emit `OSDefineMetaClassAndStructors`. |
| `KMOD_EXPLICIT_DECL(...)`, `_start`, `_stop`, `_kext_apple_cc`, `_realmain`, `_antimain` | `module.cpp` in each kext. Must stay C++; the exported `kmod_info_t` name is the bundle id. |
| Kext signing / notarisation / cdhash approvals | The signatures are over the Mach-O as a whole; a Rust staticlib changes the cdhash but not the requirement. |
| `IOLock`, `thread_call_*`, `IOSleep`, `clock_interval_to_deadline`, `IOService::callPlatformFunction` dispatch | Blocking/locking mechanism; Rust entry points are non-blocking by design and take callbacks instead. |
| `IOMemoryDescriptor`, `IOBufferMemoryDescriptor`, `IOMemoryMap`, `IODMACommand`, `task_t` mapping | DMA object lifetime. `nv_gsp_mem` and `nv_gsp_va` only plan; the kext allocates and maps. |
| `OSDictionary` / `OSArray` / `OSNumber` / `OSData` publication | Property plumbing. Rust returns value structs; the kext calls `setProperty`. |
| `Info.plist` personalities (`IOClass`, `IOPCIMatch`, `IOProbeScore`, `MetalPluginName`) | Match/launch contract. |
| `IOExternalMethodDispatch` and the selector table | `IOAccelNVGspUserClient::externalMethod` stays; only the per-selector logic moves. |

## Replacement order

Each step is independently shippable: parse-only pieces first, then stateful
policy, then the hot paths. Nothing below is done today.

| # | Kext / file | C++ replaced by | Rust crate | Risk |
|---|---|---|---|---|
| 1 | `NVGspControl/NVGspControl.cpp` `stagePackage`, `executeBoot` (booter/fwsec/VBIOS validation) | `nv_gsp_fw_*` parse/validate calls | `nvgsp-fw` | Low: pure parsing, no behaviour change if the same errors are returned. |
| 2 | `NVGspControl.cpp` `buildControl615`, `decodeControlReply615`, `enqueueRpc`, `queueRpc`, `restoreQueues` | `nv_gsp_control_*` | `nvgsp-gsp` | Low: byte-exact codecs (tests + C++ oracle). |
| 3 | `NVGspControl.hpp` `VramHeap`, `GpuMem` quota checks, `evictOneLocked`, `saveVramLocked` | `nv_gsp_mem_*` | `nvgsp-mem` | Medium: the heap handle now owns the free list; the kext must pass every alloc/free through it. |
| 4 | `NVGspControl.cpp` arena setup, `vaBind`/`vaUnbind`/`vaBindObject`, `planOwnerRemap` | `nv_gsp_va_*` with a PRAMIN backend vtable | `nvgsp-va` | Medium-high: PRAMIN callbacks run with locks held; the Rust side must not allocate. |
| 5 | `NVGspControl.cpp` `submitRing`, `submitSegments`, `waitFence`, stall capture, `stampAdvanceLocked` | `nv_gsp_fifo_*` | `nvgsp-fifo` | High: touches every submission; ring/stamp ownership must be one object (Q9). |
| 6 | `NVGspControl.cpp` `setMode`, `modesetHead0`, `dpAuxRead`, `dpReadEdid`, `olutSetup`, `gammaSet`, `cursor*`, `impCheckHead0` | `nv_gsp_display_*` | `nvgsp-display` | Medium: values are already validated by goldens; the hardware writes stay in C++. |
| 7 | `NVGspControl.cpp` `videoOpen`/`videoSetup`/`videoRing`/`videoMarkDeadLocked`; `NVVTDecoder/NVVTDecoder.cpp` decode path | `nv_gsp_video_*` | `nvgsp-video` | High: 12-step RM RPC sequence and a live decode path. |
| 8 | `NVAccelerator/NVAccelerator.cpp` `start`, AGDC `vendor_doDeviceAttribute`, flip stats, stamp book | `nv_accel_*` | `nvaccel` | Medium: needs the 16-callback `nv_accel_port` table; flip/stamp accounting must stay lock-consistent with the kext. |
| 9 | `NVDisplay/NVDisplay.cpp` mode table, hotplug, gamma, cursor policy, probe/fallback | `nv_display_*` | `nvdisplay-native` | Medium: largest C++ surface (1 300+ lines); mode IDs and flags must be bit-identical to today. |

## Linking rules for a kext staticlib

* Rust `staticlib` + `panic=abort`. The workspace already sets `panic="abort"`
  in `[profile.release]`; a kext build must also pass `-C panic=abort`.
* `-fno-exceptions -fno-rtti` on the C++ side matches the Rust staticlib (no
  unwind tables, no RTTI). `libkmod` does not provide `__cxa_*`.
* `#[no_mangle] pub extern "C"` symbols are global by default; the kext does not
  need a `.exp` file, but every symbol shares the kext's namespace. Keep the
  `nv_<crate>_` prefix so a collision with a future Apple symbol is visible.
* The C++ shim includes `shims/include/nv_*.h` inside `extern "C" { }` (the
  headers already carry their own guards).
* Do not link two copies of a crate. `nv_mtl_caps` and `nvmtl_air` are also used
  by the user-space bundle; the kext copy must be a separate staticlib build.
* A staticlib that contains `alloc` needs a `#[global_allocator]`. `nvgsp-gsp`
  and `nvmtl-air` do (`extern crate alloc`). For the kext, either supply an
  `IOMalloc`-backed allocator in the wrapper or avoid the allocating entry
  points (`registry_build`, `record_build_*`, `metallib_create`). The user-space
  bundle is unaffected.
