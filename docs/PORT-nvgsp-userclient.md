# PORT: nvgsp-userclient

Pure, hardware-free model of the `IOAccelNVGspUserClient` ABI boundary:
the external-method selector table, the privilege and reset-generation gates,
every per-handler argument rule, `clientMemoryForType`, and the container /
staging half of the GSP package path.

- Crate: `crates/nvgsp-userclient`
- Sources (read-only): `C:\hw\src\drivers\nvidia-metal-drivers-macos`
  - `NVGspControl/NVGspControlUserClient.cpp` (958 lines, all of it)
  - `NVGspControl/NVGspControl.hpp` (declarations, `resetGeneration`, `resetBusy`, `kMaxMem`)
  - `NVGspControl/NVGspControl.cpp` (`stagePackage`, `memUserDescriptor`, `ownChannelAuto`, reset generation)
  - `NVGspCore/NVGspPackage.hpp` (`parsePackage`)
  - `NVGspCore/NVGspClientGr615.hpp` (`kClientAllocs615`)
  - `NVGspCore/NVGspComputePacket615.hpp` (`sizeof(ComputeResult615)`)
- Host: Windows 11 Pro x86_64, rustc 1.100.0, edition 2024.
- Verification: `cargo test -p nvgsp-userclient` -> **85 passed, 0 failed**;
  `cargo clippy -p nvgsp-userclient --all-targets` -> no warnings from this crate.
- No dependencies, no `unsafe` (`#![forbid(unsafe_code)]`), no IOKit, no allocation,
  no MMIO, no RPC, no hardware.

The crate answers one question for one call: *may the handler run, and if so,
what exactly will it copy or write?* `ClientState::evaluate(&Call)` returns
`Decision::Allowed(Allowed { dispatch, handler, plan })` or
`Decision::Denied(Denied { selector, code, rule })` before any handler body
executes. The C++ driver bodies, IOKit object lifetime and the `super::externalMethod`
call itself are out of scope; see section 8.

---

## 1. Source map

| Source | Lines | Rust | Status |
|---|---|---|---|
| `NVGspControlUserClient.cpp` `initWithTask` (privilege capture) | 9-19 | `gate::Privilege`, `ADMIN_PRIVILEGE_KEY` | full |
| `start` (generation snapshot, `noteGpuBusy`) | 21-34 | `gate::ClientState` fields | state only |
| `ensurePackage` (lazy 128 MiB package) | 37-44 | `package::PACKAGE_CAPACITY`, `memory::Package` | decision only |
| `stop` / `clientClose` teardown ordering | 46-72 | - | not modelled (lifetime) |
| `clientMemoryForType` | 74-121 | `memory` | full |
| `commit` | 123-133 | `rules` + `package` | full |
| `boot`, `status`, `setFlags`, `flip` | 135-168 | `rules` | full |
| `submit` (selectors 5 GR / 6 CE) | 170-202 | `rules` (`Effect::SubmitGr/SubmitCe`) | full |
| `ping`, `peek`, `poke` | 204-235 | `rules` | full |
| `rpc` | 237-260 | `rules` (incl. handler generation recheck) | full |
| `vram`, `core`, `gsplog` | 262-314 | `rules` | full |
| `modeset`, `modesetLight`, `srcycle`, `setMode`, `cursorTest`, `grStateOwner` | 316-380 | `rules` | full |
| `generationStatus` | 382-388 | `gate::ClientState::generation_status` | full |
| `externalMethod` (table, bounds, admin, generation, auto channel) | 390-497 | `table`, `gate`, `rules` | full |
| `submitAsync`, `fenceWait`, `gpuReset`, `vaBind`, `execSegments` | 501-578 | `rules` | full |
| `memAlloc`, `memAdopt`, `memFree` | 580-618 | `rules` | full (task identity passed in) |
| `diagnosticVramReserve`, `nativeRuntime615`, `nativeIsolation615` | 620-653 | `rules` | full |
| `nativeClient615` (incl. op 6 detile) | 655-680 | `rules` | full |
| `nativeClientMemory615`, `nativeClientSubmit615` | 682-711 | `rules` | full |
| `nativeDisplay615`, `nativeDiag615` | 713-747 | `rules` | full |
| `nativeClientDispatch615`, `nativeCompute615` | 749-802 | `rules` | full |
| `diagnosticChannelKick`, `vaBindObject`, `userMemBind`, `vaUnbind` | 804-849 | `rules` | full |
| `memInfo`, `present`, `presentStop`, `ceFenceWait`, `videoOpen` | 851-911 | `rules` | full |
| `engineFenceWait`, `accelGo`, `clientChannel` | 913-958 | `rules` | full |
| `NVGspControl.cpp` `stagePackage` | 16259-16448 | `package::stage` | front half + outcomes |
| `NVGspControl.cpp` `memUserDescriptor` | 4468-4480 | `memory::MAX_MEM_HANDLE`, `MemoryEnv` | full |
| `NVGspControl.cpp` `ownChannelAuto` / `privateChannelGenerationAllowed` | 3117-3137 | `gate::ClientState::own_channel_auto` | state only |
| `NVGspControl.cpp` reset generation / end-of-resume bump | 6303-6322, 17401-17411 | `gate::ClientState::{generation_at_open, driver_generation, reset_busy}` | state only |
| `NVGspControl.hpp` `resetGeneration()`, `resetBusy()` | 223-226 | `gate::ClientState::generation_status` | full |
| `NVGspPackage.hpp` `PackageHeader` / `PackageEntry` | 13-31 | `package::{HEADER_BYTES, ENTRY_BYTES, PACKAGE_MAGIC, PACKAGE_VERSION}` | full |
| `NVGspPackage.hpp` `parsePackage` | 31-105 | `package::parse` | full except `parseBooterLoad` |
| `NVGspClientGr615.hpp` `kClientAllocs615` | 119 | `memory::NATIVE_ALLOC_SLOTS` | full |
| `NVGspComputePacket615.hpp` `ComputeResult615` | 80-84 | `rules::NATIVE_COMPUTE_RESULT_BYTES` | full |
| `NVGspControl.hpp` `kMaxMem` | 786 | `memory::MAX_MEM_HANDLE` | full |

---

## 2. Selector table

`table::TABLE` has 51 entries in registration order, `table::Dispatch` has one
variant per selector, and `table::Handler` has one variant per C++ function
(selectors 5 and 6 share `submit`). `V` is `kIOUCVariableStructureSize`
(0xffffffff): IOKit skips that check and the handler does its own.

The `access`, `gen` and `auto` columns come from the two `switch` blocks and the
auto-channel `if` in `externalMethod`, not from `IOExternalMethodDispatch`.

| # | dispatch | handler | sIn | structIn | sOut | structOut | access | gen | auto |
|---|---|---|---|---|---|---|---|---|---|
| 0 | `Commit` | `commit` | 1 | 0 | 0 | 0 | admin | - | - |
| 1 | `Boot` | `boot` | 0 | 0 | 0 | 0 | admin | - | - |
| 2 | `Status` | `status` | 0 | 0 | 0 | 0 | admin | - | - |
| 3 | `SetFlags` | `setFlags` | 1 | 0 | 0 | 0 | admin | - | - |
| 4 | `Flip` | `flip` | 1 | 0 | 0 | 0 | admin | - | - |
| 5 | `SubmitGr` | `submit` | 0 | V | 1 | 0 | admin | - | yes |
| 6 | `SubmitCe` | `submit` | 0 | V | 1 | 0 | admin | - | yes |
| 7 | `Ping` | `ping` | 0 | 0 | 2 | 0 | admin | - | - |
| 8 | `Peek` | `peek` | 2 | 0 | 0 | V | admin | - | - |
| 9 | `Poke` | `poke` | 2 | 0 | 0 | 0 | admin | - | - |
| 10 | `Rpc` | `rpc` | 0 | V | 0 | V | admin | - | - |
| 11 | `Vram` | `vram` | 3 | V | 0 | V | admin | - | - |
| 12 | `Core` | `core` | 0 | V | 0 | 0 | admin | - | - |
| 13 | `Gsplog` | `gsplog` | 2 | 0 | 0 | V | admin | - | - |
| 14 | `Modeset` | `modeset` | 0 | 0 | 1 | 0 | admin | - | - |
| 15 | `Srcycle` | `srcycle` | 0 | 0 | 0 | 0 | admin | - | - |
| 16 | `ModesetLight` | `modesetLight` | 0 | 0 | 1 | 0 | admin | - | - |
| 17 | `SubmitAsync` | `submitAsync` | 0 | V | 1 | 0 | admin | yes | yes |
| 18 | `FenceWait` | `fenceWait` | 2 | 0 | 1 | 0 | normal | yes | - |
| 19 | `GpuReset` | `gpuReset` | 0 | 0 | 0 | 0 | admin | - | - |
| 20 | `VaBind` | `vaBind` | 4 | 0 | 0 | 0 | admin | yes | - |
| 21 | `ExecSegments` | `execSegments` | 1 | V | 1 | 0 | normal | yes | yes |
| 22 | `MemAlloc` | `memAlloc` | 2 | 0 | 2 | 0 | normal | yes | yes |
| 23 | `MemFree` | `memFree` | 1 | 0 | 0 | 0 | normal | - | - |
| 24 | `VaBindObject` | `vaBindObject` | V | 0 | 0 | 0 | normal | yes | - |
| 25 | `VaUnbind` | `vaUnbind` | 2 | 0 | 0 | 0 | normal | yes | - |
| 26 | `MemInfo` | `memInfo` | 0 | 0 | 3 | 0 | normal | - | - |
| 27 | `Present` | `present` | 6 | 0 | 0 | 0 | admin | yes | - |
| 28 | `PresentStop` | `presentStop` | 0 | 0 | 0 | 0 | admin | - | - |
| 29 | `CeFenceWait` | `ceFenceWait` | 2 | 0 | 1 | 0 | normal | yes | - |
| 30 | `VideoOpen` | `videoOpen` | 1 | 0 | 2 | 0 | normal | yes | - |
| 31 | `EngineFenceWait` | `engineFenceWait` | 3 | 0 | 1 | 0 | normal | yes | - |
| 32 | `AccelGo` | `accelGo` | 0 | 0 | 0 | 0 | admin | - | - |
| 33 | `UserMemBind` | `userMemBind` | 4 | 0 | 1 | 0 | normal | yes | - |
| 34 | `SetMode` | `setMode` | 10 | 0 | 1 | 0 | admin | - | - |
| 35 | `CursorTest` | `cursorTest` | 1 | 0 | 0 | 0 | admin | - | - |
| 36 | `GrStateOwner` | `grStateOwner` | 0 | 0 | 1 | 0 | admin | - | - |
| 37 | `GenerationStatus` | `generationStatus` | 0 | 0 | 0 | 0 | normal | - | - |
| 38 | `MemAdopt` | `memAdopt` | 1 | 0 | 2 | 0 | normal | yes | - |
| 39 | `DiagnosticChannelKick` | `diagnosticChannelKick` | 1 | 0 | 0 | 0 | admin | yes | - |
| 40 | `ClientChannel` | `clientChannel` | 1 | 0 | 1 | 0 | normal | yes | - |
| 41 | `DiagnosticVramReserve` | `diagnosticVramReserve` | 1 | 0 | 3 | 0 | admin | yes | - |
| 42 | `NativeRuntime615` | `nativeRuntime615` | 1 | 0 | 3 | 0 | admin | yes | - |
| 43 | `NativeCompute615` | `nativeCompute615` | 0 | V | 0 | 288 | admin | yes | - |
| 44 | `NativeIsolation615` | `nativeIsolation615` | 1 | 0 | 3 | 0 | admin | yes | - |
| 45 | `NativeClient615` | `nativeClient615` | V | 0 | 3 | 0 | normal | yes | - |
| 46 | `NativeClientDispatch615` | `nativeClientDispatch615` | 0 | V | 3 | 0 | normal | yes | - |
| 47 | `NativeClientMemory615` | `nativeClientMemory615` | V | 0 | 3 | 0 | normal | yes | - |
| 48 | `NativeClientSubmit615` | `nativeClientSubmit615` | V | 0 | 3 | 0 | normal | yes | - |
| 49 | `NativeDisplay615` | `nativeDisplay615` | 0 | V | 0 | V | admin | - | - |
| 50 | `NativeDiag615` | `nativeDiag615` | 0 | 8 | 0 | 24 | admin | - | - |

Regenerate this table with:

```
cargo test -p nvgsp-userclient --test table_scan -- --ignored --nocapture
```

Derived sets (all asserted against the C++ text in `tests/table_scan.rs`):

- 51 selectors, 0..=50 contiguous; 50 distinct C++ handlers.
- 33 admin-only, 17 in the literal non-admin `case` list, 18 effectively
  available to a normal client (17 + selector 37, which returns before the gate).
- 23 generation-gated selectors: 17, 18, 20, 21, 22, 24, 25, 27, 29, 30, 31, 33,
  38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48.
- 5 auto-channel selectors: 5, 6, 17, 21, 22.
- 7 handlers that repeat the admin check: 10, 41, 42, 43, 44, 49, 50;
  `rpc` (10) also repeats `generationStatus()` even though the dispatcher does
  not gate it.

---

## 3. Gates and their order

`ClientState::evaluate` runs the same sequence as `externalMethod` lines 390-497:

1. **Selector 37** is answered first (`evaluate_generation_query`), before the
   table, the admin check and the generation switch. It requires
   `scalarInputCount == 0`, `structureInputSize == 0`, no
   `structureInputDescriptor`, `scalarOutputCount == 1` and a non-null
   `scalarOutput`; otherwise `kIOReturnBadArgument`. On success it writes
   `resetGen_` (the generation captured in `start()`, not the current one) and
   returns `kIOReturnSuccess`.
2. **Unregistered selector** -> `kIOReturnUnsupported` (0xe00002c7). The bounds
   check is before the admin check, so a normal client also sees
   `kIOReturnUnsupported`, never `kIOReturnNotPrivileged`.
3. **Admin gate** -> `kIOReturnNotPrivileged` (0xe00002c1) for a normal client
   on an admin-only selector. This precedes every argument check, so a normal
   client cannot use error codes as an oracle for argument validity.
4. **Reset-generation gate** -> `kIOReturnNotReady` (0xe00002d8) while
   `resetBusy_`, `kIOReturnOffline` (0xe00002d7) when
   `resetGen_ != resetGeneration()`. This precedes the dispatch count/size
   checks. `memFree` (23), `memInfo` (26), `presentStop` (28) and `gpuReset`
   (19) are deliberately not gated so cleanup still works after a reset.
5. **`IOExternalMethodDispatch` checks** in IOKit order: scalar input count,
   structure input size, scalar output count, structure output size.
6. **Handler argument rules** (`rules::validate`), including the handler-level
   admin recheck (`rpc`, 41, 42, 43, 44, 49, 50) and the `rpc` generation
   recheck.
7. **Auto own-channel request** is reported in the plan
   (`Plan::auto_channel_open`) for selectors 5, 6, 17, 21, 22 when
   `ownTries_ < 3`, `driver_` is present and `ownChannelAuto()` is on.
   `gate::OwnChannelBudget` reproduces the counter: success pins it at 3,
   failure increments, three failures stop trying.

Privilege is captured once, in `initWithTask`:

```cpp
admin_ = clientHasPrivilege(securityID, kIOClientPrivilegeAdministrator) == kIOReturnSuccess;
```

`gate::ADMIN_PRIVILEGE_KEY` is `"root"`, the value of
`kIOClientPrivilegeAdministrator`. `gate::Privilege::from_admin_flag` keeps the
boolean result.

`generationStatus()` is reproduced verbatim:

```
!driver_                      -> kIOReturnOffline
resetBusy()                   -> kIOReturnNotReady
resetGen_ != resetGeneration() -> kIOReturnOffline
otherwise                     -> kIOReturnSuccess
```

`resetGeneration()` is `gpuResets_ + genEnd_`; `genEnd_` advances once at the
end of a resume whose `gpuResets_` moved, so a client sees exactly one
generation step per completed reset. The crate takes both numbers as inputs
(`generation_at_open`, `driver_generation`) and does not model the counter
itself.

---

## 4. Argument rules

Every rule below runs before the handler touches the driver. All failures are
`kIOReturnBadArgument` unless stated. `s[i]` is `scalarInput[i]`; a value read
as `u32` is truncated exactly like the C++ `static_cast<UInt32>`.

| Selector(s) | Rule |
|---|---|
| 0 `commit` | package buffer must exist (an admin client mapped type 0); `s[0]` in `[32, 128 MiB]` (`sizeof(PackageHeader)..kNVGspPackageBytes`) |
| 1, 2 | no scalar input (table enforces 0/0) |
| 3, 4 | exactly one scalar (table) |
| 5, 6 `submit` | size = descriptor length if `structureInputDescriptor` is present, else `structureInputSize`; `4 <= size <= 0x40000`, `size % 4 == 0`, inline buffer or descriptor present; then `IOMalloc(size)` may fail -> `kIOReturnNoMemory` |
| 7 `ping` | two scalar outputs (table) |
| 8 `peek` | `structureOutput` present; `count = (u32)s[1]`; `1 <= count <= 64`; `structureOutputSize >= count*4`; on success `structureOutputSize = count*4` |
| 9 `poke` | two scalars (table) |
| 10 `rpc` | inline `structureInput` and `structureOutput` present, in `>= 4`, out `>= 8`; admin recheck; in `<= 3904`; own generation recheck; on success `structureOutputSize = 4 + replyBytes` |
| 11 `vram` | `count = (u32)s[1]`, `1 <= count <= 1024`; write (`s[2] != 0`): inline `structureInput` present and `>= count*4`, `IOMalloc` may fail; read: structure output present and `>= count*4`, `structureOutputSize = count*4` |
| 12 `core` | inline `structureInput` present; `4 <= size <= 1024`, `size % 4 == 0` |
| 13 `gsplog` | two scalars; structure output present and non-empty; clamp `n = min(size, 4096)`, `structureOutputSize = n` |
| 14, 16 | one scalar output (table) |
| 15 `srcycle`, 19 `gpuReset`, 28 `presentStop`, 32 `accelGo` | no arguments at all (table); the handler adds no check |
| 17 `submitAsync` | one scalar output; inline `structureInput` present; `4 <= size <= 4096`, `size % 4 == 0` |
| 18, 29, 31 fence waits | inputs/outputs per table; engine for 18/31; timeout clamped to 5,000,000 us; `kIOReturnBadArgument` if the output is missing |
| 20 `vaBind` | four scalars (table) |
| 21 `execSegments` | one scalar in/out; inline `structureInput` present; `size != 0`, `size % 16 == 0`, `size <= 64*16` (max 64 segments) |
| 22 `memAlloc` | 2 in / 2 out (table) |
| 23 `memFree` | `s[0] >> 32 == 0` |
| 24 `vaBindObject` | `scalarInputCount` is 3 or 5; `s[0] >> 32 == 0` |
| 25 `vaUnbind` | two scalars (table) |
| 26 `memInfo` | three scalar outputs (table) |
| 27 `present` | six scalars; high 32 bits of `s[0], s[2], s[3], s[4], s[5]` must be zero; `s[1]` (VRAM offset) is a full 64-bit value and is not checked |
| 30 `videoOpen` | `s[0] <= 0xff`; two scalar outputs |
| 33 `userMemBind` | 4 in / 1 out (table); 4 KiB alignment and length are checked later by `NVGspControl::userMemBind` |
| 34 `setMode` | ten scalars; one scalar output |
| 35 `cursorTest` | one scalar (table) |
| 36 `grStateOwner` | one scalar output (table) |
| 37 | see section 3 |
| 38 `memAdopt` | `s[0] >> 32 == 0`; two scalar outputs; output handle is 0 on failure |
| 39 `diagnosticChannelKick` | `s[0] <= 0xffff_ffff` |
| 40 `clientChannel` | `s[0] <= 1`; one scalar output |
| 41 `diagnosticVramReserve` | admin recheck; one scalar in, three scalar outputs, output present |
| 42 `nativeRuntime615` | admin recheck; `s[0] <= 1`; three scalar outputs present |
| 43 `nativeCompute615` | admin recheck; structure output exactly 288 bytes; structure input present (inline or descriptor), `80 <= bytes <= 32768+64`; `IOMalloc` may fail |
| 44 `nativeIsolation615` | admin recheck; `s[0] <= 15`; three scalar outputs present |
| 45 `nativeClient615` | op 6 with exactly 14 scalars -> detile (3 outputs); otherwise `scalarInputCount >= 1`, `op = s[0] <= 5`, 3 outputs present, shape `{op}` for op 0..3, `{op[, engine]}` for op 4, `{5, va, words[, engine]}` for op 5, `engine <= 1` |
| 46 `nativeClientDispatch615` | three scalar outputs present; `bytes = descriptor length or structureInputSize`; `bytes == 0` is the VA query; otherwise `112 <= bytes <= 33104` and the buffer/descriptor present; `IOMalloc` may fail |
| 47 `nativeClientMemory615` | `2 <= count <= 3`; `op = s[0] <= 4`; `count == 3` iff `op == 2`; three scalar outputs present |
| 48 `nativeClientSubmit615` | `2 <= count <= 3`; three scalar outputs present; `flags = s[2]` or 0; `flags & !0xf == 0`; `flags & 0xc` requires admin; bit 2 -> display probe, bit 3 -> EDID read, both -> probe |
| 49 `nativeDisplay615` | admin recheck; inline `structureInput` present, `16 <= in <= 3904`; structure output present, `8 <= out <= 4096` |
| 50 `nativeDiag615` | admin recheck; inline `structureInput` exactly 8 bytes and output exactly 24; `op` in `{1, 2}` else `kIOReturnUnsupported`; `flags` passed through |

Only `submit` (5, 6), `nativeCompute615` (43) and `nativeClientDispatch615`
(46) consult `arguments->structureInputDescriptor`. IOKit hands structures of
4096 bytes or less to the handler as an inline `structureInput` copy and larger
ones as a descriptor (the client's own `submit` comment: ">4 KiB inputs arrive
as structureInputDescriptor"), so every other handler can only see the inline
pointer and rejects a descriptor-only call
(`Call::struct_in.inline_present()`). The descriptor path is tested for 5, 43
and 46; descriptor-only rejection is tested for 10, 11, 12, 17, 21, 49 and 50.

Reject-without-copy: `Denied` carries no `Plan`, so no byte count, allocation or
write can be derived from it. `submit`, `vram` write, `core`, `execSegments`,
`nativeCompute615` and `nativeClientDispatch615` therefore cannot move user
bytes for a malformed call; this is asserted in
`arguments::rejected_calls_never_reach_a_handler`.

---

## 5. `clientMemoryForType`

Type word, in lookup order (the per-client forms are checked before the admin
gate, so a normal client can map its own objects):

| Type | Object | Gate | On failure |
|---|---|---|---|
| `0x40000000 \| handle` (wide, handle `<= 0x3fffffff`) | client-owned `memUserDescriptor` object | owner | handle 0 / `> 65534` / not ours -> `kIOReturnBadArgument` |
| `0x1000 \| handle` (narrow, handle `<= 0xfff`) | same | owner | same |
| `0x80615000` | owned native615 caller buffer | owner | `kIOReturnNotFound` |
| `0x80615001 + slot`, slot `0..=63` | owned native615 allocation | owner | `kIOReturnNotFound` |
| `1` | CPU/GPU shared window (GPU VA `0x30_0000_0000`) | admin | `kIOReturnNotPrivileged` for normal clients; `kIOReturnBadArgument` when the window does not exist |
| `0` | lazily allocated 128 MiB package buffer | admin | `kIOReturnNotPrivileged` for normal clients; `kIOReturnBadArgument` when `ensurePackage()` fails |
| anything else | - | admin | `kIOReturnNotPrivileged` (normal), `kIOReturnBadArgument` (admin) |

`*options` is `kIOMapAnywhere`, plus `kIOMapWriteCombineCache` when
`memUserDescriptor` reports a CPU-visible VRAM object (domain 2 / BAR1). The
64-slot window is `nvgsp::kClientAllocs615`; slot 63 is `0x80615040` and
`0x80615041` is not a valid type.

---

## 6. Package staging

`commit` only bounds the length. `stagePackage` then:

1. `!pci_`, `bytes == null` or `length > 128 MiB` -> `kIOReturnBadArgument`;
2. already staged (`staged_`) -> `kIOReturnExclusiveAccess` (0xe00002c5);
3. `parsePackage` failure, or no `ucodes` payload -> `kIOReturnBadMedia`
   (0xe00002d1);
4. BAR0 reads fail or `UsableFbSizeMb == 0` -> `kIOReturnNotReady`;
5. any of the GSP / Booter / Init stages fail -> `kIOReturnNoMemory`;
6. otherwise `staged_ = true`, `kIOReturnSuccess`.

`package::parse` reproduces `nvgsp::parsePackage` in the six-entry view:

- total length in `[192, 128 MiB]`; magic `NVGSPKG\0`; version 1 (5 entries) or
  2 (6 entries); `entryCount` matching the version; `totalBytes == length`;
  header `reserved == 0`;
- each entry: type in `1..=count`, `flags == 0`, `reserved == 0`, payload
  offsets non-decreasing and 8-byte aligned, `offset + size <= length`,
  `size != 0`, no duplicate type;
- v2 `ucodes` in `[4096, 96 MiB]`; firmware image in `[1 MiB, 256 MiB]`;
  signature exactly 4096; boot image in `[0x1000, 1 MiB]`; boot descriptor
  exactly 84; Booter Load `< 1 MiB`;
- `parseBooterLoad` itself is the one check this crate does not own; it is the
  `booter_load_valid` argument of `package::parse`.

A version-1 package **parses** but can never be **staged**: the C++ initialises
all six `PackageView`s to null, fills only five for v1, and `stagePackage`
requires `package[kPackageUcodes - 1].data`. `PackageLayout::has_ucodes()`
exposes this and `stage` returns `kIOReturnBadMedia`.

---

## 7. Tests (85)

`tests/table_scan.rs` (9) - scans the C++ text, not a Rust copy:

- `table_has_one_entry_per_selector`, `fixture_dispatch_matches_rust_table`
  (handler name + four dispatch fields per row), `every_handler_variant_is_registered`,
  `dispatch_enum_has_one_variant_per_selector` (51 variants, selector/handler
  round-trip, 5+6 share `submit`), `fixture_admin_allowlist_matches_table`,
  `fixture_generation_gate_matches_table`, `fixture_auto_channel_matches_table`,
  `handler_admin_rechecks_are_the_source_ones`,
  `live_source_matches_fixture_when_present`.

  `tests/fixtures/userclient_dispatch.cpp` holds verbatim excerpts of the
  dispatch array, the admin `case` list, the generation `case` list and the
  auto-channel condition. When the real source is reachable (env
  `NVGSP_USERCLIENT_SOURCE`, else the default export path) the same parser runs
  over it and both views must agree; with a mutated copy of the source the test
  fails, which was checked by hand before writing this document.

`tests/gates.rs` (19) - every admin-only selector denied for a normal client
(33 of them, `kIOReturnNotPrivileged`), every allowlisted selector allowed for a
normal client, admin gate before argument validation, unknown selector
(`kIOReturnUnsupported`) for both privileges, generation mismatch
(`kIOReturnOffline`), reset in progress (`kIOReturnNotReady`), generation gate
before size checks, admin gate before generation gate, cleanup selectors not
gated, missing driver, selector 37 success/argument/gate cases, auto-channel
selection and the three-try budget, privilege capture.

`tests/arguments.rs` (39) - boundary values for every handler: `commit` 31/32/
128 MiB/128 MiB+1 and the package-mapping precondition; `submit` 0/2/5/0x40000/
0x40004 plus descriptor length and GR/CE routing; `peek` 0/64/65 and output
sizes 255/256 plus the `u32` truncation of `s[1]`; `rpc` 3/4/3904/3905 and
admin/generation rechecks; `vram` 0/1024/1025 read and write; `core`
0/3/6/1024/1028; `gsplog` 0/100/5000 (clamp 4096); `modeset` outputs;
`submitAsync` 0/6/4096/4100; fence timeout clamps; `vaBind` 3/4/5;
`execSegments` 0/8/16/1024/1040; `memAlloc`/`memInfo` output counts; `memFree`
high bits; `vaBindObject` 3/4/5; `present` six scalars and the unchecked 64-bit
offset; `videoOpen`/`engineFenceWait` engine 0xff/0x100; `memAdopt`,
`diagnosticChannelKick`; `clientChannel` 0/1/2; diagnostics; `nativeCompute615`
79/80/32832/32833 and output 287/288/289/absent; `nativeClient615` all op
shapes including the 14-scalar detile; `nativeClientDispatch615` 0/111/112/
33104/33105; `nativeClientMemory615` 1..4 scalars and op 0..5;
`nativeClientSubmit615` flags `0x10`/`0xf`/`0x4`/`0x8`/`0xc` and the
normal-client display-bit denial; `nativeDisplay615` 15/16/3904/3905 and
7/8/4096/4097; `nativeDiag615` 7/8/9, 23/24/25, op 0/1/2/3, missing head;
table-level count/size checks; descriptor-only input rejected where the source reads `structureInput`; reject-without-copy.

`tests/memory.rs` (10) - type classification edges (`0x1000`, `0x1fff`,
`0x2000`, `0x40000000`, `0x7fffffff`, `0x80000000`, `0xc0000001`, `0x80615000`,
`0x80615001`, `0x80615040`, `0x80615041`, `0`, `1`, `2`), write-combine flag,
handle 0 and `> 65534`, driver absent, per-client forms before the admin gate,
`kIOReturnNotFound`, all 64 slots, shared window, package, unknown types.

`tests/package.rs` (8) - reference package; magic/version/entryCount/totalBytes/
header-reserved; 191/192 bytes and 128 MiB+1; type/flags/reserved/order/alignment/
bounds/empty/duplicate entries; ucodes 4095 and 96 MiB+1; firmware 4096 and the
unreachable 256 MiB ceiling; signature/boot image/descriptor/Booter Load sizes;
v1 parses but stages as `kIOReturnBadMedia`; all six stage outcomes and their
`IOReturn` values; `commit` + stage agreement.

Also covered indirectly: `Handler::name()`, the `IoReturn::raw()` values against
the macOS 26 SDK
(`kIOReturnBadArgument` 0xe00002c2, `ExclusiveAccess` 0xe00002c5,
`Unsupported` 0xe00002c7, `BadMedia` 0xe00002d1, `Offline` 0xe00002d7,
`NotReady` 0xe00002d8, `NotPrivileged` 0xe00002c1, `NotFound` 0xe00002f0,
`NoMemory` 0xe00002bd).

---

## 8. Coverage, deliberately not modelled

Covered completely (pure decision logic):

- the selector table including the variable-size markers and the two policy
  switches;
- privilege and generation gates, including selector 37 and `rpc`'s own checks;
- every argument check that the user client performs;
- `clientMemoryForType` type decoding and all failure codes;
- `parsePackage` container validation and all `stagePackage` outcomes;
- auto-channel attempt counter.

Not modelled (named so no caller assumes it):

- **Driver bodies.** Everything after the argument checks (RPC send/receive,
  channel submit, MMIO, fences, VRAM allocation) stays in the kext.
- **`IOMalloc` failure.** `submit`, `vram` write, `nativeCompute615` and
  `nativeClientDispatch615` can return `kIOReturnNoMemory` when their copy
  buffer cannot be allocated. `Allowed.plan.copies_structure_in` carries the
  size; the caller allocates and must report `kIOReturnNoMemory` itself.
- **Descriptor I/O failures.** `prepare()` / `readBytes()` failures produce
  `kIOReturnIOError` in the source; the crate only validates the length.
- **`task_` identity.** `memAdopt` and `userMemBind` pass the owning task to the
  driver; the crate takes ownership checks as given (`MemoryEnv::user_object`,
  `ClientState` has no task field).
- **`noteGpuBusy`, boost, start/stop/clientClose lifetime.** Only the flags that
  affect validation are modelled (`driver_present`, `package_mapped`).
- **`structureOutputDescriptor` / `structureVariableOutputData`.** The client
  never reads them; all outputs are plain `structureOutput`.
- **Async external methods.** The client registers no `IOExternalAsyncMethod`.
- **`super::externalMethod`.** The crate reproduces its four count/size checks;
  the actual IOKit call and the `IOExternalMethodDispatch` pointer arithmetic
  are the caller's job.
- **`parseBooterLoad`.** Owned by the firmware port; supplied as a boolean.

---

## 9. Findings worth a second look

1. **Selector 46 is open to normal clients.** The dispatch comment says
   "0.180.98, admin, owner's NAK dispatch", but the non-admin allowlist
   (line 462) includes `case 46`. The code wins here; `TABLE[46].access` is
   `Normal`. If the comment is the intent, the allowlist is the bug.
2. **Selector 37's dispatch row is `{nullptr, 0, 0, 0, 0}`.** In C++ it is never
   used, so the row's 0/0/0/0 does not describe the real contract (one scalar
   output). The Rust table keeps the registered values and enforces the real
   contract in the pre-table path, which is why `TABLE[37].scalar_output` is 0
   while `valid_call(37)` has one output.
3. **A version-1 package parses but never stages** (`kIOReturnBadMedia`), because
   `stagePackage` requires the ucodes view that v1 cannot fill.
4. **`rpc`'s `structureOutputSize > 0xffffffff` check is dead** - the field is
   `uint32_t`. It is documented, not reproduced.
5. **`commit` does not validate the container.** Any length in
   `[32, 128 MiB]` passes the user client; the package is only parsed in
   `stagePackage`, which returns `kIOReturnBadMedia`.
6. **Selectors 5, 6 and 17 are admin-only.** `submit`/`submitAsync` look like
   the general client submit path, but only the native615 selectors 45-48 are
   non-admin. That matches the current NVMTL path.
7. **Both handle forms reject handle 0.** `0x1000` and `0x40000000` reach
   `memUserDescriptor`, which returns null for handle 0, so the result is
   `kIOReturnBadArgument`, not "handle 0 means default".
8. **The wide form is matched first.** `0x80615000` is neither wide (`0x80000000`
   top bits) nor narrow, so the native615 types cannot be shadowed by the
   user-handle forms.
9. **The firmware 256 MiB ceiling is unreachable** inside a 128 MiB package; the
   capacity check fires first. The ucodes 96 MiB ceiling is reachable.
10. **`present` does not check the VRAM offset's high bits.** `s[1]` may be any
    64-bit value; only `s[0], s[2], s[3], s[4], s[5]` are range-checked.
11. **`peek`/`vram` truncate their count scalar to `u32`** before the range
    check, so `0x1_0000_0004` is a valid request for 4 words.
12. **`memFree`, `memAdopt` and `vaBindObject` reject 64-bit handles**, but
    `memAdopt` otherwise accepts any 32-bit handle and lets the driver decide.
13. **`srcycle`, `gpuReset`, `accelGo`, `presentStop` have no argument checks**
    because the table already forbids every argument; there is nothing left for
    the handler to validate.
14. **`userMemBind` does not check alignment at the boundary.** 4 KiB alignment
    and the page range are enforced inside `NVGspControl::userMemBind`, so an
    unaligned address passes the gate and fails later.

---

## 10. Unresolved

- `parseBooterLoad` (Booter Load header) is an input boolean until the firmware
  crate exposes it; the package tests therefore cannot validate a real
  `booter_load` payload.
- `stagePackage`'s hardware-dependent middle section (BAR0 reads, GSP staging,
  Booter staging, Init staging, queue snapshot) is collapsed to the booleans in
  `StageEnv`. The pure WPR/layout math lives elsewhere.
- Reset-generation *accounting* (`gpuResets_`, `genEnd_`, `genSeenAtEnd_`) is not
  reproduced; the crate consumes the two numbers. If a caller passes a stale
  `driver_generation`, the gate is only as correct as the caller.
- The fixture must be refreshed if the 2026-11-20 export changes. The live
  source test compares both when the path exists; on a machine without the
  export only the fixture is checked.
- `Cargo.lock` gained a `nvgsp-userclient` entry because the crate is a new
  workspace member; that file is generated by cargo, not edited here.
