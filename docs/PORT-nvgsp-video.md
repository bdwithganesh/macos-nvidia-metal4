# PORT-nvgsp-video

Safe Rust port of the video engine layer of the macOS NVIDIA driver:
NVDEC H.264/HEVC front ends, the NVC9B7 H.264 encoder bring-up and the video
channel constants of the GSP client.

| | |
|---|---|
| Crate | `crates/nvgsp-video` (`nvgsp_video`) |
| Toolchain | workspace (`rust-toolchain.toml`, `edition 2024`) |
| Dependencies | none (no `bitflags`, no `thiserror`: the crate is `#![no_std]`) |
| `unsafe` | none (`#![forbid(unsafe_code)]`) |
| Allocation | none in the library; parsers borrow, builders write into caller slices |
| Verification | `cargo test -p nvgsp-video` on Windows (the host), 31 tests |
| Cross-check | every golden value is produced by the *shipped C code* (`tools/oracle`), 595 compared lines |

## 1. Source map

All paths relative to `C:\hw\src\drivers\nvidia-metal-drivers-macos`.

| Source | Lines read | Content | Ported to |
|---|---|---|---|
| `nvdec/h264_parse.h` | 1-124 | NAL types, `h264_sps`/`h264_pps`/`h264_slice`, parser API | `src/h264/parse.rs` |
| `nvdec/h264_parse.c` | 1-474 | Annex B split, unescape, bit reader, scaling lists, SPS/PPS/slice, DPB size | `src/bits.rs`, `src/nal.rs`, `src/h264/parse.rs` |
| `nvdec/hevc_parse.h` | 1-114 | HEVC NAL helpers, `hevc_sps`/`hevc_pps`/`hevc_slice`, scaling struct | `src/nal.rs`, `src/hevc/parse.rs` |
| `nvdec/hevc_parse.c` | 1-511 | scaling lists, RPS derivation, PTL, SPS/PPS/tiles, slice segment header | `src/hevc/parse.rs` |
| `nvdec/nvdec_h264.h` | 1-145 | state structs, error codes, `NVDEC_IN_*`, layout API | `src/h264/dpb.rs`, `src/h264/stream.rs`, `src/h264/pic_setup.rs` |
| `nvdec/nvdec_h264.c` | 1-780 | POC, marking, bumping, layout, pic setup, stream, methods, block linear | `src/h264/*` |
| `nvdec/nvdec_hevc.h` | 1-86 | HEVC state, layout, input extras, API | `src/hevc/dpb.rs`, `src/hevc/pic_setup.rs` |
| `nvdec/nvdec_hevc.c` | 1-398 | HEVC DPB, POC/RPS, scaling/tile tables, setup, methods | `src/hevc/*` |
| `nvdec/nvdec_drv.h` | 1-130, 224-492, 855-962 | `nvdec_status_s`, `nvdec_dpb_entry_s`, `nvdec_h264_pic_s`, `nvdec_hevc_pic_s` | `src/h264/pic_setup.rs`, `src/hevc/pic_setup.rs` |
| `nvdec/nvdec_md5.h` | 1-120 (read only) | MD5 test helper | not ported (see §5) |
| `nvenc/nvenc_h264.h` | 1-48 | config/layout/setup/addresses API | `src/nvenc/h264.rs` |
| `nvenc/nvenc_h264.c` | 1-256 | layout, setup, pack, bit writer, SPS/PPS, push, result | `src/nvenc/h264.rs` |
| `nvenc/nvenc_drv.h` | 60-900, 1900-2160 | NVENC 8.2 structures (`nvenc_h264_*`, `nvenc_pic_stat_s`, coloc) | `src/nvenc/h264.rs` |
| `NVGspCore/NVGspVideo.hpp` | 1-216 | engine table, handles, channel flags, falcon info/promote, chunk layout, PB methods, sem release | `src/engine.rs` |
| `NVGspCore/NVGspChannel.hpp` | 1-297 | `NvChannelAllocParams`, `buildChannelAllocParams`, engine types, GPFIFO/USERD sizes | `src/engine.rs` |
| `NVGspControl/NVGspControl.cpp` | 7505-7620 (video sections), 4660-4840 (doorbell), 633-670 (BAR0 doorbells) | `videoOpen`, `videoSetup`, `videoRing`, `videoMarkDeadLocked`, `videoRunlistDiagLocked`, `kKernelCe` | constants + `find_runlist`/CHRAM geometry in `src/engine.rs`; the RPC sequence itself stays a hardware boundary (§4) |
| `C:\hw\src\tests\nvdec_h264\nvdec_h264_check.c` | 1-200 | reference driving loop (NAL walk, picture boundaries, push) | replayed in `tests/common/mod.rs` |
| `C:\hw\src\tests\nvdec_hevc\hevc_parse_check.c` | 1-71 | HEVC parse expectations | replayed in `tests/common/mod.rs` |

ABI layouts were not guessed: `clang -target x86_64-apple-darwin
-Xclang -fdump-record-layouts` on `nvdec_drv.h`/`nvenc_drv.h` produced the exact
bit offsets, and `tools/oracle/lp64_layout.c` re-asserts every byte offset the
serializers use against the real headers.

## 2. Function coverage

106 functions in the five C `.c` files: **103 ported**, 1 not applicable
(C cleanup helper), 2 deliberately not ported. All 13 helpers of
`NVGspVideo.hpp` are ported.

### 2.1 `nvdec/h264_parse.c` — 21/21

`h264_next_nal`, `h264_unescape`, `h264_bits_init`, `h264_u`, `h264_ue`,
`h264_se`, `h264_more_rbsp_data`, `load_rbsp` (folded into `parse_sps/pps/slice`),
`to_raster`, `parse_scaling_list`, `parse_scaling_matrix`, `flat_matrix`,
`skip_hrd`, `parse_vui`, `high_profile`, `h264_parse_sps`, `h264_parse_pps`,
`skip_ref_list_mod`, `skip_pred_weight`, `h264_parse_slice`,
`h264_dpb_frames`.

### 2.2 `nvdec/hevc_parse.c` — 11 ported, 1 N/A

Ported: `load_rbsp` (folded), `ceil_log2`, `diag_scan`, `scaling_default`,
`parse_scaling`, `parse_st_rps`, `skip_ptl`, `hevc_parse_sps`, `hevc_pps_tiles`,
`hevc_parse_pps`, `hevc_parse_slice`.
N/A: `freeHevcSps` — only frees the temporary heap copy of an ~18 KiB `hevc_sps`
that the C code allocates to avoid a stack overflow; the Rust parser writes into
a caller-owned `Sps`, so there is nothing to free.

### 2.3 `nvdec/nvdec_h264.c` — 37 ported, 2 not ported

Ported: `nvdec_h264_init`, `nvdec_h264_param_nal`, `nvdec_h264_new_picture`,
`is_ref`, `has_mark`, `unmark`, `frame_poc`, `bump_one`, `bump_all`, `cleanup`,
`count`, `frame_num_wrap`, `sliding_window`, `free_slot`, `free_surface`,
`unmark_all`, `activate`, `compute_poc`, `fill_gap`, `nvdec_h264_layout_for`,
`fill_setup`, `nvdec_h264_begin`, `nvdec_h264_end`, `find_pic`, `set_mark`,
`free_long_idx`, `nvdec_h264_flush`, `nvdec_h264_stream_begin` (`Stream::new` /
`reset`), `nvdec_h264_stream_slice`, `nvdec_h264_stream_end`, `hdr`, `addr_ok`,
`nvdec_h264_push`, `bl_offset`, `nvdec_detile`, `nvdec_detile_crop`,
`nvdec_tile`.
Not ported: `nvdec_surface_nv12_md5`, `nvdec_h264_surface_md5` (§5).

### 2.4 `nvdec/nvdec_hevc.c` — 19/19

`nvdec_hevc_init`, `nvdec_hevc_param_nal`, `nvdec_hevc_sps_depth`,
`nvdec_hevc_layout_for`, `count_output`, `count_used`, `drop_unneeded`, `bump`,
`latency_hit`, `nvdec_hevc_flush`, `write_scaling`, `write_tiles`, `find_poc`,
`nvdec_hevc_begin`, `nvdec_hevc_end`, `nvdec_hevc_stream_end`, `hdr` (reused
from `h264::push`), `addr_ok` (reused), `nvdec_hevc_push`.

### 2.5 `nvenc/nvenc_h264.c` — 15/15

`align_up`, `nvenc_h264_layout_init`, `surface`, `nvenc_h264_setup_init`,
`bl_offset`, `nvenc_h264_pack`, `bit`, `bits`, `ue`, `se`, `nal`,
`nvenc_h264_headers`, `addr_ok`, `nvenc_h264_push`, `nvenc_h264_result`.

### 2.6 `NVGspCore/NVGspVideo.hpp` — 13/13

`videoEngine` (table), `videoChannelHandle`, `videoBackingHandle`,
`videoObjectHandle`, `videoChannelFlags`, `falconCtxBytes`,
`buildFalconPromote` (all three variants), `buildFalconPromoteVa`,
`buildVideoObjectParams`, `videoCtxOffset`, `videoChunkBytes`, `pbInc`,
`buildVideoSemRelease`.

## 3. Public API map

| Rust | C | Notes |
|---|---|---|
| `nal::next_nal`, `nal::unescape_into`, `nal::unescape_len` | `h264_next_nal`, `h264_unescape` | shared by both codecs, as in C |
| `bits::BitReader` | `h264_bits` + `h264_u/ue/se/more_rbsp_data` | sticky error flag |
| `bits::BitWriter` | `bit_writer` in `nvenc_h264.c` | SPS/PPS writer |
| `h264::{parse_sps, parse_pps, parse_slice, dpb_frames}` | same names | out-params like C |
| `h264::H264Decoder::{param_nal, new_picture, begin, end, flush, current}` | `nvdec_h264_*` | `begin` returns the surface |
| `h264::{PicSetup, DpbEntry, Layout, layout_for}` | `nvdec_h264_pic_s`, `nvdec_dpb_entry_s`, `nvdec_h264_layout_for` | `PicSetup::write_into` is the 764-byte serialization |
| `h264::Stream::{new, reset, push_slice, end}` | `nvdec_h264_stream_*` | `end` copies the setup and clears the status block |
| `h264::push::{Addrs, push}` | `nvdec_h264_addrs`, `nvdec_h264_push` | 66 dwords |
| `h264::tile::{bl_offset, tile, detile, detile_crop}` | same names | KBL/GOB_2, as measured on AD103 |
| `hevc::*` | `hevc_parse.c`, `nvdec_hevc.c` | same shape as H.264 |
| `nvenc::{Config, Layout, Setup, setup_init, layout_init, pack, headers, push, result}` | `nvenc_h264_*` | `PushSkip` replaces the global `nvenc_h264_push_skip` |
| `engine::*` | `NVGspVideo.hpp`, `NVGspChannel.hpp` | constants, tables, builders |

## 4. Hardware boundary (not in this crate)

These C/C++ functions program the GPU or talk to GSP-RM. Only their pure data
(constants, offsets, payload builders) is ported:

| C | Why it stays out |
|---|---|
| `NVGspControl::videoOpen` / `videoSetup` | 12-step RM RPC sequence (falcon info, VRAM chunk, USERD/instance/method-buffer alloc, channel alloc, bind, schedule, work-submit token, promote, object alloc). Needs IOKit/GSP; `engine` supplies every constant and payload it embeds. |
| `NVGspControl::videoRing` / `kceRing` / `kceEnsure` | returns kext-side `Ring` structs; the offsets (`kVideoPbOff`, `kVideoSemOff`, `kVideoGpfifoOff`, VA `0x2000000000`) are ported. |
| `NVGspControl::videoMarkDeadLocked` | PRAMIN reads of USERD `GP_GET/GP_PUT` at `userd + 0x88`, semaphore read, `setProperty`. The offsets are ported. |
| `NVGspControl::videoRunlistDiagLocked` | BAR0 reads; the DEVICE_INFO2 walk, CHRAM geometry, doorbell id and token arithmetic are ported as pure functions (`find_runlist`, `chram_entry`, `runlist_token`). |
| `syncpt`/`nvdec` hardware kicks | out of scope for this crate. |

## 5. Deliberate deviations from the C code

1. **Typed errors.** C returns `int` -1/-2/... or 0. Rust returns
   `Result<_, Error>`; `Error::c_code()` maps back to the exact C value, so a
   shim can forward it. `Error::Truncated` and `Error::TooLarge` split what C
   folds into `-1`, and `Error::Skipped` carries the positive
   `NVDEC_HEVC_SKIP` status (`+1`).
2. **Oversized NALs are rejected** (`TooLarge`) instead of silently truncating
   at the fixed `RBSP_CAP` (4096 H.264 / 8192 HEVC). A real SPS/PPS is far
   below the cap; silently parsing a truncated SPS would produce a wrong
   picture setup. Slice NALs still bound the unescape to the cap exactly like
   C (`size < RBSP_CAP ? size : RBSP_CAP`), because only the header is read.
3. **No integer undefined behaviour.** Where the C code would overflow `int`
   on malformed input (`ue() + k`, `se() * 2`, crop scaling, `poc` arithmetic)
   the port computes in `i64` and range-checks or truncates explicitly. Valid
   streams are unaffected; malformed ones produce `OutOfRange` instead of UB.
4. **`nvenc_h264_push_skip` is a parameter** (`nvenc::PushSkip`) instead of a
   mutable global; the default (`0`) matches C.
5. **Manual `Debug` impls** for the large structures (`Sps`, `Pps`,
   `HevcSps`, `HevcPps`, `HevcSlice`, `Scaling`) print a one-line summary
   instead of ~18 KiB of arrays.
6. **`nvenc::Setup` stores `pic_struct`** explicitly (C leaves the field zero
   through `memset`); the serialized value is still 0.
7. `hevc::HevcDecoder::stream_end` is a method on the decoder (C's
   `nvdec_hevc_stream_end` is a free function taking the shared
   `nvdec_h264_stream`); behaviour is identical.

## 6. Tests

`cargo test -p nvgsp-video` — 31 tests, all passing on the Windows host.

| File | Tests | What it proves |
|---|---|---|
| `tests/oracle_golden.rs` | 1 | 595 lines of output from the C implementation are reproduced exactly: 4 H.264 vectors and 3 HEVC vectors picture by picture (POC, field flags, reference marks, `FrameIdx`, `refs`, 764/276-byte setup hash, method-dword hash, slice table, stream length, output order), plus the whole NVENC block. |
| `tests/units.rs` | 22 | LP64 offsets of every serialized field, layout arithmetic, block-linear round-trip and crop guards, scaling/tile tables, NVENC setup bytes and limits, SPS/PPS header bytes, status decoding, engine table/handles/flags, falcon promote payloads (all variants), object params, semaphore release, channel-alloc ABI, runlist/CHRAM walk, `Error::c_code`, DPB table. |
| `tests/fuzz_truncation.rs` | 8 | Every prefix (first 4 KiB) and 400 seeded random truncations of the real streams, plus 300 seeded bit-flip corruptions, through all four parsers: no panic, only typed errors. Oversized-NAL and empty-input behaviour. |

Fixtures: `tests/data/{base_ip,main_b,high_cqm,mbaff_tff}.h264` and
`tests/data/{hevc_ip,hevc_b,main_b_scaling}.h265` are copied from the project's
own `C:\hw\src\tests\nvdec_{h264,hevc}\vectors` (project assets, ~300 KiB total;
the 2.4 MB `hd_high` and 1.8 MB `hevc_hd` vectors are left out).

Golden regeneration and the LP64 assertions:

```powershell
powershell -File crates/nvgsp-video/tools/oracle/regen.ps1
```

That builds `tools/oracle/oracle.c` against the shipped C sources, rewrites
`tests/data/oracle.golden` and compiles `tools/oracle/lp64_layout.c` for
`x86_64-apple-darwin`.

## 7. Unresolved / not covered

1. **VPS is not parsed** — and must not be: `nvdec_hevc_param_nal` ignores
   `HEVC_NAL_VPS` (type 32) entirely. The task's "SPS/PPS/VPS parse fields
   actually used" resolves to "no VPS fields are used by this driver". The
   `nvdec_hevc_pic_s.v1/v2/v3` blocks (Main10-444 extension, MV-HEVC, slice
   decoding) are likewise never written by the C code and stay zero.
2. **PAFF (field pictures) in H.264** is fully ported (second-field pairing,
   per-field marking, `poc_top`/`poc_bottom`) but the tree has no PAFF vector;
   `mbaff_tff.h264` is MBAFF (frame-coded, `mb_adaptive_frame_field_flag`).
   `NVDEC_H264_EFIELD` is therefore reachable but untested by a stream.
3. **FMO** is rejected (`Unsupported`, C returns -2) — no FMO vector exists.
4. **HEVC RASL skip** (`NVDEC_HEVC_SKIP`, `Error::Skipped` with `c_code() == 1`): no
   available vector has a RASL picture after a CRA/BLA, so that branch is
   untested, and the reference driving loop has no defined behaviour for it.
5. **HEVC tiles**: `write_tiles`' boundary table (`u16` at 0x700) comes from the
   Tegra hwaccel and is marked untested in the C comment; the port reproduces
   it verbatim, and the available x265 streams have no tiles (1x1).
6. **10-bit HEVC**: `nvdec_hevc_layout_for`'s filter/SAO/BSD sizes are, per the
   C comment, an over-allocation "not measured for 10-bit"; the port keeps the
   same formula. No 10-bit vector is in the tree.
7. **NVENC**: only the fields `setup_init` writes are serialized; the C code
   leaves the quant table, weights and the remaining ME/MD fields zero, and so
   does the port. Several written values are marked "shortcut"/"not defined by
   nvenc_drv.h" in C (watchdog 0x204, methods 0x740-0x74c, ctrl bit 14, ME
   predictor offsets); they are reachable through `PushSkip` with the same
   defaults as C. NVC9B7 itself has never been exercised from this port.
8. **MD5 helpers** (`nvdec_surface_nv12_md5`, `nvdec_h264_surface_md5`) are not
   ported: they hash a detiled picture for the test harness. `detile_crop`
   produces the same bytes, so a harness can hash them with any MD5 crate.
   No MD5 implementation was added to keep the crate dependency-free.
9. **`docs/COVERAGE.md`** is owned by the lane coordinator; this doc carries the
   numbers (103/106 C functions, 13/13 header helpers) for that row.
10. **Stale upstream check**: `C:\hw\src\tests\nvdec_hevc\hevc_parse_check.c`
    hardcodes 208x120 / 20 pictures / scaling lists for `hevc_ip.h265`, but the
    vector in the tree is 176x144 / 24 pictures / no scaling lists, so that C
    check fails as shipped (3 failures) with the current vectors. Not modified
    (outside this lane's scope); the golden here is generated from the vectors
    that exist, so it is self-consistent.

## 8. How to verify

```sh
cargo test -p nvgsp-video
```

Expected: 31 passing tests, ~2 s. The golden test names the exact line when
anything diverges, e.g.

```
line 312 differs from the C oracle
  rust:   PIC base_ip 7 surf 3 poc 12 12 ...
  oracle: PIC base_ip 7 surf 3 poc 12 13 ...
```
