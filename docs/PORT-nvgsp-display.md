# Port: `nvgsp-display`

Pure display logic from the macOS NVIDIA driver tree at
`C:\hw\src\drivers\nvidia-metal-drivers-macos`, reimplemented as a
dependency-free Rust crate (`crates/nvgsp-display`).

Status: **ported and host-tested, NOT hardware-validated.** 80 unit tests pass
on Windows (`cargo test -p nvgsp-display`, rustc 1.100.0, edition 2024). Nothing
in this crate programs a register, writes VRAM or issues an RPC, so it makes no
claim about what the GPU does with these values. The methods it computes
(`modesetHead0`, `olutSetup`, `gammaSet`, `cursorImage`, GPU DPMS) were last
verified on hardware by the C++ driver, not by this port.

## 1. What is in the crate

| Module | Contents |
|---|---|
| `mode` | Mode validation ladder, per-field 16-bit packing, raster/sync/blank/minFrameIdle math, polarity, DP link budget, VPLL feasibility + programming values, SST watermark/blank symbols, private scan-out pitch limits, scan-out surface validation |
| `edid` | 128/256/384-byte EDID parser: base DTDs, established timings, standard timings, display descriptors, CTA-861 data blocks + VIC table + CTA DTDs, checksums, dedupe, `find_detailed` |
| `dp` | LINK_BW/LANE_COUNT decoding with the HBR2 fallback, training-data word, DPCD 0x202 lane status (0x77 gate), DPCD 0x600 power values, AUX command ids, EDID read plan, retry policy |
| `gamma` | 1025-entry UNORM16 LUT builder (identity + 3-plane table with the `(i*(count-1)+511)/1023` quantiser), 2058-dword layout, native/legacy surface address |
| `cursor` | 64x64 ARGB → 256x256 pitch-1024 packing/unpacking, control word, hotspot masking, double-buffer offsets, move word, upload chunk plan, test image |
| `ramht` | 10-bit XOR hash, RAMHT entry words (plain / chid / hClient slot forms), four-word ctxdma descriptors |
| `params` | Typed 48-byte AUX block, 0x54-byte DP stream block, 2048-byte IMP block, head/window method values, method headers, window formats and composition constants |

`#![cfg_attr(not(test), no_std)]`, no `unsafe`, no allocation, no external
crates. Every array is fixed-size, so the same code can be linked into the
kernel-side staticlib later.

## 2. Source map

### `NVGspControl/NVGspControl.cpp` (display paths)

| Lines | Symbol | Disposition |
|---|---|---|
| 2888-2890 | `kCursorCtxdma` / `kOlutCtxdma` / `kIlutCtxdma` | ported (`gamma::*_CTX_DMA`) |
| 4854-4893 | `olutSetup` | LUT image + ctxdma address math ported (`gamma::GammaLut::identity`, `ramht::*`); `vramAccess`, `praminWriteWords` are hardware boundary |
| 4895-5006 | `gammaSet` | plan builder + quantiser ported (`gamma::GammaLut::from_rgb_planes`, `gamma_index`, `lut_surface`); upload, readback compare, `gamma-skips/sets` diagnostics are hardware boundary |
| 5008-5028 | `ilutSetup` | entry/hash math ported (`ramht::entry_word_for_chid`, `chid_slot`); writes hardware boundary |
| 5030-5135 | `cursorSetup` | geometry, ctxdma span, usage-bounds constant, RAMHT slot plan ported; PIO channel alloc, zeroing upload, foreign-entry policy are hardware boundary |
| 5137-5207 | `cursorImage` | packing, control word, offsets, alpha word ported; submit/exception handling is hardware boundary |
| 5209-5234 | `cursorShow` | control enable/disable word ported (`cursor::control_for`) |
| 5236-5253 | `cursorTest` | border test image ported (`cursor::border_test_image`) |
| 5255-5281 | `cursorMove` | position word ported (`cursor::move_word`); PIO wait/write is hardware boundary |
| 5312-5355 | `dpSetPower` | DPCD 0x600 value + attempt policy ported (`dp::set_power_value`, `dp::retry::SET_POWER_*`) |
| 5383-5503 | `impCheckHead0` | fixed `kImp` table and mode overrides ported (`params::IMP_FIXED`, `params::ImpParams`) |
| 5505-5631 | `setMode` | validation ladder, method math, link budget, VPLL check, blank symbols, big-surface pitch/limits ported (`mode::validate`, `mode::vpll`); surface alloc/free, `memAlloc`, property publishing, rollback are hardware boundary |
| 5633-5974 | `modesetHead0` | snapshot method override values ported (`params::mode_method`), VPLL programming values (`mode::vpll`), stream block (`params::StreamParams`), `kHeadAddrs`-driven sequence, BAR0 snapshot/cache, core UPDATE, IMP call, window flip, verification are hardware boundary |
| 6556-6587 | `deliverHotplug` | DPCD 0x202 `0x77/0x77` gate ported (`dp::lanes_trained`) |
| 6589-6731 | `startHotplugPoll` / `pollDisplayHotplug` | presence/debounce policy (NoDevice only, 3 samples, 300 ms) documented; the 0x77 gate and retry policy are exposed in `dp`; the poller itself is driver infrastructure |
| 6733-6812 | `dpAuxRead` | request layout (`params::AuxParams::dpcd_read`), size encoding, 5x5 ms retry policy ported; `userRpc` is hardware boundary |
| 6814-6835 | `dpLaneBytes` / `dpLaneCount` / `dpTrainingData` | ported (`dp::lane_rate_bps`, `dp::lane_count`, `dp::training_data`, `dp::Dpcd`) |
| 6836-6875 | `dpReadEdid` | 17-step plan, per-step command/size/destination, `>= 128 bytes` accept rule, the `step >= 12` partial-read rule ported (`dp::edid_read_plan`, `dp::edid_partial_read_allowed`) |
| 6894-6935 | `flipWindowLocked` (method block) | window composition bypass/blend values, ILUT control, usage bounds ported (`params::WINDOW_*`); PB writes are hardware boundary |

≈1,456 lines of `NVGspControl.cpp` read for these paths.

### `NVDisplay/`

| File | Lines | Disposition |
|---|---:|---|
| `NVDisplayEdid.hpp` | whole file (285 non-empty lines) | fully ported (`edid`): `blockChecksumOk`, `refreshMilliHz`, `refreshFixed16`, `parseDtd`, `parseDisplayDescriptor`, `parseStandardTiming`, `kVics`/`vicTiming`, `haveTiming`, `parseCta`, `parse`, `findDetailed` |
| `NVDisplay.cpp` | 664-804 | `parseEdid`, `nativeTimingLocked`, `extraModeOKLocked`, `modeTimingLocked`, `timingForMode`: the **timing table + find-by-size** semantics are ported; the IOKit property publishing, NVRAM EDID cache, scaled modes and `pickDefaultModeLocked` are not |
| `NVDisplay.cpp` | 1375-1424 | `setDisplayMode`'s 10-word `tv[10]` construction and the mode/depth bookkeeping: the word mapping is ported (`mode::ModeRequest::from_edid`), the `gspCall("nvgsp-set-mode")` is hardware boundary |

### Headers and fixtures

| File | Lines | Disposition |
|---|---:|---|
| `NVGspCore/NVGspWindowSurface.hpp` | 1-31 (whole file) | ported (`params::window_format_valid`, `mode::window_surface_valid`) |
| `NVGspControl/NVGspControl.hpp` | 299-301, 452, 478, 786-798, 891-918 | constants ported: `dpcd_[48]`, `kMaxAllocBytes = 4 GiB`, `kDesktopSurface{16384,3840,2160,0xCF}`, `kMaxScanoutWidth/Height = 8192/4320`, `WindowSurface`, `HeadMode` |
| `tests/nvdisplay_edid_check.cpp` | 12-29, 70-120 | source of the 256-byte BenQ PD2705U fixture and of the expected timing values |

**Totals:** ≈2,070 source lines read; ≈2,040 lines of non-test Rust in this crate
(code only, excluding 645 doc-comment lines and 223 blank lines), 1,587 lines of
test code, 80 tests.

## 3. Golden vectors (hand-computed, not copied from the C++ run)

All values below are derived in the test file from the formulas and asserted
exactly.

| Vector | Values |
|---|---|
| 4K60 mode (BenQ preferred DTD) | `rasterSize=0x08AE0FA0`, `syncEnd=0x0004001F`, `blankEnd=0x003A006F`, `blankStart=0x08AA0F6F`, `minFrameIdle=0x0003003B`, `polarity=8`, `hBlankSym=584`, `vBlankSym=15379` |
| 1080p60 mode (VIC 16) | `rasterSize=0x04650898`, `syncEnd=0x0004002B`, `blankEnd=0x002800BF`, `blankStart=0x0460083F`, `minFrameIdle=0x00040029`, `polarity=0`, `hBlankSym=3891`, `vBlankSym=27332` |
| 1366-wide mode (steer ≠ 0) | `blankBits=288+60=348`, `rasterSize=0x031E05F8`, `syncEnd=0x0004001F`, `blankEnd=0x001A0089`, `blankStart=0x031A05DF`, `minFrameIdle=0x0003001B`, `polarity=12`, `hBlankSym=3233`, `vBlankSym=28628` |
| `minHBlank` | 4K60 HBR2x4 → 14; 1080p60 → 12; link 0 → `u32::MAX` |
| VPLL 4K60 | `P=3`, VCO 1.59975 GHz, `N=59`, `fN=-2048`, `ef04=0x00433B01` |
| VPLL 1080p60 | `P=10`, VCO 1.485 GHz, `N=55`, `fN=-4096`, `ef04=0x004A3701` |
| VPLL 100 MHz | `P=14` (VCO 1.4 GHz exactly), `N=51`, `fN=2882`, `ef04=0x004E3301` |
| LUT identity | entry 0 → `0x0000`, 512 → `0x8000`, 1023 → `0xFFBF`, 1024 → `0xFFFF`; 2058 dwords; header 8 dwords |
| Gamma quantiser | `count=1024` → `j=i` for i<1024; `count=3` → `0,0,0` for i≤255 / `1` for 256..767 / `2` for ≥768 |
| Cursor control | hotspot (0,0) → `0x800003CF`; (64,64) → `0x840403CF`; (255,255) → `0x8FFFF3CF`; hidden = `& 0x7FFFFFFF` |
| Cursor offsets | buffer 0 → 0, buffer 1 → `0x400`; surfaces `base+0` / `base+0x40000` |
| RAMHT hash | `hash10(0xc0d0d006)=60`, `0xc0d0d007=61`, `0xc0d0d002=56` |
| ctxdma words | OLUT: `[5, 0x3DE0021, 0, 0x3DE0050]`; cursor `[5, 0xFF000, 0, 0xFF7FF]` |
| IMP defaults | pclk 533250 kHz, 4000x2222, blank start 3951/2218, ends 111/58 — identical to the computed 4K60 mode |

## 4. Deliberate divergences and preserved quirks

1. **Established timings.** The in-tree `NVDisplayEdid.hpp` does not parse the
   0x23-0x25 bitmap; the newer parser recorded in `MEMORY/INDEX.md`
   (2026-11-21) "lists base established timings as nominal, preserving detailed
   timing priority and deduplicating". This port implements that: 17 table
   entries (EDID 1.4, bit 6:0 of 0x25 reserved and ignored), parsed after the
   base DTDs and before the standard timings, marked `Source::Established`,
   never `DETAILED`, deduplicated against an existing detailed timing of the
   same size within 0.5 Hz. The BenQ EDID therefore yields 31 timings
   (1 base DTD + 10 established + 6 standard + 12 VIC + 2 CTA DTD), just under
   the 32-entry cap.
2. **Unreachable-but-kept checks.** `MinFrameIdle` and `TotalTooLarge` cannot
   fire after the earlier gates: with `vSyncOffset + vSyncWidth < vBlank` the
   lead is at least 2 and `vTotal >= lead + vActive`; and the active/blank caps
   bound the totals at 40960 x 37088, far below 0x10000. `PixelClockTooLarge`
   needs a link faster than any DPCD rate. All three are preserved for parity
   with the C++ and documented as defensive; the tests assert the reachable
   errors only.
3. **`RBR2` naming.** The C++ comment calls 0x0a "RBR2" and 0x14 "HBR2"; the DP
   spec names 0x0a *HBR*. Constants keep the C++ names and values, with the
   spec name in the doc comment.
4. **`Source::Established = 4`** extends the C++ enum (0..3). The existing
   discriminant values are unchanged.
5. **`preferred` is `Option<usize>`** instead of `int32_t -1`; `find_detailed`
   behaviour is identical.
6. **`dpcd_` fallbacks** are preserved exactly: an unread mirror (all zero)
   means HBR2 x4 and `trainingData() == 0x1404`.
7. **No-write invariants are encoded as constants, not actions:** cursor usage
   bounds `0x1014` is exposed but never rewritten (writing it tore the head
   down on 7 Nov); OLUT is off unless `mode.olut` is set *and* the NVRAM opt-in
   is passed; OCSC is written `0` unless the whole matrix is programmed.
8. **Blank-symbol math is the C++ simplification:** 4 lanes, enhanced framing,
   30 bpp, fixed `blankBits = 288 + steer`, and the truncated chain
   `bits*100000/32*pclk/link/100000 + 12`. It is a port, not an independent
   derivation from `dp_watermark.cpp`.

## 5. What stays in the shim (hardware boundary)

- `userRpc` / `buildControl615` / `decodeControlReply615` transport, including
  the native615 busy admission and the 0xffffffff result paths.
- AUX transactions (`NV0073_CTRL_CMD_DP_AUXCH_CTRL` 0x731341) and their reply
  layout (status @92, bytes-done @140, reply @144, data @124).
- `vramAccess`, BAR0 mappings, PRAMIN/RAMHT writes, `praminWriteWords`,
  the foreign-entry guard in the cursor RAMHT loop (needs live reads).
- `memAlloc`/`memFree`, `submitCore`, `coreUnstick`, `coreException`,
  `flipWindowLocked`'s PIO/PB path, cursor PIO.
- `setProperty` diagnostics, `vpllCache_`/`headCache_` snapshots, S3 paths.
- EDID NVRAM cache, scaled ("looks like") modes, `pickDefaultModeLocked`,
  hotplug poller/thread call.
- `NVDisplay`'s `extraModeOKLocked` limits (8192x4320, 93400..864000 kHz) are
  documented here but not ported: they are policy on top of the parser.

## 6. Tests (80)

| Module | Tests | Covers |
|---|---:|---|
| `dp` | 9 | rate ladder incl. out-of-range, lane clamp, training word, DPCD mirror, 0x77 gate, D0/D3, EDID read plan (17 steps → 256 bytes), retry constants |
| `edid` | 18 | BenQ fixture checksums + preferred timing + table shape + CTA/VIC dedupe, base-only buffer, bad extension checksum, bad base checksum, header/length gates, refresh math (milli-Hz and 16.16, interlaced), DTD encoder/decoder round trip, standard-timing quirk, established bitmap, established-vs-DTD priority, name/range descriptors, 384-byte two-extension parse, 32-entry cap, CTA edge cases, corruption sweep |
| `mode` | 21 | word round trip, EDID→words, three VPLL goldens, VPLL boundaries, three full mode goldens (incl. steer), `minHBlank`, validation order, link budget isolation, defensive pclk limit, VPLL-infeasible, min-blank, boundary width, private surface pitch/limits, scan-out validation, DPCD-derived link |
| `gamma` | 9 | geometry, identity endpoints/midpoint/monotonicity, word layout, quantiser formula, 3-plane endpoints, plane separation, argument checks, byte image, surface addresses |
| `cursor` | 9 | packing round trip, hardware pitch placement, dirty-output zeroing, size errors, control/hotspot goldens, buffer offsets, move word, chunk plan, test image |
| `ramht` | 5 | hash goldens, OLUT/ILUT/cursor slots, ctxdma descriptors |
| `params` | 9 | method headers, head method values, OLUT/cursor/OCSC methods, AUX layouts, power/EDID commands, stream block, IMP defaults vs computed 4K60, IMP cursor size, window constants |

## 7. Fixture provenance

The 256-byte BenQ PD2705U EDID is copied byte for byte from
`C:\hw\src\tests\nvdisplay_edid_check.cpp:12-29`, whose comment identifies it as
the capture NVGspControl read over DP AUX. The embedded copy is **not** trusted
blindly: `benq_fixture_checksums_are_zero` asserts that both 128-byte blocks sum
to zero, so a transcription error fails the build. It is a test fixture only;
no live capture was taken in this session.

## 8. Unresolved

1. **No hardware run.** The port has not driven a modeset, LUT, cursor or AUX
   transaction. Whether the computed method words produce the same picture is
   unproven here; the reference remains the C++ driver's last verified session.
2. **Blank symbols / watermark** are the C++'s fixed 30 bpp 4-lane
   simplification, not a general model. DSC, YCbCr and other bpp values are not
   modelled (the C++ does not model them either).
3. **Established-timing ordering** (after DTDs, before standard) is a decision
   documented above; the newer in-tree parser it mirrors is not present in this
   source export, so the exact upstream order could not be checked.
4. **Unreachable guards** (`MinFrameIdle`, `TotalTooLarge`,
   `PixelClockTooLarge`) cannot be exercised through `validate`; they are
   compiled in and documented, not tested.
5. **`docs/COVERAGE.md` was not updated** (this lane may only write
   `crates/nvgsp-display/**` and this file). The row is:
   `nvgsp-display | NVGspControl.cpp display sections, NVDisplay/, NVGspWindowSurface.hpp | 2070 | 2040 | 80 | ported (host-tested)`.
6. **`cargo fmt`/`clippy` cleanliness** holds for this crate; the workspace-level
   "unused workspace dependency" warnings (`bitflags`, `thiserror`, `tracing`,
   `zerocopy`) come from the root `Cargo.toml` and are out of this lane's scope.
7. **Other lanes' crates appear concurrently under `crates/`**; a workspace-wide
   `cargo test` can transiently fail to load a member that is still being
   written. `cargo test -p nvgsp-display` was re-run to green afterwards.
