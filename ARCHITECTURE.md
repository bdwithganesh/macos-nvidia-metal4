# Architecture

## Why shims exist

| Layer | Apple contract | Rust role |
|---|---|---|
| Kernel extension | `OSObject`/`IOService` C++ classes, `libkmod.a`, MBE/kext signing | Rust `staticlib` (`no_std` + `alloc`) linked into a minimal C++ kext |
| Metal plug-in | `NSPrincipalClass` ObjC object implementing `MTLDevice` | Rust logic behind a C ABI; ObjC shell forwards protocol calls |
| VideoToolbox plug-in | `VTVideoDecoderSPI` ObjC/C++ | same model |
| Vulkan (NVK) | C ABI (`vk_icd`) | Rust logic behind a C ABI, C ICD entry points |

This split is a hard platform limit, not a shortcut. The shim layer is kept to
entry points, object lifetime and calls into the Rust core.

## Crate map (priority order)

| Crate | Source of truth in `C:\hw\src` | Notes |
|---|---|---|
| `nvgsp-fw` | `NVGspCore/NVGspBooterUnloadBlob.hpp`, `NVGspPackage.hpp`, `NVGspVbios.hpp`, `NVGspFwsec*` | pure parsing, fully host-testable |
| `nvgsp-gsp` | `NVGspCore/NVGspControlAbi615.hpp`, `NVGspInit*`, `NVGsp*Queue*` | msgq v2 framing, RPC/control codec |
| `nvgsp-mem` | `NVGspCore/NVGspVramHeap.hpp`, `NVGspEvict.hpp`, `NVGspDiagnosticVram615.hpp` | allocator + eviction policy |
| `nvgsp-va` | `NVGspCore/NVGspArenaMap.hpp` | page-table planning, journaled remap |
| `nvgsp-fifo` | `NVGspCore/NVGspChannel.hpp`, `NVGspChainWait.hpp` | GPFIFO, fences, stamps |
| `nvgsp-display` | `NVGspCore/NVGspWindowSurface.hpp`, `NVGspControl/NVGspControl.cpp` display sections, `NVDisplay/` | EDID/DPCD/AUX, mode math, gamma |
| `nvgsp-video` | `nvdec/`, `nvenc/`, `NVGspCore/NVGspVideo.hpp` | bitstream parsers, command builders |
| `nvmtl-air` | `NVMTLDriver/air/`, `NVMTLCompiler.m` | AIR/metallib parser |
| `nvmtl-caps` | `NVMTLDriver/NVMTLFamilyGate.h` | capability/family policy |
| `nvvt` | `NVVTDecoder/` + `nvdec/` | H.264 decode logic |

## Testing model

- Parsers: fixtures taken from the real C sources (headers, constants) and from
  captures in `C:\hw\work` where licensing allows.
- Allocators/schedulers: property tests plus replay of recorded event sequences.
- Register codecs: round-trip plus golden vectors copied from the C implementation.
- Hardware boundaries: traits (`Mmio`, `DmaAlloc`, `TimeSource`) with a mock backend.
