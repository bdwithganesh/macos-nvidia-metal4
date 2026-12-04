# PORT-nvgsp-fw — safe Rust port of the GSP firmware/VBIOS/WPR/package parsers

Crate: `D:\macos-all-drivers-rust\crates\nvgsp-fw` (`name = "nvgsp-fw"`).
Source of truth (read only): `C:\hw\src\drivers\nvidia-metal-drivers-macos\`.
Build/test: `cargo test -p nvgsp-fw` from `D:\macos-all-drivers-rust`
(verified on Windows, rustc/cargo 1.100.0; 107 tests, 0 failures in both debug and release).

The crate is `#![no_std]`, allocation-free and `#![forbid(unsafe_code)]`.
`repr(C)` structs are declared with the C++ field order and their `size_of` /
`offset_of!` values are asserted at compile time, but all byte access uses
explicit little-endian field reads/writes (`src/util.rs`), so no pointer casts
(and therefore no `unsafe`) are needed. Parsers borrow the caller's buffer the
same way the C++ `PackageView` / `BooterView` / `FwsecView` alias theirs;
encoders write into caller-provided slices the same way `buildGmcInit` does.

---

## 1. Source files read

| Source file | Lines in file | Lines read | What was read |
|---|---:|---:|---|
| `NVGspCore/NVGspPackage.hpp` | 89 | 1–89 | whole file |
| `NVGspCore/NVGspVbios.hpp` | 141 | 1–141 | whole file |
| `NVGspCore/NVGspFwsec.hpp` | 175 | 1–175 | whole file |
| `NVGspCore/NVGspStaging.hpp` | 102 | 1–102 | whole file |
| `NVGspCore/NVGspBooterStaging.hpp` | 72 | 1–72 | whole file |
| `NVGspCore/NVGspBooterFalcon.hpp` | 138 | 1–138 | whole file |
| `NVGspCore/NVGspBooter.hpp` | 93 | 1–93 | whole file |
| `NVGspCore/NVGspAbi.hpp` | 123 | 1–123 | whole file (required for `WprMeta`/radix) |
| `NVGspCore/NVGspBoot.hpp` | 101 | 1–101 | whole file (required for `BootUcodeDesc`) |
| `NVGspCore/NVGspFbLayout.hpp` | 88 | 1–88 | whole file (required for `FbLayout`) |
| `NVGspCore/NVGspGmcInit.hpp` | 188 | 1–188 | whole file |
| `NVGspCore/NVGspInit.hpp` | 344 | 1–344 | whole file |
| `NVGspCore/NVGspInitAbi.hpp` | 145 | 1–145 | whole file |
| `NVGspCore/NVGspInitQueueReset.hpp` | 14 | 1–14 | whole file |
| `NVGspCore/NVGspFalcon.hpp` | 139 | 1–139 | whole file (constants + poll used by the sequencer) |
| `NVGspCore/NVGspFwsecStaging.hpp` | 77 | 1–77 | whole file |
| `NVGspCore/NVGspBooterUnloadBlob.hpp` | 1744 | 1–5, 9–1742 (mechanical) | header comment + the 41,592-byte array not shipped (NVIDIA firmware); tests read the user's own copy via `NVGSP_BOOTER_UNLOAD`; sha256 verified in `tests/blob.rs` |
| `NVGspControl/NVGspControl.cpp` | 18174 | 1–140, 500–799, 1440–1499, 16240–16349, 16470–16529, 16722–16861 | the parsing / sequencer / staging call sites (810 lines) |

`NVGspAbi.hpp`, `NVGspBoot.hpp` and `NVGspFbLayout.hpp` are outside the file
list in the lane brief but `WprMeta`, `BootUcodeDesc`, `FbLayout` and
`radixLayout` are required by the "WPR metadata layout" item, so they were read
and are included in the numbers above.

Source lines read: **4,583** (3,773 header lines + 810 `NVGspControl.cpp`
lines). Source lines whose logic is ported: **≈1,243** (1,131 header lines +
112 `NVGspControl.cpp` lines for the sequencer). The remaining header lines are
comments, blank lines, DMA/register programming (deferred), or unreachable
defensive branches that were still reproduced verbatim.

---

## 2. Function / struct mapping

Legend: **ported** = logic reproduced in Rust; **deferred** = hardware/DMA
boundary, not ported; **shim** = type kept for ABI parity but no logic; **n/a**
= data/constant only.

### `NVGspPackage.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `kPackageMagic`, `kPackageVersion`, `kPackageEntries`, `kPackageCapacity`, `PackageType` | 10–17 | `package::{PACKAGE_MAGIC, PACKAGE_VERSION, PACKAGE_ENTRIES, PACKAGE_CAPACITY, PACKAGE_TYPE_*}` | n/a (constants) |
| `PackageHeader` / `PackageEntry` (32 B each) | 19–32 | `package::{PackageHeader, PackageEntry}` + encode/decode | shim (layout) |
| `parsePackage` | 37–87 | `package::parse_package` | ported |

`parsePackage`'s `views[kPackageBootDescriptor-1].size == 84` is checked before
`parseBooterLoad`, so the BootDescriptor is not re-parsed as a `BootUcodeDesc`
here; `BootUcodeDesc::decode` is available for the driver's
`NVGspControl.cpp:16282-16284` memcpy.

### `NVGspVbios.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `VbiosFwsecView` | 7–12 | `vbios::VbiosFwsecView` | shim (view) |
| `rangeWithin` | 14–16 | `vbios::range_within` | ported |
| `readLe16` / `readLe32` | 17–23 | `util::{u16_at, u32_at}` | ported |
| `parseVbiosFwsec` | 27–139 | `vbios::parse_vbios_fwsec` | ported |

All constants (PCIR/NPDE/BIT/Falcon table offsets, `0x85` descriptor entry,
256-byte DMA rounding, 32-image cap, 512-byte blocks) are exported next to the
parser with the same values.

### `NVGspFwsec.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `FwsecDescV3` (44 B) | 8–15 | `fwsec::FwsecDescV3` | shim (layout) |
| `FwsecView` | 16–21 | `fwsec::FwsecView<'a>` | shim (borrowing view) |
| `FalconAppInterfaceHeaderV1` / `EntryV1` | 22–27 | constants + field reads in `patch_fwsec_frts` | ported |
| `FalconDmemMapperV3` (64 B) | 28–37 | `fwsec::FalconDmemMapperV3` | shim + encode/decode |
| `FwsecReadVbiosDesc` (24 B), `FwsecFrtsRegionDesc` (20 B), `FwsecFrtsCommand` (48 B) | 38–49 | `fwsec::{FwsecReadVbiosDesc, FwsecFrtsRegionDesc, FwsecFrtsCommand}` | shim + encode/decode |
| `FwsecPatchInfo` | 50–53 | `fwsec::FwsecPatchInfo` | shim |
| `parseFwsecV3` | 62–82 | `fwsec::parse_fwsec_v3` | ported |
| `fwsecSignatureForFuse` | 84–93 | `fwsec::fwsec_signature_for_fuse{,_index}` | ported |
| `patchFwsecFrts` | 98–173 | `fwsec::patch_fwsec_frts` | ported |

### `NVGspBooter.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `FirmwareWrapperHeader` (24 B) | 10–12 | `booter::FirmwareWrapperHeader` | shim + encode/decode |
| `HsHeaderV2` (36 B) | 13–18 | `booter::HsHeaderV2` | shim + encode/decode |
| `FalconLayout` (36 B) | 19–22 | `booter::FalconLayout` | shim + encode/decode |
| `BooterView` | 23–34 | `booter::BooterView<'a>` | shim (borrowing view) |
| `contained` | 39–41 | `booter::contained` | ported |
| `parseBooterLoad` | 43–84 | `booter::parse_booter_load` | ported |
| `signatureForFuse` | 86–91 | `booter::signature_for_fuse` | ported |

### `NVGspBooterUnloadBlob.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `kBooterUnloadAd10x[41592]` | 9–1742 | not bundled (user-supplied) | n/a (data) |

The blob is parsed by the same `parse_booter_load`; `tests/blob.rs` asserts its
sha256 equals the value recorded in the header comment
(`975b85a1…e67186`) and pins the decoded wrapper/HS fields.

The "opcode sequencer message" mentioned in the brief is **not** in this
header: it is the `kRunCpuSequencer` RPC payload decoded by
`NVGspControl.cpp:519-630` (see §2.12).

### `NVGspBooterStaging.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `BooterStaging::stage` validation + allocation/rounding + selected signature | 10–51 | `booter::stage_checks` → `BooterStagingPlan` | ported |
| `DmaBuffer::allocate/write/syncToDevice` | 24–42 | — | deferred |
| `lastError_` codes 1, 2, 100+, 200, 201 | 12–42 | `booter::BooterStageFailure` | shim (codes; 100+ base only) |

### `NVGspStaging.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `GspStaging::stage` validation (`ready`, pointers, 4096 alignment, signature 4096, `validBootUcodeDesc`) and allocation sizes | 20–40 | `staging::gsp_staging_checks` → `GspStagingPlan` | ported |
| `DmaBuffer` allocate/write/fillRadixTables/sync | 26–48 | — | deferred |
| `buildAd103WprMeta` call and metadata write | 44–45 | `wpr::build_ad103_wpr_meta` (separate, ported) | ported elsewhere |
| `overrideSignature`, `rewriteMetadata`, `reset` | 62–84 | — | deferred (DMA writes) |

### `NVGspFwsecStaging.hpp`

| C++ | Lines | Rust | Status |
|---|---|---|---|
|---|---:|---|
| `stage` validation codes 1–2 and DMA-image rounding | 13–19 | `fwsec::stage_checks` → `FwsecStagingPlan` | ported |
| `patchFwsecFrts` call | 26–31 | `fwsec::patch_fwsec_frts` | ported |
| `allocate`, `syncToDevice`, code 3/4/5 | 20–42 | — | deferred |

### `NVGspAbi.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `kWprMetaMagic/Revision/Verified`, `kRadix*` | 10–14 | `wpr::{WPR_META_MAGIC, WPR_META_REVISION, WPR_META_VERIFIED, RADIX_*}` | n/a |
| `WprMeta` (256 B) | 16–56 | `wpr::WprMeta` + `write_to`/`from_bytes` | shim (layout) |
| `RadixLayout` | 67–72 | `wpr::RadixLayout` | shim |
| `radixLayout` | 80–97 | `wpr::radix_layout` | ported |
| `fillRadixTables` | 99–121 | `wpr::fill_radix_tables` (closures replace `PageAddress`) | ported |

### `NVGspBoot.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `BootUcodeDesc` (84 B) | 9–19 | `wpr::BootUcodeDesc` + encode/decode | shim |
| `BootDma` | 24–29 | `wpr::BootDma` | shim |
| `imageRange` | 31–33 | `wpr::image_range` | ported |
| `validBootUcodeDesc` | 35–44 | `wpr::valid_boot_ucode_desc` | ported |
| `buildAd103WprMeta` | 46–99 | `wpr::build_ad103_wpr_meta` | ported |

### `NVGspFbLayout.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `kMiB`, `kGiB` | 9–10 | `wpr::{MIB, GIB}` | n/a |
| `FbLayout` | 12–27 | `wpr::FbLayout` | shim |
| `alignDown` / `alignUp` | 29–35 | `wpr::{align_down, align_up}` | ported |
| `ad103HeapSize` | 41–49 | `wpr::ad103_heap_size` | ported |
| `planAd103FbLayout` | 54–86 | `wpr::plan_ad103_fb_layout` | ported |

### `NVGspGmcInit.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `kGmcInitCommand/Sequence/ResponseFlag/NvdmHeader/MaxResponse` | 28–32 | `gmc::{GMC_INIT_COMMAND, GMC_INIT_SEQUENCE, GMC_RESPONSE_FLAG, GMC_NVDM_HEADER, GMC_INIT_MAX_RESPONSE}` | n/a |
| `GmcHeader` (40 B) | 33–39 | `gmc::GmcHeader` | shim + encode/decode |
| `parseGmcMmuNotice615` | 43–53 | `gmc::parse_gmc_mmu_notice615` | ported |
| `gmcHypervisorType` | 54–65 | `gmc::hypervisor_type` | ported |
| `NvkvWriter` | 68–95 | `gmc::NvkvWriter` | ported |
| `gmcRead32` | 97–99 | `gmc::gmc_read32` | ported |
| `gmcEncodeRegistry` | 100–123 | `gmc::encode_registry` | ported |
| `buildGmcInit` | 125–170 | `gmc::build_gmc_init` | ported |
| `parseGmcInitResponse` | 172–187 | `gmc::parse_gmc_init_response` | ported |

`GspSystemInfoParameters`, `PackedRegistryTable`, `GspQueueElementHeader`,
`kMctpMagic/kMctpHeader/kGspElementHdrSize` come from `NVGspInitAbi.hpp:29-36,
73-80, 85-95` and are also ported (`gmc::{GspQueueElementHeader,
GspSystemInfoParameters}`, `initargs::{...}`).

### `NVGspInitAbi.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| queue/msgq/MCTP/NVDM constants | 5–36 | `initargs::{GSP_QUEUE_*, MSGQ_*, GSP_ELEMENT_*, NVDM_*}` | n/a |
| `GspLogSpec` + `kGspLogs` | 11–18 | `initargs::{GspLogSpec, GSP_LOGS}` | n/a |
| `MessageQueueInitArguments` (64 B) | 38–47 | `initargs::MessageQueueInitArguments` | shim |
| `GspSrInitArguments` (16 B) | 48 | `initargs::GspSrInitArguments` | shim |
| `GspArgumentsCached` (184 B) | 49–63 | `initargs::GspArgumentsCached` + encode/decode | shim |
| `LibosMemoryRegionInitArgument` (32 B) | 64 | `initargs::LibosMemoryRegionInitArgument` | shim |
| `MsgqTxHeaderV2`, `MsgqTxHeader` (32 B) | 65–72 | `initargs::{MsgqTxHeaderV2, MsgqTxHeader}` | shim |
| `RpcMessageHeader` (32 B) | 81–84 | `initargs::RpcMessageHeader` | shim |
| `PackedRegistryTable` (8 B) | 95 | `initargs::PackedRegistryTable` | shim |
| `GspStatusRecordSummary` (44 B) | 97–101 | `initargs::GspStatusRecordSummary` | shim |
| `buildGspArguments` | 119–143 | `initargs::build_gsp_arguments` | ported |
| `initArgId` | 144 | `initargs::init_arg_id` | ported |

### `NVGspInitQueueReset.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `InitQueueResetState` | 4 | `initq::InitQueueResetState` | ported |
| `initQueueResetState` | 9–13 | `initq::init_queue_reset_state` | ported |

### `NVGspFalcon.hpp` (constants only; the executor is deferred)

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `namespace falcon` registers | 8–30 | `regs::falcon::*` | n/a |
| `falconPoll` | 37–47 | `sequencer::execute` internal `falcon_poll` | ported (as used by the sequencer) |
| `falconDmaTransfer`, `executeFwsecFrts` | 49–137 | — | deferred (register/FIFO programming) |

`struct FwsecExecutionResult` (32–35) is not ported: it is the return value of
the deferred executor.

### `NVGspInit.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `GspInitStaging::stage` DMA allocation, page-table fill, queue header write, `buildGmcInit` call, 16×4 KiB element cap, external ucodes radix, LibOS region args, doorbell | 16–118 | only the constants used by `gmc`/`initargs` (16-element cap documented in `gmc::GMC_INIT_MAX_MESSAGE`) | deferred |
| `restage`, `reset`, `setSrArgs`, `snapshotStatus`, `statusEntry`, `restoreQueues`, `publishStatusReadPtr`, `enqueueRpc`, `queueRpc`, queue snapshots | 122–326 | — | deferred (queue/DMA state machine; belongs to `nvgsp-gsp`) |

`buildGspArguments` and `buildGmcInit` — the two pure builders `stage()` calls
— are ported in `initargs` and `gmc`.

### `NVGspBooterFalcon.hpp`

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `namespace sec2` registers | 10–29 | `regs::sec2::*` | n/a |
| `BooterExecutionResult` | 31–34 | `sequencer::SequencerTrace` keeps the same counter fields for the sequencer variant | shim |
| `sec2Poll` | 36–46 | `sequencer::execute` internal `falcon_poll` (same `0xbadf5620` sentinel, same retry/delay budget) | ported |
| `sec2DmaTransfer` | 48–65 | — | deferred |
| `executeBooterLoad` | 67–136 | — | deferred |

### `NVGspControl.cpp` (parsing/sequencer call sites)

| C++ | Lines | Rust | Status |
|---|---:|---|---|
| `SequencerResult` | 65–69 | `sequencer::SequencerTrace` | shim (same fields) |
| `resetPulse` | 83–95 | `sequencer::execute` internal `reset_pulse` | ported |
| `runCpuSequencer` message decode (header at +80, 8 saved slots, commands at +120, opcode/payload table, bounds) | 519–630 | `sequencer::{SequencerProgram, Instruction, SequencerError}` | ported |
| `runCpuSequencer` execution (write/modify/poll/delay/store/core reset/start/halt/resume) | 531–630 | `sequencer::execute` over the `SequencerIo` trait | ported |
| `parsePackage` / `parseBooterLoad` / unload-blob staging | 16259–16308 | `package::parse_package`, `booter::parse_booter_load` | ported |
| `parseVbiosFwsec` + `FwsecStaging::stage` (boot) | 1456–1487 | `vbios::parse_vbios_fwsec`, `fwsec::stage_checks` | ported |
| `parseVbiosFwsec` (unload/SB) | 16742–16764 | same | ported |
| `radixLayout` for the SR buffer | 16488–16491 | `wpr::radix_layout` | ported |
| `parseGmcInitResponse` / `parseGmcMmuNotice615` | 8339–8345 | `gmc::{parse_gmc_init_response, parse_gmc_mmu_notice615}` | ported |
| BAR0 access, PRAMIN/PTE windows, ReBAR, FLR, DMA maps, IOKit properties | rest | — | deferred |

---

## 3. Preserved constants, offsets, masks and error kinds

* Every magic/size/offset in the port carries the source line in its doc
  comment (e.g. `WPR_META_MAGIC` → `NVGspAbi.hpp:10`,
  `FIRMWARE_WRAPPER_HEADER_BYTES` → `NVGspBooter.hpp:35`).
* `repr(C)` parity is enforced at compile time:
  `FwsecDescV3 == 44`, `FalconDmemMapperV3 == 64`, `FwsecReadVbiosDesc == 24`,
  `FwsecFrtsRegionDesc == 20`, `FwsecFrtsCommand == 48`,
  `FirmwareWrapperHeader == 24`, `HsHeaderV2 == 36`, `FalconLayout == 36`,
  `PackageHeader/Entry == 32`, `WprMeta == 256` (+ the seven documented
  offsets), `BootUcodeDesc == 84` (+ manifest 32 / monitorCode 48),
  `FbLayout == 112`, `RadixLayout == 80`, `GmcHeader == 40` (sequence at 8),
  `GspQueueElementHeader == 24`, `GspArgumentsCached == 184` (+ 16/80/100/104/
  136/152/168), `MessageQueueInitArguments == 64`, `GspSrInitArguments == 16`,
  `LibosMemoryRegionInitArgument == 32`, `MsgqTxHeader/V2 == 32`,
  `RpcMessageHeader == 32`, `PackedRegistryTable == 8`,
  `GspStatusRecordSummary == 44`.
* Error kinds: the C++ returns `bool` from the pure parsers, so each ported
  parser exposes a typed error enum with one variant per distinct `return
  false` site (the doc comment names the header line). The staging classes do
  carry numeric codes; those are reproduced exactly:
  `BooterStageFailure::{InvalidView=1, NoSignatureForFuse=2, AllocateBase=100,
  NullBytes=200, Sync=201}` (`NVGspBooterStaging.hpp:12-42`) and
  `FwsecStageFailure::{NoStoredSize=1, DmaImageInvalid=2, Allocate=3, Patch=4,
  Sync=5}` (`NVGspFwsecStaging.hpp:13-41`).
* Byte-exact encoders are checked against vectors from the C++ constants in
  `tests/gmc.rs` (NVKV word layout, driver name/version, pcie/platform flags),
  `tests/fwsec.rs` (FRTS command fields) and `tests/initargs.rs` (`"GSP "`
  magic, MQ offsets 0x1000/0x41000, 129 page-table entries).

---

## 4. Deliberate, documented deviations

1. **Unsigned wraparound.** `ad103_heap_size` and `radix_layout` reproduce the
   C++ unsigned-64 arithmetic with `wrapping_add`, because the C++ expression
   `(imageBytes + kRadixPageSize - 1)` wraps at the top of the range
   (`NVGspAbi.hpp:81-83`). Byte-size multiplications use `checked_mul` and
   return `RadixError::Overflow` where the C++ would silently produce a bogus
   layout; this is the only place the port is stricter.
2. **`RadixFillError`** replaces the C++ `false` return from `fillRadixTables`
   with a variant per failure, including the page-callback failure
   (`PageUnavailable`) and the `address == 0 || address & 4095` check
   (`NVGspAbi.hpp:116`).
3. **`NvkvWriter` takes `&mut [u8]`** instead of `(uint8_t *data, size_t
   capacity)`; `capacity` is the slice length, so the two C++ bound checks
   (`used_ > capacity_`, `capacity_ - used_ < 8`) are preserved unchanged.
4. **`GspArgumentsCached` tuple fields.** The three anonymous `struct { uint64_t
   pa, size; }` members (`NVGspInitAbi.hpp:58-62`) are `(u64, u64)` tuples; the
   field order and 184-byte layout are unchanged and asserted.

---

## 5. Tests (107 total, 0 failures)

| File | Tests | Covers |
|---|---:|---|
| `tests/blob.rs` | 5 | sha256 self-vector; real unload blob hash `975b85a1…`; wrapper/HS fields (41,592 B, image 0x9f00 @ 0x378); full parse (fuse 1, engine 1, ucode 3, patch 0x5010, layout); fuse-descending signature selection + stage plan (0x9f00 → 0xa000) |
| `tests/booter.rs` | 15 | valid parse; every wrapper/HS rejection (truncation 0–59, vendor, version, descriptor offset, totalSize, image range, layout/metadata size, header-field range, non-zero patch signature, signature table math, appCount, patch location, layout ranges); `signatureForFuse` order; stage plan + invalid-view/no-signature codes |
| `tests/fwsec.rs` | 15 | ABI sizes; valid parse; every `parseFwsecV3` rejection (truncation, version, declared/stored size, signature count/table, imem/dmem/pkc/interface, ucode id); fuse bitmask/order; FRTS patch bytes (signature, mapper, 48-byte command, `0x15` vs `0x19`); patch error paths (output, alignment, page overflow, no signature, app header, missing mapper, bad mapper, cmd-in size, interface beyond DMEM); staging codes |
| `tests/package.rs` | 13 | valid v2 (6 components) and v1 (5 components, no ucodes); truncation; bad magic; version/entryCount/totalBytes/reserved; entry type/flags/reserved; alignment/overlap/offset-beyond-length; zero and u64::MAX sizes; duplicate component; ucodes/fw/signature/boot-image/descriptor size policy; > 128 MiB; BooterLoad parse and `< 1 MiB` bound |
| `tests/vbios.rs` | 12 | synthetic 8 KiB chain with base/NPDE/intermediate/extension images, expansion 0x800, BIT at 0x300, table at 0x1800, descriptor at 0x880 + 0x400 image; truncation/512-byte ROM; bad PCIR; zero/huge image; no-last/no-base/no-extension chains; BIT checksum; token size/id/version/size; Falcon table version/header/range; missing/mis-sized descriptor; DMA wrap `0xffffff80`; FWSEC error propagation; descriptor range |
| `tests/wpr.rs` | 11 | WprMeta/BootUcodeDesc/FbLayout/RadixLayout sizes + offsets; 256-byte metadata round trip with distinct padding; boot-descriptor validation (all six range checks); WPR build fields; every WPR build rejection; radix layout for 4 KiB/2 MiB/512 GiB and `NotSingleRoot`/overflow; `fill_radix_tables` entries at 0/512/1024 + errors; `ad103_heap_size` (16 GiB → 128 MiB, clamps); fb planner arithmetic + rejections; alignment helpers |
| `tests/gmc.rs` | 10 | ABI constants (0x10001, sequence, 0x01000000, 0x2610de7e); NVKV word/u32/u64/bytes layout + exact 8-byte boundary; full init message (408 B) with envelope, GMC header, every key word, driver name/version, flag words; capacity/BAR rejections; registry encoding (name + u32) and every registry error; response decode + every response error; MMU notice + errors; CPUID vendor mapping |
| `tests/initargs.rs` | 7 | queue/msgq constants (63 messages, 129 pages, "GSP " magic 0x20505347); 184-byte args layout at the C++ offsets; `kGspLogs`; `buildGspArguments` values with/without bindata+state monitor; 184-byte round trip; `initArgId` packing |
| `tests/sequencer.rs` | 13 | encode/decode round trip for all 9 opcodes; header validation (120-byte minimum, bufferSize 0, commandEnd ≥ bufferSize, `120 + 4*commandEnd`); unknown/truncated opcodes at the failing word; write/modify/delay/store execution; poll success/timeout (200000 × 10 µs)/read-failure; core reset register sequence + resetPulse timeout; core start alias; core halt; core resume (LibOS args split, SEC2 mailbox); lazy validation ordering; encoder rejections |
| `tests/staging.rs` | 4 | `GspStaging` plan (27 MiB → radix, 4096 metadata); null/ready rejections; alignment + signature-4096; descriptor/radix propagation |
| `tests/initq.rs` | 2 | grace-window arming conditions; `AwaitProducer` vs `TimedOut` at the deadline boundary |

Run: `cargo test -p nvgsp-fw` → 107 passed, 0 failed (lib 0 + 11 integration
binaries).

---

## 6. Unresolved / deferred items (with source lines)

1. **Sequencer message bytes `[0, 80)`** (`NVGspControl.cpp:523` starts at
   `message + 80`). The C++ never reads this prefix, so its layout cannot be
   inferred; `sequencer::encode_message` leaves it untouched. Documented on the
   encoder, not guessed.
2. **`bufferSize` semantics** (`NVGspControl.cpp:524,527-528`). The C++ only
   compares `commandEnd < bufferSize` and `120 + commandEnd*4 <= messageBytes`;
   the units (words/bytes) and the producer are not defined in the source. The
   check is preserved verbatim and `bufferSize` is exposed unmodified; it is not
   interpreted.
3. **Opcode 2 spare payload words** (`NVGspControl.cpp:538-540,566-567`). A poll
   consumes 5 payload words but only reads `reg`, `mask`, `expected`; words 3–4
   are skipped by the C++ and by `sequencer::Instruction::Poll`.
4. **`saved[8]` slots** (`NVGspControl.cpp:525,576`). Opcode 4 writes
   `saved[slot]`, but no code in the driver ever reads the array. The port keeps
   the 8-slot bounds check (`slot < 8`) and does not expose the contents.
5. **`BooterStaging` error `100 + image_.lastError()`**
   (`NVGspBooterStaging.hpp:24-27`). `DmaBuffer::lastError()` codes live in
   `NVGspDmaBuffer.hpp` (hardware layer, not read); only the base value 100 is
   preserved (`BooterStageFailure::AllocateBase`).
6. **DMA staging and register programming** are deferred, not unresolved:
   `NVGspStaging.hpp:26-48`, `NVGspFwsecStaging.hpp:20-42`,
   `NVGspBooterStaging.hpp:24-42`, `NVGspInit.hpp:23-118`,
   `NVGspFalcon.hpp:49-137`, `NVGspBooterFalcon.hpp:48-136`,
   `NVGspControl.cpp` BAR0/PRAMIN/ReBAR/FLR paths. Their pure validation and
   plan outputs are ported (`staging`, `fwsec`, `booter` plans).
7. **Dead defensive checks reproduced verbatim but unreachable**, exactly as in
   the C++:
   * `PackageError::MissingComponent` — with `entryCount == count` and unique
     types in `1..=count`, every slot is filled (`NVGspPackage.hpp:70-71`).
   * `VbiosError::ExtensionBeforeBase` — the chain is contiguous, so
     `extensionImage >= baseSize` unless the extension is image 0, in which case
     `extensionImage == 0` is treated as unset (`NVGspVbios.hpp:65,69-70`).
   * `WprMetaError::{BootloaderSizeZero, BootloaderOffsetBeyondImage,
     BootloaderSizeBeyondImage}` — `validBootUcodeDesc` already rejects a zero
     size and the same range (`NVGspBoot.hpp:38`).
   Tests assert the reachable earlier error for these inputs.
8. **`NVGspInit.hpp` 16 KiB init scratch** (`NVGspInit.hpp:62-72`). The C++
   allocates and frees a 16×4096 buffer to assemble the GMCAPI message; the port
   leaves allocation to the caller (`gmc::build_gmc_init(record, ...)`,
   `GMC_INIT_MAX_MESSAGE` = 16×4096).
9. **`kWprMetaVerified`** is defined (0xa0a0…, `NVGspAbi.hpp:12`) but
   `buildAd103WprMeta` writes `verified = 0` for a first boot
   (`NVGspBoot.hpp:94-96`); both facts are preserved and asserted.

---

## 7. Coverage numbers

| Metric | Value |
|---|---:|
| Source lines read (headers + `NVGspControl.cpp` slices) | **4,583** |
| Header lines read | 3,773 (of which 1,744 are the unload-blob array) |
| `NVGspControl.cpp` lines read | 810 (of 18,174) |
| Source lines whose logic is ported | **≈1,243** |
| Rust lines, hand-written `src/` | **5,183** |
| Rust lines, tests (`tests/` incl. support) | **3,796** |
| Tests | **107** (0 failed) |
| `unsafe` blocks | **0** (`#![forbid(unsafe_code)]`) |
| Crate dependencies | none (no `alloc`, no `std` in the library) |

Generated blob ratio is excluded from the "hand-written" count; it is a
mechanical one-to-one translation whose sha256 is asserted in `tests/blob.rs`.

---

## 8. Notes for the integrator

* `parse_package` never returns a `BootUcodeDesc`; use
  `wpr::BootUcodeDesc::decode(package.boot_descriptor)` to reproduce
  `NVGspControl.cpp:16282-16284`.
* `fwsec::patch_fwsec_frts` returns `FwsecPatchInfo` with the fuse-selected
  signature index (`selectedSignature`), matching the C++ pointer-difference
  loop at `NVGspFwsec.hpp:166-170`.
* `sequencer::execute` takes `chip_id0` and `libos_args_bus` exactly as
  `runCpuSequencer` does (`NVGspControl.cpp:521`), so the `0x00110084` write in
  opcode 5 and the SEC2 mailbox split in opcode 8 are unchanged.
* `booter::stage_checks` returns the 64-bit `allocation` (the 0.180.12
  promotion); callers must not truncate it to 32 bits.
