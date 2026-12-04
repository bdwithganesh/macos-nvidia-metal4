// Probe: does the same vtable initialiser produce the same ld "pointer not
// aligned" warnings when compiled as C++ (the shipping decoder's language)?
#include <VideoToolbox/VideoToolbox.h>
#include <CoreMedia/CoreMedia.h>

// Same two C-only typedefs the ObjC shell needs; harmless in C++.
typedef struct CMBaseProtocolVTable CMBaseProtocolVTable;
typedef struct CMBaseProtocolTable CMBaseProtocolTable;

#include "spi/VTVideoDecoderSPI.h"

static OSStatus inv(CMBaseObjectRef o) { (void)o; return 0; }
static void fin(CMBaseObjectRef o) { (void)o; }
static CFStringRef dbg(CMBaseObjectRef o) { (void)o; return CFSTR("x"); }
static OSStatus cp(CMBaseObjectRef o, CFStringRef k, CFAllocatorRef a, void *v) {
    (void)o; (void)k; (void)a; (void)v; return 0;
}
static OSStatus st(VTVideoDecoderRef d, VTVideoDecoderSession s, CMVideoFormatDescriptionRef f) {
    (void)d; (void)s; (void)f; return 0;
}
static OSStatus dec(VTVideoDecoderRef d, VTVideoDecoderFrame f, CMSampleBufferRef s,
                    VTDecodeFrameFlags fl, VTDecodeInfoFlags *i) {
    (void)d; (void)f; (void)s; (void)fl; (void)i; return 0;
}

static const CMBaseClass baseClass = {
    kCMBaseObject_ClassVersion_1, sizeof(void *), nullptr, inv, fin, dbg, cp,
    nullptr, nullptr, nullptr,
};
static const VTVideoDecoderClass decoderClass = {
    kVTVideoDecoder_ClassVersion_1, st, dec, nullptr, nullptr, nullptr,
    nullptr, nullptr, nullptr, nullptr, nullptr,
};
static const VTVideoDecoderVTable vtable = {{nullptr, &baseClass}, &decoderClass};

extern "C" const void *probe_table(void) { return &vtable; }
