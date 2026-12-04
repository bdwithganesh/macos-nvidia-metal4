<div align="center">

<img src="docs/assets/banner.svg" alt="macos-nvidia-metal4: a memory-safe NVIDIA RTX 4080 driver core for macOS, written in Rust" width="100%">

<br>

[![Download](https://img.shields.io/badge/⬇_Download-Latest_Release-76B900?style=for-the-badge)](https://github.com/bdwithganesh/macos-nvidia-metal4/releases/latest)
[![Source ZIP](https://img.shields.io/badge/⬇_Source-ZIP-2b3137?style=for-the-badge&logo=github)](https://github.com/bdwithganesh/macos-nvidia-metal4/archive/refs/heads/main.zip)
[![Buy me a coffee](https://img.shields.io/badge/☕_Buy_me_a-coffee-FFDD00?style=for-the-badge&logoColor=black)](https://www.buymeacoffee.com/bdwithganesh)

![macOS](https://img.shields.io/badge/macOS-Tahoe%2026-000000?logo=apple&logoColor=white)
![GPU](https://img.shields.io/badge/GPU-RTX%204080%20(AD103)-76B900?logo=nvidia&logoColor=white)
![Metal](https://img.shields.io/badge/Metal-4-555555?logo=apple)
![Rust](https://img.shields.io/badge/Rust-1.100-F74C00?logo=rust&logoColor=white)
![Tests](https://img.shields.io/badge/tests-1%2C872%20passing-brightgreen)
![Status](https://img.shields.io/badge/status-experimental-orange)
![License](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue)
[![Stars](https://img.shields.io/github/stars/bdwithganesh/macos-nvidia-metal4?style=social)](https://github.com/bdwithganesh/macos-nvidia-metal4/stargazers)

### An RTX 4080 talking to macOS through its own GSP firmware, with the driver brain rewritten in safe Rust.

Not a framebuffer hack. Not a translation layer. The real card, driven natively.

[⬇ Download](#-download) · [✨ Highlights](#-highlights) · [📊 Numbers](#-numbers) · [🧩 Architecture](#-architecture) · [🛠 Build](#-build) · [🗺 Roadmap](#-roadmap) · [☕ Support](#-support-the-project)

</div>

---

> [!NOTE]
> **Made for fun**, on one PC, by one person and an unreasonable number of reboots. This is an experimental research project, not a product. Please don't run it on a machine you need tomorrow morning.

## 🤔 Why this exists

Apple stopped shipping drivers for NVIDIA cards after Kepler. Since Mojave, a modern RTX card on macOS just sits there.

The first version of this project, a C/C++/Objective-C driver stack, got an **RTX 4080 running the macOS Tahoe desktop at 4K60 on Metal 4**, Liquid Glass included. This repository is the next step: **every piece of driver logic ported to Rust**, so the parts that parse firmware, plan page tables and build GPU command streams can't corrupt memory, and the remaining C++/Objective-C is only a thin entry-point shim.

## ✨ Highlights

<table>
<tr>
<td width="50%" valign="top">

### 🟢 GPU bring-up
- **GSP-RM 615** firmware boot: VBIOS / FWSEC / WPR / booter parsing
- GSP control protocol: msgq v2, RPC/control codecs
- VRAM heap, eviction, quotas
- GPU VA page-table planner with journaled remap + rollback
- GPFIFO rings, fences, ordered stamps
- Reset, FLR, S3 suspend/resume state machines

</td>
<td width="50%" valign="top">

### 🖥 Display & media
- EDID, DPCD/AUX, mode and timing math
- Hardware gamma LUT, cursor packing, hotplug
- **4K60** mode set validated against real goldens
- H.264 / HEVC parsers, DPB, NVDEC command builders
- NVENC H.264 builder
- VideoToolbox decoder session logic

</td>
</tr>
<tr>
<td width="50%" valign="top">

### 🍎 Metal 4
- `.metallib` / AIR container + LLVM bitstream reader
- Metal family & feature advertisement policy
- QMD / compute launch, texture layout, TIC/TSC
- Shader-cache keys, dispatch & limit validation
- **Hardware-only gate:** any CPU fallback = test failure

</td>
<td width="50%" valign="top">

### 🛡 Built to be safe
- `#![forbid(unsafe_code)]` wherever possible
- `no_std` kernel staticlib with abort-on-overflow
- Deterministic fuzz harness for every parser
- C ABI headers checked against Rust exports
- CI on **Windows + macOS** (fmt, clippy ratchet, tests, panic audit)

</td>
</tr>
</table>

## ⬇ Download

| Option | Link |
|---|---|
| 📦 **Latest release** (source archive + notes) | [Releases page](https://github.com/bdwithganesh/macos-nvidia-metal4/releases/latest) |
| 🗜 **Source ZIP** of `main` | [main.zip](https://github.com/bdwithganesh/macos-nvidia-metal4/archive/refs/heads/main.zip) |
| 🐙 **Clone** | `git clone https://github.com/bdwithganesh/macos-nvidia-metal4.git` |

> [!IMPORTANT]
> **No NVIDIA firmware is included, and none ever will be.** GSP-RM, the booters and the VBIOS belong to NVIDIA. Use your own copy from `linux-firmware` or an official NVIDIA driver package.

## 📊 Numbers

Reference results from the original C driver stack that this Rust core is ported from (RTX 4080, same PC, 19 Nov 2026 checkpoint):

| Test | Linux (NVIDIA 570) | Windows (NVIDIA) | **macOS through Metal** |
|---|---:|---:|---:|
| GPU memory fill | 663 GB/s | 649 GB/s | **621–626 GB/s** |
| GPU copy kernel | 293 GB/s | 290 GB/s | **297–299 GB/s** |
| FP32 compute | 47.27 TFLOPS | 47.38 TFLOPS | **20.5–21.0 TFLOPS** |
| Host ↔ GPU | 26.9 / 26.4 GB/s | 26.8 / 26.4 GB/s | **21.4 / 22.5 GB/s** |
| Desktop | — | — | **4K 60 fps, ~4 % GPU busy, 5.9 ms flip** |

Metal contract tests on that stack: **Metal 3 set 9/9, Metal 4 set 16/16**, mesh shaders, MetalFX, MPSGraph and Core Image blur passing. FP32 through Metal is still below half of native; finding out why is on the roadmap.

**This repository (Rust core), today:**

| | |
|---|---|
| Crates | **26** + `xtask` |
| Host tests | **1,872 passing, 0 failing** (`cargo test --workspace`) |
| Platforms tested | Linux x86_64, Windows 11 x86_64, macOS 26 x86_64 |
| C ABI | 5 staticlibs (`nv_ffi`, `nv_ffi_mm`, `nv_ffi_media`, `nv_ffi_gpu`, `nv_ffi_kext`) |

Rust numbers on the GPU itself are **not claimed yet**: see [GOAL.md](GOAL.md) for the acceptance contract and [docs/COVERAGE.md](docs/COVERAGE.md) for the honest per-crate status.

## 🧩 Architecture

```mermaid
flowchart TB
    subgraph user["User space"]
        WS["WindowServer / apps"]
        MTL["NVMTLDriver shim (ObjC)"]
        VT["NVVTDecoder shim (ObjC)"]
        NVK["NVK Vulkan glue"]
    end
    subgraph rustu["Rust core · user"]
        CORE["nvmtl-core · nvmtl-air · nvmtl-airir · nvmtl-caps"]
        VID["nvvt · nvgsp-video"]
    end
    subgraph kernel["Kernel"]
        KEXT["Thin C++ kext shim (IOKit)"]
        subgraph rustk["Rust core · no_std staticlib"]
            GSP["nvgsp-fw · nvgsp-gsp · nvgsp-native615"]
            MM["nvgsp-mem · nvgsp-va · nvgsp-fifo"]
            DISP["nvgsp-display · nvdisplay-native · nvaccel"]
            RST["nvgsp-reset · nvgsp-userclient"]
        end
    end
    GPU[("RTX 4080<br/>GSP-RM 615")]

    WS --> MTL --> CORE
    WS --> VT --> VID
    MTL --> KEXT
    NVK --> KEXT
    KEXT --> GSP & MM & DISP & RST
    GSP <--> GPU
```

Apple only exposes kernel drivers through IOKit C++ and user-space drivers through Objective-C protocols, so those entry points stay as **thin shims** calling `extern "C"` Rust. Everything else lives in Rust. Details: [ARCHITECTURE.md](ARCHITECTURE.md), [docs/SHIMS.md](docs/SHIMS.md).

<details>
<summary><b>📁 What's in each crate</b></summary>

<br>

| Crate | What it does |
|---|---|
| `nvgsp-fw` | GSP firmware / VBIOS / FWSEC / WPR / package / GMC parsing (`no_std`) |
| `nvgsp-gsp` | GSP 615 control protocol: msgq v2 framing, control ABI codec, RPC builders |
| `nvgsp-native615` | Native runtime state: client slots, GR phase machine, fault attribution |
| `nvgsp-mem` | VRAM heap, diagnostic reservations, eviction policy, quotas |
| `nvgsp-va` | GPU VA page-table planner (2 MiB / 64 KiB), journaled remap |
| `nvgsp-fifo` | GPFIFO ring, fence waits, ordered stamps |
| `nvgsp-display` | EDID, DPCD/AUX, mode + timing math, gamma LUT, cursor |
| `nvgsp-video` | H.264/HEVC parsers, DPB, NVDEC/NVENC command builders |
| `nvgsp-reset` | Reset / FLR / S3 / FBSR ordering |
| `nvgsp-userclient` | User-client ABI: selector table, privilege + generation gates |
| `nvaccel` | Accelerator logic: launch gate, flip pacing, stamps, watchdog |
| `nvdisplay-native` | Display-pipe policy: mode table, hotplug, gamma readback |
| `nvmtl-core` | Metal driver logic: cache keys, dispatch limits, QMD, textures |
| `nvmtl-air` / `nvmtl-airir` | `.metallib` container + AIR IR / LLVM bitstream reader |
| `nvmtl-caps` | Metal family & feature advertisement policy |
| `nvvt` | VideoToolbox decoder session for H.264 + HEVC |
| `nvk-macos-glue` | macOS-specific NVK (Vulkan) glue and WSI |
| `nvprobe` | Read-only PCI / BAR / PROM survey |
| `nvhwd` | Hardware-only rendering gate (CPU fallback = failure) |
| `nv-ffi*` | C ABI static libraries consumed by the shims |
| `nv-fuzz-check` | Deterministic malformed-input harness |

</details>

## 🛠 Build

```sh
git clone https://github.com/bdwithganesh/macos-nvidia-metal4.git
cd macos-nvidia-metal4

cargo test --workspace          # 1,872 host tests, no GPU needed
cargo build --release -p nv-ffi # C ABI staticlib for the shims
cargo xtask coverage            # per-crate coverage report
```

Full CI gates (fmt, clippy ratchet, tests, `no_std` checks, panic audit):

```sh
bash scripts/ci.sh            # macOS / Linux
pwsh scripts/ci.ps1           # Windows
```

macOS shims: [`shims/kext`](shims/kext), [`shims/objc`](shims/objc) and the [`xcode`](xcode) project.

**Optional firmware tests:** point `NVGSP_BOOTER_UNLOAD` at your own `linux-firmware/nvidia/ad103/gsp/booter_unload-570.144.bin` to run the booter parser against the real image; without it those tests skip.

## ⚠️ Before you try it

- Written for **one** card: RTX 4080 (AD103). Other Ada cards may get somewhere; older ones won't.
- Loading custom kernel extensions requires turning off SIP. Use a **test machine** (or a VM with full GPU passthrough) and keep a way to boot back.
- A bad GPU state can need a cold reboot. Back up your data. **Use at your own risk.**
- Apple Silicon is not supported, by design: there is no path to an NVIDIA PCIe GPU there.

## 🗺 Roadmap

- [x] GSP-RM boot, display, Metal desktop at 4K60 (C stack)
- [x] Port of the full driver logic to Rust, 1,872 host tests
- [x] C ABI static libraries + header agreement tests
- [x] Linked and smoke-tested on macOS
- [ ] Rust core running on the GPU in place of the C logic
- [ ] FP32 through Metal back near the native ~47 TFLOPS
- [ ] Scan-out without the CPU copy, fast Metal blits
- [ ] Ray tracing, argument buffers tier 2
- [ ] More display modes, hardware cursor, sleep/wake
- [ ] VideoToolbox hardware decode end-to-end
- [ ] Long-session stability qualification
- [ ] PyTorch (MPS) and MLX on the RTX

## ☕ Support the project

Right now this is nights and weekends on one PC. To grow into something people can install and trust, it needs **time**, **more cards to test** (4070, 4090, 30-series) and **a spare machine** so one broken boot doesn't stop everything.

<div align="center">

<a href="https://www.buymeacoffee.com/bdwithganesh"><img src="https://img.buymeacoffee.com/button-api/?text=Buy%20me%20a%20coffee&emoji=☕&slug=bdwithganesh&button_colour=FFDD00&font_colour=000000&font_family=Cookie&outline_colour=000000&coffee_colour=ffffff" alt="Buy me a coffee" height="56"></a>

**[buymeacoffee.com/bdwithganesh](https://www.buymeacoffee.com/bdwithganesh)**

</div>

Backers get their name in this README. A ⭐ or a share helps too: it shows people want this.

## 🤝 Contributing

Issues and pull requests are welcome. Please run `cargo fmt --all` and `cargo test --workspace` before sending a PR, and never attach NVIDIA or Apple binaries, firmware or proprietary source.

## 🙏 Credits

**Built by [bdwithganesh](https://github.com/bdwithganesh).** A lot of the code was written with AI help; the idea, every design call, the hardware and every test on it were done by hand.

This stands on other people's shoulders:

| Project | Thanks for |
|---|---|
| **nouveau** | Years of public GPU documentation |
| **NVIDIA open-gpu-kernel-modules / open-gpu-doc** | Open GSP-RM interfaces |
| **Mesa (NVK, NAK)** | The Vulkan driver and shader compiler this builds on |
| **envytools** | Register documentation |
| **WebKit** | The BSD-licensed VideoToolbox SPI declarations |

Full list with licences: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## 📄 License & disclaimer

Dual-licensed under **[MIT](LICENSE-MIT)** or **[Apache-2.0](LICENSE-APACHE)**, at your option. Third-party files keep their own headers and licences.

This is an independent project. It is **not affiliated with, endorsed by, or sponsored by NVIDIA or Apple**. NVIDIA, GeForce and RTX are trademarks of NVIDIA Corporation; Apple, macOS and Metal are trademarks of Apple Inc. They are used here only to describe compatibility. No proprietary firmware, binaries or source code from either company are distributed in this repository.

<div align="center">
<br>
<sub>Made in India 🇮🇳, one reboot at a time.</sub>
</div>
