# Objective-C plug-in shells (compile-only)

Status: **both bundles compile and link on the macOS guest; neither is signed,
installed or loaded, and neither implements a driver.** This document records
what is real, what is a stub, and what a real load would still need.

Lane: H3. Source lane: `shims/objc/README.md` (class shape) and
`docs/SHIMS.md` §3.9 / §3.7 (the Rust ABI). The C reference driver is
`C:\hw\src\drivers\nvidia-metal-drivers-macos` (not modified by this lane).

## 1. Files

| File | Role |
|---|---|
| `shims/objc/NVMTLDeviceShim.m` | `MTLIOAccelDevice` subclass with `initWithAcceleratorPort:`, `supportsFamily:`, `name`, `nvCapabilityRecord`, `nvAdvertisedFamilyMask` |
| `shims/objc/NVVTDecoderShim.m` | `CMBaseObject` / `VTVideoDecoderClass` vtable shell + `NVVT_H264_CreateInstance` factory; every codec callback is a stub |
| `shims/objc/build-macos.sh` | builds both `.bundle`s, lints the plists, prints `otool`/`nm` evidence |
| `shims/objc/NVMTLDriver-Info.plist` | Metal bundle plist (`NSPrincipalClass = NVMTLDevice`) |
| `shims/objc/NVVTDecoder-Info.plist` | VideoToolbox plist (`CMClassImplementations`, `CMFactoryFunction`) |
| `shims/objc/spi/CMBaseObjectSPI.h` | byte-identical copy of `NVVTDecoder/spi/CMBaseObjectSPI.h` |
| `shims/objc/spi/VTVideoDecoderSPI.h` | byte-identical copy of `NVVTDecoder/spi/VTVideoDecoderSPI.h` |
| `shims/objc/tests/pack4-probe.cpp` | evidence probe for the `ld` alignment warning (§6.2) |

SPI copy integrity (SHA-256, checked by `build-macos.sh` on every build):

```text
2e30b39dadff06145a1dfc29f735b9067eb99d08151a7fe8b9464803df784a62  spi/CMBaseObjectSPI.h
3d3f58450ba71ec689a50dfab37d3d84e3d7e686c20b01d5892300866030092f  spi/VTVideoDecoderSPI.h
```

No crate, header under `shims/include/`, `Cargo.toml` or `Cargo.lock` was
changed. `build-macos.sh` only calls `cargo build` and writes under `$OUT`.

## 2. ABI gate (both bundles)

Every capability answer is behind an ABI check, so a stale Rust staticlib can
never advertise a family or start a decoder:

* `nv_mtl_caps_abi_info()` must return `NV_OK`, `abi_version == 1`
  (`NV_ABI_VERSION` and `NV_MTL_CAPS_ABI_VERSION`), `crate_id == 9`
  (`NV_CRATE_MTL_CAPS`). On failure `supportsFamily:` returns `NO`,
  `nvAdvertisedFamilyMask` returns `0`, `nvCapabilityRecord` returns `nil`.
* `nv_gsp_video_abi_info()` must return `NV_OK`, `abi_version == 1`,
  `crate_id == 7` (`NV_CRATE_GSP_VIDEO`). On failure the factory returns
  `kVTPropertyNotSupportedErr` and creates no object.

Both entry points are additionally called as the `docs/SHIMS.md` §6 link smoke
test (`nv_mtl_caps_function_count`, `nv_gsp_video_function_count`), because a
staticlib archive member is only pulled in when something references it.

## 3. Real build result

Machine: macOS 26.7.3 (25G342), x86_64, Apple clang 21.0.0 (clang-2100.1.1.101),
rustc 1.100.0 (pinned by `rust-toolchain.toml`), Xcode at
`/Applications/Xcode.app`.

Tree: a tarball copy of this repository at
`~/objc-h3-src/macos-all-drivers-rust` (`target/` and `.cargo/`
excluded). The long-lived `~/macos-all-drivers-rust` copy on the guest is an
older snapshot that has no `crates/nv-ffi-media`, so the build must not use it.

Command:

```sh
cd ~/objc-h3-src/macos-all-drivers-rust
REPO=$PWD sh shims/objc/build-macos.sh
```

Exit status `0`. Full log: `/tmp/h3-build.log` on the guest. Load-bearing lines:

```text
    Finished `release` profile [optimized + debuginfo] target(s) in 3.46s   # first, uncached build
    Finished `release` profile [optimized + debuginfo] target(s) in 0.01s   # re-run in the same tree
-rw-r--r--  1 user  staff  20376880 .../target/release/libnv_ffi.a
-rw-r--r--  1 user  staff  20631432 .../target/release/libnv_ffi_media.a
.../build/objc-shims/NVMTLDriver.bundle/Contents/Info.plist: OK
ld: warning: pointer not aligned in '_nvvtBaseClass'+0x14 (.../NVVTDecoderShim-13a55d.o)
ld: warning: pointer not aligned in '_nvvtBaseClass'+0x1C (...)
ld: warning: pointer not aligned in '_nvvtBaseClass'+0x24 (...)
ld: warning: pointer not aligned in '_nvvtBaseClass'+0x2C (...)
.../build/objc-shims/NVVTDecoder.bundle/Contents/Info.plist: OK
-rwxr-xr-x  1 user  staff  1586304 .../NVMTLDriver.bundle/Contents/MacOS/NVMTLDriver
-rwxr-xr-x  1 user  staff  1642416 .../NVVTDecoder.bundle/Contents/MacOS/NVVTDecoder
```

The `ld` alignment warnings are Apple's `#pragma pack(4)` in
`CMBaseObjectSPI.h`, not a defect of this shell; §6.2 reproduces them with the
shipping decoder's language (C++).

### Mach-O headers

```text
      magic  cputype cpusubtype  caps    filetype ncmds sizeofcmds      flags
MH_MAGIC_64   X86_64        ALL  0x00      BUNDLE    18       3432   NOUNDEFS DYLDLINK TWOLEVEL WEAK_DEFINES BINDS_TO_WEAK MH_HAS_TLV_DESCRIPTORS
      magic  cputype cpusubtype  caps    filetype ncmds sizeofcmds      flags
MH_MAGIC_64   X86_64        ALL  0x00      BUNDLE    19       2752   NOUNDEFS DYLDLINK TWOLEVEL WEAK_DEFINES BINDS_TO_WEAK MH_HAS_TLV_DESCRIPTORS
```

`NOUNDEFS` here only means "no undefined symbols the static linker had to
resolve"; `-undefined dynamic_lookup` leaves the private/OS symbols to dyld.

### `otool -L`

```text
.../NVMTLDriver.bundle/Contents/MacOS/NVMTLDriver:
	/System/Library/Frameworks/Foundation.framework/Versions/C/Foundation (compatibility version 300.0.0, current version 5026.5.4)
	/System/Library/Frameworks/Metal.framework/Versions/A/Metal (compatibility version 1.0.0, current version 373.2.0)
	/System/Library/Frameworks/IOKit.framework/Versions/A/IOKit (compatibility version 1.0.0, current version 275.0.0)
	/usr/lib/libobjc.A.dylib (compatibility version 1.0.0, current version 228.0.0)
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1356.0.0)
	/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation (compatibility version 150.0.0, current version 5026.5.4)
.../NVVTDecoder.bundle/Contents/MacOS/NVVTDecoder:
	/System/Library/Frameworks/Foundation.framework/Versions/C/Foundation (compatibility version 300.0.0, current version 5026.5.4)
	/System/Library/Frameworks/VideoToolbox.framework/Versions/A/VideoToolbox (compatibility version 1.0.0, current version 3320.8.5)
	/System/Library/Frameworks/CoreMedia.framework/Versions/A/CoreMedia (compatibility version 1.0.0, current version 3320.8.5)
	/System/Library/Frameworks/CoreVideo.framework/Versions/A/CoreVideo (compatibility version 1.2.0, current version 734.4.0)
	/System/Library/Frameworks/CoreFoundation.framework/Versions/A/CoreFoundation (compatibility version 150.0.0, current version 5026.5.4)
	/usr/lib/libobjc.A.dylib (compatibility version 1.0.0, current version 228.0.0)
	/usr/lib/libSystem.B.dylib (compatibility version 1.0.0, current version 1356.0.0)
```

### What the linker left for dyld

```text
== ObjC class and factory exported by the bundles
00000000000ed750 S _OBJC_CLASS_$_NVMTLDevice
0000000000000b20 T _NVVT_H264_CreateInstance
== private classes/SPI that dyld must resolve at load
_OBJC_CLASS_$_MTLIOAccelDevice
_CMDerivedObjectCreate
_VTVideoDecoderGetClassID
== Rust entry points linked into the bundles
0000000000003fd0 T _nv_mtl_caps_abi_info
0000000000004010 T _nv_mtl_caps_decide
0000000000004460 T _nv_mtl_caps_function_count
00000000000046e0 T _nv_mtl_caps_supports_family
0000000000002cd0 T _nv_gsp_video_abi_info
00000000000036e0 T _nv_gsp_video_function_count
```

### The class really is an `MTLIOAccelDevice` subclass

`otool -oV` on the built binary:

```text
    superclass 0x0 _OBJC_CLASS_$_MTLIOAccelDevice
    ...
        instanceStart  8
        instanceSize   36
        name    0x36860 (0xed6f0) initWithAcceleratorPort:
        name    0x3688c (0xed728) nvAdvertisedFamilyMask
        name    0x36858 (0xed700) supportsFamily:
        name    0x3687c (0xed730) nvCapabilityRecord
        name    0x36878 (0xed738) name
```

Five instance methods, exactly the set implemented; the private base class and
the two ivars (`_rustReady`, `_families`) are what the 36-byte instance holds.

## 4. What is stubbed

### 4.1 `NVMTLDeviceShim.m`

| Selector | Behaviour | Rust call |
|---|---|---|
| `initWithAcceleratorPort:` | calls `[super initWithAcceleratorPort:]`, checks the ABI, fills `nv_mtl_caps_flags` from the environment, calls `nv_mtl_caps_decide` | **real** (`abi_info`, `function_count`, `decide`, `env_flag`, `feature_profile`) |
| `supportsFamily:` | decodes the cached `nv_mtl_caps_families` for the raw `MTLGPUFamily` value | **real** (`supports_family`) |
| `nvAdvertisedFamilyMask` | returns the mask from `decide`; `0` on ABI mismatch | real (`decide`, via init) |
| `nvCapabilityRecord` | dictionary `{shim, abi, mask, count, families}`; names come from `nv_mtl_caps_family_name` | **real** subset |
| `name` | `@"NVIDIA GPU (NVMTLDriver shim, name not wired)"` — deliberately not the shipping driver's `"NVIDIA GeForce RTX 4080"` (`NVMTLDevice.m:6567`), because no identity was queried | none |

Not implemented at all (and therefore **not** a usable Metal device): every
resource, queue, pipeline, library and encoder selector the shipping driver
implements (`newCommandQueue`, `newBufferWithLength:options:`,
`newTextureWithDescriptor:`, `newLibraryWithData:error:`, …). `MTLIOAccelDevice`
is a real private base class, so some of those may be answered by Metal itself
and some will raise `doesNotRecognizeSelector:`; which is which is **unverified
because nothing was loaded**. This shell only proves the entry point the task
asked for.

Env inputs used: `NVMTL_METAL3`, `NVMTL_METAL4`, `NVMTL_METAL4_FAMILY`
(parsed by `nv_mtl_caps_env_flag`), `NVMTL_FEATURE_PROFILE` (parsed by
`nv_mtl_caps_feature_profile`, default `0x2711`), `NVMTL_MESH` (`"0"` off, any
other value on, matching `NVMTLDevice.m:8289`), `NVMTL_UNIFIED` (presence,
matching `NVMTLDevice.m:8720`), `NVMTL_OPENGL` (only `"0"` is off, matching
`NVMTLDevice.m:6281-6283`). NVRAM receipts are passed as `ABSENT`: this shell
has no IORegistry receipt channel, and a receipt can only turn a family on, so
absent is the fail-closed direction.

### 4.2 `NVVTDecoderShim.m`

| Callback | Behaviour | Rust call |
|---|---|---|
| `NVVT_H264_CreateInstance` (plist `CMFactoryFunction`) | rejects a NULL out-param and any codec that is not `avc1`/`hvc1`; ABI gate; `CMDerivedObjectCreate` | `abi_info`, `function_count` only |
| `startSession` | **NOT WIRED** — logs, returns `kVTPropertyNotSupportedErr` | none |
| `decodeFrame` | **NOT WIRED** — logs, returns `kVTPropertyNotSupportedErr`; parses no NALs, sends no selector 45, emits no frame, never calls `nv_gsp_video_h264_push_frame` / `_hevc_push_frame` | none |
| `invalidate` | **NOT WIRED** — returns `kVTPropertyNotSupportedErr` | none |
| `finalize` | **NOT WIRED** — no-op (nothing was allocated) | none |
| `copyDebugDescription` | constant `CFSTR("NVVTDecoderShim (compile-only): decode NOT WIRED")` | none |
| `copyProperty` | `kVTPropertyNotSupportedErr` for **every** key. The shipping decoder answers `kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder = true`; claiming that here would be false | none |

`NVVTRegisterH264Decoder` / `NVVTRegisterHEVCDecoder` are intentionally **not
exported**: the shipping driver registers the decoders in-process with
`VTRegisterVideoDecoderWithInfo` (`NVMTLDevice.m:6131-6152`); exporting a
registration stub here would let a non-working decoder be registered.

`kVTPropertyNotSupportedErr` (`VTErrors.h`, `-12900`) is used as the single
"Rust side not wired" sentinel as this lane was specified. It is a public code,
but it is not the most precise one per callback; when the paths are wired, use
`kVTVideoDecoderNotAvailableNowErr` (`-12913`) for `startSession`,
`kVTVideoDecoderBadDataErr` / `kVTVideoDecoderUnsupportedDataFormatErr`
(`-12909` / `-12910`) for `decodeFrame` input, and
`kVTVideoDecoderMalfunctionErr` (`-12911`) for a broken session. All four exist
in the public `VTErrors.h` on this SDK.

## 5. What a real load would need

1. **Kernel identity first.** Metal only looks for the bundle when an
   `IOAccelerator` personality advertises it. Those keys are **not** in the
   bundle plist; the C build puts them in `NVAccelerator/Info.plist`:
   `MetalPluginName = NVMTLDriver`, `MetalPluginClassName = NVMTLDevice`,
   `MetalStatisticsName = NVMTLDriver`. A bundle-only test cannot work.
2. **Signing.** The C build ad-hoc signs (`codesign -s - --force`,
   `NVMTLDriver/build.sh:31-34`); this lane's output is unsigned on purpose.
   For VideoToolbox, `/Library/Video/Plug-Ins` bundles are loaded only when
   Apple signed them (`NVVTDecoder.cpp:476`, `NVMTLDevice.m:6131-6135`), which is
   why the shipping driver registers in-process instead; a locally signed VT
   bundle alone is not a supported load path.
3. **Private symbols at load.** `_OBJC_CLASS_$_MTLIOAccelDevice` and
   `-initWithAcceleratorPort:` are private. §6.3 shows the class symbol is in
   this SDK's `Metal.tbd`, but the method is only discoverable at runtime; the
   shell would crash in `+initialize`/`init` if the selector were gone.
4. **VideoToolbox SPI at load.** `_CMDerivedObjectCreate` and
   `_VTVideoDecoderGetClassID` are undefined in the VT bundle and must exist in
   CoreMedia/VideoToolbox. A wired decoder also needs
   `VTDecoderSessionSetPixelBufferAttributes`,
   `VTDecoderSessionGetPixelBufferPool` and `VTDecoderSessionEmitDecodedFrame`,
   none of which this shell calls.
5. **The engine.** Selector 45/47 user clients on `NVGspControl` (or the
   `NVAccelerator` `'NVGP'` client), buffer maps, fences and the CE detile are
   all absent by design. No part of this lane touches IOKit beyond linking it.
6. **The rest of the Metal device.** Queues, buffers, textures, libraries,
   encoders and the in-process compiler (`libnakc.dylib`, which the C build
   copies into `Contents/Resources`) are not part of these shells.

## 6. Findings

### 6.1 The in-tree SPI pair is C++-only

`NVVTDecoder.cpp` is compiled with `c++ -std=c++17`, where a struct tag is a
type name. In C/Objective-C it is not, so the copied headers fail with:

```text
shims/objc/spi/CMBaseObjectSPI.h:75:5: error: must use 'struct' tag to refer to type 'CMBaseProtocolVTable'
shims/objc/spi/CMBaseObjectSPI.h:97:10: error: must use 'struct' tag to refer to type 'CMBaseProtocolTable'
```

`NVVTDecoderShim.m` therefore forward-declares those two tags before the
include (`typedef struct CMBaseProtocolVTable CMBaseProtocolVTable;` …). No
layout, constant or symbol changes; the header copies stay byte-identical and
the build script still checks their SHA-256. This is required for any future
`.m` (as opposed to `.cpp`/`.mm`) consumer of these headers.

### 6.2 The `ld` alignment warnings come from Apple's `#pragma pack(4)`

`shims/objc/tests/pack4-probe.cpp` instantiates the same vtable as C++ (the
shipping language) and produces the same warnings, plus one more:

```text
ld: warning: disabling chained fixups because of unaligned pointers
ld: warning: pointer not aligned in '__ZL9baseClass'+0x14
ld: warning: pointer not aligned in '__ZL9baseClass'+0x1C
ld: warning: pointer not aligned in '__ZL9baseClass'+0x24
ld: warning: pointer not aligned in '__ZL9baseClass'+0x2C
```

So the shipping decoder's bundle has the same property; the shell did not
introduce it. `CMBaseClass` is declared under `#pragma pack(push, 4)` in
Apple's header, which puts function pointers at 4-byte-aligned offsets. x86_64
tolerates the unaligned stores; the cost is that chained fixups are disabled.

### 6.3 `MTLIOAccelDevice` **is** in this SDK's `Metal.tbd`

`docs/SHIMS.md` Q5 and `NVMTLDriver/build.sh:21` assume the class is missing
from the tbd. On the macOS 26.7.3 SDK it is listed:

```text
$ grep -n MTLIOAccelDevice $SDK/System/Library/Frameworks/Metal.framework/Metal.tbd
248:                       MTLIOAccelDevice, MTLIOAccelDeviceShmem,
332:                       MTLIOAccelDevice._accelID, MTLIOAccelDevice._acceleratorPort, ...
```

and a test link of the shell **without** `-undefined dynamic_lookup` also
succeeds (`/tmp/nvmtl_nolookup`, 1,581,032 bytes). The build script keeps
`-undefined dynamic_lookup` for parity with the C build and for older SDKs.
What this does **not** prove: that `-initWithAcceleratorPort:` still exists and
is called — that is a runtime fact and nothing was loaded.

### 6.4 `MetalPluginName` is not a bundle key

The Metal bundle plist has only `NSPrincipalClass` (same shape as
`NVMTLDriver/Info.plist`). `MetalPluginName` / `MetalPluginClassName` /
`MetalStatisticsName` belong to the `NVAccelerator` IOKit personality (§5.1).
Adding them to the bundle plist would not change what Metal does.

### 6.5 `-undefined dynamic_lookup` defers the whole libSystem surface

Because of the flag the Rust `std` staticlib's libc references stay undefined
and are resolved by dyld at load (411 undefined symbols across the two
bundles). The C build uses the same flag and has the same shape. Consequence: a
consumer must not statically inspect these bundles for "all symbols resolved";
`otool -L` + the dyld lookup is the contract.

### 6.6 Apple `nm` cannot read the Rust archive on this Xcode

`nm -gU target/release/libnv_ffi.a` fails with `Not an int attribute` /
`Unknown attribute kind (105)` (the objects carry LLVM 23 bitcode from rustc
1.100.0; Xcode 21's `nm` reads Apple LLVM 21). **This does not affect linking**;
`nm` on the linked bundles works and is what §3 quotes. Do not use `nm` on the
`.a` as a symbol-existence check on this toolchain.

## 7. What is *not* proven

* No kext was built, signed, installed or loaded; no bundle was signed,
  installed, `dlopen`ed or handed to Metal/VideoToolbox.
* No `supportsFamily:` answer was observed at runtime; the mask is whatever
  `nv_mtl_caps_decide` returns for the flags as read from the environment.
* No decode, no NVDEC submit, no frame, no fence.
* No claim about ordinary Metal readiness, WindowServer or app compatibility:
  this lane adds a compile/link boundary only.

## 8. Reproduce

On the guest, with the tree at `$REPO`:

```sh
cd "$REPO"
REPO=$PWD sh shims/objc/build-macos.sh          # writes build/objc-shims/
```

The script exits non-zero on: a changed SPI copy, a missing staticlib, a
compile/link failure, or a plist that `plutil -lint` rejects. To build a fresh
copy of the tree on the guest (what this lane did, because
`~/macos-all-drivers-rust` is an older snapshot without `crates/nv-ffi-media`):

```sh
# from the Windows host
tar -C D:\ -cf %TEMP%\h3-src.tar --exclude macos-all-drivers-rust/target \
    --exclude macos-all-drivers-rust/.cargo macos-all-drivers-rust
scp -i %USERPROFILE%\.ssh\macos_qemu_ed25519 -o UserKnownHostsFile=C:/hw/fresh-install/user_known_hosts \
    %TEMP%\h3-src.tar user@mac-host:/tmp/h3-src.tar

# on the guest
rm -rf ~/objc-h3-src && mkdir -p ~/objc-h3-src
tar -xf /tmp/h3-src.tar -C ~/objc-h3-src
cd ~/objc-h3-src/macos-all-drivers-rust
REPO=$PWD sh shims/objc/build-macos.sh
```
