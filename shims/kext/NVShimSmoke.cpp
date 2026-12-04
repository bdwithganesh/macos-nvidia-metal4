/*
 * NVShimSmoke.cpp - minimal macOS kext that links the no_std Rust staticlib and
 * calls it from kernel space. This is a LINK/RUN-BOUNDARY TEST, not a driver:
 * it matches an IONameMatch that never exists ("nv-shim-smoke"), publishes a
 * property and registers. It must not be installed as a production kext.
 */

#include <IOKit/IOLib.h>
#include <IOKit/IOService.h>
#include <mach/kmod.h>

extern "C" {
kern_return_t _start(kmod_info_t *ki, void *data);
kern_return_t _stop(kmod_info_t *ki, void *data);
KMOD_EXPLICIT_DECL(org.local.OpenNVDA.NVShimSmoke, "0.0.1", _start, _stop)
__attribute__((visibility("hidden"))) kmod_start_func_t *_realmain = nullptr;
__attribute__((visibility("hidden"))) kmod_stop_func_t *_antimain = nullptr;
__attribute__((visibility("hidden"))) int _kext_apple_cc = __APPLE_CC__;

kern_return_t _start(kmod_info_t *ki, void *data) {
    (void)ki;
    (void)data;
    return KERN_SUCCESS;
}

kern_return_t _stop(kmod_info_t *ki, void *data) {
    (void)ki;
    (void)data;
    return KERN_SUCCESS;
}

typedef struct nv_abi_kext {
    uint32_t size;
    uint16_t abi_version;
    uint16_t flags;
    uint32_t crate_id;
    uint32_t crate_version;
} nv_abi_kext;

typedef struct nv_cbuf_kext {
    const uint8_t *data;
    size_t len;
} nv_cbuf_kext;

int32_t nv_gsp_fw_abi_info(nv_abi_kext *out);
int32_t nv_gsp_fw_function_count(void);
int32_t nv_gsp_fw_kext_package_check(nv_cbuf_kext buf);
}

class NVShimSmoke : public IOService {
    OSDeclareDefaultStructors(NVShimSmoke)
public:
    bool start(IOService *provider) override;
    void stop(IOService *provider) override;
};

#define super IOService
OSDefineMetaClassAndStructors(NVShimSmoke, IOService)

bool NVShimSmoke::start(IOService *provider) {
    if (!super::start(provider)) return false;

    nv_abi_kext abi = {};
    abi.size = sizeof(abi);
    const int32_t status = nv_gsp_fw_abi_info(&abi);
    const int32_t count = nv_gsp_fw_function_count();
    nv_cbuf_kext empty = {nullptr, 0};
    const int32_t reject = nv_gsp_fw_kext_package_check(empty);

    IOLog("NVShimSmoke: rust abi status=%d version=%u crate=%u funcs=%d empty-reject=%d\n",
          status, abi.abi_version, abi.crate_id, count, reject);
    setProperty("NVShimSmoke-rust-abi-status", (unsigned long long)(uint32_t)status, 32);
    setProperty("NVShimSmoke-rust-funcs", (unsigned long long)(uint32_t)count, 32);
    setProperty("NVShimSmoke-rust-empty-reject", (unsigned long long)(uint32_t)reject, 32);
    registerService();
    return true;
}

void NVShimSmoke::stop(IOService *provider) {
    super::stop(provider);
}
