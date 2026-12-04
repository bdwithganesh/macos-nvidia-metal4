# PORT-nv-ffi-gpu: the C ABI layer for `nv_accel.h` and `nv_display.h`

Status: 2026-11-28. **All 74 declarations are exported.** Host-tested on Windows
(`cargo test -p nv-ffi-gpu`: 34 tests pass; `cargo clippy -p nv-ffi-gpu
--all-targets`: clean; `cargo build -p nv-ffi-gpu --release` produces the
staticlib). Nothing in this document is a readiness claim for the driver: no C
compiler, macOS linker, kext link or hardware run was performed here, and the
two underlying crates are themselves host-tested, not hardware-validated.

| Header | Crate | Declared | Exported | Deferred | Caveats |
|---|---|---:|---:|---:|---:|
| `shims/include/nv_accel.h` | `nvaccel` | 42 | 42 | 0 | 12 |
| `shims/include/nv_display.h` | `nvdisplay-native` | 32 | 32 | 0 | 10 |
| **total** | | **74** | **74** | **0** | **22** |

"Deferred" is zero: there is no declaration this wrapper chose not to export.
"Caveat" means the export is implemented, but one v1 struct cannot express a
value the crate produces (or the header states no convention), so the wrapper
documents an interpretation in §6. `crates/nv-ffi-gpu/src/inventory.rs` is the
machine-readable form of this table; `tests/header_agreement.rs` asserts it.

---

## 1. The crate

```
crates/nv-ffi-gpu/
  Cargo.toml              crate-type = ["staticlib", "rlib"], name nv_ffi_gpu
  src/lib.rs              crate docs, `unsafe` policy, panic/allocation notes
  src/common.rs           nv_abi / nv_buf / nv_cbuf / nv_range and nv_status
  src/accel.rs            nv_accel.h (42)
  src/display.rs          nv_display.h (32)
  src/inventory.rs        declaration/export ledger (machine readable)
  tests/support/mod.rs    extern "C" declarations, symbol table, C-style callbacks
  tests/header_agreement.rs
  tests/abi_calls.rs
```

The crate depends only on `nvaccel` and `nvdisplay-native` by path. It did not
touch the root `Cargo.toml` (`members = ["crates/*"]` already covers it) or the
two crates.

### 1.1 `unsafe`, panics and unwinding

* `#![forbid(unsafe_op_in_unsafe_fn)]`; every `unsafe` block has a `// SAFETY:`
  line. Every pointer is null-checked before a reference or slice is formed,
  every `hdr.size` is compared with the v1 size before a field is read, and
  every caller length is checked with `isize`/`usize` bounds before a slice is
  created.
* There is no `unwrap`, `expect`, or indexing on a caller-controlled length.
  A malformed argument is an `nv_status`; nothing to panic on.
* Release builds inherit the workspace's `[profile.release] panic = "abort"`,
  so an unforeseen bug aborts instead of unwinding across the C boundary. The
  debug test profile unwinds, which is why the no-panic rule is enforced by
  construction, not by `catch_unwind` (forbidden by `docs/SHIMS.md` §2.6).
* `nvaccel` is `std`: property dictionaries and AGDC overrides allocate through
  the global allocator. A kext staticlib must provide a `#[global_allocator]`,
  exactly as `shims/README.md` §3 says for `nvgsp-gsp`.
* `nv_accel_start` interns the bundle version because the crate's
  `StartInputs::version` is `&'static str`. Each distinct version is leaked
  once (a bounded, documented allocation); `gate::start` needs the value for
  the duration of `start()` only, but the type does not allow borrowing.
* The wrapper starts no thread and holds no lock apart from the version intern
  pool. Handles are not thread-safe: the caller serialises calls with the kext
  lock, as the C++ does.

### 1.2 ABI header rules as implemented

* Output structs: `hdr.size` must be at least the v1 `sizeof` or the call
  returns `NV_ERR_ABI` **before writing or causing a side effect**. On success
  the wrapper writes `hdr.size = sizeof(v1)`, `abi_version = 1`, `flags = 0`,
  `crate_id` (10 or 11) and `crate_version` (`major<<16 | minor<<8 | patch`).
* Const input structs are size-checked but not written back (C declares them
  `const`).
* `nv_buf`/`nv_cbuf`: NULL with length 0 is the empty buffer; NULL with a
  non-zero length is `NV_ERR_BAD_ARGUMENT`. The fixed-layout AGDC replies and
  the gamma table require their **exact** byte count: shorter is
  `NV_ERR_NO_SPACE`, longer is `NV_ERR_BAD_ARGUMENT` (a longer buffer means the
  caller and header disagree about the struct, not that there is spare room).
* Handles are Rust `Box` owners. NULL is never valid; freeing twice is
  undefined behaviour, the same rule as the C++.

---

## 2. Handles

| C handle | Rust owner | Created / freed |
|---|---|---|
| `nv_accel_launch` | `LaunchSequence` | `nv_accel_launch_create` / `_destroy` |
| `nv_accel_crash_guard` | `CrashGuard` | `nv_accel_crash_create` / `_destroy` |
| `nv_accel_flip_queue` | `FlipQueue` | `nv_accel_queue_create` / `_destroy` |
| `nv_accel_presenter` | `Presenter` | `nv_accel_presenter_create` / `_destroy` |
| `nv_accel_stamp_book` | `StampBook` | `nv_accel_stamp_create` / `_destroy` |
| `nv_display_head` | `edid::Info` + `ScaledTable` + path/boot/aperture | `nv_display_head_create` / `_destroy` |
| `nv_display_hotplug` | `HotplugMachine` + the 20 ms retry bit | `nv_display_hotplug_create` / `_destroy` |
| `nv_display_cursor` | `CursorPolicy` + a **copy** of `nv_display_gsp` | `nv_display_cursor_create` / `_destroy` |

Gamma has no handle: `nv_display_gamma_*` are value/table calls, and
`nv_display_gamma_program` borrows the caller's `nv_display_gamma_store` for the
duration of one call.

### 2.1 Callback lifetime rules

The port tables are copied by value before use. Consequently:

* The `nv_accel_port` table may be a stack temporary; `ctx` and every pointer a
  callback dereferences must stay valid for the duration of
  `nv_accel_start`, `nv_accel_publish_start` or
  `nv_accel_presenter_publish`. No callback is stored past the call.
* Callbacks run synchronously, on the caller's thread, in the order the crate
  would call `AcceleratorPort`/`GspPlatform`/`GammaStore`.
* A property key, its byte payload or a text value is valid **only during that
  callback**; a callee that needs it later must copy it.
* A null callback means "not provided": reads report absent, `start` fails with
  `FamilyStartFailed`, publish/stop/`set_property` are no-ops. Null never turns
  into a success. The two publication-only entry points
  (`nv_accel_publish_start`, `nv_accel_presenter_publish`) are stricter: a table
  with no `publish` callback is refused with `NV_ERR_BAD_ARGUMENT`, because
  returning `NV_OK` would claim properties were written when nothing ran.
* `nv_display_cursor_create` copies the whole `nv_display_gsp`, so the caller's
  table only has to be valid for the create call; `ctx` and the callback
  targets must outlive the cursor handle. This is a documented relaxation of
  the header's "`gsp` must outlive the policy" (copying satisfies it by
  construction).
* The gamma store table is borrowed for `nv_display_gamma_program` only.

---

## 3. `nv_accel.h` — 42 exports

| # | Symbol | Crate call |
|---:|---|---|
| 1 | `nv_accel_abi_info` | — (`crate_id = 10`) |
| 2 | `nv_accel_function_count` | — (42 declarations) |
| 3 | `nv_accel_start` | `gate::start` through `PortAdapter` |
| 4-8 | `nv_accel_launch_*` | `LaunchSequence::{new,step,on_go,failure}` |
| 9-14 | `nv_accel_crash_*` | `CrashGuard::{new,on_boot,arm,disarm,armed}` |
| 15 | `nv_accel_agdc_size` | attribute size table |
| 16 | `nv_accel_agdc_vendor_info` | `agdc::vendor_info` |
| 17 | `nv_accel_agdc_gpu_capability` | `agdc::gpu_capability` |
| 18 | `nv_accel_agdc_flag_word` | `agdc::flag_word` |
| 19 | `nv_accel_agdc_framebuffers` | `agdc::framebuffers` |
| 20 | `nv_accel_agdc_fb_flag` | `agdc::fb_flag` |
| 21 | `nv_accel_agdc_711` | `agdc::build_711_sub` + the GSP override rule |
| 22 | `nv_accel_prop_lookup` | `props::lookup` |
| 23 | `nv_accel_publish_start` | `props::publish_start_properties` |
| 24-28 | `nv_accel_queue_*` | `FlipQueue::{new,submit,take,pending_complete}` |
| 29-35 | `nv_accel_presenter_*` | `Presenter::{new,note_submit,note_presented,queue,note_gamma,publish}` |
| 36-42 | `nv_accel_stamp_*` | `StampBook::{new,begin,record,observe,retire,watchdog}` |

### 3.1 The port table

`nv_accel_port` maps one-to-one to `nvaccel::ports::AcceleratorPort`. The
non-obvious conversions:

| Trait method | Callback result → crate value |
|---|---|
| `start` | `0` → `Ok`; `8` (`NV_ACCEL_NO_MEMORY`) → `NoStampMemory`; any other non-zero → `FamilyStartFailed` |
| `register_vblank` / `unregister_vblank` / `register_stamp` / `submit_flip` / `boot_hold_release` / `gamma_set` | `nv_accel_return`/`kIOReturn` code → `IoReturn`. `1 NotReady`, `2 Busy`→`NotReady` (the crate has no `Busy` variant), `3/4`→`Unsupported`, `5`→`BadArgument`, `6`→`NotPrivileged`, `7`→`NotAttached`, `8`→`NoMemory`, `9`→`IoError`, else `Error` |
| `read_number` / `read_flag` / `read_nvram_flag` | `1` = present (value copied); anything else = absent |
| `ring_progress` / `stamp_region` | non-zero = present |
| `read_number`/`read_flag` service | `GspControl` → `0`, `Pci` → `3` (`PROVIDER`). The crate models no framebuffer/display reads |
| `agdc_711_override` | one call into a 0x1964-byte window (the largest override `agdc` applies). `0` + `*out_len` → `Some(bytes)`; a larger requirement → `None` |

`start`'s three-way mapping is not stated by the header. It is the only split
`gate::start` can act on: no stamp memory is a distinct `StartOutcome`
(`2`), and everything else is `3` (family failed). A shim whose
`nvgsp-stamp-register` was refused should report **success** (the source keeps
starting with native stamps off), exactly as `gate::start` expects.

### 3.2 AGDC replies

The byte layouts and golden values are `nvaccel::agdc`'s (see
`docs/PORT-nvaccel.md` §3). The wrapper only sizes the buffers:

* `nv_accel_agdc_size` answers `0x1→0x2c`, `0x3→4`, `0x711→0x196c`,
  `0x921→0xb0`, `0x925→0xc`, `0x980→0xdc`, `0x2001→0`; unknown attributes are
  `NV_ERR_UNSUPPORTED`.
* `nv_accel_agdc_framebuffers` rejects `count > 2` before the crate's
  `1u64 << n` shift (which would panic in a debug build).
* `nv_accel_agdc_fb_flag` does not zero the reply (a preserved source quirk).
* `nv_accel_agdc_711` has no request input, so it cannot reproduce
  `Agdc::query_711`'s "echo the whole request first". The shim can pre-fill
  `out` if it wants the echo. A non-empty `override_bytes` replaces bytes 8..
  exactly as the GSP override path does and must fit 0x1964 bytes.

### 3.3 Launch / crash

`nv_accel_launch_step`/`_on_go` encode `gate::Action` as the header's kind:
`0 disabled`, `1 poll now`, `2 sleep until` (+`deadline_ns`), `3 send go`
(+`attempt`), `4 go timed out` (+`attempt`), `5 wait go` (+`attempt`),
`6 started`, `7 give up` (+`failure`). `failure` is `0 Disabled`,
`1 ChainNotReady`, `2 GoFailed`. The ported sequence reports the disabled case
as `GiveUp(Disabled)`; the `Disabled` action kind exists in the ABI but no
current state produces it.

`nv_accel_launch_failure` writes `0xffffffff` when there is no failure, because
`0` is the code for `Disabled` and cannot double as "none".

### 3.4 Flip queue and presenter

* `nv_accel_queue_submit` reports `dropped` and the replaced flip; the crate
  replaces a pending flip rather than queueing two.
* `nv_accel_queue_take` zeroes the output when nothing is pending and sets
  `*out_present = 0`.
* `nv_accel_presenter_note` kinds: `0 submit`, `1 presented` (format),
  `2 empty`, `3 render wait`, `4 gamma` (the `gamma_result` code is classified
  **and** stored verbatim as `-gamma-last`). Unknown kinds are refused.
* `nv_accel_presenter_report` saturates the two vblank counters from `u64` to
  `u32`. Several fields have no trigger in this ABI and therefore stay 0:
  `copy_ns` (the C++ measures the copy duration around the copy call),
  `async_flips` (the `FlipQueue` async counter is not one of the note kinds),
  `ce_flips`/`ce_fails` (the CE policy is internal), and
  `vblank_waits`/`vblank_timeouts` (nothing reports a vblank wait). The
  presenter's embedded `FlipQueue` also has no submit entry point here; the
  header exposes `nv_accel_queue_*` for the queue itself.
* `nv_accel_presenter_rings` writes 1024 bytes into each buffer; shorter is
  `NV_ERR_NO_SPACE`, extra bytes are untouched.
* `nv_accel_presenter_publish` emits the same 30 keys, in the same order and
  with the same types, as `statsPublish`. A table with no publish callback is
  refused rather than returning `NV_OK`.

### 3.5 Stamp book

`begin`/`record` reject an index outside `0..2` with `NV_ERR_BAD_ARGUMENT`
(the crate silently ignores it; rejecting cannot change a valid call).
`observe`/`retire` take the two-word mapped page. `watchdog` takes the caller's
`out_of_work`/`gpu_unavailable` flags and the optional `assigned` floor, and
writes the floor back into `base` in every case; `values` is the forced floor
only for `kind == 2` and is zero otherwise.

### 3.6 `DictBools`

The v1 `nv_accel_property.kind` enum has no dictionary value, but
`publish_start_properties` publishes `IOAccelDisplayPipeCapabilities` as an
`OSDictionary` of two booleans. The wrapper uses the additive kind
`NV_ACCEL_PROP_DICT_BOOLS = 5`:

```
number = member count
bytes  = for each member: key bytes, 0x00, one value byte (0 or 1)
```

The shim decodes that payload into the dictionary. A shim that does not know
kind 5 must synthesise `IOAccelDisplayPipeCapabilities` itself
(`DisplayPipeSupported = true`, `TransactionsSupported = true`); the wrapper
cannot drop it silently because that key is what makes CoreDisplay accept the
display pipe. This is the single most important caveat in this pass.

---

## 4. `nv_display.h` — 32 exports

| # | Symbol | Crate call |
|---:|---|---|
| 1-2 | `nv_display_abi_info`, `_function_count` | — (`crate_id = 11`, 32 declarations) |
| 3 | `nv_display_edid_parse` | `edid::parse` |
| 4-16 | `nv_display_head_*` | `edid::Info`, `ScaledTable`, `ModeEnv`, `modes::{default_mode,scaled_ok}` |
| 17 | `nv_display_probe_decide` | `fallback::decide` |
| 18 | `nv_display_probe_scores` | `fallback::probe_scores` |
| 19 | `nv_display_refresh_override` | `fallback::refresh_override_valid` |
| 20-22 | `nv_display_gamma_*` | `gamma::{from_os_table,identity,program}` |
| 23-25 | `nv_display_hotplug_*` | `HotplugMachine::{poll,poll_after_retry,on_edid_result}` |
| 26-30 | `nv_display_cursor_*` | `CursorPolicy::{probe,image_result,cursor_state}` |
| 31-32 | `nv_display_surface_*` | `surface::{fits_aperture,scanout_bytes}` |

### 4.1 The head and the missing `nv_display_head_config` inputs

`nv_display_head_create` takes the EDID, `path`, the boot raster and the
aperture size. The header also declares `nv_display_head_config` (path,
`fRefresh`, `fRefreshOverride`, `fDefaultMode`, boot, aperture) but **no
function takes it**. The wrapper therefore uses:

* `refresh_hz = 60`, `refresh_override = false`;
* `default_mode` derived from the EDID on each `head_mode_info` call (no NVRAM
  override). `nv_display_head_default` still accepts the requested `WxH`, but
  the flag in `nv_display_head_mode_info` cannot see that result.

`tests/header_agreement.rs` fails if a future header starts passing
`nv_display_head_config`, so this assumption cannot go stale silently.

A failed EDID parse does not fail `head_create`: NVDisplay keeps the previous
(here: empty) table, and `nv_display_edid_parse` is the call that reports the
error. `head_replace_edid` is strict: a parse failure keeps the current table
and returns the parser error.

A boot raster above 8192 in either dimension is refused: `ScaledTable::builtin`
multiplies it in `u32`, and 8192 is the crate's own mode-width ceiling.

`nv_display_os_timing` has one active-size pair and a reserved `flags` word.
For a scaled timing, `h_active`/`v_active` are read as the **requested scan-out
size**: `OsTiming.h_active`/`v_active` come from the boot raster (which is what
`scaled_ok` requires) and `h_scaled`/`v_scaled` from the pair. `flags` must be
0; polarity/inset/rotate are then false, which is the only shape the scaler
accepts anyway. A refused timing returns `NV_ERR_UNSUPPORTED`, not a silent
success.

### 4.2 Probe decision

`fallback::decide` needs a `ConsoleInfo` with a base and depth, which
`nv_display_probe_facts` does not carry:

* console base = `bar1.start`, depth = 32. A console at an offset into BAR1
  cannot be expressed and is treated as at `bar1.start`.
* native615 `bytes` = `row_bytes * height` (0 on overflow). The shim's
  `native615_valid` flag is honoured before the crate re-validates: a zero flag
  passes no native615 facts.

The decision field numbers are the header's: owner `0 NVDisplay`, `1
NVFramebuffer`, `2 IONDRVFramebuffer`; path `0 native615`, `1 gop console`.

### 4.3 Gamma

`nv_display_gamma_os` maps `GammaError::{NoData,ChannelCount,DataCount,DataWidth}`
to `NV_ERR_BAD_ARGUMENT` and `BufferTooShort` to `NV_ERR_TRUNCATED`.
`nv_display_gamma_program` requires both store callbacks, writes the status
struct even when programming fails, and returns the `nv_status` mapping of
`gamma::program`'s `Return`. Because this ABI keeps no `GammaStats` between
calls, a failed programming reports `verified = 0`, `mismatch = 0` rather than
the previous success's values. The store callbacks are the
`NVGspControl::vramAccess` boundary: read 2058 dwords, write 2058 dwords.

### 4.4 Hotplug

The v1 sample has no display id, no transport-error case, and combines the link
sample with an EDID read result:

* `present == 0` → `NoDevice`; `present && lanes_locked` → `Locked`;
  otherwise `Unlocked` with `[0x77, 0x76]`.
* The crate asks for a 20 ms AUX retry on the first absent sample; the wrapper
  remembers that and calls `poll_after_retry` on the next call, so the
  three-sample unplug debounce can complete. Without that bit the poll would
  request a retry forever.
* A non-zero display id (1) is substituted because the crate uses 0 for
  "absent"; the id is not surfaced in the effects.
* `edid_read_ok`/`edid_blocks` feed `on_edid_result` when either is non-zero.
* Effects are collapsed: unplug if `ClearEdid`, else replug if a plug raised
  `plugs` and an EDID read was requested, else "re-read EDID", else none.
  `Notify` becomes `raise_connect_interrupt`; `RetryAuxAfter` becomes
  `repoll_after_ms`. The retrain action is not reachable from the poll path.
* A caller whose AUX read itself failed must **skip** the call; the ABI cannot
  express `TransportError`.

### 4.5 Cursor

`nv_display_cursor_create` has no NVRAM gate fields: `opt_in` is true (the
caller chose the hardware path) and `gsp_gate` is true only when
`cursor_probe` is non-null.

`nv_display_cursor_image` mirrors `setCursorImage`'s decision point: the shim
has already converted the image and called `nvgsp-cursor-image`, and passes
`converted` (did the conversion succeed), `width`/`height`, the call result and
the `coreException` flag. The policy receives those as `CursorSubmit`; it does
**not** call the image callback. `*out_return` is the `nv_display_return` code,
while the function result is `nv_status`. The callback's `out_submit` is not
used by the policy (the C++ branches on the call result and `coreException`).

---

## 5. Return mapping

`nv_status` is `nv_common.h`'s stable table. The crate `Return` mapping used by
`nv_display_*` and the callbacks:

| `nvdisplay_native::Return` | `nv_status` | `nv_display_return` |
|---|---|---|
| `Success` | `NV_OK` | 0 |
| `NotReady` | `NV_ERR_NOT_READY` | 1 |
| `Busy` | `NV_ERR_BUSY` | 2 |
| `Unsupported` | `NV_ERR_UNSUPPORTED` | 3 |
| `UnsupportedMode` | `NV_ERR_UNSUPPORTED` | 4 |
| `BadArgument` | `NV_ERR_BAD_ARGUMENT` | 5 |
| `NotPermitted` | `NV_ERR_PERMISSION` | 6 |
| `NoDevice` | `NV_ERR_NOT_FOUND` | 7 |
| `NoMemory` | `NV_ERR_NO_MEMORY` | 8 |
| `IoError` | `NV_ERR_IO` | 9 |
| `Error` | `NV_ERR_HW` | 10 |

EDID parse errors: `TooShort → NV_ERR_TRUNCATED`,
`BadHeader`/`BadBaseChecksum → NV_ERR_CHECKSUM`. Unknown `setDisplayMode`
rejections: `Depth`/`NoTiming → NV_ERR_BAD_ARGUMENT`,
`Native615NoModeset → NV_ERR_UNSUPPORTED`,
`NoTimingToRestore → NV_ERR_NOT_FOUND`.

---

## 6. Caveats (22)

Each row is exported and tested; the note is what a shim author must know.

### `nv_accel.h` (12)

| Symbol | Why |
|---|---|
| `nv_accel_start` | `DictBools` kind 5 (§3.6); `port->start` code mapping (§3.1) |
| `nv_accel_launch_failure` | `0xffffffff` means "no failure" |
| `nv_accel_agdc_size` | also `0x3→4` and `0x2001→0`; unknown → `NV_ERR_UNSUPPORTED` |
| `nv_accel_agdc_fb_flag` | reply not zeroed (source quirk); count > 2 refused |
| `nv_accel_agdc_711` | no request input, so no automatic echo; override window 0x1964 |
| `nv_accel_prop_lookup` | type/disposition numbers are the crate enum order |
| `nv_accel_publish_start` | same dictionary encoding |
| `nv_accel_presenter_note` | gamma result kept verbatim; unknown kinds refused; no async/CE trigger |
| `nv_accel_presenter_report` | vblank counters saturate; copy_ns/async_flips/CE/vblank have no trigger |
| `nv_accel_stamp_begin` | out-of-range index refused, not ignored |
| `nv_accel_stamp_record` | same |
| `nv_accel_stamp_watchdog` | `values` is the floor only for forced |

### `nv_display.h` (10)

| Symbol | Why |
|---|---|
| `nv_display_head_create` | invalid EDID → empty table; no refresh/default inputs; boot ≤ 8192 |
| `nv_display_head_replace_edid` | parse failure keeps the old table |
| `nv_display_head_mode_info` | `flags.default` is EDID-derived, not the NVRAM override |
| `nv_display_head_validate_timing` | one active-size pair, `flags` must be 0 |
| `nv_display_head_add_scaled` | same; refused timing returns `NV_ERR_UNSUPPORTED` |
| `nv_display_probe_decide` | console base = `bar1.start`, depth 32; honours `native615_valid`; bytes = row × height |
| `nv_display_gamma_program` | status written on failure; both callbacks required |
| `nv_display_hotplug_step` | no display id/transport error; retry bit; merged EDID result |
| `nv_display_cursor_create` | no NVRAM gate fields; table copied; `ctx` must outlive |
| `nv_display_cursor_image` | `out_submit` unused; policy never calls the image callback |

### 6.1 What was **not** skipped

Nothing. There is no `Missing` entry. The two headers' declarations are all
implementable; the caveats are value-shape interpretations, not absent
behavior.

### 6.2 `FramebufferHost` has no C vtable

The task list mentions `FramebufferHost`. `nv_display.h` does not declare a
host callback table: `nv_display_probe_decide` takes the flattened
`nv_display_probe_facts` a host would have produced, and every other function
takes values or the head handle. There is therefore nothing to adapt; the host
(`getConsoleInfo`, BAR1, NVRAM, connect interrupt, `sleep_ms`) stays in the
shim, which is also what `docs/PORT-nvdisplay-native.md` §4 says. This is
recorded so a later header that adds a host table does not get a silent partial
adapter: it needs its own pass.

---

## 7. Tests (34)

### 7.0 Built-in adapter tests (5)

The exported functions do not call every port callback: `gate::start`,
`presenter_publish`, `cursor_*` and `gamma_program` reach only a subset. The
remaining callbacks are covered by unit tests that build the `PortAdapter`,
`GspAdapter` and `GammaStoreAdapter` directly with `extern "C"` function
pointers:

| Test | Covers |
|---|---|
| `accel::adapter_tests::every_port_callback_is_invoked_and_mapped` | start/stop, all property kinds (including the dictionary payload), remove, vblank/stamp/flip, read_number/flag/nvram, ring/region, boot hold, gamma, override |
| `accel::adapter_tests::null_port_callbacks_are_absent_not_successful` | every missing callback is absent/`Unsupported`/start failure, never success |
| `display::adapter_tests::every_gsp_callback_is_invoked_and_mapped` | hotplug, probe, image, move, show, DPMS, gamma set/status, set-mode, scaled-mode, set-property |
| `display::adapter_tests::null_gsp_callbacks_are_absent_not_successful` | the same set with null callbacks |
| `display::adapter_tests::gamma_store_adapter_reads_and_writes` | 2058-dword read/write and missing callbacks |

### 7.1 `tests/header_agreement.rs` (9)

| Test | Asserts |
|---|---|
| `every_header_declaration_is_in_the_inventory` | text scan of both `NV_API` sets equals the inventory, name for name |
| `inventory_has_no_duplicate_names` | unique names; every `Missing`/caveat has a note; total 74 |
| `function_counts_match_the_headers` | scan sees 42/32; the C `function_count` exports agree |
| `every_implemented_entry_is_exported` | the symbol table and the inventory are the same set |
| `every_export_has_a_nonzero_address` | every declaration resolves |
| `missing_list_is_exact` | `MISSING` is empty |
| `caveat_count_matches_the_inventory` | 22 caveats, 52 plain |
| `the_unused_head_config_is_not_a_function_parameter` | no `NV_API` line takes `nv_display_head_config` |
| `fixed_size_abi_images_match_the_c_header` | 34 `sizeof` values (16…6168), including `nv_accel_port` 136 and `nv_display_gamma_table` 6168 |

### 7.2 `tests/abi_calls.rs` (20)

Every one of the 74 exports is called through the `extern "C"` declarations in
`tests/support`; a wrapper name is referenced by every test file, so a lost
`#[unsafe(no_mangle)]` is a link failure.

| Test | Focus |
|---|---|
| `abi_info_and_function_counts` | crate ids, version, short-header rejection |
| `accel_start_runs_the_port_and_publishes` | all callbacks invoked; version/enabled/dict payload; remove `IOCFPlugInTypes` |
| `accel_start_failure_paths_are_not_successes` | locks/no-stamp/no-family failures, null start callback, no callback on a bad output header |
| `launch_sequence_matches_the_gate` | disabled, 2 s chain wait, poll-now, 20 s go alarm, 5 s backoff, started, failure sentinel |
| `crash_guard_round_trip` | stale marker, arm/disarm/armed |
| `agdc_sizes_and_replies` | sizes, 0x1/0x3/0x921/0x980/0x925/0x711 goldens, the 0x30 quirk, override path, oversized override |
| `property_lookup_and_start_publication` | Text/Published, U64/Consumed, Dict/Deferred, unknown key untouched, publication |
| `flip_queue_submit_take_pending` | submit, 100 ms complete, take/empty take, dropped flip |
| `presenter_notes_report_rings_and_publish` | submit gaps, interval/latency rings, 30-key publish, short ring buffer |
| `stamp_book_observe_retire_and_watchdog` | CPU write, resolved-by-GPU, observe, not-due/delayed/forced |
| `edid_parse_golden_and_errors` | 31 timings, preferred, short/bad-header/bad-checksum |
| `head_native615_modes_and_plan` | 1+3 modes, mode/timing/pixel info, scaled plan, depth refusal |
| `head_gop_program_plan_and_scaled_timings` | 1+8 modes, 4K24 program words, scaled validate/install, flags refusal, EDID replace |
| `head_create_accepts_invalid_edid_with_an_empty_table` | empty table is still a valid handle |
| `probe_decide_native_console_and_not_ours` | native615, GOP fallback, not-ours, scores, 24–240 Hz |
| `gamma_os_identity_and_program` | 8-bit ramp, identity, store read/write/readback, skip, failed write, null callback |
| `hotplug_debounce_retry_and_replug` | 20 ms retry bit, three-sample debounce, replug, steady state |
| `cursor_policy_uses_the_platform_table` | probe, image result, move/show, core-exception fallback, transient retry, table copy |
| `surface_fits_and_bytes` | aperture fit and pitch × height |
| `null_handles_and_pointers_are_refused` | NULL for every pointer/handle argument of all 74 functions returns a negative code |

The callback recorders are ordinary Rust structs passed as `void *ctx` to
`extern "C"` functions, i.e. the same contract a C shim has. That exercises
both directions: Rust exports called from a C-style caller, and C-style
callbacks called by Rust.

### 7.3 What the tests do not prove

No C compiler saw these symbols, no macOS linker consumed the archive, no kext
linked it, and no GPU/display behaviour was observed. The goldens are the
crates' own host-test vectors. This is a build/ABI claim, not a hardware claim.

---

## 8. Build and link

Windows (executed):

```powershell
cargo test -p nv-ffi-gpu             # 34 tests
cargo clippy -p nv-ffi-gpu --all-targets
cargo build -p nv-ffi-gpu --release  # nv_ffi_gpu.lib (MSVC staticlib)
```

macOS (what the shim lane would run):

```sh
cargo build -p nv-ffi-gpu --release
# -> target/release/libnv_ffi_gpu.a
clang -std=c11 -I shims/include my_shim.c target/release/libnv_ffi_gpu.a -o my_shim
```

The release profile is the workspace's (`lto`, `codegen-units = 1`,
`panic = "abort"`). A debug archive without abort needs
`cargo rustc -p nv-ffi-gpu --crate-type staticlib -- -C panic=abort`.

The archive contains one global symbol per export (`#[unsafe(no_mangle)]`).
`llvm-nm --defined-only target/release/nv_ffi_gpu.lib` lists exactly the 74
`nv_accel_*`/`nv_display_*` symbols on the Windows host, with no extra declared
name missing. Call `nv_accel_function_count()` and
`nv_display_function_count()` once from the shim as a cheap link smoke test; the
inventory test is the complete export check.

`nvaccel` is `std`, so the archive references the Rust allocator. A kext link
must provide a `#[global_allocator]` (the user-space bundle gets `std`'s
allocator). `nvdisplay-native` is `no_std` outside tests, but it is linked
through this `std` crate.

---

## 9. Known limits / next steps

1. **No C/macOS/kext link** — the only executed evidence is Windows
   `cargo test`/`clippy`/release build.
2. **`DictBools` kind 5** (§3.6) — an additive header value would make it
   standard; until then the shim must decode the documented payload.
3. **`nv_display_head_config` is unused** — the header should pass it to
   `head_create` (or add a setter) so `fRefresh`/`fRefreshOverride`/
   `fDefaultMode` reach the head.
4. **`nv_display_probe_facts` lacks the console base/depth** — add both to the
   struct rather than the `bar1.start`/32-bpp convention.
5. **`nv_display_link_sample` lacks the display id and a transport-error
   selector** — the wrapper substitutes id 1 and requires the caller to skip
   transport errors.
6. **`nv_display_os_timing` lacks the scaled pair and sync flags** — the
   wrapper reads the pair as the requested size and requires `flags == 0`.
7. **`nv_accel_presenter_stats` has fields with no ABI trigger** — `copy_ns`,
   `async_flips`, `ce_flips`/`ce_fails` and the two vblank counters stay 0;
   the presenter's embedded `FlipQueue` has no submit entry. Either extend the
   note kinds or document that the standalone queue is the only queue this ABI
   can feed.
8. **`nv_accel_property` has no dictionary kind** — same as item 2.
9. **Version intern leak** — one small allocation per distinct bundle version;
   an additive `StartInputs` API taking a borrowed string would remove it.
10. **`nvgsp-stamp-register` refusal** — the shim must report success (native
    stamps off), not a start failure; see §3.1.
11. **No persistent gamma diagnostics** — a failed
    `nv_display_gamma_program` reports zeros, not the previous verified/mismatch
    pair; a handle would be needed to keep the C++ state.

---

## 10. What this changes for the driver

Nothing. The crate adds an ABI layer and its tests; it does not touch IOKit,
MMIO, VRAM, the GSP transport or the RTX 4080. Engineering readiness stays
**99 %** and ordinary Metal readiness stays **19/20** until a macOS shim links
this archive and validates the paths on hardware.
