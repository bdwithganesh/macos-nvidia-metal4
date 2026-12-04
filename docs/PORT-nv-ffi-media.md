# PORT-nv-ffi-media: C ABI over nvgsp-display, nvgsp-video and nvmtl-air

Crate: `crates/nv-ffi-media` (`nv_ffi_media`)

Headers: `shims/include/nv_gsp_display.h`, `nv_gsp_video.h`, `nv_mtl_air.h`

Crate types: `staticlib` + `rlib` (the kext/bundle links the archive; the
tests and downstream Rust use the rlib).

## 1. Result

| Header | Declared | Exported | Deferred | Caveats |
|---|---:|---:|---:|---:|
| `nv_gsp_display.h` | 32 | 32 | 0 | 4 |
| `nv_gsp_video.h` | 30 | 29 | 1 | 4 |
| `nv_mtl_air.h` | 10 | 10 | 0 | 0 |
| **total** | **72** | **71** | **1** | **8** |

`*_function_count()` returns the declaration count of its own header (32, 30,
10), as the header comments say. `src/inventory.rs` is the export ledger; the
integration test compares it with the `NV_API` declarations **and** with the
symbol-address table in `tests/support`.

The one deferred declaration:

* `nv_gsp_video_sem_release(sem_va, value, out_words[8])` —
  `engine::build_video_sem_release` also needs `subch` and `obj_class`; both
  are encoded in the SET_OBJECT word and its value. The header carries neither,
  and choosing 4 / `0xc9b0` would invent a channel binding. Unblock with an
  additive v2 symbol taking `uint32_t subch, uint32_t obj_class`, or a v2
  header that documents the fixed binding.

## 2. What each header wraps

### 2.1 `nv_gsp_display.h` → `nvgsp-display`

Every call is a direct crate call; no state is kept (the crate functions are
pure and value-returning).

| C entry | crate path |
|---|---|
| `edid_parse` | `edid::parse` (full `Info` copied into the 1080-byte value) |
| `edid_timing` | `Info::timings()[index]` from the value the caller holds |
| `edid_refresh` | `edid::refresh_fixed16` + `edid::refresh_milli_hz` |
| `edid_dtd` / `edid_vic` | `edid::parse_dtd` / `edid::vic_timing` |
| `edid_have` | the same comparison as `edid::have_timing` |
| `mode_validate` / `mode_from_edid` | `ModeRequest::from_words` / `from_edid` + `mode::validate` |
| `mode_vpll` | `mode::vpll` |
| `surface_valid` / `surface_fits` | `mode::window_surface_valid`, `big_surface_fits`, `needs_private_surface` |
| `gamma_identity` / `gamma_from_planes` | `GammaLut::identity` / `from_rgb_planes` + `write_bytes_le` |
| `gamma_bytes` | little-endian dword copy of the caller's words |
| `gamma_surface` | `gamma::lut_surface` |
| `cursor_pack` / `cursor_control` / `cursor_move` | `cursor::pack_into` / `control_word` / `move_word` |
| `dp_lanes` / `dp_edid_plan` | `dp::decode_lane_status` + `lanes_trained`, `dp::edid_read_plan` |
| `aux_*` | `AuxParams::dpcd_read`, `dpcd_write_u8`, `edid_offset_write`, `edid_read`, `edid_stop`, `set_data` |
| `mode_method` | `params::mode_method` |
| `stream` / `imp` | `StreamParams::new` / `ImpParams::new` |
| `ramht_hash` / `ramht_ctxdma` | `ramht::hash10` + `slot`, `ramht::ctxdma_words` |

`edid_have` walks the C value directly because `edid::Info` has private fields
and no public constructor from parts. The test asserts the FFI answer equals
`edid::have_timing` for every timing of the captured EDID.

### 2.2 `nv_gsp_video.h` → `nvgsp-video`

Stateful handles:

| Handle | Owns |
|---|---|
| `nv_gsp_video_h264` | `H264Decoder` + the `h264::Addrs` from `set_addrs` |
| `nv_gsp_video_hevc` | `HevcDecoder` + the `hevc::Addrs` from `set_addrs` |
| `nv_gsp_video_encoder` | `nvenc::Config` + `nvenc::Layout` from `configure` |

`*_push_frame` performs the composition the C++ performs
(`begin` → `Stream::begin/slice/end` → `push`). The caller-owned `nv_buf` is
the NVDEC DMA block; `out_words`/`words_cap` is the separate method stream.
`_end` must be called after the fence for the picture state to advance; the
wrapper does not call it from `push_frame` (the header exports it separately).
If a stream/push step fails after `begin`, the picture is left open and the
caller should destroy the handle or complete it with `_end`; the FFI never
reports success for that frame.

The NVENC wrapper accepts the header's advertised 52-word capacity even though
`nvenc::push` requires a 64-dword scratch slice and writes 52 dwords; the same
applies to HEVC's 74-word capacity vs the crate's 76-dword bound. Both use a
local scratch array and copy the written words out.

### 2.3 `nv_mtl_air.h` → `nvmtl-air`

`nv_mtl_air_metallib` copies the parsed function table (name, raw TYPE, HASH,
module offset/size) into caller-visible records and records each module as an
`nv_range` **relative to the container**. The header still requires the caller
to keep the container bytes alive: `nv_mtl_air_function.module` names them.

`nv_mtl_air_find_linked` runs the crate's fast reject → parse → `defines`
order. The callback is invoked with the module slice and the caller's `ctx`;
the first `defines != 0` wins. Empty name, name not present in the container,
or a container that fails to parse → `NV_ERR_NOT_FOUND`
(C returns nil without reporting the parse error).

## 3. Caveats (inventory `ImplementedWithCaveat`)

1. **`nv_gsp_display_edid_dtd` / `timing.source` numbering.** The header
   comment says `0 detailed, 1 standard, 2 established, 3 cta, 4 range`; the
   crate's `edid::Source` (and therefore the value the parser writes into
   `nv_gsp_display_timing.source`) is `0 base-dtd, 1 standard, 2 cta-dtd,
   3 cta-vic, 4 established`. The wrapper uses the crate numbering; the
   comment is stale, not the value.
2. **`nv_gsp_display_gamma_bytes`.** `GammaLut::write_bytes_le` serialises a
   LUT the crate built; it has no constructor from raw words. The wrapper
   performs the identical little-endian dword copy. The test compares it with
   `GammaLut::identity().write_bytes_le()` over all 2058 words.
3. **`nv_gsp_display_aux_set_data`.** The C image is the decoded 56-byte view,
   not the crate's private 48-byte `AuxParams` block. The wrapper copies into
   `data[16]` with `set_data`'s bound and leaves `size` untouched; rebuilding
   `AuxParams` would drop `size`.
4. **`nv_gsp_display_dp_lanes`.** `out_lane0`/`out_lane1` are not specified
   byte-for-byte. They carry the decoded lane-0/lane-1 status of the first
   DPCD byte, packed as bit0 clock-recovery, bit1 channel-equalisation, bit2
   symbol-lock. The reserved nibble bit is dropped by
   `LaneStatus::from_nibble`. The second byte is used for `lanes_trained`
   only.
5. **`nv_gsp_video_error_code`.** The direction is `nv_status` → parser code
   because the forward direction is many-to-one. The table is:
   `BAD_ARGUMENT`/`TRUNCATED`/`RANGE`/`STATE` → `-1`;
   `UNSUPPORTED` → `-2`; `NO_MEMORY` → `-4` (no surface);
   `NO_SPACE` → `-5`; everything else → unchanged. It is asserted in
   `tests/video_calls.rs`.
6. **`nv_gsp_video_hevc_set_addrs`.** `nv_gsp_video_addrs` has the H.264
   member names. HEVC's `nvdec_hevc_addrs` has `filter_va`/`misc_va` where the
   header has `mbhist_va`/`history_va`. The wrapper maps positionally:
   `mbhist_va → filter_va`, `history_va → misc_va`. A dedicated v2 struct is
   the real fix.
7. **`nv_gsp_video_h264_push_frame`.** `fence` is an output only. The wrapper
   encodes `pictures + 1`, exactly like the C oracle harness
   (`Dpb::pictures` is the SET_PICTURE_INDEX the stream carries). Each slice
   may carry a leading `00 00 01`/`00 00 00 01`; the NAL handed to the parser
   starts at the header byte.
8. **`nv_gsp_video_hevc_push_frame`.** Same fence rule. The crate keeps
   `pictures` at 0 for HEVC, matching the C golden output, so the encoded
   fence is 1 for every frame. Start-code stripping is the same.

## 4. Error mapping

`nv_status` values are the stable `nv_common.h` numbers.

Display:

| crate error | status |
|---|---|
| `edid::ParseError::TooShort` | `NV_ERR_TRUNCATED` |
| `ParseError::BadHeader`, `BadBaseChecksum` | `NV_ERR_CHECKSUM` |
| `ModeError::{Zero*, ActiveWidthTooSmall}` | `NV_ERR_BAD_ARGUMENT` |
| `ModeError::{Active*TooLarge, BlankTooLarge, SyncOutsideBlank, TotalTooLarge, PixelClockTooLarge, MinFrameIdle}` | `NV_ERR_RANGE` |
| `ModeError::{LinkBudgetExceeded, VpllInfeasible, MinBlank}` | `NV_ERR_UNSUPPORTED` |
| `GammaError::CountTooSmall`, `PlaneSize` | `NV_ERR_BAD_ARGUMENT` |
| `GammaError::CountTooLarge` | `NV_ERR_RANGE` |
| `ParamError::BadAuxSize` | `NV_ERR_BAD_ARGUMENT` |
| `ParamError::AuxDataTooLarge` | `NV_ERR_BAD_ARGUMENT` (the FFI checks first) |
| `CursorError::ImageSize` | `NV_ERR_BAD_ARGUMENT` |
| `CursorError::PackedSize` | `NV_ERR_NO_SPACE` |
| no DTD / VIC / method value / timing index | `NV_ERR_NOT_FOUND` |
| gamma surface / legacy scratch too low | `NV_ERR_RANGE` |

Video:

| crate error | status |
|---|---|
| `Truncated` | `NV_ERR_TRUNCATED` |
| `OutOfRange`, `TooLarge` | `NV_ERR_RANGE` |
| `Unsupported`, `Field`, `Format` | `NV_ERR_UNSUPPORTED` |
| `NoSpace` | `NV_ERR_NO_SPACE` |
| `NoSurface` | `NV_ERR_NO_MEMORY` |
| `Param` | `NV_ERR_BAD_ARGUMENT` |
| `Skipped` (NVDEC_HEVC_SKIP) | `NV_ERR_AGAIN` (no picture in flight) |
| no addresses set | `NV_ERR_STATE` |

AIR:

| crate error | status |
|---|---|
| `TooShort` | `NV_ERR_TRUNCATED` |
| `NotMetallib`, `UniversalWithoutAirSlice`, `UniversalTableTruncated`, `UniversalNestingTooDeep`, `NotBitcode` | `NV_ERR_CHECKSUM` |
| all section/entry/range errors, `WrapperOutOfRange` | `NV_ERR_RANGE` |
| `find_linked` miss | `NV_ERR_NOT_FOUND` |

## 5. Buffer and header rules

* Every output struct with `nv_abi hdr` validates `hdr.size` with
  `output_fits` and returns `NV_ERR_ABI` instead of writing a partial record.
  The callee writes the size it understood back into `hdr`.
* Every const input struct with `nv_abi hdr` is validated with
  `input_covers`; a smaller size is `NV_ERR_ABI`.
* `nv_buf`/`nv_cbuf`: NULL is legal only with `len == 0`; a null pointer with
  a non-zero length is `NV_ERR_BAD_ARGUMENT`. Lengths a slice cannot represent
  are refused.
* `nv_gsp_display_edid_parse` enforces the header's 128..=384-byte window:
  a longer buffer returns `NV_ERR_RANGE` instead of reading extension blocks
  past the declared size.
* `nv_gsp_display_mode_validate`/`mode_from_edid` accept only the documented
  DP lane counts (1, 2, 4); other values are `NV_ERR_BAD_ARGUMENT`.
* All `out_*` pointers must be non-null. `nv_gsp_display_dp_edid_plan` writes
  the required count before returning `NV_ERR_NO_SPACE` so the caller can
  size its array.
* Handles are Rust-owned. `*_destroy` consumes the pointer once; NULL is
  `NV_ERR_BAD_ARGUMENT`. A handle is not thread-safe (the shim serialises with
  its existing lock, matching the C++).

## 6. Tests

`cargo test -p nv-ffi-media` (29 tests, Windows x86_64):

| file | tests | coverage |
|---|---:|---|
| `tests/header_agreement.rs` | 8 | text scan vs inventory, `*_function_count`, symbol-address table, missing/caveat counts, all `sizeof`s |
| `tests/display_calls.rs` | 9 | all 32 exports; captured BenQ EDID, 4K60 DP mode, VPLL, gamma LUT, cursor image, lane status, AUX blocks, method/stream/IMP |
| `tests/video_calls.rs` | 6 | all 29 exports; `base_ip.h264` (two access units) and `hevc_ip.h265` (two units) pushed through the FFI and compared byte-for-byte with the crate's `begin`/`Stream`/`push`; engine payloads; NVENC push/result |
| `tests/air_calls.rs` | 6 | all 10 exports; real `gfx.metallib`, synthetic plain + universal containers, cache gates, linked-module callback order |

Fixtures are the ones the crates already ship:

* `crates/nvgsp-display/src/edid.rs` — the 256-byte BenQ PD2705U capture,
  copied byte for byte into `tests/support/mod.rs` (checksums are asserted by
  the parser).
* `crates/nvgsp-video/tests/data/base_ip.h264` and `hevc_ip.h265`.
* `crates/nvmtl-air/tests/data/gfx.metallib` (SHA-256 in its README).
* Synthetic `MTLB` and `0xcafebabe` containers built from the public
  `nvmtl_air::format` constants.

No test fakes success: every positive result is compared with the safe crate
API or with a captured/golden value, and every invalid-input path asserts a
specific negative status.

## 7. Build notes

* The crate is `std`. `nvmtl-air` uses `alloc` and the metallib handle owns a
  `Vec`; a kext link therefore needs a `#[global_allocator]`
  (`shims/README.md` §3). The display and video halves allocate nothing
  themselves; the video handles are boxed once at `_create`.
* The staticlib is `target/<profile>/nv_ffi_media.lib` (MSVC) or
  `libnv_ffi_media.a` (GNU); `cargo build -p nv-ffi-media` produces both the
  archive and the rlib.
* Root `[profile.release]` sets `panic = "abort"`; no branch in this crate
  has a reachable panic on caller input.
* `crates/nv-ffi-media` is listed in the workspace `rustfmt.toml` `ignore`
  list by the lane coordinator. This lane ran `rustfmt` on its own files, so
  the entry can be removed once the tree-wide format pass is scheduled.

## 8. Not proven / open

1. No hardware was touched. Every result is the crate's pure output; the
   register/DMA side effects stay in the shims (`modesetHead0`, cursor PIO,
   GR/NVDEC submission, NVENC surface pack, metallib compiler cache).
2. `nv_gsp_video_sem_release` stays deferred (section 1).
3. HEVC RASL skip (`NVDEC_HEVC_SKIP`) has no vector in the tree; the wrapper
   maps the crate's `Unsupported` while `Skipped` would map to
   `NV_ERR_AGAIN`. This branch is untested, as the crate's own port doc says.
4. PAFF, FMO, HEVC tiles and 10-bit HEVC remain untested by vectors in the
   tree (see `docs/PORT-nvgsp-video.md` §7); the FFI passes them through
   unchanged, so those crate limits are inherited.
5. The HEVC picture counter never advances in the C oracle either, so every
   `push_frame` reports fence 1. This is faithful, not a wrapper bug; a real
   fence allocation belongs to the shim/channel layer.
