// NVMTLDeviceShim.m - compile-only shell for NVMTLDriver.bundle.
//
// SCOPE: this file is a *shape* shim, not a driver. It exists to prove that the
// Objective-C surface Metal needs (private MTLIOAccelDevice subclass +
// -initWithAcceleratorPort:) can be expressed against the Rust C ABI in
// shims/include/nv_mtl_caps.h and to compile/link on the target. Nothing here
// creates a command queue, a resource or a pipeline, and no hardware path is
// touched.
//
// Metal.framework instantiates NSPrincipalClass with -initWithAcceleratorPort:
// for every IOAccelerator whose MetalPluginName names this bundle
// (NVMTLDevice.m:1-5). MTLIOAccelDevice is the private base class that opens
// the IOAcceleratorFamily2 device/shared user clients; it is NOT in the public
// Metal headers, so it is declared here only as far as used (same declaration
// style as NVMTLDevice.m:234-242, which is the shipping driver).
//
// FAIL-CLOSED CONTRACT: every entry point that answers a capability question
// returns NO/nil unless the linked Rust library reports ABI version 1 and the
// nvmtl-caps crate id. A missing/mismatched ABI can therefore never advertise
// a GPU family.

#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <IOKit/IOKitLib.h>

#include <stdlib.h>
#include <string.h>

#include "nv_common.h"
#include "nv_mtl_caps.h"

// Private base classes, declared only as far as used. The real superclass
// chain (MTLIOAccelDevice : _MTLDevice : ...) is resolved by the runtime.
// Only -initWithAcceleratorPort: is needed by this shell, so only that one
// method is declared; no other private selector is invented here.
@interface MTLIOAccelDevice : NSObject
- (instancetype)initWithAcceleratorPort:(io_service_t)port;
@end

@interface NVMTLDevice : MTLIOAccelDevice
// The capability method named by shims/include/nv_mtl_caps.h and by the
// shipping driver (NVMTLDevice.m:6219). This shell returns a *subset* record;
// see the implementation for the exact keys.
- (NSDictionary *)nvCapabilityRecord;
// The raw AdvertisedFamilies mask from nv_mtl_caps_decide().
- (uint32_t)nvAdvertisedFamilyMask;
@end

// ---------------------------------------------------------------------------
// ABI gate
// ---------------------------------------------------------------------------

// Returns YES only for ABI version 1 from the nvmtl-caps crate. Both version
// numbers are checked because nv_common.h (NV_ABI_VERSION) and nv_mtl_caps.h
// (NV_MTL_CAPS_ABI_VERSION) must agree before a struct layout is trusted.
static BOOL nvShimCapsABIReady(void) {
    nv_abi abi;
    memset(&abi, 0, sizeof abi);
    abi.size = (uint32_t)sizeof abi;

    const int32_t status = nv_mtl_caps_abi_info(&abi);
    if (status != NV_OK) {
        NSLog(@"NVMTLDeviceShim: nv_mtl_caps_abi_info -> %d (fail closed)", (int)status);
        return NO;
    }
    if (abi.abi_version != NV_ABI_VERSION || abi.abi_version != NV_MTL_CAPS_ABI_VERSION) {
        NSLog(@"NVMTLDeviceShim: Rust ABI %u, expected %u (fail closed)",
              (unsigned)abi.abi_version, (unsigned)NV_MTL_CAPS_ABI_VERSION);
        return NO;
    }
    if (abi.crate_id != NV_CRATE_MTL_CAPS) {
        NSLog(@"NVMTLDeviceShim: crate id %u, expected %u (fail closed)",
              (unsigned)abi.crate_id, (unsigned)NV_CRATE_MTL_CAPS);
        return NO;
    }
    return YES;
}

// ---------------------------------------------------------------------------
// Per-process gate inputs
//
// The environment is read here (the C driver does the same in
// NVMTL4.m:66-69 / NVMTLDevice.m:6167-6175); the *parsing* is done by the Rust
// crate, because that is where the shipped rules live. Nothing is read from
// NVRAM: the shell has no IORegistry receipt channel, so the receipts are
// passed as ABSENT, which is the fail-closed direction (a receipt can only turn
// a family on, never off).
// ---------------------------------------------------------------------------

static uint32_t nvShimEnvFlag(const char *name) {
    const char *value = getenv(name);
    if (!value) return 0;
    uint32_t on = 0;
    if (nv_mtl_caps_env_flag(value, &on) != NV_OK) return 0;
    return on ? 1u : 0u;
}

static uint32_t nvShimFeatureProfile(void) {
    // parse_feature_profile() has base-0 strtoul semantics and returns 0x2711
    // for a NULL/invalid value; keep that value if the call itself fails.
    uint32_t profile = 0x2711u;
    (void)nv_mtl_caps_feature_profile(getenv("NVMTL_FEATURE_PROFILE"), &profile);
    return profile;
}

static uint32_t nvShimMesh(void) {
    // NVMTLDevice.m:8289 gates mesh pipelines on `NVMTL_MESH=0` (off) and treats
    // any other value as an override on; unset means "crate default". That is
    // not the first-byte env_flag() rule, so it is spelled out here.
    const char *value = getenv("NVMTL_MESH");
    if (!value) return NV_MTL_MESH_DEFAULT;
    return strcmp(value, "0") == 0 ? NV_MTL_MESH_OFF : NV_MTL_MESH_ON;
}

static void nvShimFlags(nv_mtl_caps_flags *flags) {
    NV_ABI_INIT(flags);
    flags->metal3 = nvShimEnvFlag("NVMTL_METAL3");
    flags->metal4 = nvShimEnvFlag("NVMTL_METAL4");
    flags->metal4_family = nvShimEnvFlag("NVMTL_METAL4_FAMILY");
    flags->mesh = nvShimMesh();
    // NVMTLDevice.m:8720: hasUnifiedMemory is NVMTL_UNIFIED *presence*.
    flags->unified_memory = getenv("NVMTL_UNIFIED") != NULL ? 1u : 0u;
    // NVMTLDevice.m:6281-6283: NVMTL_OPENGL=0 is the only off value.
    const char *opengl = getenv("NVMTL_OPENGL");
    flags->opengl = (opengl && strcmp(opengl, "0") == 0) ? 0u : 1u;
    flags->feature_profile = nvShimFeatureProfile();
}

// ---------------------------------------------------------------------------
// Shell
// ---------------------------------------------------------------------------

@implementation NVMTLDevice {
    BOOL _rustReady;                  // nvShimCapsABIReady() result, cached
    nv_mtl_caps_families _families;   // AdvertisedFamilies from decide()
}

- (instancetype)initWithAcceleratorPort:(io_service_t)port {
    self = [super initWithAcceleratorPort:port];
    if (!self) return nil;

    memset(&_families, 0, sizeof _families);
    _rustReady = nvShimCapsABIReady();

    // Link smoke test (docs/SHIMS.md section 6): an archive member is only
    // pulled in when something references it, so name the entry point here
    // instead of trusting that nv_mtl_caps_decide() alone keeps the crate.
    NSLog(@"NVMTLDeviceShim: port 0x%x abi-ready %d nv_mtl_caps functions %d",
          (unsigned)port, (int)_rustReady, (int)nv_mtl_caps_function_count());

    if (!_rustReady) {
        // No device capabilities are claimed; supportsFamily: answers NO.
        return self;
    }

    nv_mtl_caps_flags flags;
    nv_mtl_caps_receipts receipts;
    nvShimFlags(&flags);
    NV_ABI_INIT(&receipts);
    receipts.metal3 = NV_MTL_RECEIPT_ABSENT;   // no NVRAM channel in this shell
    receipts.metal4 = NV_MTL_RECEIPT_ABSENT;

    NV_ABI_INIT(&_families);
    const int32_t status = nv_mtl_caps_decide(port != MACH_PORT_NULL ? 1u : 0u,
                                              &flags, &receipts, &_families);
    if (status != NV_OK) {
        NSLog(@"NVMTLDeviceShim: nv_mtl_caps_decide -> %d (fail closed)", (int)status);
        memset(&_families, 0, sizeof _families);
        NV_ABI_INIT(&_families);   // empty set, ABI header still valid
    }
    NSLog(@"NVMTLDeviceShim: advertised families mask 0x%02x count %u profile 0x%x",
          (unsigned)_families.mask, (unsigned)_families.count, (unsigned)flags.feature_profile);
    return self;
}

- (uint32_t)nvAdvertisedFamilyMask {
    if (!_rustReady) return 0;
    return _families.mask;
}

- (BOOL)supportsFamily:(MTLGPUFamily)family {
    if (!_rustReady) return NO;
    uint32_t supported = 0;
    if (nv_mtl_caps_supports_family(&_families, (uint32_t)family, &supported) != NV_OK)
        return NO;
    return supported != 0;
}

// Capability record: the shell does not reproduce the shipping driver's key
// set (NVMTLDevice.m:6219-6250). Only what the Rust side actually decided is
// reported here, so a tool reading this record cannot mistake it for the full
// driver record.
- (NSDictionary *)nvCapabilityRecord {
    if (!_rustReady) return nil;

    static const uint32_t kAdvertisable[] = {
        NV_MTL_FAMILY_MAC1,   NV_MTL_FAMILY_MAC2,
        NV_MTL_FAMILY_COMMON1, NV_MTL_FAMILY_COMMON2, NV_MTL_FAMILY_COMMON3,
        NV_MTL_FAMILY_METAL3, NV_MTL_FAMILY_METAL4,
    };
    NSMutableArray *families = [NSMutableArray arrayWithCapacity:7];
    for (size_t i = 0; i < sizeof kAdvertisable / sizeof kAdvertisable[0]; i++) {
        if (![self supportsFamily:(MTLGPUFamily)kAdvertisable[i]]) continue;
        char name[32];
        memset(name, 0, sizeof name);
        if (nv_mtl_caps_family_name(kAdvertisable[i], name, sizeof name) != NV_OK) continue;
        NSString *s = [NSString stringWithUTF8String:name];
        if (s) [families addObject:s];
    }
    return @{
        @"shim": @"NVMTLDeviceShim",
        @"abi": @(NV_ABI_VERSION),
        @"mask": @(_families.mask),
        @"count": @(_families.count),
        @"families": families,
    };
}

- (NSString *)name {
    // Deliberately not the shipping driver's "NVIDIA GeForce RTX 4080"
    // (NVMTLDevice.m:6567): this shell has not queried any device identity and
    // must not claim one.
    return @"NVIDIA GPU (NVMTLDriver shim, name not wired)";
}

@end
