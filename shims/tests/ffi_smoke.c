/*
 * ffi_smoke.c - link and behaviour smoke test for the Rust C ABI static library.
 *
 * Real checks, not placeholders: every assertion below fails the process with a
 * non-zero exit if the Rust side returns the wrong value. Run it on macOS after
 * `cargo build --release -p nv-ffi` (see shims/Makefile).
 */

#include <stdint.h>
#include <stdio.h>
#include <string.h>

#include "nv_common.h"
#include "nv_gsp_fw.h"
#include "nv_gsp_control.h"
#include "nv_mtl_caps.h"

static int failures;

static void check(int ok, const char *what) {
    if (!ok) {
        ++failures;
        printf("FAIL %s\n", what);
    }
}

int main(void) {
    nv_abi abi;
    memset(&abi, 0, sizeof abi);
    abi.size = (uint32_t)sizeof abi;

    /* ---- nvmtl-caps ---------------------------------------------------- */
    check(nv_mtl_caps_abi_info(&abi) == NV_OK, "caps abi_info returns NV_OK");
    check(abi.abi_version == NV_ABI_VERSION, "caps abi version");
    check(abi.crate_id == NV_CRATE_MTL_CAPS, "caps crate id");
    check(nv_mtl_caps_function_count() > 0, "caps function count > 0");

    nv_mtl_caps_flags flags;
    memset(&flags, 0, sizeof flags);
    NV_ABI_INIT(&flags);
    nv_mtl_caps_receipts receipts;
    memset(&receipts, 0, sizeof receipts);
    NV_ABI_INIT(&receipts);
    receipts.metal3 = NV_MTL_RECEIPT_ABSENT;
    receipts.metal4 = NV_MTL_RECEIPT_ABSENT;

    nv_mtl_caps_families fam;
    memset(&fam, 0, sizeof fam);
    NV_ABI_INIT(&fam);
    check(nv_mtl_caps_decide(1u, &flags, &receipts, &fam) == NV_OK, "caps decide ok");

    uint32_t supported = 0;
    check(nv_mtl_caps_supports_family(&fam, NV_MTL_FAMILY_MAC2, &supported) == NV_OK &&
              supported == 1u,
          "baseline advertises Mac2");
    supported = 1;
    check(nv_mtl_caps_supports_family(&fam, NV_MTL_FAMILY_APPLE9, &supported) == NV_OK &&
              supported == 0u,
          "Apple9 is never advertised");
    supported = 1;
    check(nv_mtl_caps_supports_family(&fam, NV_MTL_FAMILY_METAL3, &supported) == NV_OK &&
              supported == 0u,
          "Metal3 family is opt-in only");

    char name[32];
    memset(name, 0, sizeof name);
    check(nv_mtl_caps_family_name(NV_MTL_FAMILY_MAC2, name, sizeof name) == NV_OK &&
              strcmp(name, "Mac2") == 0,
          "family name Mac2");

    uint32_t on = 7;
    check(nv_mtl_caps_env_flag("1", &on) == NV_OK && on == 1u, "env_flag 1");
    check(nv_mtl_caps_env_flag(NULL, &on) == NV_OK && on == 0u, "env_flag unset");

    uint64_t ws = 0;
    check(nv_mtl_caps_working_set(0u, 0, &ws) == NV_OK && ws > 0, "working set default");

    /* ---- nvgsp-fw ------------------------------------------------------ */
    memset(&abi, 0, sizeof abi);
    abi.size = (uint32_t)sizeof abi;
    check(nv_gsp_fw_abi_info(&abi) == NV_OK, "fw abi_info");
    check(abi.crate_id == NV_CRATE_GSP_FW, "fw crate id");
    check(nv_gsp_fw_function_count() > 0, "fw function count");

    nv_gsp_fw_package pkg;
    memset(&pkg, 0, sizeof pkg);
    NV_ABI_INIT(&pkg);
    nv_cbuf empty = {NULL, 0};
    check(nv_gsp_fw_package_parse(empty, &pkg) != NV_OK, "empty package is rejected");

    /* ---- nvgsp-gsp ----------------------------------------------------- */
    memset(&abi, 0, sizeof abi);
    abi.size = (uint32_t)sizeof abi;
    check(nv_gsp_control_abi_info(&abi) == NV_OK, "gsp abi_info");
    check(abi.crate_id == NV_CRATE_GSP_CONTROL, "gsp crate id");
    check(nv_gsp_control_function_count() > 0, "gsp function count");

    printf(failures ? "RESULT FAIL (%d)\n" : "RESULT OK\n", failures);
    return failures ? 1 : 0;
}
