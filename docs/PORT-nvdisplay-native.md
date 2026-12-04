# Port: `nvdisplay-native`

Display-pipe **policy** from the macOS NVIDIA driver tree at
`C:\hw\src\drivers\nvidia-metal-drivers-macos`, reimplemented as a
dependency-free Rust crate (`crates/nvdisplay-native`).

Status: **policy ported and host-tested, NOT hardware-validated.** 82 unit
tests pass on Windows (`cargo test -p nvdisplay-native`, rustc 1.100.0, edition
2024). No function in this crate writes a register, touches VRAM, issues an AUX
transaction or an RPC, so nothing here makes a claim about what the GPU or the
panel does. The behaviours were last observed with the C++ driver on hardware;
this crate only reproduces the decisions and value construction, and the real
shim has not been written.

The C++ `NVDisplay` is an `IOFramebuffer` subclass. The base class is
deliberately **not** ported: `IOFramebuffer`, its object graph, interrupt
delivery and the IOKit property store stay in the shim behind
`FramebufferHost` / `GspPlatform`
(`crates/nvdisplay-native/src/shim.rs`).

## 1. What is in the crate

| Module | Contents |
|---|---|
| `edid` | 128/256/384-byte parser: base DTDs, established bitmap, standard timings, name/range descriptors, CTA-861 data blocks, VIC table, CTA DTDs, checksums, 0.5 Hz de-duplication, 32-entry cap, `find_detailed` |
| `modes` | Mode ids (`1`, `0x100+i`, `0x200+i`), extra-mode eligibility (8192x4320, 93400..864000 kHz, progressive, not native), list ordering with the advertised-count cap, default/preferred choice, `IODisplayModeInformation`, `IODetailedTimingInformationV2`, `IOPixelInformation`, `setDisplayMode` plan, built-in + OS-installed scaled modes (1.5667x limit, width multiple of 16, aperture) |
| `hotplug` | Register/poll/event state machine, 300 ms poll, `NoDevice` retry after 20 ms, 3-sample unplug debounce, transport-error skip, replug EDID read + notify, once-a-second EDID retry, 2 s registration retry bound, immediate unplug notify, `0x77/0x77` lock gate, "never retrain a locked link" |
| `gamma` | OS table validation, 1024-entry resample, 16-bit conversion with rounding, identity detection, 1025-entry UNORM16 LUT layout, read-first skip-identical, readback mismatch count, `GammaSession` platform flow and 16.16 scale attributes |
| `cursor` | NVRAM/probe gating, transient probe failure vs cached software fallback, core-exception fallback, 256x256 pitch-1024 packing/premultiply, `CONTROL_CURSOR` word, `W256_H256` usage-bounds read-only invariant |
| `surface` | `NVGspWindowSurface.hpp` format/pitch/raster validation and aperture bounds |
| `fallback` | Probe scores, `/options:nvdisp` gate consumption, native615 validation, GOP console aperture (incl. moved BAR1), NVFramebuffer fallback, "claimed start failure is not a fallback" |
| `shim` | `FramebufferHost` (IOFramebuffer/IOGraphics) and `GspPlatform` (`callPlatformFunction`) traits; recording mocks for tests |

`#![cfg_attr(not(test), no_std)]`, no `unsafe`, no allocation, no external
crates. Fixed-size arrays only, so the policy can be linked into the kext-side
staticlib later. The 256x256 cursor image and the 2058-dword LUT are passed in
as caller-owned buffers rather than allocated.

The BenQ PD2705U EDID fixture is copied byte for byte into
`tests/data/benq_pd2705u.edid` (from `nvgsp-display`'s embedded copy of
`C:\hw\src\tests\nvdisplay_edid_check.cpp:12-29`). The crate has **no**
dependency on `nvgsp-display`; the checksum test proves the copy.

## 2. Source map

### `NVDisplay/NVDisplayEdid.hpp` (309 lines, whole file)

| Lines | Symbol | Disposition |
|---|---|---|
| 16-60 | `kMaxTimings`, `Source`, `TimingFlags`, `Timing`, `Info` | ported (`edid::{Timing, Source, flags, Info}`) |
| 62-84 | `blockChecksumOk`, `refreshMilliHz`, `refreshFixed16` | ported |
| 86-125 | `addTiming`, `parseDtd` | ported |
| 127-150 | `parseDisplayDescriptor` | ported |
| 152-169 | `parseStandardTiming` | ported |
| 171-217 | `VicTiming`, `kVics`, `vicTiming`, `haveTiming` | ported (13 VICs) |
| 219-240 | `parseCta` | ported |
| 242-289 | `parse` | ported, with the established-timing insert described below |
| 291-305 | `findDetailed` | ported (`find_detailed`) |

### `NVDisplay/NVDisplay.cpp` (≈1,100 of 1,792 lines read)

| Lines | Symbol | Disposition |
|---|---|---|
| 62-76 | `kNVDisplayMode`, `nvModeOK` | ported (`modes::NATIVE_MODE_ID`, mode 0 alias) |
| 108-302 | class state for modes/hotplug/gamma/cursor | modelled as value types with the same fields |
| 317-337 | `probe` (`nvdisp` gate, one-shot removal) | ported (`fallback::probe_gate`) |
| 341-367 | `nativeFramebuffer615` validation | ported (`fallback::native615_valid`) |
| 369-564 | `start` (native615 vs GOP aperture, moved BAR1, `nvdisp-hz`, scaler info, encoder hold) | aperture/geometry and `nvdisp-hz` range ported; service matching, accelerator hold, `IOFramebuffer::start`, property publishing are shim |
| 566-603 | `stop`/`free` | deferred (object lifetime) |
| 605-622 | `evictIondrv` | deferred (registry policy) |
| 624-655 | `fetchEdid` | EDID source is the shim; "first valid EDID wins" documented |
| 664-749 | `parseEdid` (table + debug properties) | parse ported; property dictionaries are shim |
| 751-804 | `nativeTimingLocked`, `extraModeOKLocked`, `modeTimingLocked`, `timingForMode` | ported (`modes::{native_index, extra_mode_ok, mode_timing}`) |
| 806-827 | `saveEdidToNvram` | deferred (NVRAM cache) |
| 829-908 | `edidCallout` (register retry, cache verify, poll bound, connect interrupt) | registration retry/bound and notify policy ported (`hotplug`); thread-call plumbing is shim |
| 953-973 | `hasDDCConnect`, `getDDCBlock` | deferred (EDID serving) |
| 1008-1043 | `onHotplug`, `registerHotplug` | ported (`hotplug::{event_plug, event_unplug, on_register, register}`) |
| 1196-1217 | `pickDefaultModeLocked` | ported (`modes::default_mode`) |
| 1219-1248 | `getDisplayModeCount`, `getDisplayModes` | ported (`ModeEnv::{mode_count, fill_modes}`) |
| 1250-1332 | `getInformationForDisplayMode`, `getTimingInfoForDisplayMode` | ported (`ModeEnv::{information, timing_info}`) |
| 1336-1368 | `getPixelInformation` | ported (`ModeEnv::pixel_information`) |
| 1379-1424 | `setDisplayMode` | ported as a plan (`ModeEnv::set_mode_plan`); the `nvgsp-set-mode`/`nvgsp-scaled-mode` calls are shim |
| 1430-1507 | `addBuiltinScaled`, `scaledOK`, `scaledForMode`, `validateDetailedTiming`, `setDetailedTimings` | ported (`ScaledTable`, `scaled_ok`) |
| 1523-1569 | `nvSetPowerState`, `setDpms` | deferred (power/DPMS state machine); the platform call is exposed |
| 1571-1669 | `hwCursorAllowed`, `setCursorImage`, `setCursorState` | ported (`CursorPolicy`) |
| 1684-1723 | gamma scale attributes | ported (`GammaSession::scale`) |
| 1743-1792 | `setGammaTable` (both overloads) | ported (`GammaTable::from_os_table`, `GammaSession`) |

### `NVGspControl/NVGspControl.cpp` (≈870 of 18,174 lines read)

| Lines | Symbol | Disposition |
|---|---|---|
| 2157-2260 | `callPlatformFunction`: cursor probe/image/move/show, DPMS, gamma set/status, scaled-mode, set-mode | method names, argument roles and result shapes documented in `shim::GspPlatform`; the RPC/VRAM work is shim |
| 2357-2370 | `nvgsp-hotplug-register` | ported (`HotplugMachine::register`), arm/poll split documented |
| 4895-5006 | `gammaSet` (1025-entry LUT, read-first skip, readback mismatch) | ported (`gamma::{GammaLut, program, GammaStats}`) |
| 5030-5207 | `cursorSetup`, `cursorImage` (256x256 pitch-1024, `W256_H256`, usage-bounds read-only, 2 ms settle + exception) | policy/words ported (`cursor::*`); ctxdma/RAMHT/PIO/VRAM are shim |
| 5312-5355 | `dpSetPower` (DPCD 0x600, 10 attempts x 10 ms) | deferred (DPMS state machine); call shape exposed |
| 5505-5631 | `setMode` (validation ladder, VPLL, link budget, blank symbols, 8K surface) | **not duplicated**: `nvgsp-display` owns the method math; this crate only produces the `[u32;10]` timing word and consumes `{result, code}` |
| 6556-6587 | `deliverHotplug` (re-read EDID, retrain only when lanes are not `0x77/0x77`) | ported (`HotplugMachine::event_plug`) |
| 6589-6731 | `startHotplugPoll`, `pollDisplayHotplug` (300 ms, NoDevice-only, 20 ms retry, 3 samples, EDID retry every third poll) | ported (`HotplugMachine::poll*`, `on_edid_result`) |
| 6733-6812 | `dpAuxRead` (RM status vs transport error, `NoDevice` distinction) | the classification is ported (`LinkSample`); the RPC is shim |
| 6814-6835 | `dpLaneBytes`, `dpLaneCount` | not needed for policy; link budget stays in `nvgsp-display` |

### `NVGspControl/NVGspIsolation615.inc` (≈255 of 3,011 lines read)

| Lines | Symbol | Disposition |
|---|---|---|
| 1835-1879 | `displayEdid615` (SPECIFIC_GET_EDID_V2, publishes `NVGspControl-edid`) | the "read before notify, failure keeps pending" outcome is modelled in `hotplug`; the control RPC is shim |
| 2083-2098 | op 10 cursor registration (surface/user offset) | `cursor` constants and policy only; transport is shim |
| 2789-2860 | `displayScaledMode615` (native vs scaled, 1.5667x, width % 16, aperture) | policy ported (`modes::scaled_ok`, `ScaledTable`); push buffers/copies are shim |
| 2928-3011 | `displayCursorPosition615`, `displayCursorWrite615`, `displayCursor615` (premultiply, clear previous region, max 256) | packing and policy ported (`cursor::pack_image`, `CursorPolicy`); BAR0 writes/VRAM are shim |

### `NVFramebuffer/NVFramebuffer.cpp` (≈400 of 2,684 lines read)

| Lines | Symbol | Disposition |
|---|---|---|
| 1-170 | rationale: GOP linear surface, no modeset, no hardware cursor | documented |
| 2115-2280 | `start`: device gate, console validation, BAR1 subrange, quiet/diagnostic split | ported (`fallback::framebuffer_fallback`, `console_aperture`); HUD/probe/threads deferred |
| 2280-2330 | `stop`/`free` | deferred |
| 2387-2476 | mode API: one mode, 60 Hz, 32 bpp, `setDisplayMode` accepts only mode 1 | modelled by the `Path::GopConsole` mode table (extra EDID modes are listed by NVDisplay, not by NVFramebuffer) |
| 2486-2501 | `kIOHardwareCursorAttribute` returns 0 | documented: the fallback never uses the hardware cursor |

### Headers / plists

| File | Lines | Disposition |
|---|---|---|
| `NVGspCore/NVGspWindowSurface.hpp` | 1-31 (whole) | ported (`surface`) |
| `NVDisplay/Info.plist` | 1-61 | probe score 110000 and the `NVDA`/`IOFramebuffer` match modelled in `fallback` |
| `NVFramebuffer/Info.plist` | 1-29 | probe score 100000 modelled in `fallback` |

**Totals:** ≈3,050 source lines read; 3,402 lines of non-test Rust (including
doc comments), 2,524 lines of test code, 82 tests.

## 3. Golden vectors

All values below are asserted in the tests and derived from the fixture/rules,
not copied from a hardware run.

| Vector | Values |
|---|---|
| BenQ timing table | 31 entries = 1 base DTD + 10 established + 6 standard + 12 VIC + 2 CTA DTD; cap 32 |
| BenQ preferred/native | index 0, 3840x2160, 533.250 MHz, 4000x2222, 59.997 Hz, hsync +, vsync − |
| BenQ extra modes | mode ids `1, 0x111, 0x112, 0x113, 0x114, 0x115, 0x116, 0x11D, 0x11E` = 4K24/25/30/50, 1080p60/50, 2560x1440@59.95, 1920x2160@59.99 |
| Default-mode override | `3840x2160 -> 0x111`, `1920x2160 -> 0x11E`, `1280x720 -> 0` (native) |
| 4K `nvgsp-set-mode` words | `[533250, 3840, 160, 48, 32, 2160, 62, 3, 5, 1]` |
| 1080p60 words | `[148500, 1920, 280, 88, 44, 1080, 45, 4, 5, 3]` |
| Extra-mode ceilings | 8192x4320 inclusive; 93400 kHz inclusive; 864000 kHz exclusive; interlaced/established rejected |
| Built-in scaled modes (4K, 80 MiB) | `0x200 5120x2880`, `0x201 4608x2592`, `0x202 6016x3384`; 64 MiB drops the last |
| Scaled limits | 6016x3384 on 3840x2160 is 1.5667x (accepted); 6032 wide rejected; 5121 rejected (not %16); inset/rotate/upscale rejected |
| Hotplug debounce | first sample baseline; `NoDevice` → 20 ms retry; 3 absent samples → `ClearEdid + Notify(0)`; transport errors only increment skips |
| Hotplug retrain | event plug with `[0x77,0x77]` → `ReadEdid + Notify`, **no** retrain; `[0x77,0x76]` → `ReadEdid + Retrain + Notify` |
| Gamma endpoints | 8-bit 0/255 and 16-bit 0/0xFFFF → LUT entries 0x0000/0xFFFF; entry 1024 repeats 1023; 2058 dwords |
| Gamma resample | 3 entries → 0/1/2 boundaries at 0/256/768; 1024 entries map 1:1 |
| Gamma readback | one flipped dword → `verified=false`, `mismatch=1`, `mismatch_events=1`; identical table → `skips=1`, no second write |
| Cursor control | `(0,0) -> 0x800003CF`, `(64,64) -> 0x840403CF`, `(255,255) -> 0x8FFFF3CF`; hidden clears bit 31 |
| Cursor usage bounds | armed `0x1014` (`W256_H256`); write count stays 0 |
| Probe scores | NVDisplay 110000, NVFramebuffer 100000; no `nvdisp` → NVFramebuffer; one-shot consumed before start |
| GOP aperture | console `0x1_0000_0000` + 33,177,600 B; moved BAR1 followed by NVDisplay only |

## 4. Shim boundaries (no hardware claims)

### `GspPlatform` ↔ `callPlatformFunction` on NVGspControl

| Trait method | Platform function | Arguments / result |
|---|---|---|
| `hotplug_register` | `nvgsp-hotplug-register` | `p1 = HotplugFn`, `p2 = ref`; success if event client or poll is live |
| `cursor_probe` | `nvgsp-cursor-probe` | `displayCursor615(0)`; NotReady is transient |
| `cursor_image` | `nvgsp-cursor-image` | `p1 = 256x256 ARGB`, `p2 = w | h << 16`; includes 2 ms settle + `coreException()` |
| `cursor_move` | `nvgsp-cursor-move` | `p1 = x`, `p2 = y` |
| `cursor_show` | `nvgsp-cursor-show` | `p1 != 0` shows |
| `dpms` | `nvgsp-dpms` | `p1 != 0` = D0, null = D3 |
| `gamma_set` | `nvgsp-gamma-set` | `p1 = 3 x 1024 UNORM16`, `p2 = 1024`; includes LUT read/skip/write/readback |
| `gamma_status` | `nvgsp-gamma-status` | `p1 = UInt32[2] {verified, mismatch}` |
| `set_mode` | `nvgsp-set-mode` | `p1 = UInt32[10]`, `p2 = UInt32 *code` |
| `scaled_mode` | `nvgsp-scaled-mode` | `p1 = UInt32[2] {width, height}` |
| `set_property` | `setProperty` | diagnostics only (`NVDisplay-*`, `NVGspControl-*`) |

The `GammaStore` trait is the `NVGspControl::vramAccess` boundary inside
`gammaSet` (read/write the whole 2058-dword LUT surface; the real store chunks
it into 1024-dword transfers and owns the surface address).

### `FramebufferHost` ↔ IOFramebuffer/IOGraphics

| Trait method | IOKit call |
|---|---|
| `console_info` | `getPlatform()->getConsoleInfo(&PE_Video)` |
| `bar1` | `IOPCIDevice::getDeviceMemoryWithRegister(kIOPCIConfigBaseAddress1)` |
| `gsp_bar1` | `NVGspControl-bar1-phys` / `-bytes` properties |
| `nvram_get` / `nvram_remove` | `/options` property read / `removeProperty` |
| `set_property` | `IOService::setProperty` |
| `connect_interrupt_register` / `raise_connect_interrupt` | `registerForInterruptType(kIOFBConnectInterruptType)` and its `IOFBInterruptProc` |
| `handle_event` | `IOFramebuffer::handleEvent` |
| `sleep_ms` | `IOSleep` |

The mocks (`shim::mock::{MockGsp, MockHost, MockGammaStore}`) record calls and
inject failures; they are `#[cfg(test)]` only.

## 5. Deliberate divergences and preserved quirks

1. **Established timings.** The in-tree `NVDisplayEdid.hpp` does not parse the
   `0x23..0x25` bitmap; the newer parser recorded in `MEMORY/INDEX.md`
   (2026-11-21) lists them as nominal entries while keeping detailed-timing
   priority. This port does the same: 17 table entries, parsed after base DTDs
   and before standard timings, never `DETAILED`, de-duplicated against a
   detailed timing of the same size within 0.5 Hz. The BenQ fixture therefore
   yields 31 timings, and a 384-byte buffer with a duplicated CTA block reaches
   the 32-entry cap because CTA DTDs are appended without de-duplication (the
   C++ `parseCta` does not de-duplicate DTDs either).
2. **Identity detection is a preserved quirk.** `setGammaTable` compares every
   resampled entry with `(i*65535+511)/1023` and fails identity when the
   deviation exceeds `65535/512 = 127`. A perfect 256-entry 8-bit ramp deviates
   by 128 at `i=2`, so the C++ would also call it non-identity; only a
   1024-entry 16-bit ramp is identity by this test. The port keeps the rule and
   the test asserts the quirk rather than hiding it.
3. **Gamma buffer bounds.** The C++ entry point has no buffer length, so it
   cannot check the caller's allocation; `from_os_table` takes a slice and adds
   the check. This can only reject a table the C++ might read past the end of.
4. **No automatic NVFramebuffer fallback after a claimed start failure.**
   IOKit does not re-probe a lower-scored personality when the winner's `start`
   returns false, and `probe` has already consumed the one-shot `nvdisp`
   variable. `fallback::is_claimed_start_failure` models that; it does not
   invent a handoff the platform does not perform.
5. **`Return` has no numeric IOReturn values.** The shim maps the enum to and
   from `kIOReturn*`; the policy only distinguishes the cases the C++ branches
   on (`NoDevice` vs `NotReady`/`Busy` vs success).
6. **`SetModePlan::Scaled` is produced even for the current size.** The C++
   compares `wh` with `fWidth`/`fHeight` before calling
   `nvgsp-scaled-mode`; `ModeEnv::scaled_call_needed` exposes that comparison so
   the plan stays a pure description.
7. **Default mode can point outside the native615 list.** `pickDefaultModeLocked`
   is called at parse time and does not check `fNative615`; on the native615
   path the mode list contains scaled ids, not extra EDID ids. The port keeps
   that ordering/selection rule; `default_mode` is documented as the C++
   behaviour, not as a WindowServer-visible guarantee.
8. **VIC/native dedupe is by active size and 0.5 Hz only.** CTA DTDs are not
   de-duplicated, and a VIC repeating a CTA DTD is not folded; only a repeated
   detailed timing already in the table is. This matches `haveTiming`.
9. **Hotplug `Unlocked` carries the raw DPCD pair.** `LinkSample::Locked`
   implies `0x77/0x77`; `Unlocked` requires the caller to pass the bytes it
   read, so "don't retrain a locked link" cannot be accidentally satisfied by a
   placeholder value.
10. **No vblank/watchdog port.** The 60 Hz synthetic-vblank tick, its absolute
    deadline arithmetic and the MSI workloop delivery are deferred; see below.

## 6. Deferred (read but not ported)

- `IOFramebuffer`/`IOService` object lifetime, `start`/`stop`/`free`,
  `evictIondrv`, the 120 s accelerator hold before publishing the display.
- Vblank: `onVblank`, `deliverVbl`, the four VBL client slots, the 60 Hz
  watchdog/period (`updateVblPeriod`), `registerForInterruptType`,
  `unregisterInterrupt`, `setInterruptState`.
- Power management: `initForPM`, `maxCapabilityForDomainState`,
  `nvSetPowerState`, `setDpms` retry policy, `kConnectionPower` and the
  `handleEvent` sequence. Only the `dpms` platform call shape is exposed.
- `NVDisplay2DClient` (IOFramebuffer connect type 2), `newUserClient`.
- EDID transport: `dpReadEdid`/`displayEdid615` control RPCs, the 17-step AUX
  read plan, the NVRAM EDID cache (`nvdisp-edid`), `getDDCBlock`.
- Hotplug event-client allocation (`armHotplug` / NV01_EVENT), the
  `SYSTEM_GET_CONNECT_STATE` fallback, and the `nvgsp-reset-register` callback.
- `setMode`/`modesetHead0`/`displayScaledMode615` method programming, VPLL,
  DP link budget/watermark and the scan-out copy/flip path: these belong to
  `nvgsp-display` or to the shim, not to this policy crate.
- Gamma/OLUT surface address, ctxdma, RAMHT and the ILUT/OLUT bring-up.
- Cursor ctxdma/RAMHT slots, surface zeroing, double-buffer offsets, PIO
  submits and the BAR0 position write.
- The real kernel shim, kext wiring and **any hardware validation**. No
  hardware claim is made by this crate or by its tests.

## 7. Tests

`cargo test -p nvdisplay-native` → **82 passed, 0 failed** (Windows, rustc
1.100.0). `cargo clippy -p nvdisplay-native --all-targets` reports no warnings
for the crate (the workspace manifest's unused-dependency warnings are
pre-existing and outside this lane's files).

| Module | Tests | Focus |
|---|---:|---|
| `edid` | 12 | checksums, preferred timing, 31-entry table shape/priority, established bitmap, standard aspect codes, CTA VICs/DTDs/dedupe, base-only, bad blocks, extension cap, 32-entry cap, refresh math, corruption sweep (every byte and every length) |
| `modes` | 11 | BenQ mode-list golden/order, native+preferred/default choice, mode 0 alias, timing/pixel info, 8K/864 MHz/93.4 MHz/interlaced gates, advertised-count cap, set-mode words, native615 refusal, built-in/OS scaled modes and limits |
| `hotplug` | 18 | register via the platform boundary, bounded retry, baseline, stable, NoDevice retry, transport skips, 3-sample unplug, absent baseline, replug, EDID retry, event plug locked/unlocked, event unplug, raw lane pairs, host/platform flow, transition table |
| `gamma` | 12 | endpoints, 3-channel planes, identity quirk/tweak, 16-bit/resampling, invalid inputs, clean/skip/mismatch/write-failure/read-failure, session status and scale |
| `cursor` | 12 | gates, transient probe, image success, core-exception fallback, error fallback, conversion refusal, pre-probe refusal, control words, move/show, packing/premultiply/clear, geometry errors, usage-bounds invariant |
| `fallback` | 13 | probe order, device gate, absent-gate fallback, bad console, one-shot/persist, native615 preference/validation, moved BAR1, NVFramebuffer limitation, claimed start failure, surface handoff, boot-arg/mask helpers |
| `surface` | 4 | format list, desktop pitch, alignment/row/raster limits, aperture math |

The fixture is `tests/data/benq_pd2705u.edid` (256 bytes). Nothing in the test
suite opens a device, calls the kernel, or asserts a hardware result.
