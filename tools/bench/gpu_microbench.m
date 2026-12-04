// gpu_microbench.m - GOAL section 4 GPU measurement harness.
//
// Measures, with public Metal API only:
//   * buffer fill bandwidth (blit fill)
//   * device-to-device buffer copy bandwidth (blit copy)
//   * FP32 and FP16 GEMM (MSL tiled kernel, results verified on the CPU)
//   * offscreen draw loop, plain (commit+wait per command buffer)
//   * offscreen draw loop, pipelined (3 command buffers in flight)
//   * CAMetalLayer swapchain present loop (presentedTime pacing proxy)
//
// Prints exactly one JSON object on stdout.  Diagnostics go to stderr.  Any
// allocation, shader, command-buffer or verification failure produces a
// non-zero exit and an error object; it never substitutes a fake number.
//
// Build (macOS 12+, Xcode command line tools):
//   xcrun --sdk macosx clang -fobjc-arc -O2 -Wall -Wextra \
//     -Wno-deprecated-declarations -mmacosx-version-min=12.0 \
//     -o build/gpu_microbench gpu_microbench.m \
//     -framework Foundation -framework AppKit -framework Metal -framework QuartzCore
//
// Exit codes: 0 ok, 1 measurement/test failure, 2 setup/environment/usage
// failure.  A GUI login session is required for the present loop; use
// --skip-present only when presentation evidence is not part of the run.

#if !__has_feature(objc_arc)
#error "gpu_microbench.m must be compiled with -fobjc-arc"
#endif

#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>

#include <errno.h>
#include <math.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/sysctl.h>
#include <sys/types.h>
#include <sys/utsname.h>
#include <time.h>
#include <unistd.h>

static const char *kSchema = "nvbench.microbench.v1";
static NSString *const kToolName = @"gpu_microbench";
static NSString *const kToolVersion = @"1.0.0";
static const size_t kDefaultSampleCap = 20000;
static NSString *gJSONPath = nil;

// ---------------------------------------------------------------------------
// small utilities
// ---------------------------------------------------------------------------

static NSString *schema_string(void) {
    return [NSString stringWithUTF8String:kSchema];
}

static double now_ms(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC_RAW, &ts) != 0) {
        if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
            return (double)time(NULL) * 1000.0;
        }
    }
    return (double)ts.tv_sec * 1000.0 + (double)ts.tv_nsec / 1.0e6;
}

static NSString *utc_now(void) {
    time_t t = time(NULL);
    struct tm tm_value;
    char buffer[32];
    if (gmtime_r(&t, &tm_value) == NULL) {
        return @"1970-01-01T00:00:00Z";
    }
    strftime(buffer, sizeof(buffer), "%Y-%m-%dT%H:%M:%SZ", &tm_value);
    return [NSString stringWithUTF8String:buffer];
}

static NSString *sysctl_string(const char *name) {
    size_t length = 0;
    if (sysctlbyname(name, NULL, &length, NULL, 0) != 0 || length == 0) {
        return nil;
    }
    char *buffer = malloc(length + 1);
    if (buffer == NULL) {
        return nil;
    }
    if (sysctlbyname(name, buffer, &length, NULL, 0) != 0) {
        free(buffer);
        return nil;
    }
    buffer[length] = '\0';
    NSString *value = [NSString stringWithUTF8String:buffer];
    free(buffer);
    return value;
}

static void add_error(NSMutableArray *errors,
                      NSString *test,
                      NSString *code,
                      NSString *message) {
    [errors addObject:@{
        @"test": test ?: @"harness",
        @"code": code ?: @"error",
        @"message": message ?: @""
    }];
}

static NSMutableDictionary *error_test(NSString *code, NSString *message) {
    return [@{
        @"status": @"error",
        @"error_code": code ?: @"error",
        @"message": message ?: @""
    } mutableCopy];
}

static NSString *command_buffer_error(id<MTLCommandBuffer> cb) {
    if (cb == nil) {
        return @"command buffer is nil";
    }
    if (cb.status == MTLCommandBufferStatusError) {
        NSError *error = cb.error;
        return [NSString stringWithFormat:
                @"command buffer '%@' failed: %@ (code %ld, domain %@)",
                cb.label ?: @"unlabeled",
                error.localizedDescription ?: @"no NSError attached",
                (long)error.code,
                error.domain ?: @"?"];
    }
    if (cb.error != nil) {
        NSError *error = cb.error;
        return [NSString stringWithFormat:
                @"command buffer '%@' has an error but status %lu: %@ (code %ld)",
                cb.label ?: @"unlabeled",
                (unsigned long)cb.status,
                error.localizedDescription ?: @"no NSError attached",
                (long)error.code];
    }
    if (cb.status != MTLCommandBufferStatusCompleted) {
        return [NSString stringWithFormat:
                @"command buffer '%@' ended in status %lu (not Completed)",
                cb.label ?: @"unlabeled",
                (unsigned long)cb.status];
    }
    return nil;
}

// IEEE-754 binary16 -> float.  Inputs are generated as exact half values, but
// the GEMM output can contain any half pattern, so this handles subnormals,
// infinities and NaNs.
static float half_to_float(uint16_t h) {
    const int sign = (h & 0x8000u) ? -1 : 1;
    const int exponent = (int)((h >> 10) & 0x1Fu);
    const int mantissa = (int)(h & 0x3FFu);
    if (exponent == 0) {
        return (float)sign * ldexpf((float)mantissa, -24);
    }
    if (exponent == 31) {
        return mantissa ? NAN : ((float)sign * INFINITY);
    }
    return (float)sign * ldexpf((float)(1024 + mantissa), exponent - 25);
}

// Exact binary16 encoding for q / 16384 with |q| <= 1024.  The smallest
// magnitude (q=1) is 2^-14, the smallest normal half, so no subnormals occur.
static uint16_t half_from_q(int q) {
    if (q == 0) {
        return 0;
    }
    uint16_t sign = (q < 0) ? 0x8000u : 0u;
    unsigned int a = (unsigned int)(q < 0 ? -q : q);
    int p = 31 - __builtin_clz(a);
    unsigned int exponent = (unsigned int)(p + 1);
    unsigned int mantissa = (a - (1u << p)) << (10 - p);
    return (uint16_t)(sign | (exponent << 10) | mantissa);
}

// ---------------------------------------------------------------------------
// streaming statistics
// ---------------------------------------------------------------------------

typedef struct {
    double *values;
    size_t cap;
    uint64_t seen;
    double min_value;
    double max_value;
    double sum;
    uint32_t rng;
} Stat;

typedef struct {
    double median_ms;
    double p99_ms;
    double min_ms;
    double max_ms;
    double mean_ms;
    uint64_t seen;
    size_t used;
    BOOL reservoir;
} StatSummary;

static int compare_double(const void *a, const void *b) {
    const double x = *(const double *)a;
    const double y = *(const double *)b;
    return (x < y) ? -1 : ((x > y) ? 1 : 0);
}

static void stat_init(Stat *s, size_t cap) {
    memset(s, 0, sizeof(*s));
    s->cap = cap > 0 ? cap : 1;
    s->values = calloc(s->cap, sizeof(double));
    s->min_value = INFINITY;
    s->max_value = -INFINITY;
    s->rng = 0x9E3779B9u;
}

static void stat_free(Stat *s) {
    if (s != NULL) {
        free(s->values);
        s->values = NULL;
        s->seen = 0;
    }
}

static void stat_add(Stat *s, double value) {
    if (s == NULL || s->values == NULL || !isfinite(value) || value < 0.0) {
        return;
    }
    const uint64_t index = s->seen;
    if (index < s->cap) {
        s->values[index] = value;
    } else {
        s->rng ^= s->rng << 13;
        s->rng ^= s->rng >> 17;
        s->rng ^= s->rng << 5;
        const uint64_t replacement = (uint64_t)s->rng % (index + 1);
        if (replacement < s->cap) {
            s->values[replacement] = value;
        }
    }
    s->seen = index + 1;
    if (value < s->min_value) {
        s->min_value = value;
    }
    if (value > s->max_value) {
        s->max_value = value;
    }
    s->sum += value;
}

static double percentile(const double *sorted, size_t n, double p) {
    if (n == 0) {
        return NAN;
    }
    size_t rank = (size_t)ceil(p * (double)n);
    if (rank == 0) {
        rank = 1;
    }
    if (rank > n) {
        rank = n;
    }
    return sorted[rank - 1];
}

static BOOL stat_summary(Stat *s, StatSummary *out) {
    if (s == NULL || s->values == NULL || s->seen == 0) {
        return NO;
    }
    const size_t used = (size_t)(s->seen < s->cap ? s->seen : s->cap);
    if (used == 0) {
        return NO;
    }
    qsort(s->values, used, sizeof(double), compare_double);
    memset(out, 0, sizeof(*out));
    out->median_ms = percentile(s->values, used, 0.50);
    out->p99_ms = percentile(s->values, used, 0.99);
    out->min_ms = s->min_value;
    out->max_ms = s->max_value;
    out->mean_ms = s->sum / (double)s->seen;
    out->seen = s->seen;
    out->used = used;
    out->reservoir = (s->seen > s->cap);
    return YES;
}

static BOOL add_stats(NSMutableDictionary *dict, Stat *s, StatSummary *out) {
    StatSummary q;
    if (!stat_summary(s, &q)) {
        return NO;
    }
    dict[@"median_ms"] = @(q.median_ms);
    dict[@"p99_ms"] = @(q.p99_ms);
    dict[@"min_ms"] = @(q.min_ms);
    dict[@"max_ms"] = @(q.max_ms);
    dict[@"mean_ms"] = @(q.mean_ms);
    dict[@"samples"] = @(q.seen);
    dict[@"samples_used"] = @(q.used);
    dict[@"sampling"] = q.reservoir ? @"reservoir" : @"full";
    if (out != NULL) {
        *out = q;
    }
    return YES;
}

static NSDictionary *stats_dict(Stat *s) {
    NSMutableDictionary *dict = [NSMutableDictionary dictionary];
    if (!add_stats(dict, s, NULL)) {
        return nil;
    }
    return dict;
}

// ---------------------------------------------------------------------------
// shaders (compiled at runtime with -newLibraryWithSource:)
// ---------------------------------------------------------------------------

static const char *kShaderSource =
    "#include <metal_stdlib>\n"
    "using namespace metal;\n"
    "\n"
    "kernel void gemm_f32(device const float *A [[buffer(0)]],\n"
    "                     device const float *B [[buffer(1)]],\n"
    "                     device float *C [[buffer(2)]],\n"
    "                     constant uint &N [[buffer(3)]],\n"
    "                     uint2 tid [[thread_position_in_threadgroup]],\n"
    "                     uint2 tgid [[threadgroup_position_in_grid]]) {\n"
    "    threadgroup float As[16][16];\n"
    "    threadgroup float Bs[16][16];\n"
    "    const uint row = tgid.y * 16u + tid.y;\n"
    "    const uint col = tgid.x * 16u + tid.x;\n"
    "    float acc = 0.0f;\n"
    "    for (uint k0 = 0u; k0 < N; k0 += 16u) {\n"
    "        As[tid.y][tid.x] = A[row * N + k0 + tid.x];\n"
    "        Bs[tid.y][tid.x] = B[(k0 + tid.y) * N + col];\n"
    "        threadgroup_barrier(mem_flags::mem_threadgroup);\n"
    "        for (uint k = 0u; k < 16u; ++k) {\n"
    "            acc += As[tid.y][k] * Bs[k][tid.x];\n"
    "        }\n"
    "        threadgroup_barrier(mem_flags::mem_threadgroup);\n"
    "    }\n"
    "    C[row * N + col] = acc;\n"
    "}\n"
    "\n"
    "kernel void gemm_f16(device const half *A [[buffer(0)]],\n"
    "                     device const half *B [[buffer(1)]],\n"
    "                     device half *C [[buffer(2)]],\n"
    "                     constant uint &N [[buffer(3)]],\n"
    "                     uint2 tid [[thread_position_in_threadgroup]],\n"
    "                     uint2 tgid [[threadgroup_position_in_grid]]) {\n"
    "    threadgroup half As[16][16];\n"
    "    threadgroup half Bs[16][16];\n"
    "    const uint row = tgid.y * 16u + tid.y;\n"
    "    const uint col = tgid.x * 16u + tid.x;\n"
    "    half acc = half(0.0);\n"
    "    for (uint k0 = 0u; k0 < N; k0 += 16u) {\n"
    "        As[tid.y][tid.x] = A[row * N + k0 + tid.x];\n"
    "        Bs[tid.y][tid.x] = B[(k0 + tid.y) * N + col];\n"
    "        threadgroup_barrier(mem_flags::mem_threadgroup);\n"
    "        for (uint k = 0u; k < 16u; ++k) {\n"
    "            acc += As[tid.y][k] * Bs[k][tid.x];\n"
    "        }\n"
    "        threadgroup_barrier(mem_flags::mem_threadgroup);\n"
    "    }\n"
    "    C[row * N + col] = acc;\n"
    "}\n"
    "\n"
    "struct DrawVaryings {\n"
    "    float4 position [[position]];\n"
    "    float4 color;\n"
    "};\n"
    "\n"
    "vertex DrawVaryings draw_vertex(uint vid [[vertex_id]],\n"
    "                                constant uint &draw_id [[buffer(0)]]) {\n"
    "    const float2 corner = float2(vid == 1u ? 6.0 : 0.0,\n"
    "                                 vid == 2u ? 6.0 : 0.0);\n"
    "    const uint cell_x = draw_id % 32u;\n"
    "    const uint cell_y = (draw_id / 32u) % 32u;\n"
    "    const float2 origin = float2(float(cell_x) * 14.0 + 4.0,\n"
    "                                 float(cell_y) * 14.0 + 4.0);\n"
    "    const float2 px = origin + corner;\n"
    "    DrawVaryings out;\n"
    "    out.position = float4(px.x / 512.0 * 2.0 - 1.0,\n"
    "                          1.0 - px.y / 512.0 * 2.0,\n"
    "                          0.0, 1.0);\n"
    "    out.color = float4(0.15 + 0.03 * float(draw_id % 7u), 0.35, 0.65, 1.0);\n"
    "    return out;\n"
    "}\n"
    "\n"
    "fragment float4 draw_fragment(DrawVaryings in [[stage_in]]) {\n"
    "    return in.color;\n"
    "}\n";

// ---------------------------------------------------------------------------
// Bench: device resources and single-operation helpers
// ---------------------------------------------------------------------------

@interface Bench : NSObject {
    id<MTLDevice> _device;
    id<MTLCommandQueue> _queue;
    id<MTLLibrary> _library;
    id<MTLComputePipelineState> _gemmF32;
    id<MTLComputePipelineState> _gemmF16;
    id<MTLRenderPipelineState> _drawPipeline;
    id<MTLBuffer> _fillBuf;
    id<MTLBuffer> _copySrc;
    id<MTLBuffer> _copyDst;
    id<MTLBuffer> _a32;
    id<MTLBuffer> _b32;
    id<MTLBuffer> _c32;
    id<MTLBuffer> _a16;
    id<MTLBuffer> _b16;
    id<MTLBuffer> _c16;
    id<MTLBuffer> _stageA32;
    id<MTLBuffer> _stageB32;
    id<MTLBuffer> _stageA16;
    id<MTLBuffer> _stageB16;
    id<MTLBuffer> _read32;
    id<MTLBuffer> _read16;
    id<MTLBuffer> _verifyBuf;
    id<MTLTexture> _drawTex;
    uint32_t _gemmN;
    NSUInteger _fillBytes;
    NSUInteger _copyBytes;
    NSUInteger _drawWidth;
    NSUInteger _drawHeight;
}
@property (nonatomic, readonly) id<MTLDevice> device;
@property (nonatomic, readonly) id<MTLCommandQueue> queue;
@property (nonatomic, readonly) id<MTLRenderPipelineState> drawPipeline;
@property (nonatomic, readonly) uint32_t gemmN;
@property (nonatomic, readonly) NSUInteger fillBytes;
@property (nonatomic, readonly) NSUInteger copyBytes;

- (instancetype)initWithDevice:(id<MTLDevice>)device
                        fillMB:(NSUInteger)fillMB
                        copyMB:(NSUInteger)copyMB
                         gemmN:(uint32_t)gemmN
                     drawWidth:(NSUInteger)drawWidth
                    drawHeight:(NSUInteger)drawHeight
                         error:(NSString **)error;

- (NSString *)fillOnceMs:(double *)ms;
- (NSString *)copyOnceMs:(double *)ms;
- (NSString *)gemmOnceF16:(BOOL)f16 ms:(double *)ms;
- (id<MTLCommandBuffer>)commitDrawWithBase:(uint32_t)base
                                    draws:(int)draws
                                   cpuMs:(double *)cpuMs
                                startedMs:(double *)startedMs
                                    error:(NSString **)error;

- (NSString *)validateFill;
- (NSString *)validateCopy;
- (NSString *)validateGemmF16:(BOOL)f16
                         atol:(double)atol
                         rtol:(double)rtol
                       maxAbs:(double *)maxAbs
                       maxRel:(double *)maxRel
                      checked:(uint32_t *)checked;
@end

@interface Bench ()
- (BOOL)setupPipelines:(NSString **)error;
- (BOOL)setupBuffers:(NSString **)error;
- (BOOL)setupGemm:(NSString **)error;
- (NSString *)verifyBuffer:(id<MTLBuffer>)buffer
                  expected:(uint8_t)expected
                     label:(NSString *)label
                    length:(NSUInteger)length;
@end

@implementation Bench

@synthesize device = _device;
@synthesize queue = _queue;
@synthesize drawPipeline = _drawPipeline;
@synthesize gemmN = _gemmN;
@synthesize fillBytes = _fillBytes;
@synthesize copyBytes = _copyBytes;

- (instancetype)initWithDevice:(id<MTLDevice>)device
                        fillMB:(NSUInteger)fillMB
                        copyMB:(NSUInteger)copyMB
                         gemmN:(uint32_t)gemmN
                     drawWidth:(NSUInteger)drawWidth
                    drawHeight:(NSUInteger)drawHeight
                         error:(NSString **)error {
    self = [super init];
    if (self == nil) {
        return nil;
    }
    _device = device;
    _queue = [device newCommandQueue];
    _queue.label = @"gpu_microbench";
    _fillBytes = fillMB * 1024u * 1024u;
    _copyBytes = copyMB * 1024u * 1024u;
    _gemmN = gemmN;
    _drawWidth = drawWidth;
    _drawHeight = drawHeight;

    if (![self setupPipelines:error] ||
        ![self setupBuffers:error] ||
        ![self setupGemm:error]) {
        return nil;
    }
    return self;
}

- (BOOL)setupPipelines:(NSString **)error {
    NSError *nsError = nil;
    MTLCompileOptions *options = [MTLCompileOptions new];
    options.languageVersion = MTLLanguageVersion2_0;
    options.fastMathEnabled = YES;

    NSString *source = [NSString stringWithUTF8String:kShaderSource];
    _library = [_device newLibraryWithSource:source options:options error:&nsError];
    if (_library == nil) {
        if (error != NULL) {
            *error = [NSString stringWithFormat:@"Metal shader compilation failed: %@",
                      nsError.localizedDescription ?: @"unknown compiler error"];
        }
        return NO;
    }

    id<MTLFunction> function = [_library newFunctionWithName:@"gemm_f32"];
    if (function == nil) {
        if (error != NULL) {
            *error = @"shader function gemm_f32 is missing";
        }
        return NO;
    }
    _gemmF32 = [_device newComputePipelineStateWithFunction:function error:&nsError];
    if (_gemmF32 == nil) {
        if (error != NULL) {
            *error = [NSString stringWithFormat:@"gemm_f32 pipeline failed: %@",
                      nsError.localizedDescription ?: @"unknown error"];
        }
        return NO;
    }

    function = [_library newFunctionWithName:@"gemm_f16"];
    if (function == nil) {
        if (error != NULL) {
            *error = @"shader function gemm_f16 is missing";
        }
        return NO;
    }
    _gemmF16 = [_device newComputePipelineStateWithFunction:function error:&nsError];
    if (_gemmF16 == nil) {
        if (error != NULL) {
            *error = [NSString stringWithFormat:@"gemm_f16 pipeline failed: %@",
                      nsError.localizedDescription ?: @"unknown error"];
        }
        return NO;
    }

    id<MTLFunction> vertex = [_library newFunctionWithName:@"draw_vertex"];
    id<MTLFunction> fragment = [_library newFunctionWithName:@"draw_fragment"];
    if (vertex == nil || fragment == nil) {
        if (error != NULL) {
            *error = @"draw_vertex/draw_fragment shader function is missing";
        }
        return NO;
    }
    MTLRenderPipelineDescriptor *descriptor = [MTLRenderPipelineDescriptor new];
    descriptor.label = @"draw";
    descriptor.vertexFunction = vertex;
    descriptor.fragmentFunction = fragment;
    descriptor.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
    _drawPipeline = [_device newRenderPipelineStateWithDescriptor:descriptor error:&nsError];
    if (_drawPipeline == nil) {
        if (error != NULL) {
            *error = [NSString stringWithFormat:@"draw pipeline failed: %@",
                      nsError.localizedDescription ?: @"unknown error"];
        }
        return NO;
    }
    return YES;
}

- (BOOL)setupBuffers:(NSString **)error {
    _fillBuf = [_device newBufferWithLength:_fillBytes
                                    options:MTLResourceStorageModePrivate];
    _copySrc = [_device newBufferWithLength:_copyBytes
                                    options:MTLResourceStorageModePrivate];
    _copyDst = [_device newBufferWithLength:_copyBytes
                                    options:MTLResourceStorageModePrivate];
    _verifyBuf = [_device newBufferWithLength:4096
                                      options:MTLResourceStorageModeShared];
    if (_fillBuf == nil || _copySrc == nil || _copyDst == nil || _verifyBuf == nil) {
        if (error != NULL) {
            *error = [NSString stringWithFormat:
                      @"buffer allocation failed (fill=%lu MiB, copy=%lu MiB)",
                      (unsigned long)(_fillBytes >> 20),
                      (unsigned long)(_copyBytes >> 20)];
        }
        return NO;
    }

    MTLTextureDescriptor *textureDescriptor =
        [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
                                                           width:_drawWidth
                                                          height:_drawHeight
                                                       mipmapped:NO];
    textureDescriptor.usage = MTLTextureUsageRenderTarget;
    textureDescriptor.storageMode = MTLStorageModePrivate;
    _drawTex = [_device newTextureWithDescriptor:textureDescriptor];
    if (_drawTex == nil) {
        if (error != NULL) {
            *error = @"draw render target allocation failed";
        }
        return NO;
    }

    id<MTLCommandBuffer> cb = [_queue commandBuffer];
    cb.label = @"init-copy-pattern";
    id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
    [blit fillBuffer:_copySrc range:NSMakeRange(0, _copyBytes) value:0xA5];
    [blit endEncoding];
    [cb commit];
    [cb waitUntilCompleted];
    NSString *cbError = command_buffer_error(cb);
    if (cbError != nil) {
        if (error != NULL) {
            *error = cbError;
        }
        return NO;
    }
    return YES;
}

- (BOOL)setupGemm:(NSString **)error {
    const NSUInteger elements = (NSUInteger)_gemmN * (NSUInteger)_gemmN;
    const NSUInteger bytes32 = elements * sizeof(float);
    const NSUInteger bytes16 = elements * sizeof(uint16_t);

    _stageA32 = [_device newBufferWithLength:bytes32 options:MTLResourceStorageModeShared];
    _stageB32 = [_device newBufferWithLength:bytes32 options:MTLResourceStorageModeShared];
    _stageA16 = [_device newBufferWithLength:bytes16 options:MTLResourceStorageModeShared];
    _stageB16 = [_device newBufferWithLength:bytes16 options:MTLResourceStorageModeShared];
    _read32 = [_device newBufferWithLength:bytes32 options:MTLResourceStorageModeShared];
    _read16 = [_device newBufferWithLength:bytes16 options:MTLResourceStorageModeShared];
    _a32 = [_device newBufferWithLength:bytes32 options:MTLResourceStorageModePrivate];
    _b32 = [_device newBufferWithLength:bytes32 options:MTLResourceStorageModePrivate];
    _c32 = [_device newBufferWithLength:bytes32 options:MTLResourceStorageModePrivate];
    _a16 = [_device newBufferWithLength:bytes16 options:MTLResourceStorageModePrivate];
    _b16 = [_device newBufferWithLength:bytes16 options:MTLResourceStorageModePrivate];
    _c16 = [_device newBufferWithLength:bytes16 options:MTLResourceStorageModePrivate];

    if (_stageA32 == nil || _stageB32 == nil ||
        _stageA16 == nil || _stageB16 == nil ||
        _read32 == nil || _read16 == nil ||
        _a32 == nil || _b32 == nil || _c32 == nil ||
        _a16 == nil || _b16 == nil || _c16 == nil) {
        if (error != NULL) {
            *error = [NSString stringWithFormat:
                      @"GEMM buffer allocation failed for N=%u (%lu bytes each)",
                      _gemmN, (unsigned long)bytes32];
        }
        return NO;
    }

    float *a32 = (float *)_stageA32.contents;
    float *b32 = (float *)_stageB32.contents;
    uint16_t *a16 = (uint16_t *)_stageA16.contents;
    uint16_t *b16 = (uint16_t *)_stageB16.contents;
    uint32_t rngA = 0x12345678u;
    uint32_t rngB = 0x9E3779B9u;

    for (NSUInteger i = 0; i < elements; i++) {
        rngA = rngA * 1664525u + 1013904223u;
        rngB = rngB * 1664525u + 1013904223u;
        const int qa = (int)((rngA >> 16) % 2049u) - 1024;
        const int qb = (int)((rngB >> 16) % 2049u) - 1024;
        a32[i] = (float)qa / 16384.0f;
        b32[i] = (float)qb / 16384.0f;
        a16[i] = half_from_q(qa);
        b16[i] = half_from_q(qb);
    }

    id<MTLCommandBuffer> cb = [_queue commandBuffer];
    cb.label = @"init-gemm-data";
    id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
    [blit copyFromBuffer:_stageA32 sourceOffset:0 toBuffer:_a32 destinationOffset:0 size:bytes32];
    [blit copyFromBuffer:_stageB32 sourceOffset:0 toBuffer:_b32 destinationOffset:0 size:bytes32];
    [blit copyFromBuffer:_stageA16 sourceOffset:0 toBuffer:_a16 destinationOffset:0 size:bytes16];
    [blit copyFromBuffer:_stageB16 sourceOffset:0 toBuffer:_b16 destinationOffset:0 size:bytes16];
    [blit endEncoding];
    [cb commit];
    [cb waitUntilCompleted];
    NSString *cbError = command_buffer_error(cb);
    if (cbError != nil) {
        if (error != NULL) {
            *error = cbError;
        }
        return NO;
    }
    return YES;
}

- (NSString *)fillOnceMs:(double *)ms {
    @autoreleasepool {
        id<MTLCommandBuffer> cb = [_queue commandBuffer];
        cb.label = @"fill";
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        [blit fillBuffer:_fillBuf range:NSMakeRange(0, _fillBytes) value:0x5A];
        [blit endEncoding];
        const double start = now_ms();
        [cb commit];
        [cb waitUntilCompleted];
        const double end = now_ms();
        if (ms != NULL) {
            *ms = end - start;
        }
        return command_buffer_error(cb);
    }
}

- (NSString *)copyOnceMs:(double *)ms {
    @autoreleasepool {
        id<MTLCommandBuffer> cb = [_queue commandBuffer];
        cb.label = @"copy";
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        [blit copyFromBuffer:_copySrc sourceOffset:0
                    toBuffer:_copyDst destinationOffset:0
                        size:_copyBytes];
        [blit endEncoding];
        const double start = now_ms();
        [cb commit];
        [cb waitUntilCompleted];
        const double end = now_ms();
        if (ms != NULL) {
            *ms = end - start;
        }
        return command_buffer_error(cb);
    }
}

- (NSString *)gemmOnceF16:(BOOL)f16 ms:(double *)ms {
    @autoreleasepool {
        id<MTLComputePipelineState> pipeline = f16 ? _gemmF16 : _gemmF32;
        id<MTLBuffer> a = f16 ? _a16 : _a32;
        id<MTLBuffer> b = f16 ? _b16 : _b32;
        id<MTLBuffer> c = f16 ? _c16 : _c32;
        id<MTLCommandBuffer> cb = [_queue commandBuffer];
        cb.label = f16 ? @"gemm_f16" : @"gemm_f32";
        id<MTLComputeCommandEncoder> encoder = [cb computeCommandEncoder];
        [encoder setComputePipelineState:pipeline];
        [encoder setBuffer:a offset:0 atIndex:0];
        [encoder setBuffer:b offset:0 atIndex:1];
        [encoder setBuffer:c offset:0 atIndex:2];
        uint32_t n = _gemmN;
        [encoder setBytes:&n length:sizeof(n) atIndex:3];
        [encoder dispatchThreadgroups:MTLSizeMake(_gemmN / 16u, _gemmN / 16u, 1)
                threadsPerThreadgroup:MTLSizeMake(16, 16, 1)];
        [encoder endEncoding];
        const double start = now_ms();
        [cb commit];
        [cb waitUntilCompleted];
        const double end = now_ms();
        if (ms != NULL) {
            *ms = end - start;
        }
        return command_buffer_error(cb);
    }
}

- (id<MTLCommandBuffer>)commitDrawWithBase:(uint32_t)base
                                    draws:(int)draws
                                   cpuMs:(double *)cpuMs
                                startedMs:(double *)startedMs
                                    error:(NSString **)error {
    const double start = now_ms();
    id<MTLCommandBuffer> cb = [_queue commandBuffer];
    cb.label = @"draw";
    MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
    pass.colorAttachments[0].texture = _drawTex;
    pass.colorAttachments[0].loadAction = MTLLoadActionClear;
    pass.colorAttachments[0].storeAction = MTLStoreActionStore;
    pass.colorAttachments[0].clearColor = MTLClearColorMake(0.0, 0.0, 0.0, 1.0);
    id<MTLRenderCommandEncoder> encoder = [cb renderCommandEncoderWithDescriptor:pass];
    if (encoder == nil) {
        if (error != NULL) {
            *error = @"renderCommandEncoderWithDescriptor returned nil";
        }
        return nil;
    }
    [encoder setRenderPipelineState:_drawPipeline];
    for (int d = 0; d < draws; d++) {
        uint32_t drawID = base + (uint32_t)d;
        [encoder setVertexBytes:&drawID length:sizeof(drawID) atIndex:0];
        [encoder drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
    }
    [encoder endEncoding];
    [cb commit];
    const double committed = now_ms();
    if (cpuMs != NULL) {
        *cpuMs = committed - start;
    }
    if (startedMs != NULL) {
        *startedMs = start;
    }
    if (error != NULL) {
        *error = nil;
    }
    return cb;
}

- (NSString *)verifyBuffer:(id<MTLBuffer>)buffer
                  expected:(uint8_t)expected
                     label:(NSString *)label
                    length:(NSUInteger)length {
    if (length < 4096) {
        return [NSString stringWithFormat:@"%@ verification size %lu is below 4096",
                label, (unsigned long)length];
    }
    const NSUInteger offsets[3] = {
        0,
        length / 2,
        length - 4096
    };
    for (int sample = 0; sample < 3; sample++) {
        @autoreleasepool {
            const NSUInteger offset = offsets[sample];
            id<MTLCommandBuffer> cb = [_queue commandBuffer];
            cb.label = [NSString stringWithFormat:@"verify-%@", label];
            id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
            [blit copyFromBuffer:buffer sourceOffset:offset
                        toBuffer:_verifyBuf destinationOffset:0
                            size:4096];
            [blit endEncoding];
            [cb commit];
            [cb waitUntilCompleted];
            NSString *cbError = command_buffer_error(cb);
            if (cbError != nil) {
                return cbError;
            }
            const uint8_t *bytes = (const uint8_t *)_verifyBuf.contents;
            for (NSUInteger i = 0; i < 4096; i++) {
                if (bytes[i] != expected) {
                    return [NSString stringWithFormat:
                            @"%@ verification failed at buffer offset %lu + %lu: "
                            @"got 0x%02x, expected 0x%02x",
                            label, (unsigned long)offset, (unsigned long)i,
                            (unsigned)bytes[i], (unsigned)expected];
                }
            }
        }
    }
    return nil;
}

- (NSString *)validateFill {
    return [self verifyBuffer:_fillBuf
                     expected:0x5A
                        label:@"fill"
                       length:_fillBytes];
}

- (NSString *)validateCopy {
    return [self verifyBuffer:_copyDst
                     expected:0xA5
                        label:@"copy"
                       length:_copyBytes];
}

- (NSString *)validateGemmF16:(BOOL)f16
                         atol:(double)atol
                         rtol:(double)rtol
                       maxAbs:(double *)maxAbs
                       maxRel:(double *)maxRel
                      checked:(uint32_t *)checked {
    const NSUInteger elements = (NSUInteger)_gemmN * (NSUInteger)_gemmN;
    const NSUInteger bytes = elements * (f16 ? sizeof(uint16_t) : sizeof(float));
    id<MTLBuffer> output = f16 ? _c16 : _c32;
    id<MTLBuffer> readback = f16 ? _read16 : _read32;

    @autoreleasepool {
        id<MTLCommandBuffer> cb = [_queue commandBuffer];
        cb.label = @"verify-gemm";
        id<MTLBlitCommandEncoder> blit = [cb blitCommandEncoder];
        [blit copyFromBuffer:output sourceOffset:0 toBuffer:readback destinationOffset:0 size:bytes];
        [blit endEncoding];
        [cb commit];
        [cb waitUntilCompleted];
        NSString *cbError = command_buffer_error(cb);
        if (cbError != nil) {
            return cbError;
        }
    }

    const uint32_t n = _gemmN;
    const float *a32 = (const float *)_stageA32.contents;
    const float *b32 = (const float *)_stageB32.contents;
    const uint16_t *a16 = (const uint16_t *)_stageA16.contents;
    const uint16_t *b16 = (const uint16_t *)_stageB16.contents;
    const float *c32 = (const float *)_read32.contents;
    const uint16_t *c16 = (const uint16_t *)_read16.contents;

    uint32_t flat[66];
    int count = 0;
    flat[count++] = 0;
    flat[count++] = (uint32_t)(elements - 1);
    flat[count++] = (uint32_t)((n / 2u) * n + (n / 2u));
    uint32_t rng = 0xC0FFEEu;
    while (count < 66) {
        rng = rng * 1664525u + 1013904223u;
        const uint32_t i = (rng >> 8) % n;
        rng = rng * 1664525u + 1013904223u;
        const uint32_t j = (rng >> 8) % n;
        flat[count++] = i * n + j;
    }

    double worstAbs = 0.0;
    double worstRel = 0.0;
    NSString *firstFailure = nil;
    for (int t = 0; t < count; t++) {
        const uint32_t i = flat[t] / n;
        const uint32_t j = flat[t] % n;
        double reference = 0.0;
        for (uint32_t k = 0; k < n; k++) {
            const double av = f16 ? (double)half_to_float(a16[(NSUInteger)i * n + k])
                                  : (double)a32[(NSUInteger)i * n + k];
            const double bv = f16 ? (double)half_to_float(b16[(NSUInteger)k * n + j])
                                  : (double)b32[(NSUInteger)k * n + j];
            reference += av * bv;
        }
        const double gpu = f16 ? (double)half_to_float(c16[flat[t]]) : (double)c32[flat[t]];
        if (!isfinite(gpu) || !isfinite(reference)) {
            if (firstFailure == nil) {
                firstFailure = [NSString stringWithFormat:
                                @"GEMM %s produced non-finite value at row=%u col=%u: "
                                @"gpu=%.9g ref=%.9g",
                                f16 ? "fp16" : "fp32", i, j, gpu, reference];
            }
            continue;
        }
        const double absError = fabs(gpu - reference);
        const double relError = absError / fmax(1.0e-12, fabs(reference));
        if (absError > worstAbs) {
            worstAbs = absError;
        }
        if (relError > worstRel) {
            worstRel = relError;
        }
        if (firstFailure == nil && absError > atol + rtol * fabs(reference)) {
            firstFailure = [NSString stringWithFormat:
                            @"GEMM %s verification failed at row=%u col=%u: gpu=%.9g ref=%.9g "
                            @"abs=%.9g rel=%.9g tolerance=%.9g+%.9g*|ref|",
                            f16 ? "fp16" : "fp32", i, j, gpu, reference,
                            absError, relError, atol, rtol];
        }
    }
    if (maxAbs != NULL) {
        *maxAbs = worstAbs;
    }
    if (maxRel != NULL) {
        *maxRel = worstRel;
    }
    if (checked != NULL) {
        *checked = (uint32_t)count;
    }
    return firstFailure;
}

@end

// ---------------------------------------------------------------------------
// PresentLoop: real CAMetalLayer swapchain present loop
// ---------------------------------------------------------------------------

typedef struct {
    pthread_mutex_t lock;
    Stat interval;
    uint64_t callbacks;
    uint64_t presented;
    uint64_t bad_time;
    uint64_t out_of_order;
    uint64_t dropped;
    double expected_ms;
    double previous_ms;
    double first_ms;
    double last_ms;
} PresentCtx;

static void present_note(PresentCtx *ctx, double seconds) {
    const double t = seconds * 1000.0;
    pthread_mutex_lock(&ctx->lock);
    ctx->callbacks++;
    if (!isfinite(t) || t <= 0.0) {
        ctx->bad_time++;
        pthread_mutex_unlock(&ctx->lock);
        return;
    }
    if (ctx->presented == 0) {
        ctx->first_ms = t;
    } else if (t > ctx->previous_ms) {
        const double delta = t - ctx->previous_ms;
        stat_add(&ctx->interval, delta);
        if (ctx->expected_ms > 0.0 && delta > ctx->expected_ms * 1.5) {
            const long missed = lround(delta / ctx->expected_ms) - 1;
            if (missed > 0) {
                ctx->dropped += (uint64_t)missed;
            }
        }
    } else {
        ctx->out_of_order++;
    }
    if (ctx->presented == 0 || t > ctx->previous_ms) {
        ctx->previous_ms = t;
    }
    if (t > ctx->last_ms) {
        ctx->last_ms = t;
    }
    ctx->presented++;
    pthread_mutex_unlock(&ctx->lock);
}

@interface PresentLoop : NSObject {
    id<MTLCommandQueue> _queue;
    id<MTLRenderPipelineState> _pipeline;
    NSWindow *_window;
    CAMetalLayer *_layer;
    NSMutableArray<id<MTLCommandBuffer>> *_pending;
    PresentCtx *_ctx;
    Stat _cpu;
    BOOL _started;
    BOOL _finished;
    BOOL _handlersSettled;
    double _wall0;
    double _wall1;
    double _refreshHz;
    NSString *_refreshSource;
    NSUInteger _width;
    NSUInteger _height;
    uint64_t _attempted;
}
@property (nonatomic, readonly) double refreshHz;
@property (nonatomic, readonly) NSString *refreshSource;

- (instancetype)initWithDevice:(id<MTLDevice>)device
                         queue:(id<MTLCommandQueue>)queue
                      pipeline:(id<MTLRenderPipelineState>)pipeline
               refreshOverride:(double)refreshHz
                         error:(NSString **)error;
- (BOOL)presentFrame:(uint64_t)index error:(NSString **)error cpuMs:(double *)cpuMs;
- (NSDictionary *)finishWithRequested:(uint64_t)requested
                            attempted:(uint64_t)attempted
                               errors:(NSMutableArray *)errors;
@end

@implementation PresentLoop

@synthesize refreshHz = _refreshHz;
@synthesize refreshSource = _refreshSource;

- (instancetype)initWithDevice:(id<MTLDevice>)device
                         queue:(id<MTLCommandQueue>)queue
                      pipeline:(id<MTLRenderPipelineState>)pipeline
               refreshOverride:(double)refreshHz
                         error:(NSString **)error {
    self = [super init];
    if (self == nil) {
        return nil;
    }
    if (NSScreen.screens.count == 0) {
        if (error != NULL) {
            *error = @"no NSScreen available (headless/SSH session?); run in a GUI login session";
        }
        return nil;
    }
    _queue = queue;
    _pipeline = pipeline;
    _width = 1280;
    _height = 720;
    _pending = [NSMutableArray array];

    NSScreen *screen = [NSScreen mainScreen];
    if (refreshHz > 0.0) {
        _refreshHz = refreshHz;
        _refreshSource = @"cli";
    } else if (screen != nil && screen.maximumFramesPerSecond > 0) {
        _refreshHz = (double)screen.maximumFramesPerSecond;
        _refreshSource = @"NSScreen.maximumFramesPerSecond";
    } else {
        _refreshHz = 60.0;
        _refreshSource = @"default_60";
    }

    @try {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        [NSApp finishLaunching];

        const NSRect rect = NSMakeRect(0.0, 0.0, (CGFloat)_width, (CGFloat)_height);
        _window = [[NSWindow alloc] initWithContentRect:rect
                                             styleMask:NSWindowStyleMaskBorderless
                                               backing:NSBackingStoreBuffered
                                                 defer:NO];
        _window.releasedWhenClosed = NO;
        _window.ignoresMouseEvents = YES;
        _window.title = @"gpu_microbench present loop";
        _window.level = NSFloatingWindowLevel;
        _window.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                                     NSWindowCollectionBehaviorStationary;

        NSView *view = [[NSView alloc] initWithFrame:rect];
        view.wantsLayer = YES;
        view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;

        _layer = [CAMetalLayer layer];
        _layer.device = device;
        _layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        _layer.framebufferOnly = YES;
        _layer.drawableSize = CGSizeMake((CGFloat)_width, (CGFloat)_height);
        _layer.contentsScale = 1.0;
        _layer.displaySyncEnabled = YES;
        _layer.maximumDrawableCount = 3;
        _layer.opaque = YES;
        view.layer = _layer;

        _window.contentView = view;
        [_window makeKeyAndOrderFront:nil];
        [NSApp activateIgnoringOtherApps:YES];
    } @catch (NSException *exception) {
        if (error != NULL) {
            *error = [NSString stringWithFormat:@"present window setup failed: %@",
                      exception.reason ?: exception.name ?: @"unknown exception"];
        }
        return nil;
    }

    _ctx = calloc(1, sizeof(PresentCtx));
    if (_ctx == NULL) {
        if (error != NULL) {
            *error = @"out of memory allocating present tracking context";
        }
        return nil;
    }
    if (pthread_mutex_init(&_ctx->lock, NULL) != 0) {
        free(_ctx);
        _ctx = NULL;
        if (error != NULL) {
            *error = @"pthread_mutex_init failed for present tracking context";
        }
        return nil;
    }
    stat_init(&_ctx->interval, kDefaultSampleCap);
    stat_init(&_cpu, kDefaultSampleCap);
    _ctx->expected_ms = 1000.0 / _refreshHz;
    _finished = NO;
    _handlersSettled = NO;
    _attempted = 0;
    return self;
}

- (NSString *)waitOldest {
    if (_pending.count == 0) {
        return nil;
    }
    id<MTLCommandBuffer> cb = _pending[0];
    [_pending removeObjectAtIndex:0];
    [cb waitUntilCompleted];
    return command_buffer_error(cb);
}

- (BOOL)presentFrame:(uint64_t)index error:(NSString **)error cpuMs:(double *)cpuMs {
    if (_finished) {
        if (error != NULL) {
            *error = @"present loop already finished";
        }
        return NO;
    }
    {
        // The caller owns the autorelease pool for this frame.  Keeping the
        // pool outside this method makes out-parameter error strings valid
        // until the caller consumes them.
        if (!_started) {
            _wall0 = now_ms();
            _started = YES;
        }
        id<CAMetalDrawable> drawable = [_layer nextDrawable];
        if (drawable == nil) {
            if (error != NULL) {
                *error = @"CAMetalLayer nextDrawable returned nil "
                         "(WindowServer unavailable or layer not visible)";
            }
            return NO;
        }
        MTLRenderPassDescriptor *pass = [MTLRenderPassDescriptor renderPassDescriptor];
        pass.colorAttachments[0].texture = drawable.texture;
        pass.colorAttachments[0].loadAction = MTLLoadActionClear;
        pass.colorAttachments[0].storeAction = MTLStoreActionStore;
        pass.colorAttachments[0].clearColor = MTLClearColorMake(0.02, 0.02, 0.05, 1.0);

        const double start = now_ms();
        id<MTLCommandBuffer> cb = [_queue commandBuffer];
        cb.label = @"present";
        id<MTLRenderCommandEncoder> encoder = [cb renderCommandEncoderWithDescriptor:pass];
        if (encoder == nil) {
            if (error != NULL) {
                *error = @"renderCommandEncoderWithDescriptor returned nil for drawable";
            }
            return NO;
        }
        [encoder setRenderPipelineState:_pipeline];
        uint32_t drawID = (uint32_t)(index % 1024u);
        [encoder setVertexBytes:&drawID length:sizeof(drawID) atIndex:0];
        [encoder drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
        [encoder endEncoding];

        PresentCtx *ctx = _ctx;
        [drawable addPresentedHandler:^(id<MTLDrawable> presented) {
            present_note(ctx, presented.presentedTime);
        }];
        [cb presentDrawable:drawable];
        [cb commit];
        const double committed = now_ms();
        stat_add(&_cpu, committed - start);
        if (cpuMs != NULL) {
            *cpuMs = committed - start;
        }
        _attempted++;
        [_pending addObject:cb];
        if (_pending.count > 8) {
            NSString *drainError = [self waitOldest];
            if (drainError != nil) {
                if (error != NULL) {
                    *error = drainError;
                }
                return NO;
            }
        }
    }
    return YES;
}

- (NSDictionary *)finishWithRequested:(uint64_t)requested
                            attempted:(uint64_t)attempted
                               errors:(NSMutableArray *)errors {
    if (_finished) {
        return @{@"status": @"error", @"message": @"finish called twice"};
    }
    _finished = YES;
    BOOL ok = YES;
    NSString *firstError = nil;

    while (_pending.count > 0) {
        NSString *drainError = [self waitOldest];
        if (drainError != nil) {
            add_error(errors, @"present", @"command_buffer_error", drainError);
            if (firstError == nil) {
                firstError = drainError;
            }
            ok = NO;
        }
    }
    _wall1 = now_ms();

    uint64_t callbacks = 0;
    for (int i = 0; i < 600; i++) {
        pthread_mutex_lock(&_ctx->lock);
        callbacks = _ctx->callbacks;
        pthread_mutex_unlock(&_ctx->lock);
        if (callbacks >= attempted) {
            break;
        }
        usleep(5000);
    }

    pthread_mutex_lock(&_ctx->lock);
    callbacks = _ctx->callbacks;
    const uint64_t presented = _ctx->presented;
    const uint64_t badTime = _ctx->bad_time;
    const uint64_t outOfOrder = _ctx->out_of_order;
    const uint64_t dropped = _ctx->dropped;
    const double firstMs = _ctx->first_ms;
    const double lastMs = _ctx->last_ms;
    pthread_mutex_unlock(&_ctx->lock);
    _handlersSettled = (callbacks >= attempted);

    if (!_handlersSettled) {
        NSString *message = [NSString stringWithFormat:
                             @"present callbacks %llu < attempted %llu after 3 s wait",
                             (unsigned long long)callbacks,
                             (unsigned long long)attempted];
        add_error(errors, @"present", @"present_callbacks_missing", message);
        if (firstError == nil) {
            firstError = message;
        }
        ok = NO;
    }
    if (badTime > 0) {
        NSString *message = [NSString stringWithFormat:
                             @"%llu presented callbacks had no valid presentedTime",
                             (unsigned long long)badTime];
        add_error(errors, @"present", @"present_time_invalid", message);
        if (firstError == nil) {
            firstError = message;
        }
        ok = NO;
    }
    if (outOfOrder > 0) {
        NSString *message = [NSString stringWithFormat:
                             @"%llu present timestamps were not monotonic",
                             (unsigned long long)outOfOrder];
        add_error(errors, @"present", @"present_time_order", message);
        if (firstError == nil) {
            firstError = message;
        }
        ok = NO;
    }
    if (attempted < requested) {
        NSString *message = [NSString stringWithFormat:
                             @"present loop stopped early: attempted %llu of %llu requested",
                             (unsigned long long)attempted,
                             (unsigned long long)requested];
        add_error(errors, @"present", @"present_aborted", message);
        if (firstError == nil) {
            firstError = message;
        }
        ok = NO;
    }
    const uint64_t notPresented = (requested > callbacks) ? (requested - callbacks) : 0;
    if (notPresented > 0) {
        NSString *message = [NSString stringWithFormat:
                             @"%llu requested frames never presented",
                             (unsigned long long)notPresented];
        add_error(errors, @"present", @"present_incomplete", message);
        if (firstError == nil) {
            firstError = message;
        }
        ok = NO;
    }

    const double wallSeconds = _started ? ((_wall1 - _wall0) / 1000.0) : 0.0;
    const double spanSeconds = (lastMs - firstMs) / 1000.0;
    const double fps = (presented > 1 && spanSeconds > 0.0)
                           ? ((double)(presented - 1) / spanSeconds)
                           : 0.0;

    NSMutableDictionary *dict = [NSMutableDictionary dictionary];
    dict[@"requested_frames"] = @(requested);
    dict[@"attempted_frames"] = @(attempted);
    dict[@"presented_frames"] = @(presented);
    dict[@"not_presented"] = @(notPresented);
    dict[@"bad_timestamps"] = @(badTime);
    dict[@"out_of_order"] = @(outOfOrder);
    dict[@"dropped_frames"] = @(dropped);
    dict[@"refresh_hz"] = @(_refreshHz);
    dict[@"refresh_source"] = _refreshSource ?: @"unknown";
    dict[@"expected_interval_ms"] = @(1000.0 / _refreshHz);
    dict[@"window_s"] = @(wallSeconds);
    dict[@"width"] = @(_width);
    dict[@"height"] = @(_height);
    dict[@"fps"] = @(fps);
    dict[@"ops_per_s"] = @(fps);
    dict[@"present_time_source"] = @"MTLDrawable.addPresentedHandler/presentedTime";
    dict[@"note"] = @"presentedTime is the compositor presentation timestamp, not physical scanout";

    NSDictionary *interval = stats_dict(&_ctx->interval);
    NSDictionary *cpu = stats_dict(&_cpu);
    if (interval != nil) {
        dict[@"interval_ms"] = interval;
        // Flat aliases so every test exposes the same median/p99/min/max
        // vocabulary; for present these are presentation intervals.
        dict[@"median_ms"] = interval[@"median_ms"];
        dict[@"p99_ms"] = interval[@"p99_ms"];
        dict[@"min_ms"] = interval[@"min_ms"];
        dict[@"max_ms"] = interval[@"max_ms"];
        dict[@"mean_ms"] = interval[@"mean_ms"];
    } else {
        add_error(errors, @"present", @"no_present_intervals",
                  @"no valid present intervals were recorded");
        if (firstError == nil) {
            firstError = @"no valid present intervals were recorded";
        }
        ok = NO;
    }
    if (cpu != nil) {
        dict[@"cpu_ms"] = cpu;
    }
    dict[@"status"] = ok ? @"ok" : @"error";
    if (firstError != nil) {
        dict[@"message"] = firstError;
    }

    [_window orderOut:nil];
    [_window close];
    _window = nil;
    _layer = nil;
    return dict;
}

- (void)dealloc {
    if (_window != nil) {
        [_window orderOut:nil];
        [_window close];
        _window = nil;
    }
    stat_free(&_cpu);
    if (_ctx != NULL) {
        if (_handlersSettled) {
            stat_free(&_ctx->interval);
            pthread_mutex_destroy(&_ctx->lock);
            free(_ctx);
        }
        // If callbacks were still pending, a presented handler may run after
        // this object dies.  Leaking this small context is safer than a
        // use-after-free; the process is about to exit anyway.
        _ctx = NULL;
    }
}

@end

// ---------------------------------------------------------------------------
// test runners
// ---------------------------------------------------------------------------

static NSDictionary *run_fill_test(Bench *bench,
                                   int warmup,
                                   int iterations,
                                   size_t sampleCap,
                                   NSMutableArray *errors) {
    NSString *failure = nil;
    for (int i = 0; i < warmup; i++) {
        double ms = 0.0;
        failure = [bench fillOnceMs:&ms];
        if (failure != nil) {
            break;
        }
    }
    if (failure != nil) {
        add_error(errors, @"buffer_fill", @"command_buffer_error", failure);
        return error_test(@"command_buffer_error", failure);
    }

    Stat stat;
    stat_init(&stat, sampleCap);
    for (int i = 0; i < iterations; i++) {
        @autoreleasepool {
            double ms = 0.0;
            failure = [bench fillOnceMs:&ms];
            if (failure != nil) {
                break;
            }
            if (!(ms > 0.0) || !isfinite(ms)) {
                failure = @"fill timing was not a positive finite duration";
                break;
            }
            stat_add(&stat, ms);
        }
    }

    StatSummary summary;
    NSMutableDictionary *dict = [NSMutableDictionary dictionary];
    const BOOL haveStats = add_stats(dict, &stat, &summary);
    NSString *validation = nil;
    if (failure == nil) {
        validation = [bench validateFill];
    }
    stat_free(&stat);

    if (failure != nil || validation != nil || !haveStats) {
        NSString *message = failure ?: validation ?: @"no fill samples";
        NSString *code = failure != nil ? @"command_buffer_error"
                                        : (validation != nil ? @"verification_failed"
                                                             : @"measurement_error");
        add_error(errors, @"buffer_fill", code, message);
        return error_test(code, message);
    }

    const double seconds = summary.median_ms / 1000.0;
    dict[@"status"] = @"ok";
    dict[@"unit"] = @"write";
    dict[@"direction"] = @"write";
    dict[@"buffer_bytes"] = @(bench.fillBytes);
    dict[@"bytes_per_op"] = @(bench.fillBytes);
    dict[@"bytes_per_s"] = @((double)bench.fillBytes / seconds);
    dict[@"gb_per_s"] = @((double)bench.fillBytes / seconds / 1.0e9);
    dict[@"gib_per_s"] = @((double)bench.fillBytes / seconds / 1073741824.0);
    dict[@"ops_per_s"] = @(1.0 / seconds);
    return dict;
}

static NSDictionary *run_copy_test(Bench *bench,
                                   int warmup,
                                   int iterations,
                                   size_t sampleCap,
                                   NSMutableArray *errors) {
    NSString *failure = nil;
    for (int i = 0; i < warmup; i++) {
        double ms = 0.0;
        failure = [bench copyOnceMs:&ms];
        if (failure != nil) {
            break;
        }
    }
    if (failure != nil) {
        add_error(errors, @"buffer_copy", @"command_buffer_error", failure);
        return error_test(@"command_buffer_error", failure);
    }

    Stat stat;
    stat_init(&stat, sampleCap);
    for (int i = 0; i < iterations; i++) {
        @autoreleasepool {
            double ms = 0.0;
            failure = [bench copyOnceMs:&ms];
            if (failure != nil) {
                break;
            }
            if (!(ms > 0.0) || !isfinite(ms)) {
                failure = @"copy timing was not a positive finite duration";
                break;
            }
            stat_add(&stat, ms);
        }
    }

    StatSummary summary;
    NSMutableDictionary *dict = [NSMutableDictionary dictionary];
    const BOOL haveStats = add_stats(dict, &stat, &summary);
    NSString *validation = nil;
    if (failure == nil) {
        validation = [bench validateCopy];
    }
    stat_free(&stat);

    if (failure != nil || validation != nil || !haveStats) {
        NSString *message = failure ?: validation ?: @"no copy samples";
        NSString *code = failure != nil ? @"command_buffer_error"
                                        : (validation != nil ? @"verification_failed"
                                                             : @"measurement_error");
        add_error(errors, @"buffer_copy", code, message);
        return error_test(code, message);
    }

    const double seconds = summary.median_ms / 1000.0;
    const double bytesPerOp = (double)bench.copyBytes * 2.0;
    dict[@"status"] = @"ok";
    dict[@"unit"] = @"copy";
    dict[@"direction"] = @"device_to_device";
    dict[@"buffer_bytes"] = @(bench.copyBytes);
    dict[@"bytes_per_op"] = @(bytesPerOp);
    dict[@"bytes_per_s"] = @(bytesPerOp / seconds);
    dict[@"gb_per_s"] = @(bytesPerOp / seconds / 1.0e9);
    dict[@"gib_per_s"] = @(bytesPerOp / seconds / 1073741824.0);
    dict[@"ops_per_s"] = @(1.0 / seconds);
    return dict;
}

static NSDictionary *run_gemm_test(Bench *bench,
                                   BOOL f16,
                                   int warmup,
                                   int iterations,
                                   size_t sampleCap,
                                   NSMutableArray *errors) {
    NSString *testName = f16 ? @"gemm_fp16" : @"gemm_fp32";
    NSString *failure = nil;
    for (int i = 0; i < warmup; i++) {
        double ms = 0.0;
        failure = [bench gemmOnceF16:f16 ms:&ms];
        if (failure != nil) {
            break;
        }
    }
    if (failure != nil) {
        add_error(errors, testName, @"command_buffer_error", failure);
        return error_test(@"command_buffer_error", failure);
    }

    Stat stat;
    stat_init(&stat, sampleCap);
    for (int i = 0; i < iterations; i++) {
        @autoreleasepool {
            double ms = 0.0;
            failure = [bench gemmOnceF16:f16 ms:&ms];
            if (failure != nil) {
                break;
            }
            if (!(ms > 0.0) || !isfinite(ms)) {
                failure = @"GEMM timing was not a positive finite duration";
                break;
            }
            stat_add(&stat, ms);
        }
    }

    StatSummary summary;
    NSMutableDictionary *dict = [NSMutableDictionary dictionary];
    const BOOL haveStats = add_stats(dict, &stat, &summary);
    const double atol = f16 ? 5.0e-2 : 1.0e-3;
    const double rtol = f16 ? 5.0e-2 : 1.0e-3;
    double maxAbs = 0.0;
    double maxRel = 0.0;
    uint32_t checked = 0;
    NSString *validation = nil;
    if (failure == nil) {
        validation = [bench validateGemmF16:f16
                                      atol:atol
                                      rtol:rtol
                                    maxAbs:&maxAbs
                                    maxRel:&maxRel
                                   checked:&checked];
    }
    stat_free(&stat);

    if (failure != nil || validation != nil || !haveStats) {
        NSString *message = failure ?: validation ?: @"no GEMM samples";
        NSString *code = failure != nil ? @"command_buffer_error"
                                        : (validation != nil ? @"verification_failed"
                                                             : @"measurement_error");
        add_error(errors, testName, code, message);
        NSMutableDictionary *errorDict = error_test(code, message);
        errorDict[@"verified"] = @NO;
        errorDict[@"samples_checked"] = @(checked);
        errorDict[@"max_abs_error"] = @(maxAbs);
        errorDict[@"max_rel_error"] = @(maxRel);
        return errorDict;
    }

    const double seconds = summary.median_ms / 1000.0;
    const double n = (double)bench.gemmN;
    const double flops = 2.0 * n * n * n;
    dict[@"status"] = @"ok";
    dict[@"unit"] = @"gemm";
    dict[@"m"] = @(bench.gemmN);
    dict[@"n"] = @(bench.gemmN);
    dict[@"k"] = @(bench.gemmN);
    dict[@"dtype"] = f16 ? @"fp16" : @"fp32";
    dict[@"accum"] = f16 ? @"fp16" : @"fp32";
    dict[@"flops_per_s"] = @(flops / seconds);
    dict[@"gflops"] = @(flops / seconds / 1.0e9);
    dict[@"ops_per_s"] = @(1.0 / seconds);
    dict[@"verified"] = @YES;
    dict[@"samples_checked"] = @(checked);
    dict[@"max_abs_error"] = @(maxAbs);
    dict[@"max_rel_error"] = @(maxRel);
    dict[@"atol"] = @(atol);
    dict[@"rtol"] = @(rtol);
    return dict;
}

static NSDictionary *run_draw_test(Bench *bench,
                                   BOOL pipelined,
                                   int warmup,
                                   int commandBuffers,
                                   int drawsPerCommandBuffer,
                                   size_t sampleCap,
                                   NSMutableArray *errors) {
    NSString *testName = pipelined ? @"draw_pipelined" : @"draw_plain";
    NSString *failure = nil;
    for (int i = 0; i < warmup; i++) {
        double cpu = 0.0;
        double started = 0.0;
        id<MTLCommandBuffer> cb = [bench commitDrawWithBase:(uint32_t)(i * drawsPerCommandBuffer)
                                                      draws:drawsPerCommandBuffer
                                                      cpuMs:&cpu
                                                  startedMs:&started
                                                      error:&failure];
        if (cb == nil) {
            break;
        }
        [cb waitUntilCompleted];
        failure = command_buffer_error(cb);
        if (failure != nil) {
            break;
        }
    }
    if (failure != nil) {
        add_error(errors, testName, @"command_buffer_error", failure);
        return error_test(@"command_buffer_error", failure);
    }

    Stat latency;
    Stat cpuStat;
    stat_init(&latency, sampleCap);
    stat_init(&cpuStat, sampleCap);

    int completed = 0;
    NSString *firstError = nil;
    const double wallStart = now_ms();

    if (!pipelined) {
        for (int c = 0; c < commandBuffers; c++) {
            @autoreleasepool {
                double cpu = 0.0;
                double started = 0.0;
                NSString *encodeError = nil;
                id<MTLCommandBuffer> cb =
                    [bench commitDrawWithBase:(uint32_t)(c * drawsPerCommandBuffer)
                                       draws:drawsPerCommandBuffer
                                       cpuMs:&cpu
                                   startedMs:&started
                                       error:&encodeError];
                if (cb == nil) {
                    firstError = encodeError ?: @"draw command buffer creation failed";
                    break;
                }
                [cb waitUntilCompleted];
                const double end = now_ms();
                stat_add(&latency, end - started);
                stat_add(&cpuStat, cpu);
                NSString *cbError = command_buffer_error(cb);
                if (cbError != nil) {
                    firstError = cbError;
                    break;
                }
                completed++;
            }
        }
    } else {
        const int inflight = 3;
        NSMutableArray<NSArray *> *ring = [NSMutableArray array];
        for (int c = 0; c < commandBuffers; c++) {
            @autoreleasepool {
                double cpu = 0.0;
                double started = 0.0;
                NSString *encodeError = nil;
                id<MTLCommandBuffer> cb =
                    [bench commitDrawWithBase:(uint32_t)(c * drawsPerCommandBuffer)
                                       draws:drawsPerCommandBuffer
                                       cpuMs:&cpu
                                   startedMs:&started
                                       error:&encodeError];
                if (cb == nil) {
                    firstError = encodeError ?: @"draw command buffer creation failed";
                    break;
                }
                stat_add(&cpuStat, cpu);
                [ring addObject:@[cb, @(started)]];
                if ((int)ring.count >= inflight) {
                    NSArray *entry = ring[0];
                    [ring removeObjectAtIndex:0];
                    id<MTLCommandBuffer> oldest = entry[0];
                    [oldest waitUntilCompleted];
                    const double end = now_ms();
                    stat_add(&latency, end - [entry[1] doubleValue]);
                    NSString *cbError = command_buffer_error(oldest);
                    if (cbError != nil) {
                        firstError = cbError;
                        break;
                    }
                    completed++;
                }
            }
        }
        for (NSArray *entry in ring) {
            id<MTLCommandBuffer> oldest = entry[0];
            [oldest waitUntilCompleted];
            const double end = now_ms();
            stat_add(&latency, end - [entry[1] doubleValue]);
            NSString *cbError = command_buffer_error(oldest);
            if (cbError != nil && firstError == nil) {
                firstError = cbError;
            }
            if (cbError == nil) {
                completed++;
            }
        }
    }

    const double wallEnd = now_ms();
    const double wallSeconds = (wallEnd - wallStart) / 1000.0;

    StatSummary latencySummary;
    NSMutableDictionary *dict = [NSMutableDictionary dictionary];
    const BOOL haveLatency = add_stats(dict, &latency, &latencySummary);
    NSDictionary *cpuSummary = stats_dict(&cpuStat);
    stat_free(&latency);
    stat_free(&cpuStat);

    if (firstError != nil) {
        add_error(errors, testName, @"command_buffer_error", firstError);
    }
    if (!haveLatency) {
        add_error(errors, testName, @"measurement_error", @"no draw latency samples");
    }

    dict[@"status"] = (firstError == nil && haveLatency) ? @"ok" : @"error";
    dict[@"mode"] = pipelined ? @"pipelined" : @"plain";
    dict[@"latency"] = @"encode_commit_wait";
    dict[@"draws_per_cb"] = @(drawsPerCommandBuffer);
    dict[@"command_buffers_requested"] = @(commandBuffers);
    dict[@"command_buffers_completed"] = @(completed);
    dict[@"draw_calls"] = @((uint64_t)completed * (uint64_t)drawsPerCommandBuffer);
    dict[@"total_wall_ms"] = @(wallSeconds * 1000.0);
    if (pipelined) {
        dict[@"inflight"] = @3;
    }
    if (wallSeconds > 0.0) {
        const double drawsPerSecond =
            ((double)completed * (double)drawsPerCommandBuffer) / wallSeconds;
        dict[@"draws_per_s"] = @(drawsPerSecond);
        dict[@"ops_per_s"] = @(drawsPerSecond);
        dict[@"frames_per_s"] = @((double)completed / wallSeconds);
    }
    if (cpuSummary != nil) {
        dict[@"cpu_ms"] = cpuSummary;
        const double cpuMedian = [cpuSummary[@"median_ms"] doubleValue];
        if (drawsPerCommandBuffer > 0) {
            dict[@"cpu_us_per_draw"] = @(cpuMedian * 1000.0 / (double)drawsPerCommandBuffer);
        }
    }
    if (firstError != nil) {
        dict[@"message"] = firstError;
    }
    return dict;
}

// ---------------------------------------------------------------------------
// options
// ---------------------------------------------------------------------------

typedef struct {
    NSUInteger fillMB;
    NSUInteger copyMB;
    uint32_t gemmN;
    int warmup;
    int iterations;
    int drawCommandBuffers;
    int drawsPerCommandBuffer;
    int presentFrames;
    double soakSeconds;
    double refreshHz;
    int deviceIndex;
    int maxErrors;
    size_t sampleCap;
    BOOL skipPresent;
    BOOL listDevices;
    BOOL quick;
} Options;

static void options_defaults(Options *o) {
    memset(o, 0, sizeof(*o));
    o->fillMB = 256;
    o->copyMB = 256;
    o->gemmN = 1024;
    o->warmup = 3;
    o->iterations = 20;
    o->drawCommandBuffers = 30;
    o->drawsPerCommandBuffer = 1024;
    o->presentFrames = 240;
    o->soakSeconds = 0.0;
    o->refreshHz = 0.0;
    o->deviceIndex = -1;
    o->maxErrors = 1;
    o->sampleCap = kDefaultSampleCap;
    o->skipPresent = NO;
    o->listDevices = NO;
    o->quick = NO;
}

static void print_usage(FILE *stream) {
    fprintf(stream,
            "Usage: gpu_microbench [options]\n"
            "  --json PATH              also write the JSON object to PATH\n"
            "  --device-index N         select MTLCopyAllDevices()[N] (default: system default)\n"
            "  --list-devices           print the device list and exit\n"
            "  --fill-mb N              fill buffer size in MiB (default 256)\n"
            "  --copy-mb N              copy buffer size in MiB (default 256)\n"
            "  --gemm-n N               GEMM N, multiple of 16 (default 1024)\n"
            "  --warmup N               warmup iterations (default 3)\n"
            "  --iters N                measured iterations (default 20)\n"
            "  --draw-cbs N             draw command buffers (default 30)\n"
            "  --draws-per-cb N         draw calls per command buffer (default 1024)\n"
            "  --present-frames N       present frames (default 240)\n"
            "  --refresh-hz N           override display refresh (default: NSScreen)\n"
            "  --soak-seconds N         run mixed soak for N seconds\n"
            "  --max-errors N           stop a soak after N errors (default 1)\n"
            "  --sample-cap N           max stored samples per series (default 20000)\n"
            "  --skip-present           do not run the swapchain present loop\n"
            "  --quick                  small smoke sizes\n"
            "  -h, --help               this help\n"
            "\n"
            "stdout is exactly one JSON object.  Diagnostics go to stderr.\n");
}

static int match_value(int argc, char **argv, int *index, const char *name, NSString **value) {
    NSString *arg = [NSString stringWithUTF8String:argv[*index]];
    NSString *key = [NSString stringWithUTF8String:name];
    if ([arg isEqualToString:key]) {
        if (*index + 1 >= argc) {
            return 0;
        }
        *value = [NSString stringWithUTF8String:argv[++(*index)]];
        return 1;
    }
    NSString *prefix = [key stringByAppendingString:@"="];
    if ([arg hasPrefix:prefix]) {
        *value = [arg substringFromIndex:prefix.length];
        return 1;
    }
    return -1;
}

static BOOL parse_uint(NSString *text, unsigned long long *value) {
    if (text.length == 0) {
        return NO;
    }
    errno = 0;
    char *end = NULL;
    const unsigned long long parsed = strtoull(text.UTF8String, &end, 10);
    if (errno != 0 || end == NULL || *end != '\0') {
        return NO;
    }
    *value = parsed;
    return YES;
}

static BOOL parse_int(NSString *text, long long *value) {
    if (text.length == 0) {
        return NO;
    }
    errno = 0;
    char *end = NULL;
    const long long parsed = strtoll(text.UTF8String, &end, 10);
    if (errno != 0 || end == NULL || *end != '\0') {
        return NO;
    }
    *value = parsed;
    return YES;
}

static BOOL parse_double(NSString *text, double *value) {
    if (text.length == 0) {
        return NO;
    }
    errno = 0;
    char *end = NULL;
    const double parsed = strtod(text.UTF8String, &end);
    if (errno != 0 || end == NULL || *end != '\0' || !isfinite(parsed)) {
        return NO;
    }
    *value = parsed;
    return YES;
}

static void apply_quick(Options *o) {
    o->fillMB = 64;
    o->copyMB = 64;
    o->gemmN = 512;
    o->warmup = 1;
    o->iterations = 5;
    o->drawCommandBuffers = 5;
    o->drawsPerCommandBuffer = 256;
    o->presentFrames = 60;
}

static int parse_options(int argc, char **argv, Options *o) {
    for (int i = 1; i < argc; i++) {
        NSString *arg = [NSString stringWithUTF8String:argv[i]];
        NSString *value = nil;
        int matched = -1;

        if ([arg isEqualToString:@"-h"] || [arg isEqualToString:@"--help"]) {
            print_usage(stdout);
            return 1;
        }
        if ([arg isEqualToString:@"--skip-present"]) {
            o->skipPresent = YES;
            continue;
        }
        if ([arg isEqualToString:@"--list-devices"]) {
            o->listDevices = YES;
            continue;
        }
        if ([arg isEqualToString:@"--quick"]) {
            o->quick = YES;
            apply_quick(o);
            continue;
        }

        matched = match_value(argc, argv, &i, "--json", &value);
        if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --json requires a value\n");
            return 2;
        }
        if (matched == 1) {
            gJSONPath = value;
            continue;
        }

        matched = match_value(argc, argv, &i, "--fill-mb", &value);
        if (matched == 1) {
            unsigned long long v = 0;
            if (!parse_uint(value, &v) || v < 1 || v > 8192) {
                fprintf(stderr, "gpu_microbench: invalid --fill-mb\n");
                return 2;
            }
            o->fillMB = (NSUInteger)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --fill-mb requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--copy-mb", &value);
        if (matched == 1) {
            unsigned long long v = 0;
            if (!parse_uint(value, &v) || v < 1 || v > 8192) {
                fprintf(stderr, "gpu_microbench: invalid --copy-mb\n");
                return 2;
            }
            o->copyMB = (NSUInteger)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --copy-mb requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--gemm-n", &value);
        if (matched == 1) {
            unsigned long long v = 0;
            if (!parse_uint(value, &v) || v < 16 || v > 4096 || (v % 16) != 0) {
                fprintf(stderr, "gpu_microbench: --gemm-n must be a multiple of 16 in [16,4096]\n");
                return 2;
            }
            o->gemmN = (uint32_t)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --gemm-n requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--warmup", &value);
        if (matched == 1) {
            unsigned long long v = 0;
            if (!parse_uint(value, &v) || v > 1000) {
                fprintf(stderr, "gpu_microbench: invalid --warmup\n");
                return 2;
            }
            o->warmup = (int)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --warmup requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--iters", &value);
        if (matched == 1) {
            unsigned long long v = 0;
            if (!parse_uint(value, &v) || v < 1 || v > 1000000) {
                fprintf(stderr, "gpu_microbench: invalid --iters\n");
                return 2;
            }
            o->iterations = (int)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --iters requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--draw-cbs", &value);
        if (matched == 1) {
            unsigned long long v = 0;
            if (!parse_uint(value, &v) || v < 1 || v > 1000000) {
                fprintf(stderr, "gpu_microbench: invalid --draw-cbs\n");
                return 2;
            }
            o->drawCommandBuffers = (int)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --draw-cbs requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--draws-per-cb", &value);
        if (matched == 1) {
            unsigned long long v = 0;
            if (!parse_uint(value, &v) || v < 1 || v > 1000000) {
                fprintf(stderr, "gpu_microbench: invalid --draws-per-cb\n");
                return 2;
            }
            o->drawsPerCommandBuffer = (int)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --draws-per-cb requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--present-frames", &value);
        if (matched == 1) {
            unsigned long long v = 0;
            if (!parse_uint(value, &v) || v < 1 || v > 10000000) {
                fprintf(stderr, "gpu_microbench: invalid --present-frames\n");
                return 2;
            }
            o->presentFrames = (int)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --present-frames requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--refresh-hz", &value);
        if (matched == 1) {
            double v = 0.0;
            if (!parse_double(value, &v) || v < 0.0 || v > 1000.0) {
                fprintf(stderr, "gpu_microbench: invalid --refresh-hz\n");
                return 2;
            }
            o->refreshHz = v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --refresh-hz requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--soak-seconds", &value);
        if (matched == 1) {
            double v = 0.0;
            if (!parse_double(value, &v) || v < 0.0 || v > 604800.0) {
                fprintf(stderr, "gpu_microbench: invalid --soak-seconds\n");
                return 2;
            }
            o->soakSeconds = v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --soak-seconds requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--max-errors", &value);
        if (matched == 1) {
            unsigned long long v = 0;
            if (!parse_uint(value, &v) || v < 1 || v > 10000) {
                fprintf(stderr, "gpu_microbench: invalid --max-errors\n");
                return 2;
            }
            o->maxErrors = (int)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --max-errors requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--sample-cap", &value);
        if (matched == 1) {
            unsigned long long v = 0;
            if (!parse_uint(value, &v) || v < 100 || v > 1000000) {
                fprintf(stderr, "gpu_microbench: invalid --sample-cap\n");
                return 2;
            }
            o->sampleCap = (size_t)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --sample-cap requires a value\n");
            return 2;
        }

        matched = match_value(argc, argv, &i, "--device-index", &value);
        if (matched == 1) {
            long long v = 0;
            if (!parse_int(value, &v) || v < 0 || v > 64) {
                fprintf(stderr, "gpu_microbench: invalid --device-index\n");
                return 2;
            }
            o->deviceIndex = (int)v;
            continue;
        } else if (matched == 0) {
            fprintf(stderr, "gpu_microbench: --device-index requires a value\n");
            return 2;
        }

        fprintf(stderr, "gpu_microbench: unknown argument: %s\n", argv[i]);
        print_usage(stderr);
        return 2;
    }
    return 0;
}

// ---------------------------------------------------------------------------
// metadata
// ---------------------------------------------------------------------------

static NSDictionary *platform_dict(void) {
    NSMutableDictionary *dict = [NSMutableDictionary dictionary];
    dict[@"os"] = @"macos";
    dict[@"os_version"] = NSProcessInfo.processInfo.operatingSystemVersionString ?: @"unknown";
    struct utsname uts;
    if (uname(&uts) == 0) {
        dict[@"arch"] = [NSString stringWithUTF8String:uts.machine];
        dict[@"kernel"] = [NSString stringWithUTF8String:uts.release];
    }
    NSString *model = sysctl_string("hw.model");
    if (model != nil) {
        dict[@"model"] = model;
    }
    NSString *bootUUID = sysctl_string("kern.bootsessionuuid");
    if (bootUUID != nil) {
        dict[@"boot_session_uuid"] = bootUUID;
    }
    return dict;
}

static NSDictionary *device_dict(id<MTLDevice> device, NSUInteger index, NSString *selection) {
    NSMutableDictionary *dict = [NSMutableDictionary dictionary];
    dict[@"index"] = @(index);
    dict[@"name"] = device.name ?: @"unknown";
    dict[@"registry_id"] = @(device.registryID);
    dict[@"registry_id_hex"] = [NSString stringWithFormat:@"0x%llx",
                                (unsigned long long)device.registryID];
    dict[@"low_power"] = device.lowPower ? @YES : @NO;
    dict[@"headless"] = device.headless ? @YES : @NO;
    dict[@"has_unified_memory"] = device.hasUnifiedMemory ? @YES : @NO;
    dict[@"recommended_max_working_set_bytes"] = @(device.recommendedMaxWorkingSetSize);
    dict[@"max_threads_per_threadgroup"] = @(device.maxThreadsPerThreadgroup.width);
    dict[@"selection"] = selection ?: @"unknown";
    return dict;
}

static NSArray *device_list(NSArray<id<MTLDevice>> *devices) {
    NSMutableArray *list = [NSMutableArray array];
    for (NSUInteger i = 0; i < devices.count; i++) {
        [list addObject:device_dict(devices[i], i, @"enumerated")];
    }
    return list;
}

static NSDictionary *options_dict(const Options *o, NSString *mode) {
    NSMutableDictionary *dict = [NSMutableDictionary dictionary];
    dict[@"mode"] = mode;
    dict[@"fill_mb"] = @(o->fillMB);
    dict[@"copy_mb"] = @(o->copyMB);
    dict[@"gemm_n"] = @(o->gemmN);
    dict[@"warmup"] = @(o->warmup);
    dict[@"iterations"] = @(o->iterations);
    dict[@"draw_command_buffers"] = @(o->drawCommandBuffers);
    dict[@"draws_per_command_buffer"] = @(o->drawsPerCommandBuffer);
    dict[@"present_frames"] = @(o->presentFrames);
    dict[@"soak_seconds"] = @(o->soakSeconds);
    dict[@"refresh_hz_override"] = @(o->refreshHz);
    dict[@"device_index"] = @(o->deviceIndex);
    dict[@"max_errors"] = @(o->maxErrors);
    dict[@"sample_cap"] = @(o->sampleCap);
    dict[@"skip_present"] = o->skipPresent ? @YES : @NO;
    return dict;
}

static NSDictionary *memory_dict(id<MTLDevice> device, uint64_t start, uint64_t maximum) {
    return @{
        @"metal_allocated_bytes_start": @(start),
        @"metal_allocated_bytes_end": @(device.currentAllocatedSize),
        @"metal_allocated_bytes_max": @(maximum),
        @"recommended_max_working_set_bytes": @(device.recommendedMaxWorkingSetSize),
        @"note": @"currentAllocatedSize is Metal's own allocation counter, not total VRAM usage"
    };
}

// ---------------------------------------------------------------------------
// present test (Options is now declared)
// ---------------------------------------------------------------------------

static NSDictionary *run_present_test(Bench *bench,
                                      const Options *options,
                                      NSMutableArray *errors) {
    if (options->skipPresent) {
        return @{@"status": @"skipped", @"reason": @"--skip-present"};
    }
    NSString *setupError = nil;
    PresentLoop *loop = [[PresentLoop alloc] initWithDevice:bench.device
                                                      queue:bench.queue
                                                   pipeline:bench.drawPipeline
                                            refreshOverride:options->refreshHz
                                                      error:&setupError];
    if (loop == nil) {
        add_error(errors, @"present", @"present_setup_failed",
                  setupError ?: @"present loop setup failed");
        return error_test(@"present_setup_failed",
                          setupError ?: @"present loop setup failed");
    }

    uint64_t attempted = 0;
    for (int i = 0; i < options->presentFrames; i++) {
        @autoreleasepool {
            double cpu = 0.0;
            NSString *frameError = nil;
            if (![loop presentFrame:(uint64_t)i error:&frameError cpuMs:&cpu]) {
                add_error(errors, @"present", @"present_frame_failed",
                          frameError ?: @"presentFrame failed");
                break;
            }
            attempted++;
        }
    }
    return [loop finishWithRequested:(uint64_t)options->presentFrames
                           attempted:attempted
                              errors:errors];
}

// ---------------------------------------------------------------------------
// normal benchmark
// ---------------------------------------------------------------------------

static void run_benchmark(Bench *bench,
                          const Options *options,
                          NSMutableDictionary *tests,
                          NSMutableArray *errors) {
    tests[@"buffer_fill"] = run_fill_test(bench, options->warmup,
                                           options->iterations,
                                           options->sampleCap, errors);
    tests[@"buffer_copy"] = run_copy_test(bench, options->warmup,
                                           options->iterations,
                                           options->sampleCap, errors);
    tests[@"gemm_fp32"] = run_gemm_test(bench, NO,
                                         options->warmup,
                                         options->iterations,
                                         options->sampleCap, errors);
    tests[@"gemm_fp16"] = run_gemm_test(bench, YES,
                                         options->warmup,
                                         options->iterations,
                                         options->sampleCap, errors);
    tests[@"draw_plain"] = run_draw_test(bench, NO, 2,
                                          options->drawCommandBuffers,
                                          options->drawsPerCommandBuffer,
                                          options->sampleCap, errors);
    tests[@"draw_pipelined"] = run_draw_test(bench, YES, 2,
                                              options->drawCommandBuffers,
                                              options->drawsPerCommandBuffer,
                                              options->sampleCap, errors);
    tests[@"present"] = run_present_test(bench, options, errors);
}

// ---------------------------------------------------------------------------
// mixed soak
// ---------------------------------------------------------------------------

static NSMutableDictionary *stage_dict(Stat *stat, NSString *unit, StatSummary *summary) {
    NSMutableDictionary *dict = [NSMutableDictionary dictionary];
    if (!add_stats(dict, stat, summary)) {
        dict[@"status"] = @"error";
        dict[@"message"] = @"no samples";
        return dict;
    }
    dict[@"status"] = @"ok";
    dict[@"unit"] = unit;
    return dict;
}

static void run_soak(Bench *bench,
                     const Options *options,
                     NSMutableDictionary *tests,
                     NSMutableArray *errors) {
    const double start = now_ms();
    const double deadline = start + options->soakSeconds * 1000.0;
    const uint64_t metalStart = bench.device.currentAllocatedSize;
    uint64_t metalMax = metalStart;

    Stat fillStat;
    Stat copyStat;
    Stat gemm32Stat;
    Stat gemm16Stat;
    Stat drawStat;
    Stat drawCpuStat;
    Stat cycleStat;
    stat_init(&fillStat, options->sampleCap);
    stat_init(&copyStat, options->sampleCap);
    stat_init(&gemm32Stat, options->sampleCap);
    stat_init(&gemm16Stat, options->sampleCap);
    stat_init(&drawStat, options->sampleCap);
    stat_init(&drawCpuStat, options->sampleCap);
    stat_init(&cycleStat, options->sampleCap);

    uint64_t cycles = 0;
    uint64_t attemptedPresents = 0;
    uint64_t fillBytesTotal = 0;
    uint64_t copyBytesTotal = 0;
    uint64_t gemmCalls = 0;
    uint64_t drawCalls = 0;
    uint64_t commandBufferErrors = 0;
    BOOL stoppedEarly = NO;

    PresentLoop *presentLoop = nil;
    if (!options->skipPresent) {
        NSString *setupError = nil;
        presentLoop = [[PresentLoop alloc] initWithDevice:bench.device
                                                   queue:bench.queue
                                                pipeline:bench.drawPipeline
                                         refreshOverride:options->refreshHz
                                                   error:&setupError];
        if (presentLoop == nil) {
            add_error(errors, @"present", @"present_setup_failed",
                      setupError ?: @"present loop setup failed");
            tests[@"present"] = error_test(@"present_setup_failed",
                                           setupError ?: @"present loop setup failed");
        }
    }

    // The soak loop itself uses plain draw submissions.  Measure the
    // pipelined draw path as well so the soak document still covers both GOAL
    // draw modes when it is compared with compare.py.
    NSDictionary *pipelinedDraw =
        run_draw_test(bench, YES, 2,
                      options->drawCommandBuffers,
                      options->drawsPerCommandBuffer,
                      options->sampleCap, errors);

    while (now_ms() < deadline) {
        @autoreleasepool {
            const double cycleStart = now_ms();
            NSString *failure = nil;
            double ms = 0.0;

            if (failure == nil) {
                failure = [bench fillOnceMs:&ms];
                if (failure == nil) {
                    if (ms > 0.0 && isfinite(ms)) {
                        stat_add(&fillStat, ms);
                        fillBytesTotal += (uint64_t)bench.fillBytes;
                    } else {
                        failure = @"fill timing invalid during soak";
                    }
                }
            }
            if (failure == nil) {
                failure = [bench copyOnceMs:&ms];
                if (failure == nil) {
                    if (ms > 0.0 && isfinite(ms)) {
                        stat_add(&copyStat, ms);
                        copyBytesTotal += (uint64_t)bench.copyBytes;
                    } else {
                        failure = @"copy timing invalid during soak";
                    }
                }
            }
            if (failure == nil) {
                failure = [bench gemmOnceF16:NO ms:&ms];
                if (failure == nil) {
                    if (ms > 0.0 && isfinite(ms)) {
                        stat_add(&gemm32Stat, ms);
                        gemmCalls++;
                    } else {
                        failure = @"FP32 GEMM timing invalid during soak";
                    }
                }
            }
            if (failure == nil) {
                failure = [bench gemmOnceF16:YES ms:&ms];
                if (failure == nil) {
                    if (ms > 0.0 && isfinite(ms)) {
                        stat_add(&gemm16Stat, ms);
                        gemmCalls++;
                    } else {
                        failure = @"FP16 GEMM timing invalid during soak";
                    }
                }
            }
            if (failure == nil) {
                double cpu = 0.0;
                double drawStart = 0.0;
                NSString *encodeError = nil;
                id<MTLCommandBuffer> cb =
                    [bench commitDrawWithBase:(uint32_t)(cycles * (uint64_t)options->drawsPerCommandBuffer)
                                       draws:options->drawsPerCommandBuffer
                                       cpuMs:&cpu
                                   startedMs:&drawStart
                                       error:&encodeError];
                if (cb == nil) {
                    failure = encodeError ?: @"draw command buffer creation failed";
                } else {
                    [cb waitUntilCompleted];
                    failure = command_buffer_error(cb);
                    if (failure == nil) {
                        stat_add(&drawStat, now_ms() - drawStart);
                        stat_add(&drawCpuStat, cpu);
                        drawCalls += (uint64_t)options->drawsPerCommandBuffer;
                    }
                }
            }
            if (failure == nil && presentLoop != nil) {
                double cpu = 0.0;
                NSString *frameError = nil;
                if (![presentLoop presentFrame:cycles error:&frameError cpuMs:&cpu]) {
                    failure = frameError ?: @"present frame failed";
                } else {
                    attemptedPresents++;
                }
            }

            if (failure != nil) {
                add_error(errors, @"soak", @"command_buffer_error", failure);
                commandBufferErrors++;
                stoppedEarly = YES;
                break;
            }

            cycles++;
            stat_add(&cycleStat, now_ms() - cycleStart);
            const uint64_t allocated = bench.device.currentAllocatedSize;
            if (allocated > metalMax) {
                metalMax = allocated;
            }
            if ((int)errors.count >= options->maxErrors) {
                stoppedEarly = YES;
                break;
            }
        }
    }

    const double elapsed = (now_ms() - start) / 1000.0;

    StatSummary fillSummary;
    StatSummary copySummary;
    StatSummary gemm32Summary;
    StatSummary gemm16Summary;
    StatSummary drawSummary;

    NSMutableDictionary *fillDict = stage_dict(&fillStat, @"write", &fillSummary);
    if ([fillDict[@"status"] isEqualToString:@"ok"] && fillSummary.median_ms > 0.0) {
        fillDict[@"direction"] = @"write";
        fillDict[@"buffer_bytes"] = @(bench.fillBytes);
        fillDict[@"bytes_per_op"] = @(bench.fillBytes);
        fillDict[@"bytes_per_s"] = @((double)bench.fillBytes / (fillSummary.median_ms / 1000.0));
        fillDict[@"ops_per_s"] = @(1000.0 / fillSummary.median_ms);
    }

    NSMutableDictionary *copyDict = stage_dict(&copyStat, @"copy", &copySummary);
    if ([copyDict[@"status"] isEqualToString:@"ok"] && copySummary.median_ms > 0.0) {
        copyDict[@"direction"] = @"device_to_device";
        copyDict[@"buffer_bytes"] = @(bench.copyBytes);
        copyDict[@"bytes_per_op"] = @((double)bench.copyBytes * 2.0);
        copyDict[@"bytes_per_s"] = @((double)bench.copyBytes * 2.0 / (copySummary.median_ms / 1000.0));
        copyDict[@"ops_per_s"] = @(1000.0 / copySummary.median_ms);
    }

    NSMutableDictionary *gemm32Dict = stage_dict(&gemm32Stat, @"gemm", &gemm32Summary);
    if ([gemm32Dict[@"status"] isEqualToString:@"ok"] && gemm32Summary.median_ms > 0.0) {
        const double n = (double)bench.gemmN;
        const double flops = 2.0 * n * n * n;
        gemm32Dict[@"dtype"] = @"fp32";
        gemm32Dict[@"accum"] = @"fp32";
        gemm32Dict[@"gflops"] = @(flops / (gemm32Summary.median_ms / 1000.0) / 1.0e9);
        gemm32Dict[@"flops_per_s"] = @(flops / (gemm32Summary.median_ms / 1000.0));
        gemm32Dict[@"ops_per_s"] = @(1000.0 / gemm32Summary.median_ms);
    }

    NSMutableDictionary *gemm16Dict = stage_dict(&gemm16Stat, @"gemm", &gemm16Summary);
    if ([gemm16Dict[@"status"] isEqualToString:@"ok"] && gemm16Summary.median_ms > 0.0) {
        const double n = (double)bench.gemmN;
        const double flops = 2.0 * n * n * n;
        gemm16Dict[@"dtype"] = @"fp16";
        gemm16Dict[@"accum"] = @"fp16";
        gemm16Dict[@"gflops"] = @(flops / (gemm16Summary.median_ms / 1000.0) / 1.0e9);
        gemm16Dict[@"flops_per_s"] = @(flops / (gemm16Summary.median_ms / 1000.0));
        gemm16Dict[@"ops_per_s"] = @(1000.0 / gemm16Summary.median_ms);
    }

    NSMutableDictionary *drawDict = stage_dict(&drawStat, @"draw", &drawSummary);
    if ([drawDict[@"status"] isEqualToString:@"ok"] && drawSummary.median_ms > 0.0) {
        drawDict[@"draws_per_cb"] = @(options->drawsPerCommandBuffer);
        drawDict[@"draw_calls"] = @(drawCalls);
        const double soakDrawsPerSecond =
            (double)options->drawsPerCommandBuffer / (drawSummary.median_ms / 1000.0);
        drawDict[@"draws_per_s"] = @(soakDrawsPerSecond);
        drawDict[@"ops_per_s"] = @(soakDrawsPerSecond);
        NSDictionary *cpuDict = stats_dict(&drawCpuStat);
        if (cpuDict != nil) {
            drawDict[@"cpu_ms"] = cpuDict;
        }
    }

    if (cycles > 0) {
        NSString *verification = [bench validateFill];
        if (verification != nil) {
            add_error(errors, @"buffer_fill", @"verification_failed", verification);
            fillDict[@"status"] = @"error";
            fillDict[@"message"] = verification;
        }
        verification = [bench validateCopy];
        if (verification != nil) {
            add_error(errors, @"buffer_copy", @"verification_failed", verification);
            copyDict[@"status"] = @"error";
            copyDict[@"message"] = verification;
        }
        double maxAbs = 0.0;
        double maxRel = 0.0;
        uint32_t checked = 0;
        verification = [bench validateGemmF16:NO atol:1.0e-3 rtol:1.0e-3
                                       maxAbs:&maxAbs maxRel:&maxRel checked:&checked];
        if (verification != nil) {
            add_error(errors, @"gemm_fp32", @"verification_failed", verification);
            gemm32Dict[@"status"] = @"error";
            gemm32Dict[@"message"] = verification;
        }
        gemm32Dict[@"verified"] = verification == nil ? @YES : @NO;
        gemm32Dict[@"samples_checked"] = @(checked);
        maxAbs = 0.0;
        maxRel = 0.0;
        checked = 0;
        verification = [bench validateGemmF16:YES atol:5.0e-2 rtol:5.0e-2
                                       maxAbs:&maxAbs maxRel:&maxRel checked:&checked];
        if (verification != nil) {
            add_error(errors, @"gemm_fp16", @"verification_failed", verification);
            gemm16Dict[@"status"] = @"error";
            gemm16Dict[@"message"] = verification;
        }
        gemm16Dict[@"verified"] = verification == nil ? @YES : @NO;
        gemm16Dict[@"samples_checked"] = @(checked);
    }

    tests[@"buffer_fill"] = fillDict;
    tests[@"buffer_copy"] = copyDict;
    tests[@"gemm_fp32"] = gemm32Dict;
    tests[@"gemm_fp16"] = gemm16Dict;
    tests[@"draw_plain"] = drawDict;
    tests[@"draw_pipelined"] = pipelinedDraw;

    if (options->skipPresent) {
        tests[@"present"] = @{@"status": @"skipped", @"reason": @"--skip-present"};
    } else if (presentLoop != nil) {
        tests[@"present"] = [presentLoop finishWithRequested:cycles
                                                   attempted:attemptedPresents
                                                      errors:errors];
    }

    NSMutableDictionary *soak = [NSMutableDictionary dictionary];
    soak[@"requested_s"] = @(options->soakSeconds);
    soak[@"elapsed_s"] = @(elapsed);
    soak[@"cycles"] = @(cycles);
    soak[@"stopped_early"] = stoppedEarly ? @YES : @NO;
    soak[@"command_buffer_errors"] = @(commandBufferErrors);
    soak[@"error_count"] = @(errors.count);
    soak[@"aggregate"] = @{
        @"fill_bytes": @(fillBytesTotal),
        @"copy_bytes": @(copyBytesTotal),
        @"gemm_calls": @(gemmCalls),
        @"draw_calls": @(drawCalls),
        @"present_attempts": @(attemptedPresents)
    };
    soak[@"cycle_ms"] = stats_dict(&cycleStat) ?: @{};
    soak[@"metal_allocated_bytes_start"] = @(metalStart);
    soak[@"metal_allocated_bytes_end"] = @(bench.device.currentAllocatedSize);
    soak[@"metal_allocated_bytes_max"] = @(metalMax);
    tests[@"soak"] = soak;

    stat_free(&fillStat);
    stat_free(&copyStat);
    stat_free(&gemm32Stat);
    stat_free(&gemm16Stat);
    stat_free(&drawStat);
    stat_free(&drawCpuStat);
    stat_free(&cycleStat);
}

// ---------------------------------------------------------------------------
// main
// ---------------------------------------------------------------------------

static BOOL all_tests_ok(NSDictionary *tests) {
    if (tests.count == 0) {
        return NO;
    }
    for (NSString *key in tests) {
        id value = tests[key];
        if (![value isKindOfClass:[NSDictionary class]]) {
            return NO;
        }
        NSDictionary *entry = (NSDictionary *)value;
        NSString *status = entry[@"status"];
        if (![status isEqualToString:@"ok"] && ![status isEqualToString:@"skipped"]) {
            return NO;
        }
    }
    return YES;
}

static int emit_json(NSDictionary *document, NSString *path) {
    NSError *error = nil;
    NSData *data = [NSJSONSerialization dataWithJSONObject:document
                                                   options:(NSJSONWritingPrettyPrinted |
                                                            NSJSONWritingSortedKeys)
                                                     error:&error];
    if (data == nil) {
        fprintf(stderr, "gpu_microbench: JSON serialization failed: %s\n",
                error.localizedDescription.UTF8String ?: "unknown");
        return 2;
    }
    fwrite(data.bytes, 1, data.length, stdout);
    fputc('\n', stdout);
    fflush(stdout);

    if (path != nil) {
        NSString *directory = [path stringByDeletingLastPathComponent];
        if (directory.length > 0) {
            [[NSFileManager defaultManager] createDirectoryAtPath:directory
                                      withIntermediateDirectories:YES
                                                       attributes:nil
                                                            error:NULL];
        }
        NSError *writeError = nil;
        if (![data writeToFile:path options:NSDataWritingAtomic error:&writeError]) {
            fprintf(stderr, "gpu_microbench: cannot write %s: %s\n",
                    path.UTF8String,
                    writeError.localizedDescription.UTF8String ?: "unknown");
            return 2;
        }
    }
    return 0;
}

static int emit_top_error(NSString *code, NSString *message, NSString *jsonPath) {
    NSDictionary *document = @{
        @"schema": schema_string(),
        @"tool": @{@"name": kToolName, @"version": kToolVersion, @"mode": @"error"},
        @"ok": @NO,
        @"error": @{@"code": code ?: @"error", @"message": message ?: @""},
        @"tests": @{}
    };
    return emit_json(document, jsonPath);
}

int main(int argc, char **argv) {
    @autoreleasepool {
        NSString *started = utc_now();
        const double start = now_ms();

        Options options;
        options_defaults(&options);
        const int parsed = parse_options(argc, argv, &options);
        if (parsed == 1) {
            return 0;
        }
        if (parsed != 0) {
            return 2;
        }

        NSArray<id<MTLDevice>> *devices = MTLCopyAllDevices();
        if (devices == nil) {
            devices = @[];
        }

        if (options.listDevices) {
            NSDictionary *document = @{
                @"schema": schema_string(),
                @"tool": @{@"name": kToolName, @"version": kToolVersion, @"mode": @"list"},
                @"devices": device_list(devices),
                @"ok": @YES
            };
            return emit_json(document, gJSONPath);
        }

        id<MTLDevice> device = nil;
        NSUInteger deviceIndex = 0;
        NSString *selection = @"system_default";
        if (options.deviceIndex >= 0) {
            if ((NSUInteger)options.deviceIndex >= devices.count) {
                NSString *message = [NSString stringWithFormat:
                                     @"--device-index %d is out of range (%lu Metal devices)",
                                     options.deviceIndex, (unsigned long)devices.count];
                emit_top_error(@"device_index_out_of_range", message, gJSONPath);
                return 2;
            }
            device = devices[(NSUInteger)options.deviceIndex];
            deviceIndex = (NSUInteger)options.deviceIndex;
            selection = @"cli_index";
        } else {
            device = MTLCreateSystemDefaultDevice();
            if (device != nil) {
                const NSUInteger found = [devices indexOfObjectIdenticalTo:device];
                deviceIndex = (found == NSNotFound) ? 0 : found;
            } else if (devices.count > 0) {
                device = devices[0];
                deviceIndex = 0;
                selection = @"first_available";
            }
        }
        if (device == nil) {
            emit_top_error(@"no_metal_device",
                           @"MTLCreateSystemDefaultDevice returned nil and "
                           @"MTLCopyAllDevices returned no usable device",
                           gJSONPath);
            return 2;
        }

        NSString *setupError = nil;
        Bench *bench = [[Bench alloc] initWithDevice:device
                                             fillMB:options.fillMB
                                             copyMB:options.copyMB
                                              gemmN:options.gemmN
                                          drawWidth:512
                                         drawHeight:512
                                              error:&setupError];
        if (bench == nil) {
            emit_top_error(@"bench_setup_failed",
                           setupError ?: @"bench setup failed",
                           gJSONPath);
            return 2;
        }

        const uint64_t metalStart = device.currentAllocatedSize;
        NSMutableDictionary *tests = [NSMutableDictionary dictionary];
        NSMutableArray *errors = [NSMutableArray array];
        NSString *mode = options.soakSeconds > 0.0 ? @"soak" : @"benchmark";
        if (options.soakSeconds > 0.0) {
            run_soak(bench, &options, tests, errors);
        } else {
            run_benchmark(bench, &options, tests, errors);
        }
        NSDictionary *soakInfo = nil;
        if ([mode isEqualToString:@"soak"] && [tests[@"soak"] isKindOfClass:[NSDictionary class]]) {
            soakInfo = tests[@"soak"];
            [tests removeObjectForKey:@"soak"];
        }

        const uint64_t metalEnd = device.currentAllocatedSize;
        BOOL ok = (errors.count == 0) && all_tests_ok(tests);
        if (!ok) {
            fprintf(stderr, "gpu_microbench: %lu error(s), ok=false\n",
                    (unsigned long)errors.count);
        }

        NSMutableDictionary *document = [NSMutableDictionary dictionary];
        document[@"schema"] = schema_string();
        document[@"tool"] = @{@"name": kToolName, @"version": kToolVersion, @"mode": mode};
        document[@"started_utc"] = started;
        document[@"elapsed_s"] = @((now_ms() - start) / 1000.0);
        document[@"platform"] = platform_dict();
        document[@"device"] = device_dict(device, deviceIndex, selection);
        document[@"devices"] = device_list(devices);
        document[@"config"] = options_dict(&options, mode);
        document[@"memory"] = memory_dict(device, metalStart, MAX(metalStart, metalEnd));
        document[@"tests"] = tests;
        if (soakInfo != nil) {
            document[@"soak"] = soakInfo;
        }
        document[@"errors"] = errors;
        document[@"ok"] = ok ? @YES : @NO;

        const int emitted = emit_json(document, gJSONPath);
        if (emitted != 0) {
            return 2;
        }
        return ok ? 0 : 1;
    }
}
