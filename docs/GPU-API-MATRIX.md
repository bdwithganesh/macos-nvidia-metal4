# GPU API matrix — RTX 4080 on macOS, hardware-only contract

Status: **documentation pass, no hardware was run**. Snapshot: 2026-11-28.
Scope: one row per capability of the *installed* NVIDIA Metal stack, with a source
reference, an honest current state, a hardware test, and a pass criterion.

Companion documents:
`docs/PRIORITY-MATRIX.md` (which crate owns which source), `docs/APP-MATRIX.md`
(real workloads on top of these APIs).

---

## 1. The rule this matrix enforces

From the project goal, restated as something a test can fail:

1. Pixel work is done by the GPU. A CPU path may exist only as a **counted,
   logged, opt-out-able** fallback — never as a silent substitute.
2. Every capability row carries a **hardware test** whose output can be wrong.
   A binary that always exits 0 is a report, not a gate; the pass criterion below
   names the exact line that must appear.
3. A capability the driver does not have must **refuse explicitly** (nil plus
   `NSError`, or `kIOReturnUnsupported`), with a message naming the feature. An
   empty method that returns "success" is a defect, not a fallback.

Rule 3 has one counter-example worth naming, because it looks like a defect and is
not: `NVDisplay::setCursorImage` returns `kIOReturnUnsupported`
(`NVDisplay.cpp:1611`) and clears `NVDisplay-hwcursor`, which is the correct way
to tell WindowServer "draw the cursor yourself". The driver does have one
genuinely silent refusal: `newTextureWithDescriptor:offset:` returns `nil` with no
message (`NVMTLDevice.m:8598`), so an app cannot tell a bug from a refusal. It is
listed in the gaps.

## 2. State vocabulary

| State | Meaning |
|---|---|
| **implemented** | Code path exists in the tree and a named test can fail on wrong output. Reachable without an env override unless the row says otherwise and names the gate. Where a hardware pass is recorded in this repo, the artifact is cited in the pass criterion. |
| **implemented / unverified** | Code and test exist, but no recorded hardware pass for the *installed* version exists in this tree. Needs a run before it may be called a pass. |
| **explicit refusal** | Returns nil/`NSError`/`kIOReturnUnsupported` with a message that names the feature. |
| **CPU fallback** | A correct software path exists behind the hardware path. Must be countable; §5b lists the counter that must stay at 0. |
| **unknown** | No code and no test evidence either way. Never treat as working. |

## 3. Version pin (read this before trusting any row)

| Component | Installed (live) | Tree source | Consequence |
|---|---|---|---|
| `NVGspControl` | `0.180.292` | `0.180.207` (`NVGspControl/Info.plist`) | 85 versions of drift. Counters named in §5 were re-checked against the tree only. |
| `NVMTLDriver` | `0.9.120` | `0.9.95` (`NVMTLDriver/Info.plist`) | 25 versions of drift; every line number below is the **tree**, not the running binary. |
| `NVAcceleratorDisplay1` | `1.0.1` | `NVAccelerator 0.5.37` + `NVDisplay 1.5.2` (merged, `src/docs/WORKLOG.md:7357`) | merged kext; the split plists are not what is loaded. |
| `NVVTDecoder` | `0.3.5` | `0.3.3` | decode rows must be re-verified on the installed plug-in. |
| `nvk-macos` | not installed (no ICD in any capture) | Mesa 26.0.8 patch | Vulkan rows are *source + tests only*. |

Evidence for the installed column comes from on-device driver inventories.
Path note: `MEMORY/INDEX.md` below means `C:\hw\MEMORY\INDEX.md`, the cross-session
checkpoint file; `NVMTLDevice.m` and friends mean `C:\hw\src\drivers\nvidia-metal-drivers-macos\`.

## 4. How to run the tests

All Metal test binaries are built from `C:\hw\src\tools\nvaccel\*.m` and are run
from the directory that holds them (historically `~/nvbuild` on the guest):

```sh
# build one test (shape used by every row)
xcrun clang -fobjc-arc -O2 -framework Foundation -framework Metal \
     tools/nvaccel/metal_render_test.m -o ~/nvbuild/metal_render_test

# guarded single run: refuses to start on an unhealthy GPU and aborts if the
# GPU state changes during the run (NVGspControl-rc-count / gpu-reset-count /
# reset-busy / gr-persistent), 30 s cap
sh tools/nvaccel/runsuite.sh metal_render_test

# family conformance gates (these write NVRAM receipts on --enable)
sh tools/nvaccel/metal3_conformance.sh
sh tools/nvaccel/mtl4_conformance.sh
```

`runsuite.sh:9-16` is the health guard; `:40-43` aborts on any state change.
A test that "passes" on an already-dead GPU is therefore not possible through
this harness.

---

## 5. Capability matrix

Legend for the test column: a bare name is a binary in `tools/nvaccel` (or
`tools/display`) built from the same-named source; **TO-WRITE** means the test
does not exist yet and the exact filename is given.

| # | Capability | Source evidence (file:line) | Current state | Hardware test | Pass criterion | Owner lane |
|---|---|---|---|---|---|---|
| G01 | Metal 3 family advertisement | `NVMTLDevice.m:6200-6203` (Metal3/Metal4 decided here only), `NVMTLFamilyGate.h:48-68`, `NVMTL4.m:103-115` | implemented, opt-in only (NVRAM `nvmtl-metal3=1` / env `NVMTL_METAL3=1`); not advertised by default | `sh tools/nvaccel/metal3_conformance.sh` then `metal_caps` | script exit 0, then `metal_caps` prints `Metal3=1` and `metal_family_contract_test` PASS in a **new** process; `--enable` removes the receipt if either fails (`metal3_conformance.sh:104-119`) | nvmtl-caps |
| G02 | Metal 3 render pipeline (VS/FS on the fixed-function 3D engine) | `NVMTLDevice.m:7277-7280` (`hwVS`/`hwFS` from real AIR), `:2285-2301` (draw → `nvDraw3D`), `NVMTLGsp.h:122-125` (ADA_A 0xC997), `:215` `nvGr3DDraw` | implemented; last recorded pass in-tree is `docs/driver/gpu/FEATURE-MATRIX-20261107.md:11` on 0.9.12 | `metal_render_test` (7 checks incl. interpolation, texture, 1080p target, depth) and `metal_3d_test gfx.metallib` (precompiled metallib) | exit 0 and every `check(...) PASS`; `metal_3d_test` prints no `FAIL` for checks 1-5. Re-run on 0.9.120 before claiming current-version pass | nvmtl-core + nvgsp-fifo |
| G03 | Metal 3 compute dispatch | `NVMTLGsp.h:115-120` `nvGrLaunch`, `NVMTLDevice.m:3468-3477` (dispatch encoding), `NVMTLCompiler.m:41` (nakc → SASS) | implemented | `metal_test 6` (vadd, 13020 counters) and `metal_adv_test 2` (dispatch whose group count a kernel wrote) | exit 0; `metal_test` reports the exact counter value with 0 failed buffers | nvmtl-core |
| G04 | Metal 3 blit (fill, buffer→buffer, texture↔buffer, texture→texture) | `NVMTLDevice.m:4726` `fillBuffer`, `:4729`, `:4763`, `:4857-4962` copy from texture; copy-engine fast path `NVMTLGsp.m:1693-1711` | implemented; block-linear and non-2D cases fall to `nvTexIO` (CPU, §5.F04) | `metal_test 5` (blit fill), `metal_rg8_test`, `metal_rt_sample_sizes_test` (odd sizes read back by blit) | exit 0 and all four channels of the fill match; `metal_rt_sample_sizes_test` has no streaky right column | nvmtl-core |
| G05 | Metal 3 mesh shading (object + mesh stage) | `NVMTLDevice.m:8283-8317` (pipeline), `:1566-1661` (draw, payload/grid buffers), `:6214` `supportsMeshShaders` | implemented, gated on native615 or `NVMTL_MESH=1` (`:8289-8292`); source comment records a pixel-exact match to the M1 dump (`:8286-8288`) | `metal_mesh_test ref/mesh_ref_m1.bin` with `NVMTL_METAL3=1` | prints `PASS (0 px differ from ref)`; any non-zero diff or a nil pipeline is a FAIL | nvmtl-core |
| G06 | Tessellation (control + evaluation, factor buffer) | `NVMTLDevice.m:7241-7275` (generated fetch VS + factor TCS, app TES), `:1714-1730` (`setTessellationFactorBuffer`, `drawPatches`), `NVMTLGsp.h:178-181` (tcs/tes stages) | implemented; a pipeline that cannot be built returns nil + `"tessellation pipeline failed"` (`:7273-7274`) | `metal_tess_test`, `metal_tess_lifetime_test` | `metal_tess_test` prints `metal_tess_test: PASS (0 failed)`; centroid ≈0.11 for the tessellated case vs 0.33 for the flat one (`metal_tess_test.m:3-6`) | nvmtl-core |
| G07 | Argument buffers tier 1 | `NVMTLDevice.m:7943` `argumentBuffersSupport` → `MTLArgumentBuffersTier2`, `:7782-7786` `setArgumentBuffer` | implemented (tier 2 implies tier 1) | `metal_argbuf_tier2_test` (tier-1 usage is the subset it exercises first) | exit 0, every texture in the 64-entry array contributes | nvmtl-core |
| G08 | Argument buffers tier 2 (direct writes, resource IDs, encoder) | `NVMTLDevice.m:7943`, `:7724-7940` (encoder layout), `:7851` `newArgumentEncoderForBufferAtIndex` | implemented; recorded pass `FEATURE-MATRIX-20261107.md:11` | `metal_argbuf_tier2_test` | exit 0; the `gpuResourceID`/`gpuAddress` and encoder paths must both be exercised (the test does both) | nvmtl-core |
| G09 | Function pointers / visible function tables | `NVMTLDevice.m:6293`, `:8543` `newVisibleFunctionTableWithDescriptor`, `metal_fnptr_test.m:1-5` | implemented; `newComputePipelineStateWithAdditionalBinaryFunctions` is a refusal (`:8536-8539`) | `metal_fnptr_test` | exit 0; each thread reaches a different table entry and the empty entry is not called | nvmtl-core |
| G10 | Dynamic libraries | `NVMTLDevice.m:6290-6292` all three `supports*DynamicLibraries` → `NO` | explicit refusal (capability queries say NO; no half-working path) | **TO-WRITE** `tools/nvaccel/metal_refusal_matrix_test.m` | `supportsDynamicLibraries == 0`, `supportsRenderDynamicLibraries == 0`, `newDynamicLibrary*` returns nil + non-nil error; no crash | nvmtl-caps |
| G11 | Texture views | `NVMTLDevice.m:8456-8479` (`newTextureViewWithDescriptor`, swizzle), `:717-736` (pixel-format/level/slice views), `:4660-4663` (internal use by the mip chain) | implemented | `metal_texture_view_test` | exit code 0 (the file states "Exit code = number of failures", `metal_texture_view_test.m:11`); view inherits `iosurface`/`iosurfacePlane`, minLOD and writeAccessPattern honoured | nvmtl-core |
| G12 | Heaps (buffer + texture sub-allocation) | `NVMTLDevice.m:7616-7623` `newHeapWithDescriptor`, `:7665-7671` size/align, `:6289` `supportsResourceHeaps` | implemented | `metal_heap_churn_test` | exit 0; 2000 allocations from a 4 MiB heap, textures name their heap, reserved size covers mips (`metal_heap_churn_test.m:1-5`) | nvmtl-core |
| G13 | Indirect command buffers (ICB) | `NVMTLDevice.m:7965-8186` (encode + `executeCommandsInBuffer`), `:8554` `supportIndirectCommandBuffers` | implemented | `metal_icb_test` | exit 0; two compute dispatches and one draw replay with their own buffers | nvmtl-core |
| G14 | Indirect draw/dispatch arguments | `NVMTLDevice.m:2331-2383` (counts read from the buffer at execute time), `metal_adv_test.m:1-6` | implemented for 3D-engine pipelines; refuses with `"indexed indirect draw needs a 3D-engine pipeline"` otherwise (`:2331`) | `metal_adv_test 2 3` | exit 0; indirect dispatch and indirect draw produce the expected pixels/values | nvmtl-core |
| G15 | MSAA render (2/4/8 samples) | `NVMTLDevice.m:6286` (`supportsSampleCount` 1,2,4,8), `NVMTLGsp.h:149` (`sx`,`sy`), `:203` (`aaMode`) | implemented; 8x has no dedicated assertion | `metal_sample_interpolation_test` (sample-qualified interpolation), `metal_3d_test` | every sample centre differs from the pixel centre as expected; 8x specifically → **TO-WRITE** `tools/nvaccel/metal_msaa8_resolve_test.m` | nvmtl-core |
| G16 | MSAA resolve | `NVMTLDevice.m:2446-2457` (resolve loop), `:4683-4702` `nvGpuResolve` (compute kernel), CPU path `:4492` (§5.F02) | implemented, GPU by default; CPU only when the format is not filterable or `NVMTL_CPU_RESOLVE` is set | `metal_3d_test` (uses `resolveTexture`, `metal_3d_test.m:528`), `metal_sample_interpolation_test` | resolved pixel equals the average of the samples; a resolve that fell back must show up in the F02 counter | nvmtl-core |
| G17 | Mipmap generation | `NVMTLDevice.m:4974-4978` (`generateMipmapsForTexture` → GPU or queued CPU block), `:4647-4681` `nvGpuMips`, `:4522` CPU path | implemented, GPU by default for filterable formats; `isMagicMipmapSupported` is `NO` (`:6287`) which is a *capability* answer, not a fallback | `metal_normalized_mips_test` (`NVMTL_CPU_MIPS=1` runs the CPU twin with the same checks and must agree) | exit 0; every level of 2D and 3D chains matches the CPU reference within the stated tolerance | nvmtl-core |
| G18 | Depth/stencil state and attachments | `NVMTLDevice.m:7673-7695` (compare/write + stencil ops mapped to OGL enums), `NVMTLGsp.h:196-207` (`zVa`,`zTest`,`sFail`…), `:6343` Depth24Stencil8 refused on native615 | implemented; `Depth24Stencil8` is an explicit refusal on native615 (`:6341-6343`) | `metal_depth_test`, `metal_depth_stencil_view_test`, `metal_stencil_implicit_test`, `metal_shadow_map_test` | every pixel green in `metal_depth_test` (reverse-Z and normal-Z variants); ragged-grid depth/stencil texels match `expectedDepth()` (`metal_depth_stencil_view_test.m:10-12`) | nvmtl-core |
| G19 | Blending | `NVMTLDevice.m:2837-2854` (factor/op → OGL enums), `:3208-3211`, `NVMTLGsp.h:139-141` | implemented | `metal_render_test` check 3, `metal_rbpass_test`, `metal_mrt_mask_test`, `metal_3d_test` check 5 | blended result equals src·a + dst·(1−a) per channel; `metal_mrt_mask_test` expects green 0.5 after two 0.25 additive draws and red untouched at 0.125 | nvmtl-core |
| G20 | Multiple render targets (8) | `NVMTLGsp.h:165` `NV3DTarget rt[8]`, `NVMTLDevice.m:2447` (`i < 8`), `:7265`, `:7284` (8 attachment descriptors copied) | implemented; tests cover 2 attachments | `metal_mrt_mask_test`, `mtl4_mrt_test` (Metal 4), and 8-wide → **TO-WRITE** `tools/nvaccel/metal_mrt8_test.m` | all 8 attachments present with distinct values and per-target write masks honoured | nvmtl-core |
| G21 | IOSurface-backed textures (wrap + padded stride) | `NVMTLDevice.m:7483-7614` (dimension/format/fit checks, `need = bpr*(h-1) + w*bpp` at `:7540`), `:359-460` (aligned shadow copy for 32-byte-misaligned pitch) | implemented; refuses with a message when the surface does not fit (`:7514-7518`, `:7526-7531`) | `metal_iosurface_stride_test`, `metal_big_iosurface_test` (up to 8192) | every texel read by compute equals what the CPU wrote, including a 258x258 odd-pitch surface and a CPU rewrite after wrap | nvmtl-core |
| G22 | IOSurface planes (bi-planar `420v`/`x420`) | `NVMTLDevice.m:7512-7522` (one texture per plane, `IOSurfaceGetBytesPerRowOfPlane`) | implemented in source; **no Metal test** — only the VideoToolbox path writes plane 1 | **TO-WRITE** `tools/nvaccel/metal_iosurface_planes_test.m` | plane 0 and plane 1 textures created from the same surface both read back their owner plane's bytes; the surface's plane count is asserted, not assumed | nvmtl-core |
| G23 | IOSurface cross-process GPU sharing | `NVMTLDevice.m:5049` (one GPU mapping per surface for its lifetime), `tools/nvaccel/iosurface_xproc.m:1-8` | implemented | `iosurface_xproc` | exit 0 for all three checks (child GPU write → parent CPU read, parent GPU read, parent write → child read) with a padded row pitch | nvmtl-core |
| G24 | Metal 4 object graph (allocator, queue, buffer, argument table, compiler, counter heap) | `NVMTL4.m:1359-1364` (six SPI answers), `NVMTL4.h:13-121`, `NVMTLDevice.m:7632` counter heap | implemented behind `NVMTL_METAL4=1` / NVRAM `nvmtl-metal4=1`; `nvM4DisabledError` names the gate (`NVMTL4.m:121-126`) | `sh tools/nvaccel/mtl4_conformance.sh` (14 tests + `mtl4_mesh_test` + family contract, `mtl4_conformance.sh:27-30`) | script exit 0 and per-test `PASS`; a missing binary is a failure, not a skip (`:62-66`) | nvmtl-caps |
| G25 | Metal 4 family bit | `NVMTLFamilyGate.h:65-67` (needs object gate **and** receipt), `NVMTL4.m:109-112` | explicit refusal by default; requires both `NVMTL_METAL4` and `NVMTL_METAL4_FAMILY` (or the NVRAM receipt) | `mtl4_conformance.sh --enable` then `metal_caps` in a new process | `Metal4=1`, all six `mtl4:` SPIs = 1, `metal_family_contract_test` PASS; otherwise the script deletes the receipt (`:106-121`) | nvmtl-caps |
| G26 | Binary archives | `NVMTLDevice.m:7624-7631` (`newBinaryArchiveWithDescriptor`), `:6338` `supportsBinaryArchives` YES, `:1132-1137` (manifest archive, not Apple's GPU binary format) | implemented as a *manifest + cache validation* archive — it does not carry SASS; that is stated in source and must be stated in any claim | `metal_binary_archive_test` | exit 0: add a compute function, serialize, reopen, and get the function back without recompiling (`metal_binary_archive_test.m:40-49`) | nvmtl-air |
| G27 | MetalFX spatial upscaler | `tools/nvaccel/metal_feature_test.m:53-92` (Apple's shaders through nakc), `feature_probe.m:34-41` | implemented; the only MetalFX path with a pixel assertion in-tree | `metal_feature_test` | prints `MetalFX spatial 64->128: 0 of 16384 pixels off` and overall `PASS` | nvmtl-air |
| G28 | MetalFX temporal scaler | `feature_probe.m:36-41` (feature query only); last recorded query answered `temporal=1` while `interpolation=0` and `denoiser=0` (`MEMORY/INDEX.md:129`) | implemented / unverified — no test creates a temporal scaler | **TO-WRITE** `tools/nvaccel/metalfx_temporal_denoise_test.m` | `[MTLFXSpatialScalerDescriptor supportsDevice:]` / `[MTLFXTemporalScalerDescriptor supportsDevice:]` results are consistent with object creation (both yes or both refuse), and a 2-frame history produces a stable output within tolerance | nvmtl-air |
| G29 | MetalFX denoiser / frame interpolation | no code path; `feature_probe.m` does not query them, and the last recorded run answered `interpolation=0 denoiser=0` (`MEMORY/INDEX.md:129`) | explicit refusal (the framework answers 0; the driver offers no path) | **TO-WRITE** `tools/nvaccel/metalfx_temporal_denoise_test.m` (same file, denoiser section) | a nil scaler must come with a logged reason; a non-nil scaler must produce a denoised frame that differs from the input by less than the test's tolerance | nvmtl-air |
| G30 | MPS (MetalPerformanceShaders) | `tools/nvaccel/metal_ci_test.m:22-24` (`MPSImageGaussianBlur`, `MPSImageSobel` on the device) | implemented through Metal; no MPS-specific code in the driver | `metal_ci_test` | prints `metal_ci_test: PASS (status 4)` where 4 is `MTLCommandBufferStatusCompleted`; the status printed is the last command buffer's, so a GPU failure cannot read as PASS | nvmtl-core |
| G31 | MPSGraph | `tools/nvaccel/mps_pool_test.m:1-6`, `mps_conv_test.m:1-6`, `mps_depthwise_test.m`, `run_mps_isolate.sh:19-32` | implemented through Metal; graphs run as Metal kernels. Matmul was verified once by hand (0/3072 differences, `MEMORY/INDEX.md:129`) but no checked-in assertion exists; a fused attention graph aborts in Apple's MLIR before native submit (same line) | `mps_pool_test 32 32 8`, `mps_conv_test 32 32 8`, `mps_depthwise_test 4 32 32 8`; matmul → **TO-WRITE** `tools/nvaccel/mpsgraph_matmul_test.m`; fused attention → **TO-WRITE** `tools/nvaccel/mpsgraph_attention_test.m` | each binary exits 0 with max abs error below its printed tolerance; the isolate script must show `rc=0` for every kernel (`run_mps_isolate.sh:29-31` names a hang by kernel); the attention test must fail with a named MLIR error, not a GPU hang | nvmtl-core |
| G32 | Core Image | `metal_ci_test.m:22` (`CIContext contextWithMTLDevice:`), `docs/driver/gpu/FEATURE-MATRIX-20261107.md` (CA/CoreImage use) | implemented through Metal | `metal_ci_test 60` | PASS with status 4 and no `CIContext` fallback log line; `ca_compare` PNG diff against the M1 reference is the visual gate | nvmtl-core |
| G33 | QuartzCore / CARenderer compositing | `tools/nvaccel/ca_stress.m:1-5` (drives the same CA renderer WindowServer uses), `ca_blur_probe.m:1-12`, `ca_compare.m:1-5` | implemented; a known-fixed defect is documented at `ca_blur_probe.m:8` (memory barrier ordering, 0.9.72) | `ca_stress 60 3840 2160`, then `ca_compare OUTDIR` + `python tools/nvaccel/ca_diff.py` | `ca_stress` exit 0 with a non-blank readback; `ca_diff.py` reports no vertical step > 12 in the blur columns | nvmtl-core + nvgsp-display |
| G34 | WindowServer present (flip) | `NVAccelerator.cpp:827` (`nvgsp-flip-copy`), `:1027` (copy engine first, CPU memcpy second), `NVGspControl.cpp:3816-3911` | implemented; CE flip with CPU copy behind it (§5.F08). Pixels-on-glass is still eyes-only (`metal_present.m:1-8` says so explicitly) | `fliprate 300` (`tools/display/fliprate.c:1-5`) for pacing; content → **TO-WRITE** `tools/display/present_verify.c` (render a checksum pattern, present, read the scan-out aperture back) | `fliprate`: flips/s ≤ refresh rate and `NVGspControl-flipcopy-fail` unchanged. `present_verify`: readback checksum equals the rendered checksum — that is the only hardware proof of content, not just timing | nvgsp-display + nvmtl-core |
| G35 | WindowServer uses the Metal compositor | `NVAccelerator.cpp:1542` (`NVAccelerator-alive-60s`), evidence chain in `MEMORY/INDEX.md:163-165` (WS logs `Metal compositor activated`) | implemented, but not asserted by any checked-in script | **TO-WRITE** `tools/display/ws_compositor_probe.sh` | WindowServer log contains `Metal compositor activated` for our accelerator id, `IOAccelDisplayPipeTransaction2` > 0, and `NVDisplay-vblank-synthetic` does not advance (see G38) | nvgsp-display |
| G36 | Hardware cursor | `NVDisplay.cpp:1571-1606` (`hwCursorAllowed`, probe-gated), `:1610-1666` (`setCursorImage`/`setCursorState` via `nvgsp-cursor-*`) | implemented with an explicit fallback: any failure clears `NVDisplay-hwcursor` and returns `kIOReturnUnsupported` so WindowServer draws the cursor (`NVDisplay.cpp:1600-1601`, `:1650-1651`) | `nvcursor 0`, `nvcursor 1`, `nvcursor 2` (`tools/display/nvcursor.c`) | all three exit 0, `ioreg` shows `NVDisplay-cursor-image-refused` = 0 and `NVDisplay-hwcursor` = true, and no `CONTROL_CURSOR` PB fault appears in dmesg | nvgsp-display |
| G37 | Gamma / colour LUT | `NVDisplay.cpp:1775-1790` (`nvgsp-gamma-set`, status), `NVAccelerator.cpp:304` (`applyPostGamma`), `tools/display/nvgamma.c:1-6` | implemented | `nvgamma 800`; record `NVDisplay-gamma-sets`, `-applied`, `-identity`, `-result`, `NVGspControl-gamma-sets` | `nvgamma` exits 0, the identity ramp reports `-identity` true, and the inverted-red ramp changes the panel then restores; a photometer reading is a separate, optional check | nvgsp-display |
| G38 | Hardware vblank | `NVDisplay.cpp:910-938`: the MSI display vector is **not armed** at the native615 phase-27 runtime, so a 60 Hz watchdog synthesizes ticks; counter `NVDisplay-vblank-synthetic` (`:924`) | CPU fallback (synthetic timing) — real hardware vblank is *not* in use today. This is the single largest honesty gap in the display path | `fliprate 300` and a 60 s `ioreg` poll of `NVGspControl-vblank-count` vs `NVDisplay-vblank-synthetic` | `NVGspControl-vblank-count` advances by ≈60/s **and** `NVDisplay-vblank-synthetic` stays 0 for the whole run | nvgsp-display |
| G39 | 8K Metal render (7680x4320 and 8192x4320) | `metal_dims_test.m:15-24` (both sizes, centre readback), `FEATURE-MATRIX-20261107.md:55` | implemented; the test is **report-only** (always returns 0) | `metal_dims_test` | stdout must read `7680x4320 alloc OK center=255,0,0,255` and `8192x4320 alloc OK center=255,0,0,255` — exit code alone proves nothing | nvmtl-core |
| G40 | 8K scan-out | display path can be driven at an arbitrary timing (`tools/display/nvsetmode.c`), but no 8K sink is attached (BenQ PD2705U, 4K — `FEATURE-MATRIX-20261107.md:68-69`) | unknown — cannot be tested without an 8K sink | **TO-WRITE** `tools/display/scanout_8k_probe.c` (sets an 8K timing on head 0, reads the scan-out aperture back, compares a checksum with the source surface) | mode accepted (`setMode kr 0x0`), readback checksum equals the source checksum, and `NVGspControl-flipcopy-fail` unchanged | nvgsp-display |
| G41 | OpenGL 4.1 vertex + fragment | `NVMTLDevice.m:6275-6285` (`supportsOpenGL`, `NVMTL_OPENGL=0` escape hatch), GLSL→NAK compile path `NVMTLCompiler.m:46` (`glslangValidator`) and `:288-380` (`compileNak`, `nvCompileGLSL`) | implemented (Apple's GL driver renders through our Metal device) | `gl_test` (`tools/nvaccel/gl_test.c:1-4`) | both `core` and `legacy` lines print `0 wrong of 256` and `gl_test: PASS` | nvmtl-core |
| G42 | OpenGL geometry shader | no test in tree; GL 4.1 on macOS does expose geometry shaders | unknown | **TO-WRITE** `tools/nvaccel/gl_geom_test.m` | a `GL_GEOMETRY_SHADER` program links and a point expanded to a triangle covers the expected pixels | nvmtl-core |
| G43 | OpenGL tessellation (TCS/TES) | `gl_tess_test.m:1-16`; `FEATURE-MATRIX-20261107.md:44-46` records that TCS/TES **fails to build** (Apple GL emulates it with compute) | explicit failure today — not a refusal, a build failure | `gl_tess_test` | exit 0 and the centre pixel is green (`gl_tess_test.m:16`: `px[1] > 200 && px[0] < 40`) | nvmtl-core |
| G44 | OpenGL sampler3D | `gl_3d_test.m:1-14`; `FEATURE-MATRIX-20261107.md:45-46` records the 3D sample coming out red | explicit failure today | `gl_3d_test` | sampled colour equals the volume's fill colour within tolerance; the test prints the actual RGBA | nvmtl-core |
| G45 | OpenGL 8K FBO | `gl_8k_test.m:16-21` | implemented with a documented warm-up: the first draw after pipeline creation is black, the second is correct (`FEATURE-MATRIX-20261107.md:90-92`) | `gl_8k_test` | `8K FBO status=0x8cd5 OK` (`GL_FRAMEBUFFER_COMPLETE`) and the second draw's centre pixel matches the expected colour | nvmtl-core |
| G46 | VideoToolbox H.264 decode (NVDEC) | Decoder registration from every Metal process: `NVMTLDevice.m:6136-6152` (in-process `dlopen` of the NVVT bundle); parser/command builder `nvdec/nvdec_h264.c`, `nvdec/h264_parse.c` | implemented; registration is skipped for WindowServer by design (`NVMTLDevice.m:6141`) | `tools/videotoolbox/vt_decode_test` — refuses to count a software decode as a pass (`vt_decode_test.cpp:1-5`: "the NVDEC submission counters must match the input") | every frame's NV12 digest matches the vector MD5 and the NVDEC submission counter equals the frame count | nvvt + nvgsp-video |
| G47 | VideoToolbox HEVC 8-bit decode | `nvdec/nvdec_hevc.c`, `NVVTDecoder.cpp:124-134` (surface layout), `tests/nvdec_hevc/run.sh` | implemented | `vt_decode_test` with the HEVC vector set; host parser gate `sh tests/nvdec_hevc/run.sh` | all HEVC vectors' MD5s match and the submission count equals the frame count | nvvt + nvgsp-video |
| G48 | VideoToolbox HEVC Main10 (P010) | `NVVTDecoder.cpp:21-22` (10-bit in the upper bits; low-bits layout would need a CPU detile + shift), `:218-235` (refuses formats NVDEC is not set up for, so VT picks the software decoder) | implemented; the refusal path is explicit and logs `"format not supported by NVDEC path … software decode"` | `vt_decode_test` Main10 vector | digest match plus a zero CPU-detile count (see F03) | nvvt + nvgsp-video |
| G49 | VideoToolbox pixel transfer (YCbCr→BGRA) | `tools/videotoolbox/vt_transfer_test.cpp:1-6` | implemented through Metal (VT runs its transfer kernels on the GPU) | `vt_transfer_test` | prints the BGRA result for 8-bit `420v` and 10-bit `x420`; mid-grey and the colour patch must match the expected values | nvvt |
| G50 | NVENC H.264 encode | `tests/nvenc_h264_one/venc_one.c:1-10` (selector 45 op 5, engine 1, class C9B7, watchdog < app timer) | implemented / unverified — one live frame reached stage 7 and failed (`MEMORY/INDEX.md:127`) | `nvenc_one` (writes Annex-B, decodes with VT, prints Y-PSNR) | all 30 frames decode with Y PSNR > 30 dB; anything less is a FAIL even if the bitstream is produced | nvgsp-video |
| G52 | NVK swapchain + present | `nvk-macos/vkpresent.c:1-11` (VK_KHR_display, FIFO), `vkwindow.m:1-12` (`VK_EXT_metal_surface`), `vkwindow.m` resize path | implemented / unverified (`README.md:38-40`: windowed present 120 frames at 50.9 fps, 1 Oct 2026) | `vkpresent 120`, `vkwindow 600` | frame rate printed and ≤ refresh rate; `vkpresent` returns the screen to the desktop on destroy; presenting needs eyes today → **TO-WRITE** `tools/nvk-macos/vkpresent_readback.c` | nvk-macos |
| G53 | Sparse / placement resources | `NVMTLDevice.m:6329` `supportsPlacementSparse` → NO, `NVMTL4.m:1365` `supportsMTL4PlacementSparse` → NO | explicit refusal; dense fallback is the only path | `metal_capability_contract_test` (must not throw) + **TO-WRITE** `metal_refusal_matrix_test.m` | both queries return NO without throwing, and a dense allocation of the same size still works | nvmtl-caps |
| G54 | Ray tracing | `NVMTLDevice.m:6334-6336` (`supportsRaytracing`, `supportsRaytracingFromRender`, `supportsPrimitiveMotionBlur` all NO), `:8546` intersection table → nil | explicit refusal | **TO-WRITE** `metal_refusal_matrix_test.m` | `supportsRaytracing == 0`; any acceleration-structure call returns nil + an error, never a crash or a silently empty structure | nvmtl-caps |
| G55 | Tile shading | `NVMTLDevice.m:8343-8348` (tile pipeline returns nil + `nvUnsupported(@"tile pipelines")`), `:8555-8570` (tile properties are 0) | explicit refusal | **TO-WRITE** `metal_refusal_matrix_test.m` | nil pipeline plus the exact error string; `maxTotalThreadsPerThreadgroup` is 0 and no tile draw is attempted | nvmtl-caps |
| G56 | Metal 4 ML / late-bound targets / PSO specialization | `NVMTL4.m:1256-1258` (`machineLearningCommandEncoder` → nil + log), `:1552-1556` (`newMachineLearningPipelineState` → nil + log), `:1366-1367` (late-bound targets, PSO specialization → NO) | explicit refusal | **TO-WRITE** `metal_refusal_matrix_test.m` | both ML entry points return nil with a message that contains "not implemented"; the two capability queries are 0 | nvmtl-caps |

Capability rows: **56**.

---

## 5b. CPU fallbacks and the counter that must be 0

These rows exist because the hardware path can silently degrade. Each row names
the counter *as it exists today*. Where no counter exists, that is stated, and
the counter is a TO-WRITE item — a fallback nobody can count is a fallback nobody
can prove absent.

| # | Fallback | Source evidence | Counter that must be 0 | Where to read it | Status of the counter |
|---|---|---|---|---|---|
| F01 | Mipmap chain on the CPU (`nvGenerateMips`) | `NVMTLDevice.m:4522-4561`; reached from `:4978` when `nvGpuMips` declines or `NVMTL_CPU_MIPS` is set | `NVMTLDriver-cpu-mips` | process log (`log stream --predicate 'process == "…"'`) | **TO-WRITE** — no counter exists. The only trace today is the `generateMipmaps read failed` log, which does not fire on the happy CPU path |
| F02 | MSAA resolve on the CPU (`nvResolve`) | `NVMTLDevice.m:4492-4520`; reached from `:2456` when `nvGpuResolve` declines or `NVMTL_CPU_RESOLVE` is set | `NVMTLDriver-cpu-resolve` | process log | **TO-WRITE** |
| F03 | NVDEC surface detile on the CPU | `NVVTDecoder.cpp:136-147` (CE detile, op 6), `:286-288` (CPU detile), `:174-175` (`detile frames CE %llu CPU %llu`) | the `CPU` field of `NVVTDecoder: detile frames CE n CPU m` | unified log (`log show --predicate 'eventMessage CONTAINS "detile frames"'`) | **exists** — it is a log line, not an ioreg property; the gate is `m == 0` |
| F04 | Texture/buffer blit on the CPU (`nvBufIO`/`nvTexIO`) | `NVMTLDevice.m:4386-4403`, `:4431-4440` (comment: "Goes through CPU memory; runs at commit time") | `NVMTLDriver-cpu-blits` | process log | **TO-WRITE** |
| F05 | CPU raster for a pipeline without hardware programs (`draw2` → `nvRenderDraw`) | `NVMTLDevice.m:4045` → `NVMTLRender.m:77-160`; selected at `:2304` when `hwVS` is nil; target loaded into CPU memory at `:4025-4037` and written back at `:4051-4054` | `NVMTLDriver-cpu-raster-draws` | process log | **TO-WRITE** |
| F06 | Software compositor in WindowServer (CompositorSW instead of the Metal compositor) | evidence chain `MEMORY/INDEX.md:163-165`; the driver has no compositor of its own | `NVDisplay-vblank-synthetic` must not advance **and** `NVAccelerator-flip-copies-foreign` must stay 0 | `ioreg -rc NVDisplay`, `ioreg -rc NVAccelerator` | **exists** (`NVDisplay.cpp:924`, `NVAccelerator.cpp:605`) |
| F07 | Software cursor drawn into every frame | `NVDisplay.cpp:1600-1601`, `:1650-1651` (clears `NVDisplay-hwcursor` on any failure) | `NVDisplay-cursor-image-refused` = 0 **and** `NVDisplay-hwcursor` = true | `ioreg -rc NVDisplay` | **exists** (`NVDisplay.cpp:1630`, `:1605`) |
| F08 | CPU memcpy present instead of the copy engine | `NVAccelerator.cpp:1027-1028` (CE attempted, memcpy on failure), `:829-832` (`ceFails_`), `NVGspControl.cpp:3825-3909` (`flipcopy-fail` by stage) | `NVAccelerator-flip-ce-fails` = 0 and `NVGspControl-flipcopy-fail` = 0 | `ioreg -rc NVAccelerator`, `ioreg -rc NVGspControl` | **exists** (`NVAccelerator.cpp:614`, `NVGspControl.cpp:3825`) |

Fallback rows: **8**. Total matrix rows: **64**.

A single TO-WRITE test can gate F01/F02/F04/F05: `tools/nvaccel/metal_hw_fallback_counter_test.m`
runs one mip chain, one MSAA resolve, one odd-pitch blit and one mini-scene, then
asserts all four counters are 0. `NVMTLDriver` is a userspace bundle, so the
counters cannot be IORegistry properties like the kernel ones: they need an
`os_log` line plus a `-nvFallbackCounters` method the test reads in-process (the
same shape as the existing `-nvCapabilityRecord`, `NVMTLDevice.m:6219`). Four
increments and one getter, and F01/F02/F04/F05 stop being invisible.

## 5c. TO-WRITE inventory (everything named TO-WRITE above)

| Kind | Name | Gates |
|---|---|---|
| test | `tools/nvaccel/metal_refusal_matrix_test.m` | G10, G53, G54, G55, G56 |
| test | `tools/nvaccel/metal_hw_fallback_counter_test.m` | F01, F02, F04, F05 |
| test | `tools/nvaccel/metal_iosurface_planes_test.m` | G22 |
| test | `tools/nvaccel/metal_mrt8_test.m` | G20 |
| test | `tools/nvaccel/metal_msaa8_resolve_test.m` | G15 |
| test | `tools/nvaccel/metalfx_temporal_denoise_test.m` | G28, G29 |
| test | `tools/nvaccel/mpsgraph_matmul_test.m` | G31 |
| test | `tools/nvaccel/mpsgraph_attention_test.m` | G31 |
| test | `tools/nvaccel/gl_geom_test.m` | G42 |
| test | `tools/display/present_verify.c` | G34, F08 |
| test | `tools/display/scanout_8k_probe.c` | G40 |
| test | `tools/display/ws_compositor_probe.sh` | G35, F06 |
| test | `tools/nvk-macos/vkpresent_readback.c` | G52 |
| counter | `NVMTLDriver-cpu-mips` | F01 |
| counter | `NVMTLDriver-cpu-resolve` | F02 |
| counter | `NVMTLDriver-cpu-blits` | F04 |
| counter | `NVMTLDriver-cpu-raster-draws` | F05 |

13 tests and 4 counters. Every other row already has a real binary or script.

---

## 6. Biggest coverage gaps, ranked by risk

Risk order is: *silent wrongness on the user's desktop* first, then *claims that
cannot be checked*, then *missing features that are correctly refused*.

1. **Synthetic vblank is the present-day timing source (G38, F06).** The display
   interrupt vector is not armed, so a 60 Hz watchdog fabricates ticks
   (`NVDisplay.cpp:910-918`). Every "smooth" result measured so far — flip rate,
   frame pacing, CA animation — is measured against a software clock. Risk: a
   timing-sensitive app looks fine here and tears or stutters on real vblank.
   Needs: the MSI display vector, or an explicit statement that all pacing numbers
   are synthetic.
2. **No counter exists for four of the CPU fallbacks (F01, F02, F04, F05).** Today
   a mip chain, a resolve, a blit and even a whole draw can run on the CPU with no
   observable evidence. Risk: exactly the "silent CPU fallback" the mandate
   forbids, and it is invisible in every existing log. Cheapest fix in the whole
   document: four increments and one getter in `NVMTLDriver`.
3. **The 3D path's hardware gate has no negative test (G02/G05).** `nvDraw3D` is
   chosen only when `_ps.hwVS` is non-nil (`NVMTLDevice.m:2285`); nothing asserts
   that a pipeline that *should* have hardware programs is not silently taking the
   CPU raster path. Risk: a shader that fails to compile downgrades a game to CPU
   rendering while still producing correct pixels.
4. **8K scan-out cannot be tested, and present has no pixel-level proof (G40, G34).**
   No 8K sink is attached, and `metal_present` / `vkpresent` verify the frame in
   memory and then rely on a human to say it appeared (`metal_present.m:1-8`
   states this). Risk: an 8K or a present claim is unverifiable, and a correct
   flip of the wrong buffer passes every test we have.
   `tools/display/scanout_8k_probe.c` and `tools/display/present_verify.c` close it.
5. **MetalFX temporal and denoiser are unverified (G28, G29).** Only the spatial
   upscaler has a pixel assertion. Risk: an app that asks for temporal scaling
   gets a scaler object of unknown behaviour, and the first failure appears in a
   game, not in a test.
6. **MPSGraph has no checked-in correctness test (G31).** Convolution/pooling
   reproducers exist, but the matmul result that was once verified by hand is not
   reproducible from the tree. Risk: ML regressions are found by the app.
7. **IOSurface plane 1 has no Metal test (G22).** The plane path exists in code
   and is exercised only indirectly by VideoToolbox. Risk: an HEVC or 4:2:2
   surface samples the wrong half of the buffer, which reads as a colour bug.
8. **OpenGL geometry shaders are untested and tessellation/`sampler3D` still fail
   (G42, G43, G44).** GL 4.1 is advertised (`NVMTLDevice.m:6275`), so an app is
   entitled to those three. Risk: advertised capability, broken feature — the
   exact failure mode the project forbids.
9. **`newTextureWithDescriptor:offset:` refuses silently (G21 family).** It
   returns `nil` with no log (`NVMTLDevice.m:8598`). Risk: an app sees an
   unexplained nil and retries in a loop; this is a refusal that is *not* explicit.
10. **The installed binaries are 85 / 25 versions ahead of this tree (§3).** Every
    line number here describes `NVGspControl 0.180.207` / `NVMTLDriver 0.9.95`,
    while the machine runs `0.180.292` / `0.9.120`. Risk: the matrix can be right
    about the source and wrong about the machine. Fix is process, not code:
    recover the installed sources or pin the port to the tree and say so.

Not gaps, but worth stating: Metal 4 ML, ray tracing, tile shading, sparse
resources, dynamic libraries, late-bound targets and PSO specialization are all
**explicit refusals** with a message. They are correctly absent, not broken.
