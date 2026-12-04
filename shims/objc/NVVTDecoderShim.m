// NVVTDecoderShim.m - compile-only shell for NVVTDecoder.bundle.
//
// SCOPE: this file is a *shape* shim, not a decoder. It builds the same
// CMBaseObject/VTVideoDecoderClass vtable the shipping C++ decoder builds
// (NVVTDecoder.cpp:460-474) with every callback that would touch the Rust side
// left as a NOT WIRED stub. VideoToolbox can create an instance and will get an
// error from startSession, so a half-wired decoder can never emit a frame.
//
// The SPI header pair under shims/objc/spi/ is a byte-identical copy of
// NVVTDecoder/spi/{CMBaseObjectSPI.h,VTVideoDecoderSPI.h} in the C driver tree.
// Both are Apple's BSD-licensed headers; the build script checks their SHA-256
// so a local edit cannot silently change the vtable layout.
//
// FAIL-CLOSED CONTRACT: the factory returns kVTPropertyNotSupportedErr unless
// the linked nvgsp-video crate reports ABI version 1. Every capability question
// and the decode entry point return kVTPropertyNotSupportedErr: the Rust decode
// path is not called from this file at all.

#include <VideoToolbox/VideoToolbox.h>
#include <CoreMedia/CoreMedia.h>
#include <os/log.h>

#include <string.h>

#include "nv_common.h"
#include "nv_gsp_video.h"

// The in-tree SPI pair is compiled as C++ in the shipping decoder
// (NVVTDecoder.cpp, `c++ -std=c++17`), where a struct tag is also a type name.
// C and Objective-C do not allow that, so the two tags CMBaseObjectSPI.h uses
// without `struct` are forward-declared here. This changes no layout and no
// symbol; the header copies themselves stay byte-identical (build-macos.sh
// checks their SHA-256). Without these two lines the compile fails with
//   CMBaseObjectSPI.h:75:5: error: must use 'struct' tag to refer to type
//   'CMBaseProtocolVTable'
//   CMBaseObjectSPI.h:97:10: error: must use 'struct' tag to refer to type
//   'CMBaseProtocolTable'
typedef struct CMBaseProtocolVTable CMBaseProtocolVTable;
typedef struct CMBaseProtocolTable CMBaseProtocolTable;

#include "spi/VTVideoDecoderSPI.h"

// Required by Info.plist CMFactoryFunction (NVVTDecoder/Info.plist:37). One
// factory serves both codecs, exactly like the shipping decoder
// (NVVTDecoder.cpp:479-483).
OSStatus NVVT_H264_CreateInstance(FourCharCode codec, CFAllocatorRef allocator,
                                  VTVideoDecoderRef *out);

// ---------------------------------------------------------------------------
// Rust ABI gate
// ---------------------------------------------------------------------------

static BOOL nvvtRustABIReady(void) {
    nv_abi abi;
    memset(&abi, 0, sizeof abi);
    abi.size = (uint32_t)sizeof abi;

    const int32_t status = nv_gsp_video_abi_info(&abi);
    if (status != NV_OK) {
        os_log_error(OS_LOG_DEFAULT, "NVVTDecoderShim: abi_info -> %{public}d (fail closed)",
                     (int)status);
        return NO;
    }
    if (abi.abi_version != NV_ABI_VERSION) {
        os_log_error(OS_LOG_DEFAULT,
                     "NVVTDecoderShim: Rust ABI %{public}u, expected %{public}u (fail closed)",
                     (unsigned)abi.abi_version, (unsigned)NV_ABI_VERSION);
        return NO;
    }
    if (abi.crate_id != NV_CRATE_GSP_VIDEO) {
        os_log_error(OS_LOG_DEFAULT,
                     "NVVTDecoderShim: crate id %{public}u, expected %{public}u (fail closed)",
                     (unsigned)abi.crate_id, (unsigned)NV_CRATE_GSP_VIDEO);
        return NO;
    }
    return YES;
}

// ---------------------------------------------------------------------------
// CMBaseObject storage / callbacks
//
// the shipping decoder keeps a whole engine here; the shell keeps one marker so
// derivedStorageSize is non-zero without pretending to own state.
// ---------------------------------------------------------------------------

typedef struct {
    uint32_t notWired;
} NVVTShimStorage;

static OSStatus nvvtInvalidate(CMBaseObjectRef object) {
    (void)object;
    os_log_error(OS_LOG_DEFAULT, "NVVTDecoderShim: invalidate NOT WIRED");
    return kVTPropertyNotSupportedErr;
}

static void nvvtFinalize(CMBaseObjectRef object) {
    (void)object;   // NOT WIRED: no engine, no session, no buffers to release.
}

static CFStringRef nvvtCopyDebugDescription(CMBaseObjectRef object) {
    (void)object;
    return CFSTR("NVVTDecoderShim (compile-only): decode NOT WIRED");
}

static OSStatus nvvtCopyProperty(CMBaseObjectRef object, CFStringRef propertyKey,
                                CFAllocatorRef allocator, void *valueOut) {
    (void)object;
    (void)propertyKey;
    (void)allocator;
    (void)valueOut;
    // The shipping decoder answers
    // kVTDecompressionPropertyKey_UsingHardwareAcceleratedVideoDecoder = true
    // (NVVTDecoder.cpp copyProperty). Claiming that here would be false: this
    // shell has no NVDEC path, so every property is refused.
    return kVTPropertyNotSupportedErr;
}

static OSStatus nvvtStartSession(VTVideoDecoderRef decoder, VTVideoDecoderSession session,
                                 CMVideoFormatDescriptionRef format) {
    (void)decoder;
    (void)session;
    (void)format;
    os_log_error(OS_LOG_DEFAULT, "NVVTDecoderShim: startSession NOT WIRED");
    return kVTPropertyNotSupportedErr;
}

static OSStatus nvvtDecodeFrame(VTVideoDecoderRef decoder, VTVideoDecoderFrame frame,
                                CMSampleBufferRef sample, VTDecodeFrameFlags flags,
                                VTDecodeInfoFlags *infoFlags) {
    (void)decoder;
    (void)frame;
    (void)sample;
    (void)flags;
    if (infoFlags) *infoFlags = 0;
    // NOT WIRED: nothing is parsed, no IOConnectCall* is made, the Rust codec
    // entry points (nv_gsp_video_h264_push_frame / _hevc_push_frame) are not
    // called, and no frame is emitted through VTDecoderSessionEmitDecodedFrame.
    os_log_error(OS_LOG_DEFAULT, "NVVTDecoderShim: decodeFrame NOT WIRED");
    return kVTPropertyNotSupportedErr;
}

static const CMBaseClass nvvtBaseClass = {
    kCMBaseObject_ClassVersion_1,
    sizeof(NVVTShimStorage),
    NULL,               // equal
    nvvtInvalidate,
    nvvtFinalize,
    nvvtCopyDebugDescription,
    nvvtCopyProperty,
    NULL,               // setProperty
    NULL,               // notificationBarrier
    NULL,               // protocolTable
};

static const VTVideoDecoderClass nvvtDecoderClass = {
    kVTVideoDecoder_ClassVersion_1,
    nvvtStartSession,
    nvvtDecodeFrame,
    NULL,               // copySupportedPropertyDictionary
    NULL,               // setProperties
    NULL,               // copySerializableProperties
    NULL,               // canAcceptFormatDescription
    NULL,               // finishDelayedFrames
    NULL,               // reserved7
    NULL,               // reserved8
    NULL,               // reserved9
};

static const VTVideoDecoderVTable nvvtVtable = {
    { NULL, &nvvtBaseClass },
    &nvvtDecoderClass,
};

// ---------------------------------------------------------------------------
// Factory
// ---------------------------------------------------------------------------

OSStatus NVVT_H264_CreateInstance(FourCharCode codec, CFAllocatorRef allocator,
                                  VTVideoDecoderRef *out) {
    if (!out) return kVTParameterErr;
    *out = NULL;
    if (codec != kCMVideoCodecType_H264 && codec != kCMVideoCodecType_HEVC)
        return kVTParameterErr;

    if (!nvvtRustABIReady()) {
        // Link smoke test is not even run on an ABI mismatch: the object is
        // refused before a decoder can exist.
        return kVTPropertyNotSupportedErr;
    }
    // docs/SHIMS.md section 6: name a Rust entry point so the staticlib member
    // is actually pulled into the bundle. No codec state is created.
    static int once;
    if (!once) {
        once = 1;
        os_log(OS_LOG_DEFAULT,
               "NVVTDecoderShim: nvgsp-video functions %{public}d, decode NOT WIRED",
               (int)nv_gsp_video_function_count());
    }

    return CMDerivedObjectCreate(allocator, &nvvtVtable.base, VTVideoDecoderGetClassID(),
                                 (CMBaseObjectRef *)out);
}
