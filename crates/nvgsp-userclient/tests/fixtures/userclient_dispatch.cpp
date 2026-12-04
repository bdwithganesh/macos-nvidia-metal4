// Verbatim excerpts from
//   C:\hw\src\drivers\nvidia-metal-drivers-macos\NVGspControl\NVGspControlUserClient.cpp
// (2026-11-20 export) used by tests/table_scan.rs to check that the Rust table
// still matches what the C++ registers. Do not reformat: the parser reads the
// brace initialisers and the `case N:` lists.

// --- region: dispatch (source lines 403-455) ---
    static const IOExternalMethodDispatch methods[] = {
        {commit, 1, 0, 0, 0},
        {boot, 0, 0, 0, 0},
        {status, 0, 0, 0, 0},
        {setFlags, 1, 0, 0, 0},
        {flip, 1, 0, 0, 0},
        {submit, 0, kIOUCVariableStructureSize, 1, 0},
        {submit, 0, kIOUCVariableStructureSize, 1, 0},
        {ping, 0, 0, 2, 0},
        {peek, 2, 0, 0, kIOUCVariableStructureSize},
        {poke, 2, 0, 0, 0},
        {rpc, 0, kIOUCVariableStructureSize, 0, kIOUCVariableStructureSize},
        {vram, 3, kIOUCVariableStructureSize, 0, kIOUCVariableStructureSize},
        {core, 0, kIOUCVariableStructureSize, 0, 0},
        {gsplog, 2, 0, 0, kIOUCVariableStructureSize},
        {modeset, 0, 0, 1, 0},
        {srcycle, 0, 0, 0, 0},
        {modesetLight, 0, 0, 1, 0},
        {submitAsync, 0, kIOUCVariableStructureSize, 1, 0},   // 17 (0.103.0)
        {fenceWait, 2, 0, 1, 0},                              // 18 (0.103.0)
        {gpuReset, 0, 0, 0, 0},                               // 19 (0.104.0)
        {vaBind, 4, 0, 0, 0},                                 // 20 (0.105.0)
        {execSegments, 1, kIOUCVariableStructureSize, 1, 0},  // 21 (0.106.0)
        {memAlloc, 2, 0, 2, 0},                               // 22 (0.107.0)
        {memFree, 1, 0, 0, 0},                                // 23
        {vaBindObject, kIOUCVariableStructureSize, 0, 0, 0},  // 24 (3 or 5 scalars)
        {vaUnbind, 2, 0, 0, 0},                               // 25 (0.109.0)
        {memInfo, 0, 0, 3, 0},                                // 26 (0.109.0)
        {present, 6, 0, 0, 0},                                // 27 (0.110.0)
        {presentStop, 0, 0, 0, 0},                            // 28 (0.110.0)
        {ceFenceWait, 2, 0, 1, 0},                            // 29 (0.112.0)
        {videoOpen, 1, 0, 2, 0},                              // 30 (0.116.0)
        {engineFenceWait, 3, 0, 1, 0},                        // 31 (0.116.0)
        {accelGo, 0, 0, 0, 0},                                // 32 (0.132.0)
        {userMemBind, 4, 0, 1, 0},                            // 33 (0.134.0)
        {setMode, 10, 0, 1, 0},                               // 34 (0.137.0)
        {cursorTest, 1, 0, 0, 0},                             // 35 (0.138.0)
        {grStateOwner, 0, 0, 1, 0},                           // 36 (0.145.0)
        {nullptr, 0, 0, 0, 0},                                // 37: handled above (0.174.0)
        {memAdopt, 1, 0, 2, 0},                               // 38 (0.177.0)
        {diagnosticChannelKick, 1, 0, 0, 0},                 // 39 (0.177.2), admin only
        {clientChannel, 1, 0, 1, 0},                          // 40 (0.178.0)
        {diagnosticVramReserve, 1, 0, 3, 0},                  // 41, admin, GPU-epoch reservation
        {nativeRuntime615, 1, 0, 3, 0},                       // 42, admin, owned native615 bootstrap/query
        {nativeCompute615, 0, kIOUCVariableStructureSize, 0, sizeof(nvgsp::ComputeResult615)}, // 43, admin diagnostic shader
        {nativeIsolation615, 1, 0, 3, 0},                    // 44, admin private-VAS COPY0 lifecycle proof
        {nativeClient615, kIOUCVariableStructureSize, 0, 3, 0},   // 45 (0.180.92), process-owned GR client; 0.180.191: 1 or 3 scalars
        {nativeClientDispatch615, 0, kIOUCVariableStructureSize, 3, 0}, // 46 (0.180.98), admin, owner's NAK dispatch
        {nativeClientMemory615, kIOUCVariableStructureSize, 0, 3, 0},   // 47 (0.180.101/117), owner's allocations and wraps
        {nativeClientSubmit615, kIOUCVariableStructureSize, 0, 3, 0},   // 48 (0.180.103/133), owner's pushbuffer, flags
        {nativeDisplay615, 0, kIOUCVariableStructureSize, 0, kIOUCVariableStructureSize},   // 49 (0.180.135), admin display transport
        {nativeDiag615, 0, 8, 0, 24},   // 50 (0.180.145), admin read-only diagnostics
    };

// --- region: admin (source lines 458-467) ---
    if (!admin_) {
        switch (selector) {
        case 18: case 21: case 22: case 23: case 24: case 25: case 26: case 29:   // fence wait, submit, memory, VA
        case 30: case 31: case 33: case 38: case 40:                              // video engines, user pages, adopt, own GR channel
        case 45: case 46: case 47: case 48:                                       // 0.180.104: owned native615 client
            break;
        default:
            return kIOReturnNotPrivileged;   // peek/poke, RPC, PRAMIN, modeset, reset, ...
        }
    }

// --- region: generation (source lines 468-484) ---
    // 0.110.0: after a GPU reset the channel, fence sequence and VA space
    // are new; a client from before it must not submit, wait or bind
    // against them (its fence numbers would alias the new sequence).
    // Freeing, present-stop and memInfo stay allowed for cleanup.
    switch (selector) {
    case 17: case 18: case 20: case 21: case 22: case 24: case 25: case 27: case 29:
    case 30: case 31: case 33: case 38: case 39: case 40: case 41: case 42: case 43: case 44: case 45: case 46: case 47: case 48: {
        // 0.164.0: while a reset runs nobody allocates, binds or submits.
        // A client that reopened in that window bound into tables the reset
        // then dropped (WindowServer's staging gone, CE fault, reset again).
        const IOReturn r = generationStatus();
        if (r != kIOReturnSuccess) return r;
        break;
    }
    default:
        break;
    }

// --- region: auto-channel (source lines 485-493) ---
    // 0.178.6: own GR channel before the client's first allocation or
    // submission, so none of its GR work ever ran on the shared channel
    // 0.178.10: up to 3 tries (an open can fail on a busy GSP); the kext
    // drains the shared engines before a late channel goes live
    if (ownTries_ < 3 && driver_ && (selector == 5 || selector == 6 || selector == 17 || selector == 21 || selector == 22) &&
        driver_->ownChannelAuto()) {
        UInt32 chid = 0;
        ownTries_ = driver_->clientChannelOpen(this, &chid) == kIOReturnSuccess ? 3 : ownTries_ + 1;
    }
    return super::externalMethod(selector, arguments,
