# PORT-nv-ffi: the C ABI layer, pass 1

Status: 2026-11-28. **Partial by design.** Three of the fifteen crates are
wired end to end:

| Header | Crate | Declared | Exported | Missing |
|---|---|---:|---:|---:|
| `shims/include/nv_gsp_fw.h` | `nvgsp-fw` | 21 | 20 | 1 |
| `shims/include/nv_gsp_control.h` | `nvgsp-gsp` | 22 | 22 | 0 |
| `shims/include/nv_mtl_caps.h` | `nvmtl-caps` | 11 | 11 | 0 |
| **total** | | **54** | **53** | **1** |

Three of the 53 exports carry a documented header caveat (the signature is
implementable, but the declaration disagrees with the C++/crate and the wrapper
had to choose an interpretation). They are listed in §4 and in
`crates/nv-ffi/src/inventory.rs`.

Nothing in this document is a readiness claim for the driver. It describes what
this crate compiles and what was executed on the Windows host. The macOS link
and the C smoke test in §8 were **not** run here.

---

## 1. The crate

```
crates/nv-ffi/
  Cargo.toml              crate-type = ["staticlib", "rlib"]
  src/lib.rs              #![no_std], the only `unsafe` holder in the workspace
  src/common.rs           nv_abi / nv_buf / nv_cbuf / nv_range and the status table
  src/gsp_fw.rs           nv_gsp_fw.h
  src/gsp_control.rs      nv_gsp_control.h
  src/mtl_caps.rs         nv_mtl_caps.h
  src/inventory.rs        declaration/export ledger (machine readable)
  tests/support/mod.rs    extern "C" declarations + name→address table
  tests/header_agreement.rs
  tests/abi_calls.rs
```

The crate itself is `#![no_std]` and allocates nothing. It depends on the three
crates by path, so adding it did not touch the root `Cargo.toml`
(`members = ["crates/*"]` already covers it) or the three crates.

`unsafe` discipline: every pointer is null-checked before a slice or reference
is formed; every `hdr.size` on a struct that has one is compared with the v1
struct size before a field is read or written; every `unsafe` block carries a
`// SAFETY:` line. There is no `unwrap`/`expect`/indexing on caller-controlled
lengths, so no branch can panic across the boundary.

### 1.1 `no_std` and allocation

* `nvgsp-fw` is `no_std`, allocation-free.
* `nvgsp-gsp` is `no_std` + `alloc`; its `Vec`-returning builders are used by
  `record_build_*`, `registry_*` and `queue_write`. The wrapper copies the
  result into the caller's `nv_buf` and drops the `Vec`. A kext staticlib
  therefore needs a `#[global_allocator]` (`shims/README.md` §3), exactly as
  `docs/SHIMS.md` §2.6 says.
* `nvmtl-caps` is **not** `no_std` today. Its only `std` use is
  `PerProcessFlags::from_env`, which this ABI never calls, but the crate still
  links `std`. The GSP half does not reference `std`; a kext that calls the
  `nv_mtl_caps_*` symbols will pull `std` in until `nvmtl-caps` grows a
  `no_std` gate. This is the reason a feature-gated `mtl-caps` module is the
  first follow-up in §9, not something solved here.

### 1.2 Handles

None of the three headers in this pass exposes an opaque handle (`*_create` /
`*_destroy`). All three are value/parse APIs, so there is no
`Box::into_raw`/`from_raw` in the crate. The handle pattern from
`shims/templates/ffi_skeleton.rs` remains the template for `nvgsp-mem`,
`nvgsp-va`, `nvgsp-fifo`, `nvmtl-air`, `nvaccel` and `nvdisplay-native`
in the next passes.

### 1.3 ABI header rules as implemented

* Output structs: `hdr.size` must be at least `sizeof(v1 struct)` or the call
  returns `NV_ERR_ABI` **before writing anything**. On success the wrapper
  writes `hdr.size = sizeof(v1 struct)`, `abi_version = 1`, `flags = 0`,
  `crate_id` and `crate_version` (`major<<16 | minor<<8 | patch`).
* Const input structs (`nv_gsp_fw_system_info`, `nv_gsp_control_expected`,
  `nv_gsp_control_enqueue` in `queue_write`, `nv_gsp_control_msgq_v2` in
  `status_view`, `nv_mtl_caps_flags`, `nv_mtl_caps_receipts`,
  `nv_mtl_caps_families` in `supports_family`, `nv_gsp_fw_fb_layout`): the
  header is size-checked but cannot be written back, because C declares the
  object `const`. Documented where it matters; the C++ does not write back
  either.
* Fixed value types without an `nv_abi` header (`nv_gsp_fw_wpr_meta`,
  `nv_gsp_fw_boot_ucode_desc`, `nv_gsp_fw_boot_dma`, `nv_gsp_fw_gmc_header`,
  `nv_range`, `nv_span`, `nv_uuid`) are copied whole and need only a non-null
  pointer.

---

## 2. `nvgsp-fw` — 21 declared, 20 exported

| # | Symbol | Crate call | Notes |
|---:|---|---|---|
| 1 | `nv_gsp_fw_abi_info` | — | `crate_id = 1` |
| 2 | `nv_gsp_fw_function_count` | — | 21 (declarations, see §3) |
| 3 | `nv_gsp_fw_package_parse` | `package::parse_package` | header/entries copied after the parse succeeds |
| 4 | `nv_gsp_fw_package_component` | — | entry lookup over the parsed struct; type 1..=6 |
| 5 | `nv_gsp_fw_booter_parse` | `booter::parse_booter_load` | ranges are pointer offsets into the input |
| 6 | `nv_gsp_fw_booter_signature` | — | same arithmetic as `booter::signature_for_fuse`, applied to the serialized view (the crate helper needs the bytes; the header carries only ranges) |
| 7 | `nv_gsp_fw_fwsec_parse` | `fwsec::parse_fwsec_v3` | `bytes` = `44 + count*384` descriptor + image |
| 8 | `nv_gsp_fw_fwsec_signature` | — | same selection rule as `fwsec::fwsec_signature_for_fuse_index` over the serialized descriptor |
| 9 | ~~`nv_gsp_fw_fwsec_patch_frts`~~ | — | **missing, see §3** |
| 10 | `nv_gsp_fw_vbios_fwsec_parse` | `vbios::parse_vbios_fwsec` | descriptor/image ranges relative to the ROM |
| 11 | `nv_gsp_fw_sequencer_validate` | `sequencer::SequencerProgram::{decode,validate}` | `header_words = 20` |
| 12 | `nv_gsp_fw_sequencer_instruction` | `SequencerProgram::instruction` | `word_index` = the requested index |
| 13 | `nv_gsp_fw_gmc_build_init` | `gmc::build_gmc_init` | NULL registry = absent; non-NULL/0 = present-but-empty (the C++ `RegistryTooSmall` case) |
| 14 | `nv_gsp_fw_gmc_parse_response` | `gmc::parse_gmc_init_response` | |
| 15 | `nv_gsp_fw_gmc_mmu_notice` | `gmc::parse_gmc_mmu_notice615` | |
| 16 | `nv_gsp_fw_wpr_build_meta` | `wpr::build_ad103_wpr_meta` | 84-byte descriptor is decoded first |
| 17 | `nv_gsp_fw_wpr_plan_fb` | `wpr::plan_ad103_fb_layout` | |
| 18 | `nv_gsp_fw_wpr_radix_layout` | `wpr::radix_layout` | four non-null output pointers |
| 19 | `nv_gsp_fw_initargs_build` | `initargs::build_gsp_arguments` + `write_to` | 184-byte image; short buffer sets `*out_written = 184` |
| 20 | `nv_gsp_fw_staging_check` | `staging::gsp_staging_checks` | |
| 21 | `nv_gsp_fw_unload_blob` | `nvgsp_fw::UNLOAD_AD10X` (user-supplied at build time) | `nv_cbuf` into the staticlib `.rodata`; `NV_ERR_NOT_FOUND` when built without firmware |

Pointer `nv_cbuf`/`nv_buf` arguments follow `nv_common.h`: NULL with length 0 is
the empty input; NULL with a non-zero length and lengths above `isize::MAX`
return `NV_ERR_BAD_ARGUMENT`.

Layout note for `nv_gsp_fw_fwsec_parse`: the header says "`bytes` is descriptor
+ image + signature table", but `fwsec::parse_fwsec_v3` requires the signature
table to be part of the descriptor block (`descriptor.len() == 44 +
signature_count * 384`). The C++ call site `NVGspVbios.hpp:134` is
`parseFwsecV3(rom + descriptor, descriptorSize, rom + imageOffset,
desc.storedSize, ...)` with `imageOffset = descriptor + descriptorSize`, i.e.
descriptor first, image immediately after. The wrapper uses that split at
`44 + count*384`; the header sentence is read as "descriptor (header +
signature table) + image".

---

## 3. Missing export: `nv_gsp_fw_fwsec_patch_frts`

This declaration cannot be implemented from the information it receives:

```c
int32_t nv_gsp_fw_fwsec_patch_frts(const nv_gsp_fw_fwsec *view,
                                   uint32_t fuse_version,
                                   uint64_t frts_offset,
                                   uint32_t init_command,
                                   nv_buf output,
                                   uint64_t *out_written);
```

`fwsec::patch_fwsec_frts` starts with
`output[..stored_size].copy_from_slice(view.image)`, i.e. it needs the firmware
bytes. `nv_gsp_fw_fwsec` carries only `image: nv_range` — an offset relative to
the buffer that was passed to `nv_gsp_fw_fwsec_parse`. No argument of
`patch_frts` is that buffer, so the bytes are not reachable. The alternatives
were:

* cache the last parse input in a hidden global — rejected: not thread-safe,
  leaks, and the kext holds its own mapping;
* treat `output` as pre-filled and alias it as `view.image` — rejected:
  `&FwsecView` and `&mut output` would alias the same memory (UB) and the
  header does not document that contract;
* skip it and say so — chosen.

To unblock, add an **additive v2 symbol** (never renumber v1):

```c
/* v2: the image bytes the patch copies from. */
NV_API int32_t nv_gsp_fw_fwsec_patch_frts_v2(const nv_gsp_fw_fwsec *view,
                                             nv_cbuf image, /* view->image bytes */
                                             uint32_t fuse_version,
                                             uint64_t frts_offset,
                                             uint32_t init_command,
                                             nv_buf output,
                                             uint64_t *out_written);
```

The inventory entry stays `Missing` with this reason; `tests/header_agreement.rs`
asserts that the missing list is exactly this one name, so it cannot grow
silently, and `tests/abi_calls.rs` cannot call it.

`nv_gsp_fw_function_count()` returns **21**, the number of declarations, which
is what the header comment promises ("Number of functions declared in this
header"). It is not an export count; the export ledger is
`nv_ffi::inventory` plus the tests.

---

## 4. `nvgsp-gsp` — 22 declared, 22 exported, 3 caveats

| # | Symbol | Crate call |
|---:|---|---|
| 1 | `nv_gsp_control_abi_info` | — (`crate_id = 2`) |
| 2 | `nv_gsp_control_function_count` | — (22) |
| 3 | `nv_gsp_control_build` | `control::build_control_into`, plus the 3900-byte transport limit (params ≤ 3860) |
| 4 | `nv_gsp_control_decode_reply` | `control::decode_control_reply` |
| 5 | `nv_gsp_control_msgq_write` | `MsgqV2Header::production().write_into` — **caveat** |
| 6 | `nv_gsp_control_msgq_parse` | `MsgqV2Header::parse` — **caveat** |
| 7 | `nv_gsp_control_status_view` | `StatusHeaderView::from_v2` + `is_linked` |
| 8 | `nv_gsp_control_enqueue_plan` | `msgq::plan_enqueue` |
| 9 | `nv_gsp_control_queue_plan` | `CommandQueue::new(write).plan` |
| 10 | `nv_gsp_control_queue_write` | `msgq::write_record` |
| 11 | `nv_gsp_control_status_entry` | `msgq::status_entry_offset` |
| 12 | `nv_gsp_control_publish_status_read` | `msgq::publish_status_read` |
| 13 | `nv_gsp_control_record_build_rpc` | `msgq::build_rpc_record` |
| 14 | `nv_gsp_control_record_build_control` | `msgq::build_control_record` |
| 15 | `nv_gsp_control_element_parse` | `msgq::parse_element` — **caveat** |
| 16 | `nv_gsp_control_registry_build` | `registry::build_registry` |
| 17 | `nv_gsp_control_registry_nvkv` | `registry::encode_nvkv` |
| 18 | `nv_gsp_control_sequence_next` | `RpcSequencer::{set_counter,next_sequence}` |
| 19 | `nv_gsp_control_init_queue_reset` | `init_args::init_queue_reset_state` |
| 20 | `nv_gsp_control_aux_read` | `DpAuxParams::read_with` + `to_bytes` |
| 21 | `nv_gsp_control_aux_reply_decode` | `commands::decode_dp_aux_reply` |
| 22 | `nv_gsp_control_diagnostic_request` | `diagnostic::diagnostic_request_615` |

Buffer-writing calls (`build`, `record_build_*`, `registry_*`, `msgq_write`,
`aux_read`) apply the header preamble: a short `nv_buf` returns
`NV_ERR_NO_SPACE` with the required length in `*out_written`.

### 4.1 Caveat 1: `nv_gsp_control_msgq_write`

The v2 **wire** header (`MsgqV2Header`, 32 bytes) has fields
`version, size, msgSize, msgCount, entryOff, reserved[3]` — no producer or
consumer pointers. The declaration takes `write_ptr` and `rx_head`, which do not
exist in that structure. The wrapper:

* writes the exact `MsgqV2Header::production()` image;
* requires both arguments to be zero. A non-zero value returns
  `NV_ERR_BAD_ARGUMENT` rather than being silently dropped or written into
  `reserved[]` (which would publish a non-conformant queue header).

The compatibility view with pointer slots is `nv_gsp_control_status_view`, which
takes the absolute indices as arguments.

### 4.2 Caveat 2: `nv_gsp_control_msgq_parse`

`nv_gsp_control_msgq_v2` declares `write_ptr` and `rx_head` between `msg_count`
and `entry_off`, but the 32-byte v2 image has `entry_off` at word 4 and three
reserved words after it. The wrapper parses the wire header and reports
`write_ptr = 0`, `rx_head = 0`; `version` is the raw version word
(`minor<<16 | major`), `entry_off` is the wire value. Callers that need the
slot numbers call `nv_gsp_control_status_view`.

### 4.3 Caveat 3: `nv_gsp_control_element_parse`

`nv_gsp_control_element` names its six words
`owner, type, size, flags, status, reserved`. `NVGspInitAbi.hpp:73-80` (and
`nvgsp_gsp::GspQueueElementHeader`) name them
`mctpMagic, mctpPayloadSize, mctpHeader, nvdmHeader, nvdmPayloadSize,
reserved`. The layout is identical (6 × u32 = 24 bytes), so the words are
copied positionally and the shim must read the MCTP meaning:

| ABI field | actual meaning |
|---|---|
| `owner` | `mctpMagic` (`"MCTP"` = `0x4D435450`) |
| `type` | `mctpPayloadSize` |
| `size` | `mctpHeader` (`0xC0000001`) |
| `flags` | `nvdmHeader` |
| `status` | `nvdmPayloadSize` |
| `reserved` | `reserved` |

Renaming the C fields is a header change, which this pass may not make; the
inventory records the caveat instead.

### 4.4 Interpretations that are not caveats

* `nv_gsp_control_publish_status_read`: `*out_current` receives the new
  monotonic counter, `*out_requested` echoes `requested` (the crate's
  `(delta, new_counter)` pair loses `requested`). The caller stores the pair.
* `nv_gsp_control_status_entry`: `slot` is not bounded, matching the C++
  `statusEntryOffset`; the shim must pass `0..63`.
* `nv_gsp_control_aux_reply_decode`: a refused RPC is decoded, not rejected:
  `out->status` gets `Status::first()` and the function returns `NV_OK`.
  Structural failures return the mapped error.
* `nv_gsp_control_init_queue_reset`: state codes are `0 = Parse`,
  `1 = AwaitProducer`, `2 = TimedOut` (declaration order of the crate enum).
* `nv_gsp_control_build` enforces `NV_GSP_CONTROL_MAX_PARAMS = 3860` itself
  with `NV_ERR_RANGE`, because the crate's `build_control_into` deliberately
  does not (`docs/SHIMS.md` §3.2).

---

## 5. `nvmtl-caps` — 11 declared, 11 exported

| # | Symbol | Crate call |
|---:|---|---|
| 1 | `nv_mtl_caps_abi_info` | — (`crate_id = 9`) |
| 2 | `nv_mtl_caps_function_count` | — (11) |
| 3 | `nv_mtl_caps_decide` | `decide` |
| 4 | `nv_mtl_caps_decide_process` | `decide_per_process` |
| 5 | `nv_mtl_caps_supports_family` | `GpuFamily::from_raw` + mask bit |
| 6 | `nv_mtl_caps_resolve` | `Capabilities::resolve` |
| 7 | `nv_mtl_caps_working_set` | `recommended_max_working_set` |
| 8 | `nv_mtl_caps_family_name` | `family_name` |
| 9 | `nv_mtl_caps_env_flag` | `env_flag` |
| 10 | `nv_mtl_caps_feature_profile` | `parse_feature_profile` |
| 11 | `nv_mtl_caps_receipt_honored` | `receipt_file_honored` |

Notes:

* `AdvertisedFamilies` has no public mask constructor. `mask_of()` rebuilds the
  8-bit mask from `contains()` + `advertised_index()`, and
  `nv_mtl_caps_supports_family` decodes it with the same `GpuFamily::from_raw`
  rules as `supports_family_raw`. Both use public API only and are exact.
* `nv_mtl_caps_env_flag`: `NULL` is unset. A non-NULL value is a C byte string;
  valid UTF-8 goes through `env_flag`, invalid UTF-8 falls back to the same
  first-byte rule (`non-empty && first != '0'`) so a non-UTF-8 environment value
  is not misreported.
* `nv_mtl_caps_feature_profile`: `NULL` yields `DEFAULT_FEATURE_PROFILE`
  (`0x2711`), because the header documents "default 0x2711" and the crate's
  `parse_feature_profile(None)` returns 0; the default is normally chosen by
  `PerProcessFlags::from_lookup`. A present-but-unparsable value yields 0.
* `nv_mtl_caps_working_set`: `has_total == 0` → `None` → 14 GiB fallback;
  otherwise `> 2048 MiB ? (mb - 1024) << 20 : 14 GiB`.

---

## 6. Deferred: the other twelve headers

Not wired in this pass. Each needs its own pass because it adds handles and/or
callback tables:

| Header | Crate | Declared | Handles / callbacks |
|---|---|---:|---|
| `nv_gsp_mem.h` | `nvgsp-mem` | 30 | heap/clock/owners handles, `evict_fn` callback |
| `nv_gsp_va.h` | `nvgsp-va` | 27 | arena handle, `nv_gsp_va_backend` table |
| `nv_gsp_fifo.h` | `nvgsp-fifo` | 31 | ring/scheduler/stamp handles, wait/stamp I/O tables |
| `nv_gsp_display.h` | `nvgsp-display` | 32 | none (large value structs) |
| `nv_gsp_video.h` | `nvgsp-video` | 30 | h264/hevc/encoder handles |
| `nv_mtl_air.h` | `nvmtl-air` | 10 | `nv_mtl_air_metallib` (borrows the container), `defines_fn` callback |
| `nv_accel.h` | `nvaccel` | 42 | launch/crash/flip/stamp handles, 16-entry port table |
| `nv_display.h` | `nvdisplay-native` | 32 | head/hotplug/cursor handles, gamma store table |
| **deferred total** | | **7** | |

`nvprobe` and `nvvt` still have no headers (`docs/SHIMS.md` §3.16, Q13).

The counts are the `docs/SHIMS.md` §3 declarations (367 across all fifteen
headers; 54 are this pass, 313 are deferred). This crate does not claim them,
and no `nv_*_function_count` exists for them yet.

---

## 7. Error mapping

The 19 `nv_status` values are `common::NV_*`. Mappings that are not obvious:

| Crate error | `nv_status` | Why |
|---|---|---|
| short input (`TooShort`, `DescriptorTooShort`, command-list bounds) | `NV_ERR_TRUNCATED` | header table: "parser input shorter than the header" |
| short output (`ShortBuffer`, `CapacityTooSmall`, `OutOfSpace`) | `NV_ERR_NO_SPACE` | output buffer too small |
| magic/header/field mismatch (`BadMagic`, `BadMctpMagic`, `BadPcirSignature`, `HeaderReservedNotZero`) | `NV_ERR_CHECKSUM` | the input failed an integrity check |
| offset/size out of window (`*OutOfRange`, `*BeyondLength`, `*TooLarge`, `EntryOverlapsPrevious`) | `NV_ERR_RANGE` | |
| valid but unsupported version/opcode (`UnsupportedVersion`, `FwsecParseError::BadVersion`, `UnknownOpcode`) | `NV_ERR_UNSUPPORTED` | |
| missing component/selector (`MissingComponent`, no signature for fuse) | `NV_ERR_NOT_FOUND` | |
| reply echo mismatch (`Mismatch`) | `NV_ERR_STATE` | call sequence / wrong reply |
| ring full (`QueueFull`) | `NV_ERR_FULL` | |
| staging twice (`AlreadyReady`) | `NV_ERR_STATE` | |
| three-way bool/enum (`nv_mtl_mesh`, `nv_mtl_receipt`, null+length) | `NV_ERR_BAD_ARGUMENT` | bad enum / null pointer |

Every `match` on a crate error enum is exhaustive (no `_` arm), so adding a
variant to a crate is a compile error here rather than a silent miscode.

---

## 8. Build and test

### 8.1 Host verification (executed on Windows, 2026-11-28)

```powershell
cargo test -p nv-ffi           # 24 tests, all pass
cargo clippy -p nv-ffi --all-targets   # clean
cargo build -p nv-ffi --release        # nv_ffi.lib (Windows staticlib)
```

Test breakdown:

* `tests/header_agreement.rs` (8 tests): scans the three headers for `NV_API`
  declarations and compares the name set with `inventory::INVENTORY`; checks
  `nv_*_function_count()` against the declaration count; compares the
  implemented inventory entries with the generated symbol-address table;
  asserts the missing list is exactly `nv_gsp_fw_fwsec_patch_frts`; asserts the
  fixed ABI image sizes (32/44/256/84/40/40/56/48/40/48/44/24/24/176).
* `tests/abi_calls.rs` (16 tests): calls **all 53 exports** through the C
  signatures declared in `tests/support/mod.rs`. Valid and invalid inputs for
  every parser; the package fixture is a full 1 MiB + 6-component v2 package
  whose Booter Load component also exercises `booter_*`; the VBIOS fixture is a
  complete two-image PCIR/BIT/Falcon/FWSEC walk and is validated by
  `nvgsp_fw::vbios::parse_vbios_fwsec` before the C ABI sees it.

What the tests do **not** prove: a C compiler ever saw these symbols, the
macOS linker accepts the archive, the kext can link it, or that any parser is
correct beyond the fixtures. The crates' own tests carry the source-parity
evidence.

### 8.2 Staticlib build, `panic = "abort"`

The workspace root owns profiles and already has
`[profile.release] panic = "abort"`; a member crate cannot set a profile
(Cargo ignores it with a warning). The release archive is therefore built with
abort-on-panic. For a debug archive, pass the flag explicitly.

macOS (what the shim/kext lane would run):

```sh
# from the repo root
cargo build -p nv-ffi --release
# -> target/release/libnv_ffi.a

# or, if a debug archive is wanted without touching the workspace profile:
cargo rustc -p nv-ffi --crate-type staticlib -- \
  -C panic=abort -C lto -C codegen-units=1
# -> target/debug/libnv_ffi.a (abort-on-panic)
```

The archive contains one global symbol per export (`#[unsafe(no_mangle)]`), so
LTO/archive-member selection cannot drop an entry point that the shim
references. `nv_*_function_count()` is a cheap link smoke test, as
`docs/SHIMS.md` §6 asks; it is not a full export check — the inventory test is.

### 8.3 The C smoke test a macOS shim would run

Not executed here (Windows host, no Apple SDK). On a macOS build host:

```sh
cd /path/to/macos-all-drivers-rust
cargo build -p nv-ffi --release

cat > /tmp/nv_ffi_smoke.c <<'EOF'
#include <stdio.h>
#include "nv_common.h"
#include "nv_gsp_fw.h"
#include "nv_gsp_control.h"
#include "nv_mtl_caps.h"

int main(void)
{
    nv_abi abi = {0};
    nv_mtl_caps_flags flags = {0};
    nv_mtl_caps_receipts receipts = {0};
    nv_mtl_caps_families families = {0};

    abi.size = (uint32_t)sizeof(abi);
    if (nv_gsp_fw_abi_info(&abi) != NV_OK) return 1;
    if (abi.crate_id != NV_CRATE_GSP_FW || abi.abi_version != NV_ABI_VERSION) return 2;

    if (nv_gsp_fw_function_count() != 21) return 3;
    if (nv_gsp_control_function_count() != 22) return 4;
    if (nv_mtl_caps_function_count() != 11) return 5;

    NV_ABI_INIT(&flags);
    flags.metal3 = 1;
    flags.opengl = 1;
    flags.feature_profile = 0x2711;
    NV_ABI_INIT(&receipts);          /* both receipts absent */
    NV_ABI_INIT(&families);

    if (nv_mtl_caps_decide(1, &flags, &receipts, &families) != NV_OK) return 6;
    if (families.count != 6 || families.mask != 0x3fu) return 7;

    puts("nv-ffi smoke: OK");
    return 0;
}
EOF

clang -std=c11 -Wall -Wextra -Werror \
  -I shims/include \
  /tmp/nv_ffi_smoke.c \
  target/release/libnv_ffi.a \
  -o /tmp/nv_ffi_smoke

/tmp/nv_ffi_smoke
```

`-lSystem` is implicit in clang on macOS. The three crates used here need no
framework of their own; if the linker reports the allocator (`malloc`/`free`)
or `std` symbols, the shim's own link line must provide them (see §1.1 for the
caps/std and kext/allocator caveats). For a kext link, the archive is the same
file, linked through the kext's `libkmod` world; that link is unverified and
belongs to the kext lane.

---

## 9. Known limits and next steps

1. **`nv_gsp_fw_fwsec_patch_frts`** — blocked on an additive v2 symbol (§3).
2. **`nvmtl-caps` is not `no_std`** — feature-gate the `mtl_caps` module (and
   its inventory block) so a kext build can compile `nvgsp-fw` + `nvgsp-gsp`
   only.
3. **`nvgsp-gsp` allocator** — the staticlib needs a `#[global_allocator]` in
   the kext; the wrappers themselves never allocate, but the three `Vec`
   builders do. A no-alloc variant would need new crate entry points.
4. **`nv_gsp_control_msgq_*`** and **`nv_gsp_control_element`** — header
   wording/field-name defects; fixed by additive v2 structs/symbols, not by
   this wrapper.
5. **Other twelve headers** — §6.
6. **Verification gap** — no C compile, no macOS link, no kext link. Windows
   `cargo test` and `clippy` are green; that is the whole claim.
