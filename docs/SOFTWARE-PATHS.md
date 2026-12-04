# Software fallback sites - macOS NVIDIA Metal driver

Read-only scan of `C:\hw\src\drivers\nvidia-metal-drivers-macos` on 2026-11-28.
Line numbers refer to that source export (no git metadata in the tree); the
crate that turns these sites into a runtime rule is `crates/nvhwd`, documented
in `docs/PORT-nvhwd.md`.

Nothing in this document is an implemented counter. It is the inventory that
the ObjC/C shims must instrument, with the property name each site has to
publish. Sites that do not exist are listed as absent rather than inferred.

## 1. Result

| Measure | Value |
|---|---:|
| Software fallback sites found (driver code) | 18 |
| OS-side conditions with no driver call site | 1 |
| Total rows in the inventory | 19 |
| `FallbackKind` values with at least one site | 8 of 9 |
| Named kinds with no site | 1 (`CpuShader`) |

Count by kind:

| Kind | Sites |
|---|---:|
| `CpuCopy` | 7 |
| `CpuDetile` | 3 |
| `SoftwareCursor` | 3 |
| `CpuTextureUpload` | 2 |
| `CpuMips` | 1 |
| `CpuResolve` | 1 |
| `CpuClip` | 1 |
| `SoftwareCompositor` | 1 (OS-side, no driver counter) |
| `CpuShader` | 0 (absent) |

The largest finding is that the native615 path already uses the CPU as its
"copy engine" for system memory: `NVMTLGsp.m:1595-1600` (`memmove`),
`:1708-1710` (row `memcpy`), `:2428-2433` (byte fill) and the CPU block-linear
loops at `:1630`/`:1662`/`:1701-1705`. That is not an error path - it runs
whenever the copy engine is not enabled for native615 (`nv615CeOn()`,
`NVMTLGsp.m:1546-1560`, needs `NVGspControl-client615-copy-engine >= 9` and
either `NVMTL_N615_CE=1` or the VRAM path, which defaults on) **or** both
ranges are CPU-mapped sysmem, which is the normal case for those copies. A
benchmark that reports frame time today can be measuring those loops and
calling it hardware rendering.

## 2. Inventory

"Key" is the IORegistry property the shim must publish as an `OSNumber`
(u64, saturating, one increment per event as defined in
`docs/PORT-nvhwd.md` section 4). No key is published by any code in the tree
today.

### 2.1 MTL driver (user space)

| ID | Site | What runs on the CPU | Trigger | Kind | Key |
|---|---|---|---|---|---|
| M1 | `NVMTLDriver/NVMTLDevice.m:4978` -> body `:4522-4561` (`nvGenerateMips`) | Whole mipmap chain: read level 0, box filter each level, write each level through `nvTexIO` | `nvGpuMips` returned NO (`:4648`): no layout, <2 levels, unhandled format, MSAA, sRGB 3D, pipeline/view creation failure, or `NVMTL_CPU_MIPS` set | `CpuMips` | `NVHWD-fallback-cpu-mips` |
| M2 | `NVMTLDevice.m:2456` -> body `:4492-4520` (`nvResolve`) | Multisample resolve: read all samples, average per texel, write resolved level | `nvGpuResolve` returned NO (`:4686`): format not filterable, `NVMTL_CPU_RESOLVE` set, missing pipeline/grid/output view, level/slice on a non-layout texture | `CpuResolve` | `NVHWD-fallback-cpu-resolve` |
| M3 | `NVMTLDevice.m:4897-4902` | Texture -> buffer copy bounce: `malloc`, `nvBufIO` + `nvTexIO` through CPU memory | Copy engine refused the span (BL/array/3D/private); see comment `:4383-4385` | `CpuCopy` | `NVHWD-fallback-cpu-copy` |
| M4 | `NVMTLDevice.m:4931-4936` | Texture -> texture copy bounce: `malloc`, read into CPU, write back | Same, for BL/array/3D/level/slice copies | `CpuCopy` | `NVHWD-fallback-cpu-copy` |
| M5 | `NVMTLDevice.m:5271-5272` (`nvCopy2D`) | Per-row `nvCeCopy` when the GPU copy kernel cannot run (compile failure, unaligned pointers, word count above 2^32-1); under native615 `nvCeCopy` is itself a CPU `memmove` (G1) | Any 2D buffer blit that misses the GPU kernel | `CpuCopy` | `NVHWD-fallback-cpu-copy` |
| M6 | `NVMTLDevice.m:818` and `:822` (`nvBLCopy`) | Row repack between the app's pitch and a 256-byte-aligned staging buffer, before/after `nvCeCopyBLRegion` | Every CPU read/write of a block-linear texture (`getBytes`, `replaceRegion`, `nvTexIO`) | `CpuTextureUpload` | `NVHWD-fallback-cpu-texture-upload` |
| M7 | `NVMTLDevice.m:869-872` (`replaceRegion`, private linear) | Row repack of the span that `nvBufIO` reads/writes through the copy engine | Upload to a private linear texture without a CPU mapping | `CpuTextureUpload` | `NVHWD-fallback-cpu-texture-upload` |

M5 only reaches the CPU when the GPU kernel is unavailable; when the kernel
runs, the site is not a fallback and must not be counted. The counter belongs
on the `for` loop at `:5271`, not on the function entry.

### 2.2 GSP / copy-engine layer (`NVMTLDriver/NVMTLGsp.m`)

These are the sites that make "copy engine" mean CPU on native615 system
memory. `nv615Cpu()` (`:188-194`) returns a CPU address for every mapped
sysmem range, so the condition "both sides CPU-mapped" is true for the normal
case.

| ID | Site | What runs on the CPU | Trigger | Kind | Key |
|---|---|---|---|---|---|
| G1 | `NVMTLGsp.m:1595-1600` (`nvCeCopy`) | `memmove` of the whole buffer range | native615 and (`!nv615CeOn()` or both ranges CPU-mapped) | `CpuCopy` | `NVHWD-fallback-cpu-copy` |
| G2 | `NVMTLGsp.m:1626-1631` (`nvCeCopy2DBL`) | `nv615BlCopy` (`:232-...`): per-byte tile/detile between linear and block-linear, including the zeta layouts | Same native615 condition | `CpuDetile` | `NVHWD-fallback-cpu-detile` |
| G3 | `NVMTLGsp.m:1658-1663` (`nvCeCopyBLRegion`) | `nv615BlCopy` for a level/slice region (mips, arrays) | Same native615 condition | `CpuDetile` | `NVHWD-fallback-cpu-detile` |
| G4 | `NVMTLGsp.m:1692-1706` (`nvCeCopySurf`, BL branch) | Per-byte loops with `nv615BlOffset` when either side is block-linear; comment at `:195` says "block-linear surfaces on the CPU (no copy engine on native615)" | native615 and both sides CPU-mapped | `CpuDetile` | `NVHWD-fallback-cpu-detile` |
| G5 | `NVMTLGsp.m:1708-1711` (`nvCeCopySurf`, linear branch) | Per-row `memcpy` between two linear surfaces | Same | `CpuCopy` | `NVHWD-fallback-cpu-copy` |
| G6 | `NVMTLGsp.m:2428-2433` (`nvCeFill`) | Per-byte fill of the destination | Same | `CpuCopy` | `NVHWD-fallback-cpu-copy` |

`ceSubmit` (`:1562-1571`) refuses to submit when `nv615CeOn()` is false; that
is a hard failure, not a fallback, and must not be counted as one.

### 2.3 Display / framebuffer (kext)

| ID | Site | What runs on the CPU | Trigger | Kind | Key |
|---|---|---|---|---|---|
| D1 | `NVAccelerator/NVAccelerator.cpp:1027-1028` (`NVAccelDisplayPipe::copySurface`) | Row-by-row `memcpy` of the frame into the scan-out aperture | `flipOnCopyEngine` returned false (`:787-834`): foreign framebuffer, `nvaccel-ceflip=0`, `NVGspControl-flipcopy-native615` not ready, CE failure/retry window. The failure log at `:831` says "CPU copy" | `CpuCopy` | `NVHWD-fallback-cpu-copy` |
| C1 | `NVFramebuffer/NVFramebuffer.cpp:2486-2490` (`hardwareCursorAttribute`) | System composites the cursor because the driver answers `kIOHardwareCursorAttribute = 0` | Always on this framebuffer: "No hardware cursor: make the system composite it in software" | `SoftwareCursor` | `NVHWD-fallback-software-cursor` |
| C2 | `NVDisplay/NVDisplay.cpp:1611` (`setCursorImage`) | Returns `kIOReturnUnsupported` before touching the cursor image | `hwCursorAllowed()` false (`:1571-1607`): NVRAM `nvdisp-hwcursor=0`, `nvgsp-cursor` off, probe/gate failure, or an earlier image failure | `SoftwareCursor` | `NVHWD-fallback-software-cursor` |
| C3 | `NVDisplay/NVDisplay.cpp:1658` (`setCursorState`) | Returns `kIOReturnUnsupported`, so IOFramebuffer never gets a hardware cursor | Same gate as C2 | `SoftwareCursor` | `NVHWD-fallback-software-cursor` |

C1 is unconditional and C2/C3 are the reason it is safe today. Counting C1
once at boot is enough to prove the probe; counting C3 per move would inflate
the number pointlessly (see the counting rules in the port doc).

### 2.4 Render path

| ID | Site | What runs on the CPU | Trigger | Kind | Key |
|---|---|---|---|---|---|
| R1 | `NVMTLDriver/NVMTLRender.m:139-158`, called from `NVMTLDevice.m:4045` | After the vertex compute launch, clip-space vertices are read back and each triangle is set up and launched individually from `clip + 4 * i0`; the rasterizer itself still runs on the GR engine (`:145-157`) | Every v1 draw (`nvRenderDraw`) | `CpuClip` | `NVHWD-fallback-cpu-clip` |

R1 is CPU triangle setup, not CPU shading: `nvRasterKernelForBGRA`
(`:55-58`) compiles a GLSL rasterizer that runs through `nvGrLaunch`. It is
still a per-triangle CPU loop in the frame, so it belongs in the gate.

### 2.5 OS-side software compositor

| ID | Evidence | Condition | Kind | Key |
|---|---|---|---|---|
| S1 | `NVAccelerator.cpp:1615-1623`, `NVDisplay.cpp:488-496` | No IOAccelerator is registered when WindowServer binds the display, so WindowServer composites in software. The driver deliberately does not advertise `IOCFPlugInTypes` (`:1623`) to keep that path working, and NVDisplay holds the framebuffer back for up to 120 s (`:493-496`) so WindowServer normally finds the accelerator in time | `SoftwareCompositor` | `NVHWD-fallback-software-compositor` |

S1 has no driver call site and no per-frame driver counter. It can only be
reported by the probe/bench: `IOAccelerator` absent for the display's
`IOFramebuffer`, or WindowServer's compositor selection recorded at launch.
Treating "no driver call site" as "cannot happen" is exactly the failure mode
this inventory exists to prevent.

## 3. Absent

Verified absent in this tree, with the evidence that rules them out:

| Path | Status | Evidence |
|---|---|---|
| CPU shader interpreter / software shading of Metal shaders | **absent** | `NVMTLCompiler.m` generates GLSL that is compiled to GR code; no interpreter loop, no CPU fragment/vertex evaluation. `NVMTLRender.m:155-157` returns `false` when the raster launch fails instead of shading on the CPU. Search for `interpret|emulat|softwar` in `NVMTLDriver/*.m` returns only comments and the OpenGL escape hatch |
| CPU rasterizer for Metal draws | **absent** | The rasterizer is a GLSL compute kernel launched with `nvGrLaunch` (`NVMTLRender.m:145-157`) |
| Driver-side software compositor | **absent** | The compositor is WindowServer/SkyLight; the driver only decides whether to advertise the accelerator (S1) |
| CPU texture uploader as a general path | **absent** | Uploads go through `nvBufIO`/`nvTexIO` and the copy engine; only the row repacks M6/M7 are CPU |
| Vulkan present CPU copy | **absent** | `nvk-macos/nvk_macos_wsi.c:535-541` asks for `WSI_IMAGE_TYPE_CPU` linear images with `wants_linear` (no blit); `vkpresent.c` is a test program, not a driver path |
| CPU video decode inside the Metal driver | **out of scope** | `NVMTLDevice.m:6135` notes that a process which never touches Metal keeps the OS software decode path. That is VideoToolbox, not a Metal rendering fallback, and is not counted here |

## 4. Sites that look like fallbacks but are not

| Site | Why it is not counted |
|---|---|
| `NVMTLDevice.m:4390-4392` (`nvBufIO` `memcpy` for shared/managed buffers) | That is Metal shared-memory semantics: the CPU is allowed to write those bytes. It is not a substitute for GPU work |
| `NVMTLDevice.m:4744` / `:4140-4149` (`copy2d` op) | The op first tries `nvCopy2D` (GPU kernel) and only M5 is a fallback; the op itself is the normal path |
| `NVMTLDevice.m:3403`, `:3420` (block-linear twin load/store) | Both call `nvCeCopy2DBL`; the CPU part is counted at G2, not again here |
| `NVMTLTexHw.m` descriptor pool | CPU builds TIC descriptors that the GPU reads; descriptor construction is not rendering work |
| `NVMTLDevice.m:6275-6284` (`supportsOpenGL`, `NVMTL_OPENGL=0`) | Disables the GL bridge so the app uses Apple's software GL; the fallback is outside this driver |
| `NVMTLDevice.m:1133` "software archive" | Compiler cache format, not a rendering path |

## 5. Telemetry key contract

Every key is an `OSNumber` (64-bit) on the service that owns the counter:
`NVAccelerator` for kext-side sites (D1, C1-C3, S1), and the MTL user client /
bench harness for user-space sites (M1-M7, G1-G6, R1). Counters saturate at
`u64::MAX`; they never wrap.

| Key | Type | Meaning |
|---|---|---|
| `NVHWD-fallback-cpu-mips` | u64 | M1 invocations |
| `NVHWD-fallback-cpu-resolve` | u64 | M2 invocations |
| `NVHWD-fallback-cpu-detile` | u64 | G2 + G3 + G4 invocations |
| `NVHWD-fallback-cpu-copy` | u64 | M3 + M4 + M5 + G1 + G5 + G6 + D1 invocations |
| `NVHWD-fallback-software-compositor` | u64 | S1 detections (0 or 1 per boot/bench) |
| `NVHWD-fallback-software-cursor` | u64 | C1 + C2 + C3 invocations |
| `NVHWD-fallback-cpu-clip` | u64 | R1 draws |
| `NVHWD-fallback-cpu-shader` | u64 | Always 0 today; reserved for a future CPU shading path |
| `NVHWD-fallback-cpu-texture-upload` | u64 | M6 + M7 invocations |
| `NVHWD-fallback-other` | u64 | Aggregate of `FallbackKind::Other` events; the token is carried in the event stream, not in a key |
| `NVHWD-fallback-total` | u64 | Sum of every counter above |
| `NVHWD-hardware-only` | bool | `total == 0` and the calibration mask covers the bench's required kinds |
| `NVHWD-calibration-mask` | u64 | Bit `n` set when discriminant `n` was observed at least once (bits 1-9 for the named kinds) |
| `NVHWD-gate-version` | u32 | Contract version, currently `1` |

Publishing path: no code in this tree publishes any of these keys today.
User-space MTL counters cannot write IORegistry directly; the shim has to
report them through the `NVGspControl` user client (or an equivalent kernel
telemetry entry point) and let the kext publish the aggregate. Until that
exists, a bench may export the same numbers through its own log/file, but the
key names above remain the contract.

## 6. Risk ranking

| Rank | Site(s) | Why |
|---|---|---|
| 1 | G1, G5, G6 | The CPU *is* the copy engine on native615 sysmem. Every buffer copy/fill can be a CPU `memmove` or byte loop, and nothing in the tree reports it. This decides whether "hardware-only" is even true today |
| 2 | G2, G3, G4 | Per-byte block-linear tile/detile for every BL texture access (mips, uploads, readbacks). Slowest per byte and easiest to hide inside texture setup |
| 3 | D1 | Per-frame row copy into scan-out when the CE flip is unavailable. `NVAccelerator.cpp:295` records 3.3 s for a 4K CPU copy into VRAM; a run in this state is a software present |
| 4 | M1 | A whole mip chain on the CPU, triggered by format/3D/MSAA combinations that occur in real content, not just by the env flag |
| 5 | M2 | MSAA resolve on the CPU for formats or views the GPU path refuses; per-pass, so it scales with frames |
| - | C1-C3, S1 | User-visible and cheap, but a gate that ignores them would certify a "hardware cursor" or "GPU compositor" claim that is false. S1 cannot be counted from driver code at all |
| - | M3, M4, M5, M6, M7, R1 | Real CPU work, narrower triggers (BL/3D/private copies, unaligned blits, v1 draws) |

## 7. Gaps in this inventory

- No instrumentation exists yet; this document defines the sites and keys,
  not their implementation.
- Line numbers are tied to the 2026-11-28 export of the tree. Re-scan before
  trusting a number after the driver changes.
- The `NVAccelerator` sites are kext code; the MTL sites are user space. The
  two counter domains have to be merged by the bench, and that merge point
  does not exist yet.
- S1 is a launch-condition observation, not a per-frame counter. A run that
  starts with the accelerator and later loses it will not be detected by a
  boot-time check; there is no periodic compositor-state probe in this tree.
- Vulkan (`nvk-macos/`) is scanned but its present path is zero-copy; no
  fallback site was found and none is claimed.
