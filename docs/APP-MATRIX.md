# Application matrix — real workloads on the RTX 4080 macOS stack

Status: **documentation pass, no application was launched**. Snapshot: 2026-11-28.
Companion to `docs/GPU-API-MATRIX.md` (per-capability rows).

Purpose: an API test can pass while the desktop is unusable. This file lists the
real workloads that have to work, what each one actually proves, how to run it,
and — most importantly — how to tell that the app quietly fell back to a CPU
path. A workload with no fallback detection is not evidence.

Path note: `MEMORY/INDEX.md` below means `C:\hw\MEMORY\INDEX.md`; test sources
named without a directory are under `C:\hw\src\tools\nvaccel\`.

---

## 1. Ground rules

1. **No version is assumed.** Several of these apps were seen on the machine at
   some point; none has a recorded version. Every row therefore starts by
   recording the version it actually runs (`mdls`, `defaults read`, or the app's
   own About box) into the run log. A result without a version is not a result.
2. **A benchmark score is not correctness.** Geekbench, Cinebench-class numbers
   and FPS counters can be produced by a driver that renders the wrong pixels.
   They are listed as *performance* evidence only, and the row says so.
3. **"It opened" is not a pass.** Each row's pass criterion names an observable
   that a broken driver cannot produce.
4. **Fallback detection is a counter delta, not a vibe.** The generic harness
   below snapshots `ioreg` before and after; an app that renders on the GPU must
   move the GPU counters and must not move the fallback counters.

## 2. The harness (shared by every row)

**TO-WRITE** `tools/apps/app_attest.sh` — nothing in the tree does this today;
the pieces exist but are used by hand.

```
tools/apps/app_attest.sh <label> -- <command ...>
```

It must:

1. Refuse to start unless the GPU is healthy, using the same guard as
   `tools/nvaccel/runsuite.sh:9-16`: `NVGspControl-rc-count`,
   `NVGspControl-gpu-reset-count`, `NVGspControl-reset-busy` = No,
   `NVGspControl-gr-persistent` = Yes.
2. Snapshot before: `NVGspControl-seg-submits`, `NVGspControl-vblank-count`,
   `NVGspControl-flipcopy-fail`, `NVAccelerator-flip-ce-fails`,
   `NVDisplay-vblank-synthetic`, `NVDisplay-cursor-image-refused`,
   `NVDisplay-hwcursor`, `NVMTLDriver` device name (`metal_caps`).
3. Run the command with a wall-clock bound, capturing `log stream` for the
   process (`NVMTLDriver:`, `NVMTLCompiler:`, `NVAccelerator:`, `NVDisplay:`).
4. Snapshot after and assert:
   - `seg-submits` increased (the GPU did work),
   - `gpu-reset-count` unchanged, `rc-count` unchanged,
   - `flipcopy-fail` unchanged, `flip-ce-fails` unchanged,
   - `vblank-synthetic` unchanged (see GPU-API-MATRIX G38 — today this will fail
     on a normal desktop session; that failure is the finding, not a harness bug).
5. Write one JSON line per run under `~/Library/Logs/opennvda-agent/apps/`.

Without this file, every row below is a manual procedure whose "pass" is an
opinion. That is the single biggest gap in application coverage.

## 3. Matrix

Columns are deliberately narrow; the harness call is the same in every row, so
the "exact test steps" cell only lists what is app-specific. `app_attest.sh` is
**TO-WRITE** (§2). "Not verified" in the availability column means: no capture in
on-device inventory or boot capture shows the app
installed.

| # | Workload | What it proves (and what it does not) | Install / source availability | Exact test steps | Software-fallback detection | Pass criterion |
|---|---|---|---|---|---|---|
| A01 | System Settings + WindowServer UI (open, resize, scroll, Mission Control, sidebar blur) | Proves the compositor is on the GPU for the ordinary desktop: flattened surfaces, backdrop blur, rounded masks, animated window transitions. Does **not** prove any 3D app path | Bundled with macOS 26.7.3. A logged-in session with desktop apps writing was observed on boot 53 (`MEMORY/INDEX.md:47`) | `sh tools/apps/app_attest.sh settings -- open -a "System Settings"`; then drag the window across the 4K desktop for 30 s, open Mission Control, scroll a long pane | `NVDisplay-vblank-synthetic` advancing (G38), `NVAccelerator-flip-copies-foreign` non-zero, or WindowServer logging a software compositor. Also: CPU time of `WindowServer` above ~25% during a static desktop | App opens, every pixel of the wallpaper reaches the screen (no row-banded bottom half — the historical flatten bug), no WindowServer restart, counter deltas as in §2 |
| A02 | Safari — WebGL 2 | Proves the browser's GPU process gets a working Metal device and that shader compilation through `nakc` works from a sandboxed process. Does **not** prove WebGPU (not requested here) or video | Bundled with macOS 26.7.3. Presence not verified in any capture — check `ls -d /Applications/Safari.app` first | `sh tools/apps/app_attest.sh safari-webgl -- /Applications/Safari.app/Contents/MacOS/Safari`; open **TO-WRITE** `tools/apps/safari_webgl_gate.html` (prints `WEBGL2 PASS/FAIL`, `RENDERER=`, `UNMASKED=` into the page and `document.title`) | Page must read `RENDERER=` containing the NVIDIA/RTX device, never `Software`, `llvmpipe` or `Apple Software Renderer`. A lost context (`0x9242`) is the known failure mode (`MEMORY/INDEX.md:118`) and must be treated as FAIL, not as "try again" | `WEBGL2 PASS`, a rendered triangle whose centre pixel matches the shader's constant, and no `WebGL context lost` in the unified log |
| A03 | Safari — canvas 2D, CSS filters, `backdrop-filter` | Proves the 2D path: CoreGraphics→Metal blits, CA filter chains, colour space handling. Does not prove 3D | Same as A02 | Same page as A02, section 2: draw a canvas with text and a `backdrop-filter: blur(20px)` panel; screenshot with `screencapture -x out.png` | Text must not be blurry-then-sharp on alternate frames (a CPU re-composite every other frame looks like this). `NVMTLDriver-cpu-blits` (GPU-API-MATRIX F04) once it exists | Text renders with correct subpixel weight, the blur panel is uniform (no tile seams), screenshot matches a repeat run byte-for-byte apart from the cursor |
| A04 | Safari — video playback (H.264 and HEVC, including a Main10 clip) | Proves the VideoToolbox decode path end to end in the app that matters most: `NVVTDecoder` registration from the browser's GPU process, NVDEC submission, IOSurface hand-off, then Metal compositing of the video layer | Bundled. Test clips are **TO-WRITE** assets: the existing elementary-stream vectors (`tests/nvdec_h264/vectors`, `tests/nvdec_hevc/vectors`) must be remuxed into playable `.mov`/`.mp4` files with ffmpeg (record the ffmpeg version and the per-frame MD5s) | `app_attest.sh safari-video -- open -a Safari <clip>`; play 60 s, then `log show --last 5m --predicate 'eventMessage CONTAINS "detile frames"'` | The log line `NVVTDecoder: detile frames CE n CPU m` must have `m == 0` (GPU-API-MATRIX F03). A CPU-only decode shows no such line at all — absence is a fallback signal, not a pass. Also watch for `format not supported by NVDEC path … software decode` (`NVVTDecoder.cpp:235`) | Video plays at the display rate, every frame advances, `m == 0`, no dropped-frame storm in the log, colour correct on a known test pattern |
| A05 | Chrome or an Electron app (VS Code, Slack, …) | Proves a **second** independent GPU client: its own process, its own command queues, its own shader cache, concurrent with WindowServer. Chromium's GPU process is sandboxed, which is where `libnakc` in-process compilation matters (`NVMTLCompiler.m:48-50`) | Not verified installed. Chrome and Electron apps are separate downloads; record the exact bundle version with `mdls -name kMDItemVersion` | `app_attest.sh chrome -- open -a "Google Chrome" --args --enable-logging=stderr`; open `chrome://gpu`, then a WebGL page (reuse the A02 page) | `chrome://gpu` must list the RTX device under "GL_RENDERER" and must **not** say "Software only" or "SwiftShader". Sandbox denial of `libnakc` appears as `in-process nakc unavailable` — that means every shader fell back | `chrome://gpu` reports hardware acceleration for WebGL and rasterization, a WebGL page renders, and `seg-submits` rises while nothing in the log says `unavailable` or `Software only` |
| A06 | Blender (viewport in Metal mode, then one Cycles Metal render) | Proves a real 3D engine: deep pipelines, large buffers, compute for Cycles, texture sampling, repeated pipeline creation. The heaviest per-frame Metal user on the list | Not verified installed. Free download; record the exact version from `Blender > About`. Metal backend must be selectable in Preferences → System | `app_attest.sh blender -- /Applications/Blender.app/Contents/MacOS/Blender --factory-startup`; set render engine to Cycles with the Metal device, render the default cube at 512x512, 64 samples; then rotate the viewport for 60 s | If the Metal device is not listed, Blender will render on CPU: check the render log's device line and watch CPU usage (a CPU render pins every core). `NVMTLDriver-cpu-raster-draws` (F05) must not move | Viewport is interactive and correct, the Cycles render completes with the Metal device named in the log, image is not black, no GPU reset, `flipcopy-fail` unchanged |
| A07 | DaVinci Resolve, or any installed Metal video app (Final Cut Pro, Motion) | Proves the professional video path: multi-layer compositing, 10-bit surfaces, decode→Metal texture hand-off, colour management. This is where `P010`/Main10 and IOSurface planes meet the compositor | Not verified installed. Free version available; record the exact version from the About box. **Do not assume any version** | `app_attest.sh resolve -- open -a "DaVinci Resolve"`; import one 4K H.264 clip and one HEVC Main10 clip, put both on a timeline, scrub for 60 s, export the timeline | Scrub must not fall back to a still frame; a software path shows as 100% CPU on the decode or colour process. Check `detile frames CE n CPU m` with `m == 0` and `NVAccelerator-flip-ce-fails` unchanged | Both clips decode and scrub in real time, the scopes show the expected values, the export matches the source within the app's own tolerance, and no fallback log line appears |
| A08 | Geekbench 6 or 7 — Metal compute | Proves sustained compute on a real benchmark workload, including buffer churn and kernel variety. Proves **throughput**, not correctness: a driver that computes the wrong answer fast still scores | Geekbench 7 was run on boot 49 (`MEMORY/INDEX.md:68`) — that is the only record; the version string was not captured. Free trial build; record the exact version and the exact sub-test names | `app_attest.sh geekbench -- open -a Geekbench\ 7`; run **only** the "Metal" compute benchmark, three times; save each score. Repeat with `NVMTL_NO_BATCH=1` to separate batching effects | A run that produces a score while `seg-submits` barely moves is impossible — if that happens the harness is wrong. The real check: no `native615 down`, no `0xe00002d8`, no retry storm (the boot-49 incident was 979 retries per allocation, `MEMORY/INDEX.md:68`) | Three consecutive scores within 10% of each other, no GPU epoch drop, `rc-count`/`gpu-reset-count` unchanged, and no allocation-retry lines in the log. A score with a retry storm is a FAIL |
| A09 | Cinebench | **Not applicable under this project's working assumption** that no macOS build of Cinebench runs on this Intel/AMD board. It is not in the same class as the other rows: it is a Cinema 4D renderer benchmark, not a Metal API workload, and even a passing score would say nothing about Metal correctness | No build is assumed available for this configuration. If one is found, it must be recorded with its exact version before it is used | Do not run it as a Metal test. If a macOS build exists and runs, add it as a compute row next to A08 with the same rules (three runs, version recorded). A Windows build under CrossOver is A13 evidence, not this row | n/a | **Not applicable** — record it as such rather than "untested", so it cannot be mistaken for missing coverage. If a build is later found, this row becomes a normal compute row and the assumption is corrected |
| A10 | PyTorch-MPS or MLX compute | Proves a framework that talks to Metal through MPS/MPSGraph: allocations, graphs, kernel churn, and the exact path where an op can silently run on the CPU and still give the right answer | Not verified installed. `pip install torch` (MPS backend) or `pip install mlx`; record `torch.__version__` / `mlx.__version__` and `torch.backends.mps.is_available()` in the log | `app_attest.sh torch -- python3 -c '...'` with: a matmul at 1024³ compared to a NumPy CPU result, a conv2d compared to the CPU result, and `torch.mps.synchronize()`; then the same under `MLX` | **The framework will happily fall back to CPU.** Assert `torch.backends.mps.is_built()` and `is_available()` are both true, and that the op's device is `mps` — not just that the numbers match. Cross-check with `NVMTLDriver` log lines and rising `seg-submits` | Device is `mps` for every op, max abs error vs the CPU reference within 1e-4 (fp32) / 1e-2 (fp16), and the counters show GPU work. A numerically perfect result on the CPU device is a FAIL for this row |
| A11 | `llama.cpp` with the Metal backend | Proves a real transformer inference loop: many small kernels, argument buffers, quantized weights, long-running command buffers. Closest thing to a stress test that is also a real workload | Not verified installed. Build from source: `cmake -B build -DGGML_METAL=ON` (record the commit hash — this is source, so the commit is the version) | `app_attest.sh llama -- ./build/bin/llama-cli -m <model.gguf> -p "The quick brown fox" -n 64`; then `llama-bench -m <model> -n 64` | Build log must say the Metal backend was compiled in; the run log must show the Metal device. If `ggml_metal_init: skipping …` appears, it is on CPU. Also check for an allocation retry storm as in A08 | Tokens are produced, tokens/s is stable across three runs, the log names the Metal device, no GPU reset, and output for a fixed seed/prompt is identical between runs (determinism) |
| A12 | A native Metal game — Baldur's Gate 3, World of Warcraft, or Civilization VI | Proves the whole stack under a commercial engine: large pipelines, many render passes, MSAA, depth, long sessions, windowed↔fullscreen changes. This is the strongest single end-to-end test available | None verified installed. These are large downloads and some require an account. Record the exact build string the game prints | `app_attest.sh game -- open -a "<Game>"`; play 10 minutes at the desktop resolution; then resize the window, go fullscreen and back, and alt-tab twice | A game can silently drop to a software rasterizer or to a lower feature level. Check: the game's own config/adapter string names the RTX; `NVMTLDriver-cpu-raster-draws` (F05) must not move; a sudden CPU-bound frame rate with an idle GPU is the signature | 10 minutes without a crash or GPU reset, resize/fullscreen/alt-tab survive, frame rate within 10% of a repeat run, no `flipcopy-fail` delta, and no CPU-raster counter movement |
| A13 | Direct3D through Metal — CrossOver or the Game Porting Toolkit | Proves a translation stack (D3D→`dxvk`/`vkd3d`→MoltenVK or GPTK's D3D Metal layer→Metal) on top of this driver. Different failure surface from A12: more small command buffers, more state changes, more pipeline permutations | Not verified installed. GPTK requires an Apple developer download; CrossOver is commercial. Record the CrossOver/GPTK version and the game's build | `app_attest.sh proton -- <crossover-or-gptk launcher> <game>`; run a D3D11 title for 10 minutes; then force a resolution change | If the translation falls back to WineD3D (OpenGL) the GL renderer string changes — check the launcher log for `wined3d` vs `dxvk`. If MoltenVK is used, `vkpresent`-style present errors appear. Rising `seg-submits` with a static image means frames are being submitted and dropped | The game renders and is playable for 10 minutes, the launcher log shows the D3D→Metal path (not `wined3d`), no GPU reset, and the same scene looks the same as on a reference GPU |
| A14 | `gl_test` and `gl_8k_test` (OpenGL at application level) | Proves the OpenGL 4.1 path that non-Metal apps (and Wine's fallback) still use: accelerated CGL context, GLIR→Metal shader bridge, 8K FBO. This is an app-level gate for a path with known holes (GPU-API-MATRIX G43/G44) | In tree: `tools/nvaccel/gl_test.c`, `gl_8k_test.m`, `gl_3d_test.m`, `gl_tess_test.m`. Build: `cc gl_test.c -framework OpenGL -o gl_test` and `clang -fobjc-arc gl_8k_test.m -framework OpenGL -framework Foundation -o gl_8k_test` | `app_attest.sh gl -- sh tools/nvaccel/runsuite.sh gl_test`; then `gl_8k_test`, then `gl_tess_test` and `gl_3d_test` **as expected-fail** rows | `gl_test.c:12-14` requests `kCGLPFAAccelerated` and `kCGLPFANoRecovery`, so a software renderer cannot be silently chosen — the context creation fails instead. Also check the printed `GL_RENDERER` says `Metal`, not `Apple Software Renderer` | `gl_test` prints `PASS` for both core and legacy; `gl_8k_test` prints `8K FBO status=0x8cd5 OK` (`GL_FRAMEBUFFER_COMPLETE`) and a correct centre pixel; `gl_tess_test`/`gl_3d_test` currently FAIL and that is recorded, not hidden |

Application rows: **15** (14 runnable + 1 explicitly not applicable).

## 4. Per-app TO-WRITE inventory

| File | Why it must exist | Gates |
|---|---|---|
| `tools/apps/app_attest.sh` | the shared counter/health harness of §2 | every row |
| `tools/apps/safari_webgl_gate.html` | a WebGL2 page that prints its renderer and a pixel verdict | A02, A03, A05 |
| `tools/apps/bench_gate.sh` | repeat-run wrapper for Geekbench/Blender that stores scores and version strings | A06, A08 |
| `tools/apps/llama_gate.sh` | fixed prompt/seed, three runs, determinism diff | A11 |
| `tools/apps/proton_gate.sh` | launcher log parser: `dxvk` vs `wined3d`, present errors | A13 |

Five files. Everything else in the matrix reuses an existing test binary or an
existing system app.

## 5. Recommended run order

Cheapest-first, and each step gates the next:

1. A01 (desktop) — if the compositor is wrong, nothing above it is meaningful.
2. A14 (`gl_test`, `gl_8k_test`) — five minutes, no downloads, and it separates
   "GL path broken" from "everything broken".
3. A02 + A03 (Safari) — no install, exercises the sandboxed GPU process.
4. A15 (Vulkan) — already-built samples, proves the second API.
5. A04 (video) — needs only test clips.
6. A08 (Geekbench) — needs one download, gives the first performance baseline.
7. A05 (Chrome) — second client, concurrent with the desktop.
8. A10 / A11 (ML) — pip or a source build; longest setup, so run when the stack
   is already trusted.
9. A06 / A07 (Blender / Resolve) — largest downloads; do them once the counters
   show no fallback, so a failure is attributable.
10. A12 / A13 (games, D3D) — last; they are the least diagnosable and the most
    likely to hide a problem behind "it's just slow".

## 6. Biggest coverage gaps, ranked by risk

1. **No harness exists (A01-A15 all depend on `tools/apps/app_attest.sh`).**
   Today every application claim is a human looking at a screen. The counters
   that would make it objective already exist (`seg-submits`, `flip-ce-fails`,
   `flipcopy-fail`) and are simply not sampled. This is the highest-value,
   lowest-cost gap in the whole document.
2. **No workload in this matrix proves "hardware-only" for shaders.** An app can
   render correct pixels through the CPU raster path (`draw2`) and every visual
   check passes. Until `NVMTLDriver-cpu-raster-draws` exists and is asserted to be
   exactly zero for a run, A06/A12/A13 are correctness tests, not hardware tests.
3. **Video is the most likely silent fallback, and the least instrumented.** A04
   is the only row whose fallback detector is a log line that is *absent* when the
   fallback happens — absence is easy to read as success. `vt_decode_test` has
   the right idea ("a software VT fallback cannot pass", `vt_decode_test.cpp:1-5`)
   but no Safari-level equivalent.
4. **Safari WebGL2 has a known, previously observed failure and no gate (A02).**
   A lost context with `0x9242` was reproduced and recorded
   (`MEMORY/INDEX.md:118`); there is still no checked-in page that fails loudly.
   A browser that silently retries a lost context looks like a slow page.
5. **A08 and A10 are numbers, not pictures.** A08 measures throughput and can score
   well while rendering nothing visible; A10 can pass on the CPU device without
   ever touching the GPU (which is why its row requires the device to be `mps`).
   Both are necessary and neither may be quoted as "Metal works".
6. **A12/A13 have no fixed build string and no fixed scene.** Two runs of "the
   game works" can be different scenes, different settings, different hardware
   paths. A recorded build string plus a saved save-file/scene is required before
   any game result is comparable.
7. **No app in the matrix exercises atomic/synchronisation-heavy compute under
   contention.** The closest is A11, and it is single-client. The boot-49 failure
   happened under exactly the missing condition: several heavy clients plus a
   benchmark (`MEMORY/INDEX.md:68`).
8. **No long-duration row.** Every step above is minutes. The one failure mode
   that has actually bitten this project (GPU epoch going down ~4h20m in) would
   not be caught by any row here. A 4-hour mixed run belongs in the harness, not
   in a checklist item.

Not a gap: Cinebench (A09) is marked not-applicable rather than "untested", so it
cannot be mistaken for missing coverage — and the row says which assumption would
have to be corrected to change it.
