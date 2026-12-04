# Objective-C plug-in shells

Two Apple plug-in surfaces load this driver's user-space code. Neither shell is
written today; this file fixes class names, required overrides and the points
where the Rust C ABI is called. All names below are copied from the source in
`C:\hw\src\drivers\nvidia-metal-drivers-macos`, not invented.

## 1. Metal plug-in: `NVMTLDriver.bundle`

| Fact | Value | Source |
|---|---|---|
| Bundle id | `org.local.macosdevicelab.NVMTLDriver` | `NVMTLDriver/Info.plist` |
| Package type | `BNDL` | same |
| `NSPrincipalClass` | `NVMTLDevice` | same |
| Loaded for | every `IOAccelerator` whose `MetalPluginName` names this bundle | `NVMTLDevice.m:1-5` |
| Matching keys | `MetalPluginName = NVMTLDriver`, `MetalPluginClassName = NVMTLDevice`, `MetalStatisticsName = NVMTLDriver` | `NVAccelerator/Info.plist` |
| Private base | `MTLIOAccelDevice` (resolved at load time with `-undefined dynamic_lookup`) | `NVMTLDriver/build.sh` |

### Class shape

```objc
@interface NVMTLDevice : MTLIOAccelDevice
- (instancetype)initWithAcceleratorPort:(io_service_t)port;   // required entry
- (NSString *)name;
- (BOOL)supportsFamily:(MTLGPUFamily)family;
- (BOOL)supportsMeshShaders;
- (MTLSize)maxThreadsPerThreadgroup;
- (NSUInteger)featureProfile;
- (NSUInteger)maxThreadgroupMemoryLength;
- (BOOL)supportsArgumentBuffers;
- (BOOL)supportsFunctionPointers;
- (BOOL)supportsRaytracing;
- (BOOL)supportsOpenGL;
- (NSDictionary *)nvCapabilityRecord;
@end
```

`NVMTLDevice.m:256-270` declares exactly this set; the coverage category
(`NVMTLCoverageDecl`, `:276-281`) adds `readWriteTextureSupport`,
`maxBufferLength`, `recommendedMaxWorkingSetSize`, `hasUnifiedMemory`.

Protocol conformance is added at runtime, not in the `@interface`:
`class_addProtocol(self, spi ? spi : @protocol(MTLDevice))` (`:6025`), plus one
`class_addProtocol` per resource class (`MTLTexture`, `MTLBuffer`,
`MTLFence`, `MTLHeap`, `MTLCommandQueue`, …). The base
`NVMTLObject` installs `forwardInvocation:`/`methodSignatureForSelector:`
fallbacks (`:139-142`) so an unimplemented protocol method logs once and returns
zero/nil instead of throwing.

Required `@implementation` overrides today (`NVMTLDriver` 0.9.95):
`initWithAcceleratorPort:`, `name`, `supportsFamily:`, `nvCapabilityRecord`,
`newCommandQueue`, `newBufferWithLength:options:`, `newBufferWithBytes:length:options:`,
`newTextureWithDescriptor:`, `newLibraryWithData:error:`,
`newLibraryWithFile:error:`, `newComputePipelineState*`, `newRenderPipelineState*`,
`newDepthStencilStateWithDescriptor:`, `newSamplerStateWithDescriptor:`,
`newFence`, `newSharedEvent`, `newHeapWithDescriptor:`, `newBinaryArchive*`.
Command encoders and command buffers are separate classes
(`NVMTLCommandQueue`, `NVMTLCommandBuffer`, `NVMTLBlitEncoder`,
`NVMTLComputeCommandEncoder`, `NVMTLRenderCommandEncoder`, …), each adopting its
`MTL*` protocol with `class_addProtocol` in `+load`.

### Where the Rust ABI is called

| ObjC method | Rust call | Header |
|---|---|---|
| `initWithAcceleratorPort:` | `nv_mtl_caps_decide` + `nv_mtl_caps_resolve` (family flags, capability record) | `nv_mtl_caps.h` |
| `supportsFamily:` | `nv_mtl_caps_supports_family` | `nv_mtl_caps.h` |
| `nvCapabilityRecord` | `nv_mtl_caps_resolve` (the whole record) | `nv_mtl_caps.h` |
| `maxBufferLength` / `recommendedMaxWorkingSetSize` / `hasUnifiedMemory` | `nv_mtl_caps_resolve`, `nv_mtl_caps_working_set` | `nv_mtl_caps.h` |
| `newLibraryWithData:` / `newLibraryWithFile:` / `nvNoteMetallib` / `nvAirFor:` | `nv_mtl_air_metallib_create` / `_function` / `_find_linked` | `nv_mtl_air.h` |
| decode path (`nvVideoRegister`, in-process VT registration) | `nv_gsp_video_*` via `NVVTDecoder` | `nv_gsp_video.h` |

Not called from Rust: `MTLIOAccelDevice`'s IOAccelerator connection, the
`IOConnectCall*` selectors to `NVGspControl` (`NVMTLGsp.m`), IOSurface mapping,
the in-process `libnakc.dylib` compiler (`-framework Metal` + `dlopen`).

## 2. VideoToolbox plug-in: `NVVTDecoder.bundle`

| Fact | Value | Source |
|---|---|---|
| Bundle id | `org.local.macosdevicelab.NVVTDecoder` | `NVVTDecoder/Info.plist` |
| Package type | `BNDL`, installed in `/Library/Video/Plug-Ins` | same + `NVVTDecoder.cpp:476-478` |
| `CMClassID` | `com.apple.videotoolbox.videodecoder` | Info.plist |
| Implementation ids | `…videodecoder.h264.nvdec`, `…videodecoder.hevc.nvdec` | Info.plist |
| Factory | `NVVT_H264_CreateInstance` (both codecs) | Info.plist, `.cpp:479` |
| Codec types | `avc1`, `hvc1`; `VTIsHardwareAccelerated = true`, `VTRating = 400` | Info.plist |

### Object shape

`NVVTDecoder.cpp` builds a `CMDerivedObject` with a vtable:

```c
static const CMBaseClass baseClass = {
    kCMBaseObject_ClassVersion_1, sizeof(Storage), NULL,
    invalidate, finalize, describe, copyProperty, NULL, NULL, NULL
};
static const VTVideoDecoderClass decoderClass = {
    kVTVideoDecoder_ClassVersion_1, start, decode, NULL, NULL, NULL,
    NULL, NULL, NULL, NULL, NULL
};
static const VTVideoDecoderVTable vtable = {{NULL, &baseClass}, &decoderClass};
```

Both structs come from the in-tree copies of Apple's SPI headers
`NVVTDecoder/spi/CMBaseObjectSPI.h` and `NVVTDecoder/spi/VTVideoDecoderSPI.h`
(class version 1, `startSession` and `decodeFrame` are the only non-NULL slots).
Creation goes through `CMDerivedObjectCreate(allocator, &vtable.base,
VTVideoDecoderGetClassID(), &out)`.

Required callbacks: `invalidate`, `finalize`, `copyDebugDescription`,
`copyProperty` (only `kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder`),
`startSession`, `decodeFrame`. `VTDecoderSessionSetPixelBufferAttributes` and
`VTDecoderSessionEmitDecodedFrame` are the session-side SPI calls; the pixel
buffer pool comes from `VTDecoderSessionGetPixelBufferPool`.

### Where the Rust ABI is called

| C callback | Rust call | Header |
|---|---|---|
| `start` / `decodeFrame` / `invalidate` | `nvvt` owns the CM object state machine (`session::Object`, `Session`); it calls `nvgsp-video` for the codec (`nv_gsp_video_h264_*` / `_hevc_*`) and the shim's `handoff::Engine` for selector 45. No C header for `nvvt` yet (`docs/SHIMS.md` Q13). | `nv_gsp_video.h` |

The kernel job submission stays in the shell: `IOConnectCallScalarMethod(conn,
45, …)` on `NVGspControl` and the `NVDEC_IN_SEM` fence poll
(`NVVTDecoder.cpp:150-164`). Rust produces the method words; the shell sends
them.

### Signing constraint (must be preserved)

`NVVTDecoder.cpp:476` and `NVMTLDevice.m:6131-6135` record that CoreMedia loads
a `/Library/Video/Plug-Ins` bundle only if Apple signed it. The working path is
in-process registration from every Metal process
(`VTRegisterVideoDecoderWithInfo`, weak-imported; fallback
`VTRegisterVideoDecoder`) with the same `CMClassImplementationID` and rating.
A Rust-backed bundle keeps both paths; do not remove the in-process one.

## What is not in scope here

* The compile-only shells are `NVMTLDeviceShim.m` and `NVVTDecoderShim.m`,
  built by `build-macos.sh`; what compiles, what is stubbed and what a real
  load would need is in `docs/objc-shims.md`. They implement the shape above
  and **no** driver behaviour: the decode entry point and every capability that
  needs an engine are stubs, and neither bundle is signed, installed or loaded.
* The kext side (`NVAccelerator`, `NVGspControl`) is covered in
  `shims/kext/README.md`.
* `nvk-macos` (Vulkan ICD) would use the same C ABI but has no header yet: it is
  not in the crate list this lane was given (see `docs/SHIMS.md` Q10).
