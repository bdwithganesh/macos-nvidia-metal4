# PORT: nvgsp-gsp (lane C)

NVIDIA 615.78.08 GSP control protocol, ported from
`C:\hw\src\drivers\nvidia-metal-drivers-macos` into
`crates/nvgsp-gsp`.

Scope of this crate: pure wire codecs and typed builders. IOKit, DMA
allocation, doorbells, MMIO and timing stay in shims. `#![no_std]` + `alloc`,
no dependencies.

Status: **ported**, 76 tests, `cargo test -p nvgsp-gsp` target. The workspace
root currently cannot load because sibling lanes `nvgsp-va` / `nvgsp-video`
have manifests without `src/lib.rs`; the package was verified with the same
manifest in a temporary single-member workspace (same command, same edition).
Re-run the workspace command once those crates exist.

---

## 1. Source files read

| File | Lines read | Lines mapped to Rust | Notes |
|---|---:|---:|---|
| `NVGspCore/NVGspControlAbi615.hpp` | 1-104 (104) | 19-103 (85) | 40-byte header, reply decode, device/class counters |
| `NVGspCore/NVGspInitAbi.hpp` | 1-145 (145) | 5-118, 119-144 (120) | msgq v2, GSP args, logs, element/RPC headers |
| `NVGspCore/NVGspInit.hpp` | 1-344 (344) | 46-75, 120-137, 158-217, 218-267, 269-281, 294-326 (173) | queue staging, status snapshot, enqueue rules, `queueRpc` |
| `NVGspCore/NVGspInitQueueReset.hpp` | 1-13 (13) | 4-13 (10) | init queue reset window |
| `NVGspCore/NVGspLifecycle615.hpp` | 1-161 (161) | 7-37, 49-53, 59-63, 105-109 (46) | alloc/free headers, lifecycle handles; reply decoders deferred |
| `NVGspCore/NVGspDiagnostic615.hpp` | 1-56 (56) | 5-56 (50) | diagnostic whitelist and predicates |
| `NVGspCore/NVGspSmRate615.hpp` | 1-81 (81) | 19-79 (60) | SM issue-rate request/reply, names, string |
| `NVGspCore/NVGspRegistry.hpp` | 1-109 (109) | 7-109 (100) | packed registry table |
| `NVGspCore/NVGspGmcInit.hpp` | 1-188 (188) | 28-39, 68-123 (68) | NVKV writer + `gmcEncodeRegistry`; GMCAPI envelope deferred |
| `NVGspCore/NVGspGmcConfig.hpp` | 1-132 (132) | 0 | read; GMC configuration parser belongs to the GMC lane |
| `NVGspCore/NVGspNative615State.hpp` | 1-53 (53) | 0 | read; kernel state layout, hardware boundary |
| `NVGspControl/NVGspControl.cpp` | 2060-2179, 2660-2819, 4490-4689, 5300-5419, 6000-6179, 6560-6919, 7958-8137, 8299-8302, 8482-8488, 8765-8910, 8940-9109, 9840-9959, 13740-13799, 15540-15729 (2017) | ~520 | `userRpcImpl`, `nativeControl615`, boost, DP AUX, display, `pollStatusLocked`, init phases |
| `NVGspControl/NVGspControl.hpp` | 115-125, 405-460, 930-950 (60 consulted) | ~20 | declarations, `dpDisplay()`, `displayInternalCmd615_` |
| `NVGspControl/NVGspControlUserClient.cpp` | 220-369, 390-509, 726-785 (330) | ~35 | selector table, `rpc` (76), `nativeDiag615` (50) |
| `NVGspControl/NVGspIsolation615.inc` | 1650-1799 (150) | ~70 | native connect state (0x730108), SM issue rate (0x20801230) |

Total: **15 files, ~3,943 C/C++ lines read, ~1,357 lines mapped (~34%)**.
The percentage is line-based, not feature-based; whole subsystems that were
read (display polling/EDID, locking, lifecycle alloc/free replies, GMC config)
are outside this crate's contract and are listed as deferred below.

Rust size: 3,009 lines in `src/`, 1,006 lines in `tests/`, 216-line C++ oracle.

---

## 2. Function mapping

### 2.1 Ported

| C++ | Rust | Source |
|---|---|---|
| `ControlHeader615`, `buildControl615` | `abi::ControlHeader615`, `control::build_control`, `build_control_into` | `NVGspControlAbi615.hpp:25-50` |
| `decodeControlReply615` | `control::decode_control_reply`, `decode_control_reply_exact` | `NVGspControlAbi615.hpp:60-84` |
| `ControlReply615` | `control::ControlReply` (`successful`, `status`, `require_success`) | `NVGspControlAbi615.hpp:51-59` |
| `control615U32` | `abi::read_u32` (bounds-checked) | `NVGspControlAbi615.hpp:38-41` |
| `MessageQueueInitArguments`, `GspSrInitArguments`, `GspArgumentsCached` | `init_args::{MessageQueueInitArguments, GspSrInitArguments, GspArguments}` | `NVGspInitAbi.hpp:38-63` |
| `buildGspArguments` | `init_args::build_gsp_arguments` | `NVGspInitAbi.hpp:119-143` |
| `initArgId` | `init_args::init_arg_id` | `NVGspInitAbi.hpp:144` |
| `kGspLogs`, `kGspLogCount` | `init_args::{GSP_LOGS, GSP_LOG_COUNT}` | `NVGspInitAbi.hpp:9-18` |
| `LibosMemoryRegionInitArgument` | `init_args::LibosMemoryRegion` | `NVGspInitAbi.hpp:64,112`; `NVGspInit.hpp:97-109` |
| `MsgqTxHeaderV2` | `msgq::MsgqV2Header` | `NVGspInitAbi.hpp:65-69`; `NVGspInit.hpp:50-57` |
| `MsgqTxHeader` (status view) | `msgq::StatusHeaderView` | `NVGspInitAbi.hpp:70-72`; `NVGspInit.hpp:169-189` |
| `GspQueueElementHeader` | `abi::GspQueueElementHeader` | `NVGspInitAbi.hpp:73-80` |
| `RpcMessageHeader` | `abi::RpcMessageHeader` | `NVGspInitAbi.hpp:81-84` |
| `snapshotStatus` linked check | `StatusHeaderView::is_linked` | `NVGspControl.cpp:7968-7989` |
| `enqueueRpc` admission + slot write | `msgq::{elements_for, plan_enqueue, write_record}` | `NVGspInit.hpp:218-254` |
| `queueRpc` | `msgq::build_rpc_record` | `NVGspInit.hpp:294-326` |
| `txWritePtr_` / `txSequence()` | `msgq::CommandQueue` | `NVGspInit.hpp:267,331-332` |
| `restoreQueues` pointer reset | `CommandQueue::restore` | `NVGspInit.hpp:201-207` |
| `publishStatusReadPtr` | `msgq::publish_status_read` | `NVGspInit.hpp:209-217` |
| `statusEntry` offset | `msgq::status_entry_offset` | `NVGspInit.hpp:192-197` |
| `userRpcSeq_` generator | `msgq::RpcSequencer` | `NVGspControl.cpp:2742` |
| `rpcReplyCompleted615`, `rpcLateMatch615` | `abi::{rpc_reply_completed_615, rpc_late_match_615}` | `NVGspDiagnostic615.hpp:5-18` |
| `diagnosticHandle615`, `diagnosticKickHandle615`, `diagnosticBaseline615` | `abi::{diagnostic_handle_615, diagnostic_kick_handle_615, diagnostic_baseline_615}` | `NVGspDiagnostic615.hpp:11-22` |
| `diagnosticRequest615` | `diagnostic::diagnostic_request_615` | `NVGspDiagnostic615.hpp:25-56` |
| `AllocHeader615`, `FreeParams615` | `diagnostic::{AllocHeader615, FreeParams615}` | `NVGspLifecycle615.hpp:7-9,16` |
| `initQueueResetState` | `init_args::init_queue_reset_state` | `NVGspInitQueueReset.hpp:9-13` |
| `PERF_GET_CURRENT_PSTATE` builder/decode | `commands::PstateQuery` | `NVGspControl.cpp:2087,4605,6157,15595` |
| `BOOST_SET_2X/3X` builder | `commands::{BoostSet, BoostMode}` | `NVGspControl.cpp:4591-4595,4610-4622,15555-15585` |
| DP AUX params/reply | `commands::{DpAuxParams, DpAuxReply, AuxCommand, decode_dp_aux_reply}` | `NVGspControl.cpp:5320,6750-6785,15656-15680` |
| `dpSetPower` params | `commands::DpSetPower` | `NVGspControl.cpp:5313-5325` |
| `dpAuxRead` (native) | `DpAuxParams::read` + `decode_dp_aux_reply` | `NVGspControl.cpp:6741-6785` |
| `displayProbe615` connect state | `commands::ConnectStateQuery` | `NVGspIsolation615.inc:1653-1697` |
| `smIssueRate615` + `smIssueRateReply615` | `commands::{SmIssueRateQuery, SmIssueRateReply}` | `NVGspIsolation615.inc:1732-1781`; `NVGspSmRate615.hpp:41-79` |
| `buildRegistry` | `registry::build_registry` | `NVGspRegistry.hpp:46-107` |
| `gmcEncodeRegistry`, `NvkvWriter` | `registry::encode_nvkv` | `NVGspGmcInit.hpp:100-123,68-95` |

### 2.2 Deferred (named `Error::Unsupported`)

| C++ | Reason | Stub |
|---|---|---|
| SET_REGISTRY as RM RPC 73 | `NVGspRegistry.hpp:7` names rpc 73, but no caller exists; the table rides the GMCAPI init NVKV | `deferred::set_registry_rpc_73` |
| `buildGmcInit` (`NVGspGmcInit.hpp:125-170`) | provided by `nvgsp-fw::build_gmc_init` (typed `GspSystemInfoParameters` + registry); not duplicated here | `nvgsp-fw` |
| 24-byte legacy control envelope (`NVGspControlAbi615.hpp:20`) | refused at the native615 phase-27 runtime; `diagnosticRequest615` requires 40 bytes | `deferred::legacy_control_envelope` |
| `decodeRootClient615`, `decodeRootFree615`, `decodeAlloc615` | lifecycle alloc/free reply decoders; not required by the control builders or the whitelist | — |
| `deviceInfoCount615`, `classListCount615` | init handshake payload validation; separate from the requested command set | — |
| `buildAlloc615` family, `buildRootClient615`, `buildMemoryProbe615` | lifecycle builders, next lane slice | — |

### 2.3 Shim / hardware boundary

| C++ | Rust treatment |
|---|---|
| `GspInitStaging::stage/restage/reset`, `DmaBuffer` | allocation, `syncToDevice`, page-table DMA addresses stay in the kext shim |
| `snapshotStatus/snapshotQueue/snapshotLog` | the caller maps the shared block; Rust parses the bytes |
| `setDoorbell`, `setQueueCallbacks`, `publishTxHead` | MMIO/register writes stay in the shim |
| `userRpcImpl` lock/sleep/6 s poll/late-reply state machine | pure predicates ported; the threaded state machine is a shim |
| `pollStatusLocked` interrupt/thread plumbing | record layout and acceptance rules ported; `IOMalloc`/`IOSleep`/lock stay in the shim |
| `IOAccelNVGspUserClient::rpc` / `nativeDiag615` | ABI documented (`4-byte function prefix`, 3904-byte input, 8-byte op/flags, 24-byte out); the user client itself is a shim |
| `NVGspNative615State` | kernel state layout, not protocol |
| `NVGspGmcConfig` parser | separate GMC configuration lane |

---

## 3. Wire details pinned by tests

### 3.1 Control record

```
offset 0   24  GspQueueElementHeader   MCTP / NVDM
offset 24  32  RpcMessageHeader        0x03000000 / 0x43505256
offset 56  40  ControlHeader615        client, object, command, status,
                                       paramsBytes, rpcFlags, controlFlags,
                                       accessRight, reserved(u64)
offset 96  N   params
```

A reply is `96 + paramsBytes` bytes on the native paths
(`NVGspControl.cpp:4527,6763`; `NVGspIsolation615.inc:1689`). Status precedence
is `rpcResult ?: privateResult ?: header.status`; `rpcFlags` is a separate
failure bit (`NVGspSmRate615.hpp:58-59`).

### 3.2 msgq v2

- Command and status queues are `0x40000` bytes each; page table `0x1000`;
  slots `4096`; slot count `(0x40000-0x1000)/4096 = 63`.
- The queue header carries no write/read pointers; `NV_PGSP_QUEUE_HEAD/TAIL(0)`
  and `NV_PGSP_MSGQ_HEAD/TAIL(0)` do (`NVGspInit.hpp:120-124,256-258`).
- Admission: `used = write - tail` (wrapping); refuse `used >= 63` or
  `elements > 63 - used - 1`; one slot stays free.
- Slot: `(write + i) % 63`; a record may span 16 slots.
- Status consumer converts `head % 63` and an absolute read pointer into a
  monotonic counter with a modulo-63 delta, so a 63→0 transition yields
  delta 1.
- RPC sequence: `0x80000000 | (++counter & 0x7fffffff)`; the generated value is
  never zero, which `rpcLateMatch615` requires. The counter wrap is tested at
  `0x7fffffff -> 0x80000000 -> 0x80000001`.

### 3.3 Typed commands

| Command | Value | Params | Notes |
|---|---|---|---|
| `PERF_GET_CURRENT_PSTATE` | `0x20802068` | 4 zero bytes | reply = P-state |
| `BOOST_SET_2X` | `0x20800a9a` | 8: `mode=2`, pad, seconds (3) | `BOOST_TO_MAX` |
| `BOOST_SET_3X` | `0x20800a9b` | 8: `mode=3`, pad, seconds (`0xffffffff`) | indefinite pin |
| `DP_AUXCH_CTRL` | `0x731341` | 48 | data @20, size @36, reply @40 |
| `DP SET_POWER` | `0x731341` | 48 | cmd `0x8`, addr `0x600`, D0=1 / D3=2 |
| `SYSTEM_GET_CONNECT_STATE` | `0x730108` | 16 | mask `0x7f00` @8 |
| `GR_GET_SM_ISSUE_RATE_MODIFIER` | `0x20801230` | 32 | 16-byte route info + 9 fields |
| SET_REGISTRY table | — | 8 + 16·n + strings | NVKV keys `0x3070`–`0x3073` |

---

## 4. Tests

76 tests: 5 unit (`src/`) + 15 golden + 56 protocol.

### 4.1 Golden vectors (`tests/golden.rs`)

Generated by `tests/oracle/golden_oracle.cpp`, compiled against the real
headers. The oracle prints `HEX <name> <bytes>`; every string in the test file
is copied verbatim.

1. `pstate_request_matches_cpp`
2. `boost_2x_request_matches_cpp`
3. `boost_3x_request_matches_cpp`
4. `dp_aux_dpcd_read_matches_cpp`
5. `dp_aux_i2c_read_matches_cpp`
6. `dp_set_power_params_match_cpp` (D0 and D3)
7. `connect_state_request_matches_cpp`
8. `sm_issue_rate_request_matches_cpp`
9. `msgq_v2_header_matches_cpp`
10. `queue_record_head_matches_cpp` (96-byte prefix of the 4096-byte record)
11. `gsp_arguments_matches_cpp` (184 bytes)
12. `libos_login_region_matches_cpp`
13. `registry_table_matches_cpp` (73 bytes)
14. `registry_nvkv_matches_cpp` (80 bytes)
15. `empty_registry_matches_cpp`

Regenerate:

```powershell
cd crates/nvgsp-gsp/tests/oracle
clang++ -std=c++17 -I C:/hw/src/drivers/nvidia-metal-drivers-macos/NVGspCore `
    golden_oracle.cpp -o golden_oracle.exe
./golden_oracle.exe | Select-String '^HEX '
```

### 4.2 Protocol tests (`tests/protocol.rs`)

Round-trip: `pstate_round_trip`, `boost_round_trip`,
`connect_state_round_trip`, `dp_aux_read_round_trip`,
`dp_set_power_round_trip`, `dp_set_power_accepts_an_explicit_display`,
`sm_issue_rate_round_trip`,
`control_payload_limit_is_the_3900_byte_transport_limit`.

Reply rejection: `wrong_client_is_rejected`, `wrong_object_is_rejected`,
`wrong_command_is_rejected`, `wrong_params_size_is_rejected`,
`wrong_rpc_function_is_rejected`, `bad_rpc_magic_is_rejected`,
`bad_rpc_length_is_rejected`, `non_zero_reserved_is_rejected`,
`short_reply_is_rejected`, `exact_length_is_enforced_by_native_decoders`.

Status: `rpc_status_propagates`,
`private_and_control_status_propagate_in_order`,
`rpc_flags_fail_without_a_numeric_status`,
`sm_issue_rate_rejects_status_and_flags`, `status_success_predicate`.

msgq/wrap: `element_counts_match_geometry`, `one_slot_must_stay_free`,
`producer_wraps_slots_not_counters`, `record_copies_across_the_wrap`,
`command_queue_restores_initial_pointer`,
`status_read_pointer_wraps_monotonically`,
`status_header_view_links_only_with_exact_geometry`,
`msgq_header_round_trip_and_validation`,
`multi_slot_record_headers_are_consistent`,
`rpc_record_limit_is_sixteen_slots`,
`status_entry_offset_matches_shared_layout`,
`sequence_generator_wraps_without_zero`, `reply_completion_predicates`.

Diagnostic whitelist: `diagnostic_function_whitelist_is_exact`,
`diagnostic_control_accepts_display_object`,
`diagnostic_control_rejects_bad_fields`,
`diagnostic_control_rejects_oversize_payload`,
`diagnostic_alloc_requires_listed_class`,
`diagnostic_alloc_rejects_baseline_object`,
`diagnostic_free_requires_diagnostic_object`, `diagnostic_handle_predicates`.

Init args: `init_arg_id_packs_eight_bytes`,
`libos_regions_match_log_table`, `init_queue_reset_window`,
`gsp_arguments_offsets_are_stable`.

Registry negatives: `registry_number_parser`,
`registry_skips_malformed_items`, `registry_rejects_more_than_32_entries`,
`registry_rejects_overflow`, `registry_encodes_both_value_kinds`,
`nvkv_rejects_inconsistent_tables`, `nvkv_rejects_small_capacity`.

Deferred: `deferred_paths_are_named`.

Unit tests: `diagnostic::tests::*` (4) and
`registry::tests::nvkv_element_encodings` (1).

---

## 5. Coverage

| Metric | Value |
|---|---:|
| Source files read | 15 |
| C/C++ lines read | ~3,943 |
| C/C++ lines mapped | ~1,357 (34%) |
| Requested control headers ported | 1/1 (40-byte `ControlHeader615`) |
| Reply paths ported | decode + echo + status + exact-length + short/length rejection |
| Required typed builders | 6/6 (P-state, 2X, 3X, AUX read, SET_POWER, connect state) |
| Diagnostic function whitelist | 3/3 functions (10, 76, 103), 14/15 refused |
| Queue framing | command + status + sequence + wrap rules |
| SET_REGISTRY | table + NVKV ported; standalone rpc 73 not present in C++ |
| Tests | 76 (5 unit + 15 golden + 56 protocol) |
| Rust source lines | 3,009 |
| Rust test lines | 1,006 |

The line percentage is deliberately conservative: it counts mapping, not the
read-only display polling, locking, lifecycle allocation and GMC configuration
code that this crate does not expose.

---

## 6. Unresolved items and deviations

1. **Workspace build blocker (external).** `crates/nvgsp-va` and
   `crates/nvgsp-video` have `Cargo.toml` without `src/lib.rs`, so the root
   workspace member glob fails before `nvgsp-gsp` is loaded. Not modified (lane
   boundary). Verified with a temporary single-member workspace using the same
   package manifest and `cargo test -p nvgsp-gsp`.
2. **SET_REGISTRY rpc 73** — the comment at `NVGspRegistry.hpp:7` is not backed
   by a caller. `deferred::set_registry_rpc_73` returns `Unsupported`; use
   `registry::{build_registry, encode_nvkv}`.
3. **GMCAPI init envelope** — `buildGmcInit` (`NVGspGmcInit.hpp:125-170`)
   needs `GspSystemInfoParameters` from the PCI layer. Deferred.
4. **Legacy 24-byte envelope** — `dpSetPower`
   (`NVGspControl.cpp:5315-5325`) and phases 0-33 use it. The port emits the
   615 header with the same params; the params block is golden-tested. The
   legacy envelope itself is `Unsupported`.
5. **DP SET_POWER reply** — no native615 call site exists; `decode_ack` only
   checks the 615 status with the 48-byte params, matching `dpSetPower`'s
   success rule (`status == 0 && reply == 0`, `NVGspControl.cpp:5342`).
6. **DP AUX reply offsets** — the native path pins data at `params + 20`
   (`NVGspControl.cpp:6740-6775`) and size at `+36` (`6759`). `reply_code` at
   `+40` comes from the legacy decoder (`reply + 144` with params at 104,
   `5339`). The legacy *record* base (status at 92, echo at 104) is not used;
   the 615 status comes from the control header. Intra-params offsets agree.
7. **`decodeControlReply615` leniency** — trailing bytes after the declared
   length are accepted, exactly like C++. Native call sites additionally
   require `96 + params`; both behaviours are exposed and tested.
8. **Lifecycle reply decoders** (`decodeRootClient615`, `decodeRootFree615`,
   `decodeAlloc615`) are not ported. Only `AllocHeader615` / `FreeParams615`
   parsing is needed for the diagnostic whitelist.
9. **`deviceInfoCount615` / `classListCount615`** are not ported; they belong
   to the init handshake (phases 5/7) and are outside the requested command
   set.
10. **`userRpcImpl` runtime state** — the 6 s poll loop, lock ordering,
    late-reply/S3 cancellation and generation tracking are a shim. The pure
    predicates (`rpcReplyCompleted615`, `rpcLateMatch615`, sequence generator)
    are ported.
11. **`NVGspNative615State` / `NVGspGmcConfig`** — read but not ported; they
    are kernel state and GMC configuration, not control-protocol code.
12. **`dpDisplay615_` selection** — the port keeps the default `0x200` and
    accepts an explicit display id; the probe that discovers the real DP port
    (`NVGspIsolation615.inc:1699-1715`) is display-lane work.
13. **`docs/COVERAGE.md`** — not edited because this lane may only write the
    crate and this document. Copy the numbers above into the `nvgsp-gsp` row.
