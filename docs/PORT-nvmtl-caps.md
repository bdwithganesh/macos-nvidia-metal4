# PORT — nvmtl-caps

Rust port of the Metal family-advertisement and capability policy from the
macOS NVIDIA Metal driver.

- Crate: `crates/nvmtl-caps`
- Authoritative source: `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVMTLDriver\NVMTLFamilyGate.h`
- Consumers read for this port: `NVMTLDriver/NVMTL4.m`, `NVMTLDriver/NVMTLDevice.m`
- Expectation source: `C:\hw\src\tests\test_nvmtl_family_gate.py`, plus the
  in-tree probes `tools/nvaccel/metal_caps.m` and
  `tools/nvaccel/metal_family_contract_test.m`
- Verify with: `cargo test -p nvmtl-caps`

Nothing in the crate touches Metal, IOKit, `getenv`, NVRAM or the filesystem.
The caller supplies the per-process flags and the receipt states; the crate
returns pure values.

## 1. Source map

| Source (read-only) | Lines | Ported to |
|---|---:|---|
| `NVMTLFamilyGate.h` | 26-36 | `family::GpuFamily` discriminants, `APPLE_FIRST_RAW`/`APPLE_LAST_RAW` |
| `NVMTLFamilyGate.h` | 38-42 | `gates::FamilyGates` |
| `NVMTLFamilyGate.h` | 44-55 | `family::BASELINE_FAMILIES`, `GpuFamily::is_baseline` |
| `NVMTLFamilyGate.h` | 57-68 | `FamilyGates::allowed`, `gates::family_allowed`, `family_allowed_raw` |
| `NVMTLFamilyGate.h` | 70-84 | `family::family_name`, `GpuFamily::name` |
| `NVMTLFamilyGate.h` | 86-92 | signatures of `nvMTLGateObjectsEnabled` / `nvMTLGateFamilyInputs`; the ObjC bodies live in `NVMTL4.m` |
| `NVMTL4.m` | 66-69 | `gates::env_flag` |
| `NVMTL4.m` | 71-98 | `ReceiptState::{from_bytes, from_string}`, `receipt_file_honored` |
| `NVMTL4.m` | 100-115 | `FamilyGates::from_sources` |
| `NVMTL4.m` | 117-119 | `FamilyGates::objects_enabled` |
| `NVMTLDevice.m` | 6167-6175 | `gates::parse_feature_profile`, `PerProcessFlags::feature_profile` |
| `NVMTLDevice.m` | 6181-6210 | `decision::decide`, `decide_with_gates`, `AdvertisedFamilies` |
| `NVMTLDevice.m` | 6214 | `Capabilities::mesh_shaders` |
| `NVMTLDevice.m` | 6219-6271 | the capability record field names and the features below |
| `NVMTLDevice.m` | 6273-6274, 6286-6293, 6329-6344 | limits, sample counts, refusals, feature flags |
| `NVMTLDevice.m` | 7943, 7946 | argument-buffer tier 2, read-write texture tier 2 |
| `NVMTLDevice.m` | 8283-8292 | `gates::MeshOptIn` (mesh pipeline construction gate) |
| `NVMTLDevice.m` | 8635-8636 | `Capabilities::tile_shading` (refused: 0×0) |
| `NVMTLDevice.m` | 8698-8720 | `MAX_BUFFER_LENGTH`, `recommended_max_working_set`, `unified_memory` |
| `tests/test_nvmtl_family_gate.py` | 30-35, 37-53 | `tests/family_gate_truth_table.rs::matches_the_python_family_gate_harness` |
| `tools/nvaccel/metal_caps.m` | 6 | probe list used as a cross-check (Apple7 is probed by apps) |

## 2. Family policy

Policy from `nvMTLFamilyAllowed()`; the paravirt exception in the `Mac1` row is
the device-level filter described in §3, not a header rule.

| Family | Raw | Advertised when |
|---|---:|---|
| `Mac1` | 2001 | always (baseline; 0.9.56 note in the header) — except under the paravirt profile, see §3 |
| `Mac2` | 2002 | always (baseline) |
| `Common1` | 3001 | always (baseline) |
| `Common2` | 3002 | always (baseline) |
| `Common3` | 3003 | always (baseline) |
| `Metal3` | 5001 | `metal3OptIn` only. The Metal4 bits are ignored (Python harness line 45) |
| `Metal4` | 5002 | `metal4OptIn && metal4Family` |
| `Apple1`..`Apple9` | 1001-1009 | never |
| anything else | — | never |

`FamilyGates::allowed` is the header-level function and ignores the feature
profile. The profile filter is device-level and lives in `decision`.

`AdvertisedFamilies` stores one bit per entry of `ADVERTISABLE_FAMILIES`
(7 families). Apple families have no storage slot, so "no Apple family is
advertised" is a property of the type, not a runtime check. `supports_family_raw`
maps unknown values to `false`, matching `nvMTLFamilyAllowed(42, ...) == 0`.

## 3. Device-level decision (`-[NVMTLDevice supportsFamily:]`)

`decide(device_present, flags, receipts)`:

1. no device → empty set;
2. `NVMTL_FEATURE_PROFILE == 0x2710` → the five baseline families are refused
   (`NVMTLDevice.m:6199, 6206-6208`); Metal3/Metal4 are still decided by the
   gates, because the gate branch returns before the profile check;
3. otherwise baseline is present;
4. `Metal3` when `metal3OptIn`; `Metal4` when `metal4OptIn && metal4Family`.

Advertised sets, with no receipts and the default profile `0x2711`
(bit 0 = `NVMTL_METAL3`, bit 1 = `NVMTL_METAL4`, bit 2 = `NVMTL_METAL4_FAMILY`):

| Flags | Advertised |
|---|---|
| `000` | Mac1 Mac2 Common1 Common2 Common3 |
| `001` | + Metal3 |
| `010` | baseline only |
| `011` | + Metal3 |
| `100` | baseline only |
| `101` | + Metal3 |
| `110` | + Metal4 |
| `111` | + Metal3 + Metal4 |

With `0x2710`: `000` empty, `001` Metal3 only, `110` Metal4 only, `111` both.

## 4. Inputs

### 4.1 Per-process environment

| Variable | Parse | Effect |
|---|---|---|
| `NVMTL_METAL3` | `env_flag`: set, non-empty, first byte ≠ `'0'` | `metal3OptIn` |
| `NVMTL_METAL4` | `env_flag` | `metal4OptIn` (MTL4 objects) |
| `NVMTL_METAL4_FAMILY` | `env_flag` | `metal4Family` (needs `metal4OptIn`) |
| `NVMTL_MESH` | literal `strcmp(value, "0")` | mesh pipeline construction only |
| `NVMTL_UNIFIED` | **presence** (`getenv != NULL`) | reports unified memory, even when `0` |
| `NVMTL_OPENGL` | disable only on exactly `"0"` | OpenGL bridge |
| `NVMTL_FEATURE_PROFILE` | `strtoul(value, NULL, 0)`, default `0x2711` | paravirt emulation at `0x2710` |

Two flag parsers differ on purpose and the difference is tested:
`NVMTL_MESH=""` (empty string) means **on** because `strcmp("", "0") != 0`,
while `NVMTL_METAL3=""` means **off** because `nvM4EnvFlag` rejects an empty
value.

### 4.2 Persistent receipts

| Receipt | Set by | Feeds |
|---|---|---|
| `nvmtl-metal3` | `tools/nvaccel/metal3_conformance.sh --enable` | `metal3OptIn` |
| `nvmtl-metal4` | `tools/nvaccel/mtl4_conformance.sh --enable` | `metal4OptIn` **and** `metal4Family` |

Honoured only when the property's first byte is exactly `'1'`
(`NVMTL4.m:78-84`). A `nvram nvmtl-metal3=0` property is `Off` and enables
nothing. The file fallback `/Library/Preferences/<key>` (`NVMTL4.m:89-96`)
additionally requires a regular file, `st_uid == 0`, and `st_mode & 022 == 0`;
that predicate is `receipt_file_honored` and is tested as a pure function.

`FamilyGates::from_sources` mirrors `nvMTLGateFamilyInputs()`. Constants
`RECEIPT_METAL3`, `RECEIPT_METAL4`, `RECEIPT_FILE_DIR`, `ENV_*` carry the
literal strings.

## 5. Disagreements and source findings

These are reported instead of being silently resolved in either direction.

### 5.1 The brief says "receipts never auto-enable Metal 3/4"; the C source says they do

`NVMTL4.m:107-112`:

```c
metal3OptIn  = envFlag("NVMTL_METAL3")  || nvramFlag("nvmtl-metal3");
metal4OptIn  = envFlag("NVMTL_METAL4")  || nvramFlag("nvmtl-metal4");
metal4Family = envFlag("NVMTL_METAL4_FAMILY") || nvramFlag("nvmtl-metal4");
```

So a receipt is an opt-in channel by design: after a conformance pass the
system-wide receipt alone advertises the family in every new process, which is
exactly what `CHECKLIST-2026-TESTING.md` T4.06 requires ("the NVRAM receipt must
be enough"). The port therefore exposes both views:

- `decide` / `FamilyGates::from_sources` — shipping C behaviour (tested:
  `metal3_receipt_is_an_opt_in_channel_in_the_shipping_c_policy`,
  `metal4_receipt_is_an_opt_in_channel_in_the_shipping_c_policy`);
- `decide_per_process` / `FamilyGates::from_process_only` — receipt-blind, has no
  receipt parameter at all (tested: `per_process_decision_has_no_receipt_channel`).

Two weaker statements are true in both views and are enforced:

- a receipt that is not exactly `1` enables nothing
  (`a_receipt_that_is_not_exactly_one_enables_nothing`);
- a per-process `NVMTL_METAL4=1` never advertises Metal4 without the family bit
  (`metal4_needs_the_object_graph_and_the_family_bit`).

If the strict rule is wanted in the driver, it is a driver change
(`NVMTL4.m:107-112`) plus a conformance re-run, not a port change. Choosing
`decide_per_process` in the shim would make receipts inert and break T4.06.

### 5.2 `supportsFamily:` only pre-rejects Apple1 and Apple9

Header rule: "Apple* families are never advertised" (`NVMTLFamilyGate.h:17`).
Device code rejects only `NVMTLFamilyApple1` and `NVMTLFamilyApple9` before
asking the base class (`NVMTLDevice.m:6197-6198`); `Apple2`..`Apple8` fall
through to `nvBaseSupportsFamily` at line 6205. If the base class ever answers
YES for one of those, the header rule is violated at runtime. `metal_caps.m:6`
probes `Apple7`, so an app can ask.

The port refuses the whole `1001..=1009` block unconditionally and sweeps it
over 8 flag combinations × 3 profiles × 9 receipt combinations
(`apple_families_are_never_advertised_for_any_input`). The C-side gap is left
open here because it is outside this crate; it should be a two-line fix in
`NVMTLDevice.m` (reject `nvMTLFamilyApple*` by range).

### 5.3 Mac1 is baseline in the header but refused under the paravirt profile

The porting brief lists the baseline as "Mac2, Common1/2/3"; the authoritative
header and the Python harness (line 41) also include `Mac1` since 0.9.56, and
the port follows the header.

Independently of that, `NVMTLFamilyGate.h:48-55` makes Mac1 unconditional
baseline while `NVMTLDevice.m:6199` returns NO for Mac1 when
`featureProfile == 0x2710`. Both behaviours are kept,
separated: `FamilyGates::allowed` (header) versus `decide` (device, profile
aware). The Python harness only tests the header function, so it cannot catch
this difference.

### 5.4 Mesh: README says off by default, code says on for native615

`README.md:349, 935, 976` describes mesh as gated off with known black output.
`NVMTLDevice.m:8289-8292` builds mesh pipelines by default when
`nvGspNative615()` is true, and the 0.9.42 comment there claims a pixel-exact
match against `mesh_ref_m1.bin`. The port models the tri-state exactly and
reports `mesh_pipeline` and `mesh_shaders` separately; it does not decide which
claim is currently true. `mesh_shaders` follows the Metal3 family
(`supportsMeshShaders`), so it is off by default regardless.

### 5.5 Python harness coverage

No expectation in `test_nvmtl_family_gate.py` contradicts the port; the 16
assertions are reproduced verbatim. The harness is a strict subset: it does not
cover Metal3 with Metal4-only gates, Metal4 with Metal3 gates, the other six
gate combinations, any `Apple*` other than Apple9, unknown raw values, the
paravirt profile, or the device-level `supportsFamily:`. Those gaps are covered
here.

### 5.6 Query values that look like capabilities but are not

- `hasUnifiedMemory` is `getenv("NVMTL_UNIFIED") != NULL`, so
  `NVMTL_UNIFIED=0` still reports YES. Modelled literally and marked A/B-only.
- `depth24Stencil8` is `!nvGspNative615()`, i.e. it is advertised on the older
  path and refused on the shipping one.
- `supportsFunctionPointers` is YES for compute but
  `supportsFunctionPointersFromRender` is NO; the port keeps both bits.
- `machineLearning` stays refused in the capability record even though macOS 26
  MTL4 exposes a machine-learning encoder, because pipeline creation returns
  `nvM4UnsupportedError` (`NVMTL4.m:128-132`).

## 6. Capability table

| Rust field | ObjC query | Value | Evidence |
|---|---|---|---|
| `metal3_family` | `supportsFamily:MTLGPUFamilyMetal3` | gate | `NVMTLDevice.m:6200-6204` |
| `metal4_family` | `supportsFamily:5002` | gate | same |
| `metal4_objects` | `nvMTLGateObjectsEnabled` | `metal4OptIn` | `NVMTL4.m:117-119` |
| `mesh_shaders` | `supportsMeshShaders` | = Metal3 family | `NVMTLDevice.m:6214` |
| `mesh_pipeline` | `newRenderPipelineStateWithMeshDescriptor:` | `NVMTL_MESH` tri-state | `NVMTLDevice.m:8289-8292` |
| `tessellation` | `drawPatches:` family of calls | **true** (implemented path, not a query) | `NVMTLDevice.m:1307-1308, 1714-1728, 7242-7274` |
| `sparse_resources` | `supportsPlacementSparse` | **false, refused** | `NVMTLDevice.m:6329` |
| `ray_tracing` | `supportsRaytracing` | **false, refused** | `NVMTLDevice.m:6334` |
| `ray_tracing_from_render` | `supportsRaytracingFromRender` | **false** | `NVMTLDevice.m:6335` |
| `primitive_motion_blur` | `supportsPrimitiveMotionBlur` | **false** | `NVMTLDevice.m:6336` |
| `tile_shading` | `tilePipeline`, `tileWidth/Height` | **false** (0×0) | `NVMTLDevice.m:6258, 8635-8636` |
| `machine_learning` | record `machineLearning` | **false** | `NVMTLDevice.m:6259` |
| `binary_archives` | `supportsBinaryArchives` | true | `NVMTLDevice.m:6338` |
| `unified_memory` | `hasUnifiedMemory` | `NVMTL_UNIFIED` present | `NVMTLDevice.m:8720` |
| `resource_heaps` | `supportsResourceHeaps` | true | `NVMTLDevice.m:6289` |
| `argument_buffers` | `supportsArgumentBuffers` | true | `NVMTLDevice.m:6288` |
| `argument_buffers_tier` | `argumentBuffersSupport` | tier 2 | `NVMTLDevice.m:7943` |
| `function_pointers` | `supportsFunctionPointers` | true | `NVMTLDevice.m:6293` |
| `function_pointers_from_render` | `supportsFunctionPointersFromRender` | **false** | `NVMTLDevice.m:6337` |
| `dynamic_libraries` | `supportsDynamicLibraries` | **false** | `NVMTLDevice.m:6290` |
| `stateful_dynamic_libraries` | `supportsStatefulDynamicLibraries` | **false** | `NVMTLDevice.m:6291` |
| `render_dynamic_libraries` | `supportsRenderDynamicLibraries` | **false** | `NVMTLDevice.m:6292` |
| `read_write_texture_tier` | `readWriteTextureSupport` | tier 2 | `NVMTLDevice.m:7946` |
| `shared_texture_handles` | `supportsSharedTextureHandles` | **false** | `NVMTLDevice.m:6339` |
| `programmable_sample_positions` | `areProgrammableSamplePositionsSupported` | **false** | `NVMTLDevice.m:6340` |
| `pull_model_interpolation` | `supportsPullModelInterpolation` | true | `NVMTLDevice.m:6330` |
| `shader_barycentric_coordinates` | `supportsShaderBarycentricCoordinates` | true | `NVMTLDevice.m:6331` |
| `magic_mipmap` | `isMagicMipmapSupported` | **false** | `NVMTLDevice.m:6287` |
| `depth24_stencil8` | `isDepth24Stencil8PixelFormatSupported` | `!native615` | `NVMTLDevice.m:6343` |
| `opengl` | `supportsOpenGL` | `NVMTL_OPENGL != "0"` | `NVMTLDevice.m:6275-6285` |
| `max_threads_per_threadgroup` | `maxThreadsPerThreadgroup` | 1024×1024×64 | `NVMTLDevice.m:6273` |
| `max_threadgroup_memory_length` | same | 32768 | `NVMTLDevice.m:6274` |
| `max_buffer_length` | `maxBufferLength` | 4 GiB | `NVMTLDevice.m:8698` |
| `max_sample_count` | `supportsSampleCount:` | 8 (1/2/4/8) | `NVMTLDevice.m:6286` |

Not ported on purpose: counter-set/sample-buffer policy
(`NVMTLDevice.m:6294-6327`), the capability-record serialisation, buffer heap
attribute swizzling, and everything that needs IOKit or a live device. They are
device queries, not family/feature gates.

## 7. Coverage

| Measure | Value |
|---|---:|
| `NVMTLFamilyGate.h` inspected | 98 lines (whole file) |
| Policy lines ported | 59 (`26-84`), plus the two SPI signatures |
| `NVMTL4.m` inspected / ported | 135 / 54 (`66-119`) |
| `NVMTLDevice.m` inspected | ~450 lines across 6040-6349, 8275-8329, 8635-8720 |
| `NVMTLDevice.m` queries modelled | 34 feature/limit bits |
| Python expectations reproduced | 16 of 16 |
| Named families | 9 (`Apple1`, `Apple9`, `Mac1`, `Mac2`, `Common1..3`, `Metal3`, `Metal4`) |
| Advertisable families | 7 |
| Tests | 40 + 1 doctest, all passing on Windows |

Test files:

| File | Tests | Covers |
|---|---:|---|
| `tests/family_values.rs` | 6 | raw values, names, baseline set, Apple classification |
| `tests/family_gate_truth_table.rs` | 4 | Python harness port, all 8 gate combinations, raw form, unknown values |
| `tests/decision_tests.rs` | 14 | advertised-set table, Metal3/Metal4 separation, no device, paravirt, receipts, monotonicity, Apple sweep, `Capabilities` consistency |
| `tests/capability_tests.rs` | 9 | feature truth table, refusals, tiers, limits, working set, mesh tri-state, unified-memory hook |
| `tests/env_tests.rs` | 7 | env flag edge cases, receipt parsing, receipt-file predicate, profile parser, flag lookup |
| `src/lib.rs` doctest | 1 | the documented default advertisement |

`docs/COVERAGE.md` still has the `nvmtl-caps` row at 0/pending. It was not
edited because this lane may only create `crates/nvmtl-caps/**` and this file;
the coordinator should set it to: source `NVMTLDriver/NVMTLFamilyGate.h`,
lines read 98 + 135 + ~450, lines ported ~147 (113 header/gate + the ~34-line
`supportsFamily:` block), tests 41, status `ported / host-tested`.

## 8. Unresolved items

1. **Receipt policy decision** (§5.1). The port ships the C behaviour. If
   "receipts never auto-enable" is the intended product rule, `NVMTL4.m:107-112`
   must change and T4.06 in the checklist must be rewritten.
2. **Apple2..Apple8 device-level hole** (§5.2). Fix belongs in `NVMTLDevice.m`,
   not in this crate.
3. **Mesh output truth** (§5.4). README and the 0.9.42 code comment disagree;
   only a fresh `metal_mesh_test`/`mtl4_mesh_test` pixel run settles it.
4. **`float`/`double`/`half` FP configs** (`NVMTLDevice.m:6346-6348` return 0)
   and the `MTLDeviceInfo` limits table were not modelled: they are device
   tables, not gate policy.
5. **`MTLGPUFamilyApple2`..`Apple8` numeric values** are not named in the driver
   source, so the crate classifies them by the contiguous 1001..1009 block
   rather than by invented variants.
6. **Base-class answers under `0x2710`** for `Common1`/`Common2` come from
   Apple's `MTLIOAccelDevice`, which is not in the tree. `decide` refuses all
   baseline families under that profile; if the base class is later observed to
   answer YES for a Common family, `decide_with_gates` needs a `base_answers`
   input.

## 9. Fidelity notes

- `FamilyGates::allowed` matches the C function including the ordering
  (`baseline` first, null gates second, Metal3 ignores Metal4 bits).
- `family_allowed(.., None)` reproduces the C null-pointer branch.
- `env_flag` reproduces `v && v[0] && v[0] != '0'`, including `"01"` → off.
- `parse_feature_profile` follows `strtoul(..., 0)` for decimal, `0x`/`0X` hex
  and leading-zero octal; signs and overflow fail closed to `0` (documented
  approximation, no effect on `0x2710`/`0x2711`).
- The advertised set is monotonic in the flag bits; the test asserts it over
  all 8×8 pairs with and without receipts.
- `Capabilities::resolve` derives its family set from `decide`, and a test
  asserts they never disagree.
