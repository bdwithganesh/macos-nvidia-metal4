// Golden-vector generator for nvgsp-gsp.
//
// This file is NOT part of the crate build. It exists so that every byte in
// tests/golden.rs can be regenerated from the C++ source of truth with the
// real headers, instead of being hand-computed:
//
//   clang++ -std=c++17 -I C:/hw/src/drivers/nvidia-metal-drivers-macos/NVGspCore \
//       crates/nvgsp-gsp/tests/oracle/golden_oracle.cpp -o golden_oracle.exe
//   ./golden_oracle.exe
//
// Sources copied here (read-only in the project tree):
//   NVGspCore/NVGspControlAbi615.hpp   buildControl615, ControlHeader615
//   NVGspCore/NVGspInitAbi.hpp         buildGspArguments, MsgqTxHeaderV2, GspQueueElementHeader
//   NVGspCore/NVGspInit.hpp            queueRpc (private; field-for-field copy below)
//   NVGspCore/NVGspRegistry.hpp        buildRegistry
//   NVGspCore/NVGspGmcInit.hpp         NvkvWriter / gmcEncodeRegistry
//   NVGspCore/NVGspSmRate615.hpp       kSmIssueRate*
//   NVGspControl/NVGspControl.cpp      command params for pstate/boost/aux/connect/power

#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>

#include "NVGspControlAbi615.hpp"
#include "NVGspInitAbi.hpp"
#include "NVGspGmcInit.hpp"
#include "NVGspRegistry.hpp"
#include "NVGspSmRate615.hpp"

static void dump(const char *name, const uint8_t *p, size_t n) {
    printf("%s len=%zu\n", name, n);
    printf("HEX %s ", name);
    for (size_t i = 0; i < n; ++i) printf("%02x", p[i]);
    printf("\n");
    for (size_t i = 0; i < n; ++i) {
        if (i % 16 == 0) printf("    ");
        printf("0x%02x,", p[i]);
        if (i % 16 == 15 || i + 1 == n) printf("\n");
        else printf(" ");
    }
}

int main() {
    using namespace nvgsp;

    // 1. PERF_GET_CURRENT_PSTATE through the native control path:
    //    NVGspControl.cpp:4605 nativeControl615(subdevice, 0x20802068, &pstate, 4)
    //    -> buildControl615 + 4 zeroed params (NVGspControl.cpp:4522-4523).
    {
        uint8_t b[40 + 4] = {};
        buildControl615(b, sizeof(b), 0xc0d00001, 0xc0d02080, 0x20802068, 4);
        dump("PSTATE_GET", b, sizeof(b));
    }

    // 2. BOOST_SET_2X / 3X: NVGspControl.cpp:4591-4595 (native path).
    {
        uint8_t b[40 + 8] = {};
        uint8_t prm[8] = {};
        prm[0] = 2;
        uint32_t seconds = 3;
        memcpy(prm + 4, &seconds, 4);
        buildControl615(b, sizeof(b), 0xc0d00001, 0xc0d02080, 0x20800a9a, 8);
        memcpy(b + 40, prm, sizeof(prm));
        dump("BOOST_2X", b, sizeof(b));
    }
    {
        uint8_t b[40 + 8] = {};
        uint8_t prm[8] = {};
        prm[0] = 3;
        uint32_t seconds = 0xffffffffu;
        memcpy(prm + 4, &seconds, 4);
        buildControl615(b, sizeof(b), 0xc0d00001, 0xc0d02080, 0x20800a9b, 8);
        memcpy(b + 40, prm, sizeof(prm));
        dump("BOOST_3X", b, sizeof(b));
    }

    // 3. DP AUX read: NVGspControl.cpp:6750-6759 (native path), DPCD 0x202 2 bytes.
    {
        uint8_t b[40 + 48] = {};
        buildControl615(b, sizeof(b), 0xc0d00001, 0xc0d00073, 0x731341, 48);
        uint8_t *pp = b + 40;
        uint32_t displayId = 0x200, cmd = 0x9, addr = 0x202, size = 1;
        memcpy(pp + 4, &displayId, 4);
        memcpy(pp + 12, &cmd, 4);
        memcpy(pp + 16, &addr, 4);
        memcpy(pp + 36, &size, 4);
        dump("DP_AUX_READ_DPCD202", b, sizeof(b));
    }
    // EDID I2C-over-AUX read step (NVGspControl.cpp:15673-15680).
    {
        uint8_t b[40 + 48] = {};
        buildControl615(b, sizeof(b), 0xc0d00001, 0xc0d00073, 0x731341, 48);
        uint8_t *pp = b + 40;
        uint32_t displayId = 0x200, cmd = 0x5, addr = 0x50, size = 15;
        memcpy(pp + 4, &displayId, 4);
        memcpy(pp + 12, &cmd, 4);
        memcpy(pp + 16, &addr, 4);
        memcpy(pp + 36, &size, 4);
        dump("DP_AUX_I2C_READ", b, sizeof(b));
    }

    // 4. DP SET_POWER params: NVGspControl.cpp:5315-5325 (legacy 24-byte envelope,
    //    params start at +24). The port keeps the params block and uses the 615
    //    40-byte header; only the params bytes are golden here.
    {
        uint8_t ctrl[24 + 48] = {};
        const uint32_t hdr[6] = {0xc0d00001, 0xc0d00073, 0x731341, 0, 48, 0};
        memcpy(ctrl, hdr, sizeof(hdr));
        uint8_t *pp = ctrl + 24;
        uint32_t displayId = 0x200, cmd = 0x8, addr = 0x600, size = 0;
        memcpy(pp + 4, &displayId, 4);
        memcpy(pp + 12, &cmd, 4);
        memcpy(pp + 16, &addr, 4);
        pp[20] = 1; // D0
        memcpy(pp + 36, &size, 4);
        dump("DP_SET_POWER_D0_PARAMS", pp, 48);
        pp[20] = 2; // D3
        dump("DP_SET_POWER_D3_PARAMS", pp, 48);
    }

    // 5. SYSTEM_GET_CONNECT_STATE: NVGspIsolation615.inc:1682-1685 (native path).
    {
        uint8_t b[40 + 16] = {};
        buildControl615(b, sizeof(b), 0xc0d00001, 0xc0d00073, 0x730108, 16);
        uint8_t params[16] = {};
        uint32_t mask = 0x7f00;
        memcpy(params + 8, &mask, 4);
        memcpy(b + 40, params, sizeof(params));
        dump("CONNECT_STATE", b, sizeof(b));
    }

    // 6. GET_SM_ISSUE_RATE_MODIFIER: NVGspIsolation615.inc:1752-1753.
    {
        uint8_t b[40 + 32] = {};
        buildControl615(b, sizeof(b), 0xc0d00001, 0xc0d02080, 0x20801230, 32);
        dump("SM_ISSUE_RATE", b, sizeof(b));
    }

    // 7. msgq v2 command-queue header: NVGspInit.hpp:50-57.
    {
        uint8_t b[32] = {};
        MsgqTxHeaderV2 h{};
        h.versionMajor = kMsgqVersionMajor;
        h.versionMinor = kMsgqVersionMinor;
        h.size = kGspQueueBytes;
        h.msgSize = kMsgqMsgSize;
        h.msgCount = kMsgqMsgCount;
        h.entryOff = kMsgqEntryOff;
        memcpy(b, &h, sizeof(h));
        dump("MSGQ_V2_HEADER", b, sizeof(b));
    }

    // 8. One RPC record: NVGspInit.hpp:294-326 (queueRpc). 76 + 48-byte params,
    //    4096-byte slot. The oracle prints the first 96 bytes; the helper below
    //    proves the rest is zero.
    {
        uint8_t slot[4096];
        memset(slot, 0, sizeof(slot));
        const uint32_t payloadBytes = 48;
        const uint32_t rpcBytes = 32 + payloadBytes;
        const uint32_t elementBytes = 24 + rpcBytes;
        GspQueueElementHeader e{};
        e.mctpMagic = kMctpMagic;
        e.mctpPayloadSize = elementBytes;
        e.mctpHeader = kMctpHeader;
        e.nvdmHeader = kNvdmHeader;
        e.nvdmPayloadSize = rpcBytes;
        memcpy(slot, &e, sizeof(e));
        RpcMessageHeader r{};
        r.headerVersion = 0x03000000;
        r.signature = 0x43505256;
        r.length = rpcBytes;
        r.function = 76;
        r.result = 0xffffffff;
        r.privateResult = 0xffffffff;
        r.sequence = 0x80000001;
        memcpy(slot + 24, &r, sizeof(r));
        for (uint32_t i = 0; i < payloadBytes; ++i) slot[24 + 32 + i] = uint8_t(i);
        size_t nonzero = 0;
        for (size_t i = elementBytes; i < sizeof(slot); ++i) nonzero += slot[i] != 0;
        printf("QUEUE_RECORD nonzero_tail=%zu len=4096\n", nonzero);
        dump("QUEUE_RECORD_HEAD", slot, 96);
    }

    // 9. GSP_ARGUMENTS_CACHED: NVGspInitAbi.hpp:119-143.
    {
        GspArgumentsCached a = buildGspArguments(0x123456789ab0ULL, 0xabc000ULL, 0x123ULL, 0xdead0000ULL);
        dump("GSP_ARGUMENTS", reinterpret_cast<const uint8_t *>(&a), sizeof(a));
    }

    // 10. LIBOS memory region for LOGINIT: NVGspInit.hpp:97-104.
    {
        LibosMemoryRegionInitArgument r{};
        r.id8 = initArgId("LOGINIT");
        r.pa = 0x11223344000ULL;
        r.size = 0x10000;
        r.kind = 1;
        r.loc = 1;
        dump("LIBOS_LOGINIT", reinterpret_cast<const uint8_t *>(&r), sizeof(r));
    }

    // 11. SET_REGISTRY packed table + NVKV encoding: NVGspRegistry.hpp:46-107,
    //     NVGspGmcInit.hpp:100-123.
    {
        const char spec[] = "Key=1;Name=abc;Hex=0x10";
        uint8_t table[512] = {};
        uint32_t bytes = 0, entries = 0;
        bool ok = buildRegistry(spec, uint32_t(sizeof(spec) - 1), table, sizeof(table), &bytes, &entries);
        printf("REGISTRY ok=%d entries=%u size=%u\n", int(ok), entries, bytes);
        dump("REGISTRY_TABLE", table, bytes);

        NvkvWriter kv(table + 400, 100);
        const uint8_t *reg = table;
        const uint32_t regBytes = bytes;
        // gmcEncodeRegistry writes into the writer; use a scratch writer instead.
        uint8_t scratch[512] = {};
        NvkvWriter w(scratch, sizeof(scratch));
        bool enc = gmcEncodeRegistry(w, reg, regBytes);
        printf("REGISTRY_NVKV enc=%d size=%zu\n", int(enc), w.size());
        dump("REGISTRY_NVKV", scratch, w.size());
    }

    // 12. Empty registry table (8-byte header) sent when unset.
    {
        uint8_t table[8] = {};
        uint32_t bytes = 0, entries = 0;
        bool ok = buildRegistry("", 0, table, sizeof(table), &bytes, &entries);
        printf("REGISTRY_EMPTY ok=%d entries=%u size=%u\n", int(ok), entries, bytes);
        dump("REGISTRY_EMPTY", table, bytes);
    }
    return 0;
}
