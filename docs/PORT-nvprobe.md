# PORT - nvprobe

Rust port of the read-only diagnostics in the two macOS NVIDIA probe kexts.

- Crate: `crates/nvprobe`
- Sources (read-only):
  - `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVFBProbe\` - `NVFBProbe.cpp` (513 lines), `module.cpp` (12), `Info.plist` (26)
  - `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVMSIProbe\` - `NVMSIProbe.cpp` (49), `module.cpp` (12), `Info.plist` (64)
- Related source read for the NVRAM policy: `NVFramebuffer\NVFramebuffer.cpp` (the `nvfb-nvram` gate and beat schedule live there, not in the probe kexts)
- Verify with: `cargo test -p nvprobe` (122 tests: 77 unit, 44 integration, 1 doc test)
- Lints: `cargo clippy -p nvprobe --all-targets -- -D warnings`, `cargo fmt -p nvprobe -- --check`

Nothing in the crate links IOKit, reads hardware or writes NVRAM. Every access
goes through a trait (`PciConfig`, `BarMap`, `ProbeHardware`), so the whole
report is produced from a byte image on the Windows host.

## 1. Source map

### NVFBProbe.cpp

| Source lines | Content | Ported to |
|---:|---|---|
| 33-62 | 30 constants: register offsets, head stride, PROM base/size | `regs::*` constants |
| 64-71 | `readBar0` bounds check | `pci::read_bar32` |
| 72-80 | `writeBar0` | not ported (mutating, FWSEC only) |
| 81-90 | `Bar0Io` (`read`/`write`/`delay`) | not ported (FWSEC only) |
| 92-136 | `stageGspPackage` (NVGspCore parse/stage, property publish) | deferred; 9 keys inventoried |
| 138-153 | `GspResourceContext` / `gspResourceCallback` (kext resource load) | deferred; 4 keys inventoried |
| 156-164 | `IOService::probe` + vendor/device gate `10de:2704` | `probe::run` (`Outcome::RejectedDevice`) |
| 166-167 | `==== begin ==== vendor= device= class=` | `format::begin` |
| 169-183 | `getConsoleInfo` / `no platform expert` | `format::console_info`, `NO_PLATFORM_EXPERT` |
| 185-198 | six-BAR loop, `<== CONSOLE IS HERE` | `probe::run` + `format::bar` |
| 200-204 | BAR0 map or `BAR0 map unavailable` | `probe::run` + `format::BAR0_MAP_UNAVAILABLE` |
| 205-213 | `BOOT0`/`BOOT42`, `arch`, `impl` | `regs::BootId`, `format::boot_id` |
| 214-217 | `WPR2` + enable bit 31 | `regs::Wpr2`, `format::wpr2` |
| 218-220 | `GSP RISC-V CPUCTL` | `format::gsp_cpuctl` |
| 221-229 | `usable-FB` + VGA workspace bit 3 / offset | `regs::FramebufferGeometry`, `format::usable_framebuffer` |
| 230-236 | heads 0..3 at `+0x800`, mode bits 9:8 | `regs::head_state_offset`, `HeadState`, `format::head` |
| 237-247 | SEC2 fuse raw + version (highest bit + 1) | `regs::FuseVersion`, `format::sec2_fuse`, 2 keys |
| 248-255 | GSP ucode9 fuse raw + version (no log line) | `regs::FuseVersion`, 2 keys |
| 256-258 | `nvgspreset`, `nvgspfwsec` parsing (`== 1`) | `probe::request_gates` |
| 259-269 | `nvgspstage` + embedded package gate | `probe::request_gates` (deferred action) |
| 270-291 | `nvgspresource` request + tag/result keys | `probe::request_gates` (deferred action) |
| 292-351 | Falcon reset: BAR0 writes, 5000/200000 poll loops, identity check | deferred; 11 keys and the log line inventoried |
| 352-371 | `gspSurvey[]`, 17 offset/key pairs | `regs::GSP_SURVEY` |
| 372-376 | survey loop: property only when readable | `regs::survey`, `probe::survey_bar0` |
| 377-409 | 1 MiB PROM copy, chain walk, VBIOS publish | `rom::read_prom`, `rom::walk_chain`, 4 keys |
| 410-417 | `captured VBIOS bytes= ... images=` | `format::vbios_captured` |
| 418-478 | FWSEC: VBIOS parse, layout plan, bus mastering, FRTS execute | deferred; 20 keys and the log line inventoried |
| 479-483 | `PROM did not contain a valid PCI ROM chain` | `format::PROM_CHAIN_INVALID`, `NVFBProbe-VBIOS-valid=false` |
| 485-488 | BAR0 unavailable branch | `probe::run` |
| 490-507 | DMA mapping survey (4 KiB / 2 MiB, pages 0 and 511) | `probe::DmaSurvey` + `ProbeHardware::dma_buffer` |
| 509-513 | `cmd= ... ==== end ==== declining attachment`, `return nullptr` | `format::end`, `Outcome::Declined` |

### NVMSIProbe.cpp

| Source lines | Content | Ported to |
|---:|---|---|
| 11-14 | `super::start`, provider cast | shim boundary |
| 15-16 | `findPCICapability(0x05, &cap)` | `caps::find_capability` |
| 17-20 | `ctrl=+2`, `addr-lo=+4`, `addr-hi=+8`, `data=+12`, absent => 0 | `msi::MsiProbeSnapshot::read` |
| 21-22 | `command=configRead16(0x04)`, id `= configRead32(0)>>16` | same |
| 23-29 | seven properties with widths 32/8/16/32/32/16/16 | `MsiProbeSnapshot::properties` |
| 30-42 | `IOInterruptSpecifiers` count + 4 x 64-bit spec keys | `properties` + `decode_specifier` |
| 43-44 | `IOLog("NVMSIProbe %s: ...")` | `MsiProbeSnapshot::log_line` |
| 45 | `return true` | survey is a pure function, no attach |

### Not ported

`module.cpp` (both), `Info.plist` (both): kext registration glue. The match
keys are recorded here for the shim: NVFBProbe `0x270410DE`; NVMSIProbe
`0x270410DE` (GPU) and `0x22BB10DE` (HDAU). `NVMSIProbe` performs no vendor
or device check in code, so `nvprobe::msi` does not gate either; the provider
is expected to hand it the right function.

## 2. What the port preserves

### 2.1 Property keys and widths

86 property keys, each with the exact `setProperty` size argument:

| Prefix | Count | Examples |
|---|---:|---|
| `NVFBProbe-GSP-` | 45 | `mailbox0` (32), `package-bytes` (64), `reset-attempted` (bool) |
| `NVFBProbe-SEC2-` | 2 | `ucode3-fuse-raw`, `ucode3-fuse-version` (32) |
| `NVFBProbe-VBIOS` | 5 | blob (1 048 576 bytes), `-size`, `-standard-chain-size`, `-images` (32), `-valid` (bool) |
| `NVFBProbe-FWSEC-` | 20 | `stage-bus` (64), `frts-offset` (64), `stage-ok` (bool) |
| `NVFBProbe-DMA-` | 5 | `small-bus`/`first-bus`/`last-bus` (64), two bools |
| `NVMSIProbe-` | 9 | `cap` (8), `ctrl`/`data`/`command` (16), `spec%u` (64) |

`keys::PROPERTY_KEYS` is not hand-maintained: the fixture under
`tests/fixtures/` was generated from the C++ string literals (comment-aware),
and `tests/keys_scan.rs` fails if the fixture, the registry and the live
sources disagree in either direction. The same test checks that every runtime
key produced by a survey has a registered width.

Two behaviours are deliberately preserved even though they look wrong:

- `NVMSIProbe-vendor-device` is `configRead32(0) >> 16`, i.e. the device id
  alone. For `10de:2704` it publishes `0x2704`, not `0x27042704`.
- The MSI reads use fixed offsets. On a 32-bit MSI capability (`is_64bit == 0`)
  `+8` is the message data and `+12` is the per-vector mask, so `addr-hi` and
  `data` carry those fields. `MsiProbeSnapshot::offsets_match_spec()` reports
  the mismatch and `layout()` exposes the spec-correct offsets; the published
  values are unchanged.

### 2.2 Formatting

Every `IOLog` line has a pure formatter in `format.rs` and a byte-exact golden
in `tests/format_goldens.rs`. `format::IMPLEMENTED_TEMPLATES` is asserted to be
exactly the set of `NVFBProbe:`/`NVMSIProbe` log literals, so a formatter
cannot be added for a string the sources do not contain, and a source string
cannot lose its formatter.

C conversion details that matter: `%06x` is a minimum width (a 7-digit value
is not truncated), `%u` prints booleans as `0`/`1`, `%lu` is 64-bit on macOS,
and the end line has two spaces before `====`.

### 2.3 Register survey order

The log order is the source's: begin, console, BARs, BOOT0, WPR2, CPUCTL,
usable-FB, head0..3, SEC2 fuse, VBIOS, DMA, end. `tests/probe_survey.rs`
compares the whole vector, not individual lines.

The property order follows `setProperty` call order: SEC2 raw/version, GSP fuse
raw/version, 17 survey keys in table order, 4 VBIOS keys, 5 DMA keys (30 keys
for the reference machine).

### 2.4 Bounds policy

`readBar0` in the source is:

```c
if (!map || !value || offset > map->getLength() ||
    map->getLength() - offset < sizeof(UInt32)) return false;
```

`pci::read_bar32` reproduces both comparisons in the same order, so
`offset == len` and `offset == len - 3` fail, `offset == len - 4` succeeds, and
a huge offset cannot wrap the subtraction. A short map therefore leaves a
register absent instead of reading a neighbouring register.

The capability walk adds the checks `findPCICapability` relies on: status bit 4
must be set, the pointer must be 4-byte aligned and at least `0x40`, offsets
are visited at most once, and at most 48 entries are walked. `WalkEnd` names
the exact stop reason (`NoCapabilityList`, `BadPointer{from,value}`,
`Loop{at}`, `Limit`).

The ROM chain walk keeps the source's order: `offset + 0x1a < len`, `PCIR`
signature, `blocks != 0`, `image_bytes <= len - offset`, LAST bit, 32 images.
A 1 MiB copy is only attempted when the map is at least `0x300000 + 0x100000`
bytes; otherwise no VBIOS property is published at all (not even `-valid=false`,
which matches the source's nested `if`).

## 3. Capability walk and MSI report

The walk returns first-match offsets, so `NVMSIProbe` and a future MSI-X
consumer share one implementation. Synthetic cases covered:

| Config space | Result |
|---|---|
| status bit 4, ptr `0x50`, cap `05` | `EndOfList`, entry `0x50`, MSI found |
| ptr `0x60`, cap `11` (MSI-X) | MSI-X found, MSI absent, report publishes zeros |
| status bit 4 clear | `NoCapabilityList`, nothing read |
| ptr `0x00` | `EndOfList` |
| `0x50 -> 0x60 -> 0x50` | `Loop{at:0x50}`, both entries recorded |
| cap next = own offset | `Loop`, one entry |
| next `0x10` (< 0x40) | `BadPointer{from:0x50,value:0x10}` |
| next `0x4e` (unaligned) | `BadPointer` |
| 48-entry cycle | `Limit` (cap wins over the loop check) |
| 64-byte image, `0x34` reads `0xff` | `BadPointer{from:0x34,value:0xff}` |

Decoding beyond the raw words: `MsiControl` (enable, MMC, MME, 64-bit, PVMC,
pending, `1 << mmc` vectors, `mme > mmc` flag, mask offset), `MsixControl`
(enable, function mask, table size), `BirOffset`, `MsixTableEntry` (address,
data, mask bit), `msi_masked_vectors` (clipped to the requested vector count),
`msix_vector_masked`.

## 4. NVRAM gating and rate limiting

This is **not** in the two probe sources: `NVFBProbe` and `NVMSIProbe` only set
IOKit properties. The gate belongs to `NVFramebuffer.cpp` and is modelled in
`nvram.rs` because the persistent channel is what makes a headless survey
readable after a reset.

Gate, verbatim semantics:

```text
fNvram   = PE_parse_boot_argn("nvfb-nvram") && value;   // non-zero enables
fProbe   = PE_parse_boot_argn("nvfb-probe") && value;
fDiag    = PE_parse_boot_argn("nvfb-diag")  && value;
if (!fNvram)        delete all 13 variables;
else if (!fProbe)   delete the 8 heavy-probe variables;
put():              if (!fNvram) return false;          // never writes
```

Rate limits replicated:

| Rule | Value |
|---|---:|
| diagnostic beat spacing / count | 30 s, 20 beats |
| quiet console tick / stop | 1 s, 600 beats |
| process-list writes / mount writes | 4 / 2 |
| trace flushes / selector slots | 8 / 24 |
| event coalescing | 1 000 ms |
| largest variable | 2 000 bytes |

Beat index semantics: `1` writes mounts, `2/4/6/10` write processes+mounts,
`2` also runs the PCI/storage probe, `6` also captures dmesg. `beat 0` is
written once at start only in the quiet build; the diagnostic build starts at
beat 1. Quiet beats never write NVRAM (0.23.0 showed the writing thread stops
returning after a handful of writes).

The variable lists are checked against `NVFramebuffer.cpp` when the source
export is present (`tests/keys_scan.rs::nvram_variables_still_exist_in_nvframebuffer`).

## 5. Coverage ledger

| Unit | Status |
|---|---|
| `readBar0` | ported + tested |
| BAR enumeration, console match | ported + tested |
| `BOOT0`/`WPR2`/`CPUCTL`/`usable-FB`/heads/fuses | ported + tested |
| `gspSurvey[]` + property publication | ported + tested |
| PROM copy, ROM chain, VBIOS properties | ported + tested |
| DMA mapping survey | ported + trait boundary + tested |
| vendor/device gate | ported + tested |
| `nvgsp*` boot-argument gating and "attempted once" latches | ported + tested (actions deferred) |
| `writeBar0`, `Bar0Io` | deferred (FWSEC only) |
| Falcon reset block | deferred |
| FWSEC block | deferred |
| `stageGspPackage` | deferred |
| `gspResourceCallback` / `OSKextRequestResource` | deferred |
| capability walk + MSI/MSI-X decode | ported + tested |
| `NVMSIProbe` keys, specifiers, log | ported + tested |
| `module.cpp`, `Info.plist` | not ported (kext glue) |
| NVRAM gate + beat schedule (`NVFramebuffer.cpp`) | ported + tested (store itself behind no trait) |

Rough line split of `NVFBProbe.cpp` (513 lines): about 310 lines are the
read-only survey, the boot-argument gate and the reporting, and are ported;
about 200 lines are the mutating paths (reset, FWSEC, `writeBar0`, `Bar0Io`)
plus the package/resource loaders, and are deferred. The remainder is comments
and IOKit glue.

Deferral reasons are explicit in `probe.rs` (`DEFER_RESET`, `DEFER_FWSEC`,
`DEFER_STAGE`, `DEFER_RESOURCE`) and surface as `GateOutcome::Deferred(reason)`
in the report. No deferred path returns a success value.

## 6. Divergences from the source

1. `BarInfo::holds` treats a window whose end overflows the address space as
   extending to the top; the C++ `start + len` would wrap. Real BARs never
   overflow, and the saturating behaviour is the only sane reading of a
   hostile synthetic descriptor.
2. `MsiProbeSnapshot::specifiers` distinguishes "property absent" (`None`)
   from "empty array" (`Some(vec![])`), because the source publishes
   `spec-count = 0` for an empty array. A test pins both.
3. A failed BAR read inside the PROM copy leaves zeros, matching the source's
   uninitialised-then-partially-written buffer; the length gate makes the case
   unreachable, and it is documented instead of being turned into an error.
   `rom::walk_chain` bounds the loop by the buffer it was given rather than by
   the 1 MiB constant, so a short synthetic image cannot be read out of
   bounds; the source would read past it.
4. `MsiProbeSnapshot::vendor_device` keeps the source's shift; the name is
   misleading and the doc comment says so.
5. The DMA boundary returns `DmaBufferInfo { bus_address, page_buses }`
   instead of reproducing `nvgsp::DmaBuffer`; only page 0 and page 511 are
   consulted, as in the source.
6. `NvfbProbe` has no attach path at all: the only outcomes are
   `RejectedDevice` and `Declined`, because the kext returns `nullptr` in both.

## 7. Deferred work

- **Falcon reset**: writes `kGspFalconEngine`, polls `hwcfg2` bit 12 up to
  5000 x 10 ms, flips RISC-V BCR and waits for bit 0 up to 200000 x 10 ms,
  then checks the RM identity. Needs a write-capable BAR trait and a delay
  boundary; the 11 property keys, their widths and the log line are already
  inventoried.
- **FWSEC**: depends on `NVGspCore` `parseVbiosFwsec`, `planAd103FbLayout` and
  `executeFwsecFrts`, plus bus-master toggling. 20 keys and the log line are
  inventoried.
- **GSP package staging / kext resource load**: depends on `NVGspCore`
  staging and the `OSKextRequestResource` callback; 9 + 4 keys inventoried.
- **Real NVRAM store**: `NvramPolicy` decides, but the actual
  `PEWriteNVRAMProperty`/`PERemoveNVRAMProperty` calls and the
  `nvfb-trace`/`nvfb-beat`/`nvfb-ps` payload builders are not ported.
- **PCI/storage snapshots (`nvfb-pci0..4`, `nvfb-stor`)**: these are built in
  `NVFramebuffer.cpp`, not in the probe kexts. This crate models only their
  names, the delete policy and the beat that triggers them; the registry walk
  over `IOPCIDevice`/`IOMedia` is out of scope for this lane.
- **Shim**: a userspace or kext-side adapter that implements `ProbeHardware`
  over `IOPCIDevice` and publishes the returned `PropertyBag` as IOKit
  properties. Not written; this lane is host-only.
- `docs/COVERAGE.md` was not edited because this lane is limited to
  `crates/nvprobe/**` and this file. The ledger above is the input for it.

## 8. Tests

| File | Tests | Covers |
|---|---:|---|
| `src/*` unit tests | 77 | decoders, bounds, budgets, per-module behaviour |
| `tests/capability_chain.rs` | 12 | MSI at 0x50, MSI-X, absent list, two loops, bad pointers, 48-entry cap, duplicate ids, short image |
| `tests/msi_probe.rs` | 6 | exact key set/order/widths, specifier count and cap at 4, log golden, absent capability |
| `tests/format_goldens.rs` | 3 | every log line byte-exact, captured-value round trip, template/registry closure |
| `tests/keys_scan.rs` | 11 | fixture <-> registry <-> live sources, no invented keys, widths, boot args, NVRAM variables, format strings |
| `tests/probe_survey.rs` | 12 | full 16-line golden log, 30-key property set, width agreement, VBIOS blob, invalid/short/missing BAR0, deferred gates, rejection |
| doctest | 1 | `regs::survey` + `ConfigSpace` |

Regenerating the fixtures: extract the literals from the two `.cpp` files with
the comment-aware extractor in `tests/keys_scan.rs` (same algorithm as the
generator), write them sorted, then run `cargo fmt -p nvprobe`. The
`committed_fixture_matches_the_live_sources` test fails until the fixture and
the registry agree.

## 9. Unresolved

- The deferred mutating paths are untested on hardware by design; their
  decisions are tested, their side effects are not.
- The shim's property publication (including the 1 MiB `NVFBProbe-VBIOS`
  `OSData`) has no implementation or runtime check.
- `NVMSIProbe`'s behaviour for a non-`OSData` element inside
  `IOInterruptSpecifiers` (the loop skips it but `spec-count` counts it) is
  modelled as `Vec<Vec<u8>>`, so that element shape cannot be represented.
  Real arrays only contain `OSData`.
- The `0x22BB10DE` HDAU personality is recorded here but has no dedicated
  test; the MSI code is device-agnostic.
- Whether the source's fixed `+4/+8/+12` MSI reads were intentional for
  32-bit capabilities is unknown; the port preserves them and flags the
  mismatch instead of guessing.
