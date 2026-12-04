# PORT-nvvt

Safe Rust port of the `NVVTDecoder` VideoToolbox decoder plug-in — **both
codecs the source registers**, H.264 (`avc1`) and HEVC (`hvc1`) — plus the
registration metadata and the NVDEC hand-off structs.

| | |
|---|---|
| Crate | `crates/nvvt` (`nvvt`) |
| Source of truth | `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVVTDecoder\` (869 lines across six files) and `nvdec/hevc_parse.c` + `nvdec/nvdec_hevc.c` (via `nvgsp-video`) |
| Toolchain | workspace (`rust-toolchain.toml`, `edition 2024`) |
| Dependencies | `nvgsp-video` (path) — the already-ported `nvdec/` parsers, DPBs, method streams and detile. No other crate, no `bitflags`, no `thiserror`. |
| `unsafe` | none (`#![forbid(unsafe_code)]`) |
| Objective-C | none: every CoreMedia/CoreVideo/VideoToolbox call is a trait ([`traits`]) |
| Verification | `cargo test -p nvvt` on the Windows host — **149 tests + 1 doctest** |
| Hardware | **not run**: no Mac, no GPU, no IOKit in this crate |

## 1. Source map

All paths relative to `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVVTDecoder`.

| Source | Lines | Content | Ported to |
|---|---|---|---|
| `NVVTDecoder.cpp` | 524 | `Decoder` (open/allocate/configure/configureHevc/ceDetile/execute), `start`, `decode`, `decodeHevc`, `emitSurface`, `invalidate`, `copyProperty`, the two class tables, `create`, the three exported registration/statistics entry points | `src/session.rs`, `src/handoff.rs`, `src/format.rs` |
| `NVVTDecoder.h` | 17 | `NVVTRegisterH264Decoder`, `NVVTRegisterHEVCDecoder`, `NVVTStats`/`NVVTGetStats` | `src/codec.rs`, `src/stats.rs` |
| `Info.plist` | 87 | bundle keys, `CMClassImplementations` (H.264 **and** HEVC dicts) | `src/codec.rs` |
| `spi/VTVideoDecoderSPI.h` | 92 | `VTVideoDecoderClass` slots and versions, `VTDecoderSession*` SPI | `src/codec.rs` (metadata), `src/traits.rs` (calls) |
| `spi/CMBaseObjectSPI.h` | 117 | `CMBaseClass`, `kCMBaseObject_ClassVersion_1`, `kCMBaseObjectError_ValueNotAvailable` | `src/codec.rs`, `src/osstatus.rs` |
| `build.sh` | 32 | `-dynamiclib` + bundle build, `-framework` list, `vt_decode_test` link | not ported (build system, §7) |
| `C:\hw\src\tools\videotoolbox\vt_decode_test.cpp` | 272 | the reference client: `loadH264`/`loadHevc` access-unit split, PTS→display mapping, `NVVTStats` assertions | replayed by `tests/common/mod.rs` |
| `nvdec/h264_parse.c`, `nvdec/nvdec_h264.c`, `nvdec/nvdec_drv.h` | — | SPS/PPS/slice parsing, DPB, 764-byte setup, method stream, block-linear detile | **not duplicated**: `nvgsp-video` |
| `nvdec/hevc_parse.c`, `nvdec/nvdec_hevc.c`, `nvdec/nvdec_hevc.h` | — | HEVC SPS/PPS/slice parsing, POC/RPS/DPB, 276-byte setup, scaling/tile tables, 74-dword method stream | **not duplicated**: `nvgsp-video` |
| `C:\hw\src\tests\nvdec_hevc\vectors\*.h265` | — | `hevc_ip` (24 pictures), `hevc_b` (40), `main_b_scaling` (20) | `tests/data/` (§7) |

## 2. Function coverage

Three C sources are in scope: `NVVTDecoder.cpp` (26 functions, members and
tables), the two SPI headers (declarations only) and the plist (data).
**26 of 26 ported** — eight of them as constants/metadata rather than code.

### 2.1 `NVVTDecoder.cpp` — 26 ported

| C | Rust |
|---|---|
| `kHevc10Shift` | `format::HEVC_10BIT_SHIFT` |
| `sessions`, `submitted`, `emitted`, `errors`, `gpuNS` | `stats::Stats` (per object, §5.4) |
| `struct Buffer` | `handoff::{SurfacePlan, HevcSurfacePlan}` + `handoff::Engine` |
| `Decoder::Decoder` (two `nvdec_*_init`) | `Session::start` (`H264Decoder::new` + `HevcDecoder::new`) |
| `Decoder::~Decoder`, `Decoder::release` | `Drop` of the `Engine` implementation |
| `Decoder::allocate` | `handoff::align_up` + `handoff::alloc_args`/`free_args`, walked by the shim's `Engine` |
| `Decoder::open` | `handoff::Engine::open`, `iokit::OPEN_RETRY`, `iokit::open_action` |
| `Decoder::configure` | `handoff::plan_h264` + `handoff::h264_addrs` + `Engine::configure_h264` |
| `Decoder::configureHevc` | `handoff::plan_hevc` + `handoff::hevc_addrs` + `Engine::configure_hevc` |
| `Decoder::ceDetile` | `handoff::CeDetileRequest` (+`::args`) and `Engine::ce_detile` |
| `Decoder::execute` | `Session::execute` + `handoff::FENCE_*` |
| `struct Storage`, `storage()` | `session::Object` |
| `invalidate`, `finalize` | `Object::invalidate` (idempotent, same function in C) |
| `describe` | `codec::DEBUG_DESCRIPTION`, `Object::debug_description` |
| `copyProperty` | `osstatus::copy_property` |
| `start` | `Object::start` (state) + `Session::start` (format policy, both codecs) |
| `emitSurface` | `Session::emit_surface`/`emit_surface_hevc` + `session::detile_plane(_geometry)` |
| `decodeHevc` | `Session::decode_hevc` |
| `decode` | `Session::decode` + `Session::parse_access_unit` |
| `baseClass`, `decoderClass`, `vtable` | `codec::{CM_BASE_OBJECT_CLASS_VERSION, VT_VIDEO_DECODER_CLASS_VERSION, FILLED_SLOTS, NULL_SLOTS, DERIVED_STORAGE_BYTES}` |
| `create` | `Object::new` |
| `NVVT_H264_CreateInstance` | `codec::FACTORY_FUNCTION` + `Object::new` |
| `NVVTRegisterH264Decoder` | `codec::H264_REGISTRATION` + `CodecSet::registration_for(Codec::H264)` |
| `NVVTRegisterHEVCDecoder` | `codec::HEVC_REGISTRATION` + `CodecSet::registration_for(Codec::Hevc)` |
| `NVVTGetStats` | `Object::stats`, `Session::stats` |
| `VTRegisterVideoDecoderWithInfo` (weak import) | `codec::Registration` matching info |

Not applicable: the SPI headers declare no function bodies of their own.

### 2.2 Behaviour that only shows up when reading the C closely

Nine details were found by following the C line by line; the port reproduces
them and each has a test:

1. **The fence is read before `end()` advances the counter.** `nvdec_h264_push`
   and `execute` use `d->h264.pictures` / `pictures + 1`, and
   `nvdec_h264_end` increments afterwards (`NVVTDecoder.cpp:447-452`,
   `nvdec/nvdec_h264.c:588`). Picture *i* therefore gets `SET_PICTURE_INDEX` = i
   and fence i + 1 — the engine semaphore value is never reused across
   pictures. The HEVC path is the mirror image: `decodeHevc` increments itself
   (`:364`) because `nvdec_hevc_end` does not. The port keeps both orders,
   `tests/decode_vectors.rs::picture_index_and_fence_come_from_the_pre_end_counter`
   and `tests/hevc_decode.rs::hevc_picture_index_and_fence_advance_per_picture`.
2. **`start` takes the codec from the format description, not from `create`.**
   `create`'s argument is only validated (`:470`); `start` re-reads
   `CMFormatDescriptionGetMediaSubType` (`:193`). `Object::codec` is recorded but
   unused by `start`; `tests/hevc_state_machine.rs::a_hevc_format_starts_by_default_and_takes_the_codec_from_the_format`
   starts an `avc1` object on an `hvc1` format.
3. **A failed `start` leaves a decoder installed.** `st->decoder = d` happens
   *before* every format check (`:198`), so a second `start` answers
   `kVTVideoDecoderUnsupportedDataFormatErr`, and a later `decode` runs on a
   `Decoder` that was never configured instead of answering "no session". What
   that decode returns depends on how far `start` got: buffers are missing, so
   the first picture's `configure` fails and the answer is
   `kVTAllocationFailedErr`; if `start` died before `nalUnitHeaderLength` was
   set, the length walk sees a zero prefix and the answer is
   `kVTVideoDecoderBadDataErr`. (The size gate
   `bytes > input.bytes - NVDEC_IN_BITSTREAM - 32` also wraps to a huge number
   when `input.bytes == 0`, which is a latent hole even though `configure`
   currently catches every path to it.) The port refuses the decode with
   `kVTVideoDecoderMalfunctionErr` instead of replaying a half-built session.
   `tests/state_machine.rs::a_failed_start_poisons_the_slot`,
   `tests/hevc_state_machine.rs::a_malformed_hevc_format_poisons_the_slot`.
4. **`finishDelayedFrames` and `setProperty` are NULL slots.** VideoToolbox
   never asks this decoder to flush and can never set a property. The crate
   still exposes `finish_delayed_frames()` (answer: `noErr`, nothing is ever
   delayed) and documents `copy_property` as the whole property surface.
   `codec::NULL_SLOTS`.
5. **Emit errors on a dropped frame are not sticky.** Every dropped-frame
   branch returns `VTDecoderSessionEmitDecodedFrame`'s status *without*
   `fail()` (`:338`, `:368`, `:453-454`); the same error on a shown frame goes
   through `emitSurface` and then `fail()` (`:456-457`). Tests pin both sides.
6. **A slice parse failure is `UnsupportedDataFormat`, not `BadData`**
   (`:405-406`), and so is an H.264 field picture. Both let VideoToolbox fall
   back to the software decoder instead of failing the session outright. Kept
   as is. (HEVC is the opposite: a slice parse failure there is `BadData`,
   `:322`.)
7. **HEVC accepts in-band parameter sets, H.264 refuses them.** `decodeHevc`
   feeds VPS/SPS/PPS/EOS NALs to `nvdec_hevc_param_nal` (`:326-329`) and only
   refuses the picture later if the *layout* moved (`:349-351`); `decode`
   returns `UnsupportedDataFormat` for an H.264 SPS/PPS inside a sample
   (`:410-412`). Both are tested.
8. **`NVDEC_HEVC_SKIP` is a dropped frame, not an error.** A RASL picture of a
   CRA/BLA that starts decoding gets `VTDecoderSessionEmitDecodedFrame(…,
   kVTDecodeInfo_FrameDropped, NULL)` and does not touch the picture counter
   (`:337-338`). `tests/hevc_decode.rs::a_rasl_picture_is_a_dropped_frame_not_a_failure`
   retypes one `TRAIL_R` picture of `hevc_ip` to `RASL_R` (identical slice
   syntax) to reach it.
9. **`nvdec_hevc_stream_end` stores `stream_len` without the 16 zero bytes it
   appends**, unlike the H.264 end sequence. The per-picture golden compares
   `stream_len` against the C value.

## 3. Public API map

| Rust | C | Notes |
|---|---|---|
| `Object::new(fourcc, engine, clock)` | `create` | `kVTParameterErr` for anything but `avc1`/`hvc1` |
| `Object::start(vt, format)` | `start` | returns the `OSStatus` a shim hands back |
| `Object::decode_frame(frame, sample, flags)` | `decode` | `(Status, InfoFlags)`, info always 0 |
| `Object::decode_frame_with_params` / `DecodeParams` | `decodeFrame` + `VTDecodeFrameFlags` | "decode frame with params" |
| `Object::finish_delayed_frames` / `wait_for_asynchronous_frames` | `finishDelayedFrames` (NULL slot), `VTDecompressionSessionWaitForAsynchronousFrames` | `noErr`; nothing is delayed |
| `Object::invalidate` | `invalidate` / `finalize` | idempotent |
| `Object::with_config(Config)` | the `hevc` flag / `NVVT_CPU_DETILE` | codec set + detile mode |
| `Object::stats`, `Session::stats`, `Stats` | `NVVTGetStats` | per object (§5.4) |
| `Session::start` | `start`'s format policy | usable without `Object` |
| `Session::decode`, `decode_frame_with_params` | `decode` / `decodeHevc` | dispatches on `Session::codec` |
| `Session::pictures`, `dpb`, `hevc`, `plan`, `hevc_plan`, `ce_frames`, `cpu_frames` | `d->h264.pictures` / `d->hdec.pictures`, `d->h264`, `d->hdec`, `d->layout`, `d->hlayout`, … | diagnostics; `pictures()` follows the session's codec |
| `format::{h264_depth, hevc_depth, dimensions_accepted, frame_matches_session, hevc_frame_matches_session, frame_origin, hevc_frame_origin, dpb_picture_count}` | `depthOf`, `:240`, `:417-437`, `:340-344`, `:431`, `:346`, `h264_dpb_frames` | |
| `format::{H264FormatDescription, HevcFormatDescription, PixelBufferAttributes, attributes_for}` | `CMVideoFormatDescription*`, the 4-key attributes dict | |
| `avcc::parse`, `AvccConfig` | (VideoToolbox's own `avcC` parse) | so the boundary can be tested and fed |
| `handoff::{plan_h264, h264_addrs, plan_hevc, hevc_addrs, SurfacePlan, HevcSurfacePlan, DetileGeometry, CeDetileRequest, MAX_SAMPLE_BYTES, FENCE_*}` | `Decoder::configure`, `configureHevc`, `ceDetile`, `execute` | the hand-off structs |
| `handoff::Engine` | `Decoder`'s IOKit calls | trait; `configure_hevc`/`hevc_addrs` are defaulted (§5.8) |
| `traits::{FormatDescription, SampleBuffer, BlockBuffer, PixelBuffer, VtSession, Clock}` | CoreMedia / CoreVideo / VideoToolbox | traits; the HEVC parameter-set calls are defaulted |
| `codec::{H264_REGISTRATION, HEVC_REGISTRATION, CodecSet, registered, registration_for, BundleMetadata::to_plist_for, …}` | `Info.plist`, `:487-521` | |
| `osstatus::*`, `iokit::*`, `flags::*` | `VTErrors.h`, `IOReturn.h` | |
| `mock::*` | — | recording test doubles for every trait |

### 3.1 API changes in this lane

The HEVC port could not keep every signature; these are the breaks:

| before | after | why |
|---|---|---|
| `codec::HEVC_REGISTERED == false` | `true` (derived from `CodecSet::SOURCE_DEFAULT.hevc`) | the source registers `hvc1` |
| `codec::registered() -> 1 entry` | `2 entries`, `avc1` then `hvc1` | ditto |
| `BundleMetadata::to_plist()` → 1 dict | → 2 dicts | ditto; use `to_plist_for(CodecSet::H264_ONLY)` for the old output |
| `codec::HEVC_UNREGISTERED` | `codec::HEVC_REGISTRATION`; the old name stays as a `#[deprecated]` alias | the name was false |
| `Config { cpu_detile }` (struct literal) | `Config { cpu_detile, codecs }` | a new field breaks literals; `Config::default()`/`from_env()`/`h264_only()` build it |
| `Session::start` refused `Codec::Hevc` | accepts it unless the config's set excludes it | |
| `format::Sps`-only helpers | plus `format::{hevc_depth, hevc_frame_matches_session, hevc_frame_origin, hevc_sps_of, HevcFormatDescription}` | new |
| `handoff::Engine` implementors | still compile: `configure_hevc` defaults to `false`, `hevc_addrs` to all-zero | an engine that predates HEVC refuses it instead of pushing to unallocated surfaces |
| `traits::FormatDescription` implementors | still compile: `hevc_parameter_set_count`/`hevc_nal_length_size` default to the H.264 accessors | a real shim must route on the media subtype |

## 4. Hardware boundary

Everything that needs a Mac stays behind a trait:

| Trait | Real implementation | Boundary calls |
|---|---|---|
| `FormatDescription` | `CMVideoFormatDescriptionRef` | `GetMediaSubType`, `GetDimensions`, `GetH264ParameterSetAtIndex` / `GetHEVCParameterSetAtIndex` |
| `SampleBuffer` | `CMSampleBufferRef` | `GetDataBuffer`, `GetNumSamples` |
| `BlockBuffer` | `CMBlockBufferRef` | `GetDataLength`, `CopyDataBytes` |
| `PixelBuffer` | `CVPixelBufferRef` | format/width/height/plane count, lock/unlock, plane base + pitch, plane VAs, `IOSurfaceGetID` |
| `VtSession` | `VTVideoDecoderSession` | `SetPixelBufferAttributes`, pool + `CVPixelBufferPoolCreatePixelBuffer`, `EmitDecodedFrame` |
| `Engine` | the selector-45/47 user client | `IOServiceOpen`, `IOConnectCallScalarMethod`, `IOConnectMapMemory64`, the fence poll |
| `Clock` | `mach_absolute_time` + `usleep` | |

`Engine` is the only place that would need `unsafe` (IOKit), and it lives in the
shim. `PixelBuffer::plane()` hands out `&mut [u8] + pitch`, so the CPU detile is
ordinary safe code.

## 5. Deliberate deviations

1. **Registration is data, not a constant** — `CodecSet` (§6). `start` refuses
   a codec outside the configured set *before* it claims the decoder slot, which
   C never has to do (VideoToolbox only calls the codec it registered).
2. **A failed `start` poisons the object** (`State::Poisoned`) instead of
   leaving a `Decoder` with no buffers installed (§2.2 item 3). The observable
   `start` answer still matches C: a second `start` is
   `kVTVideoDecoderUnsupportedDataFormatErr`; only the `decode` answer differs
   (`kVTVideoDecoderMalfunctionErr` here, `kVTAllocationFailedErr` or
   `kVTVideoDecoderBadDataErr` in C depending on how far `start` got). The
   failed `Engine` is dropped, which closes the user client; C keeps it open
   until `invalidate`.
3. **`invalidate` is final.** C's `start` would allocate a fresh `Decoder` after
   `invalidate` because it only tests `st->decoder`; a `CMBaseObject` is not
   callable after `finalize`, so the port answers
   `kVTVideoDecoderUnsupportedDataFormatErr`.
4. **Counters are per object**, not file-scope atomics. Two sessions in one
   process no longer share `NVVTGetStats`; a shim that wants the process view
   sums `Stats::plus` over live objects. The C counters are also the only
   process-wide state in the plug-in, so this is the whole difference.
5. **The CPU detile is bounds-checked.** The C writes through raw pointers at
   `y * pitch + x`; the port uses `slice::get_mut` and skips a row that does not
   fit. A correct `CVPixelBuffer` pitch always fits; a malformed one now yields
   zero rows instead of memory corruption.
6. **`crate::session::detile_plane` and `detile_plane_geometry` are public**
   (they are static functions in C) so the crop arithmetic can be tested
   without a session, for either codec's layout.
7. **No `-Wall -Werror -dynamiclib` build.** `build.sh` stays the authority for
   the dylib/bundle; this crate is a `rlib` that a shim links.
8. **The two `Engine` HEVC methods are defaulted.** The trait is public; a
   defaulting `configure_hevc -> false` keeps an out-of-tree engine compiling
   while making HEVC fail closed (`kVTAllocationFailedErr`) instead of silently
   using zero addresses.
9. **The HEVC skip is mapped from `Error::Unsupported` as well as
   `Error::Skipped`.** `nvgsp-video`'s `HevcDecoder::begin` documents
   `Error::Skipped` for the RASL case but constructs `Error::Unsupported`
   (`crates/nvgsp-video/src/hevc/dpb.rs:170`); the port accepts either spelling
   so the C rule survives without patching that crate. Recorded here rather than
   fixed there, because `nvgsp-video` is out of this lane's scope.

## 6. HEVC: ported and registered by default

**The crate now ports and registers HEVC.** `codec::CodecSet` holds the two
flags, and there is exactly one place that decides what a bundle advertises:

| set | registrations | where |
|---|---|---|
| `CodecSet::SOURCE_DEFAULT` (**`Default`**) | `avc1` + `hvc1`, plist order | the C snapshot: `Info.plist:21-85`, `NVVTRegisterH264Decoder` + `NVVTRegisterHEVCDecoder` (`:487-521`) |
| `CodecSet::H264_ONLY` | `avc1` only | the interim D4 state; `Config::h264_only()` |
| `CodecSet::HEVC_ONLY` | `hvc1` only | not expressible in C; modelled because the set is plain data |
| `CodecSet::NONE` | nothing | inert bundle |

`Config::codecs` selects the set a session runs with, and `Object::start`
refuses a codec outside it with `kVTVideoDecoderUnsupportedDataFormatErr`
*before* the decoder slot is claimed, so an H.264 format can still start
afterwards. `tests/registration.rs` checks both directions; the plist renderer
(`BundleMetadata::to_plist_for`) emits exactly the configured dicts.

### 6.1 The conflict found in the source snapshot

The original instruction behind the first lane was "the C source does not
register HEVC". That was **not what `C:\hw\src` contains**, and the evidence is
kept here rather than silently dropped:

| Evidence | What it says |
|---|---|
| `NVVTDecoder/Info.plist:54-84` | a second `CMClassImplementations` dict: `CMClassImplementationID = org.local.macosdevicelab.videodecoder.hevc.nvdec`, `VTCodecType = hvc1`, `VTIsHardwareAccelerated = true`, `VTRating = 400`, same factory `NVVT_H264_CreateInstance` |
| `NVVTDecoder.cpp:506-521` | `NVVTRegisterHEVCDecoder()` exported, calls `VTRegisterVideoDecoderWithInfo(kCMVideoCodecType_HEVC, …)` with the same rating |
| `NVVTDecoder.cpp:194`, `:198`, `:211-213`, `:231`, `:242`, `:272`, `:278`, `:293-297`, `:307-372`, `:394` | a complete HEVC branch in `start`/`decode` (`decodeHevc`) |
| `drivers/nvidia-metal-drivers-macos/README.md:398` | "`NVVTDecoder.bundle` — H.264 only; HEVC not registered" |
| `docs/WORKLOG.md` 2026-11-19/20 | HEVC Main and Main10 hardware decode verified (600/600 frames), i.e. HEVC *was* shipping |

Resolution: the source wins over its README. Both codecs are ported and the
default registration is the plist's. A shim that must ship the README's
behaviour selects `CodecSet::H264_ONLY`; nothing else changes.

### 6.2 What the HEVC path does

`Session::start` (`NVVTDecoder.cpp:199-243`) reads the parameter sets through
`CMVideoFormatDescriptionGetHEVCParameterSetAtIndex` (the trait's
`hevc_parameter_set_count`/`hevc_nal_length_size`, defaulting to the H.264
accessors), requires `1..=32` sets, `nalUnitHeaderLength ∈ {1,2,4}`, every set
≥ 2 bytes and parseable, then `depthOf` with `nvdec_hevc_sps_depth`: all valid
SPS must agree on 8 or 10 bits, 4:2:0, and the Main10 profile flag.

`Session::decode_hevc` (`:306-372`) walks the length-prefixed NALs (a NAL shorter
than 2 bytes is `BadData`), parses slice headers with
`nvgsp_video::hevc::parse_slice`, requires the first slice segment to come
first, feeds in-band VPS/SPS/PPS/EOS to `HevcDecoder::param_nal`, calls
`HevcDecoder::begin` (POC 8.3.1, RPS 8.3.2, bumping C.5.2, the 276-byte setup,
the scaling/tile tables), resets `n_out`, maps `NVDEC_HEVC_SKIP` to a dropped
frame, checks the per-picture depth/size/crop gates, allocates the buffers via
`Engine::configure_hevc` on the first picture (and refuses a moved layout
afterwards), fills the bitstream with `nvdec_h264_stream_*` +
`HevcDecoder::stream_end`, pushes the 74 method dwords with
`hevc::push::push`, waits for `pictures + 1`, increments `hdec.pictures`, and
emits the surface (or a dropped frame when `cur_output` is 0 or
`kVTDecodeFrame_DoNotOutputFrame` is set).

Main10 uses `x420`, `bps = 2`, and `hevc_layout_for`'s 16-bit pitch
(`round_up(w * 2, 64) * 2` bytes per row). `HEVC_10BIT_SHIFT` stays 0, so the
copy engine does the detile and no CPU shift runs — measured 2026-11-20, §9.3.

## 7. Tests

`cargo test -p nvvt` — **149 tests + 1 doctest**, all passing on the Windows
host.

| File | Tests | What it proves |
|---|---|---|
| `src/lib.rs` unit tests | 39 | `OSStatus` numbers and names; `kIOReturn` encoding and the 500 × 20 ms retry budget; `VTDecodeFrameFlags`/`InfoFlags` bits; `avcC` cases (1/2/3 SPS/PPS, zero PPS, every truncation prefix, bad version, reserved length size, overrun, 33 sets); H.264 and HEVC depth policy; both frame/dimension gates; attributes; `plan_h264`/`plan_hevc` alignment and the C `CFG` values; `hevc_addrs`; selector argument arrays; `CE` argument array; `MAX_SAMPLE_BYTES`; `Stats` arithmetic; `CodecSet` expansion; both plists; vtable metadata |
| `tests/state_machine.rs` | 21 | create/start/decode/flush/invalidate transitions incl. invalid orders: decode before start, start twice, the codec-set gate (empty slot), a default-config HEVC format claiming the slot, depth/size refusals claiming the slot, failed start poisoning, attribute/open/configure/submit/fence/pool failures, sticky failure, both emit-error asymmetries, idempotent invalidate, no-op flush, second picture in one sample, in-band parameter sets |
| `tests/hevc_state_machine.rs` | 16 | HEVC start on an `avc1` object (codec from the format), `Config::h264_only()` refusing `hvc1` before claiming the slot, start twice, malformed/oversized formats poisoning, idempotent invalidate, configure/submit/fence failures, the CE request's HEVC geometry, the CPU detile with `hlayout.luma_bytes`, a wrong pixel-buffer shape, a Main10 picture in a Main session, two pictures in one sample, parameter-set-only samples, config agreement |
| `tests/decode_vectors.rs` | 8 | real H.264 vectors end-to-end: `base_ip` 24 pictures (one submit each, 66 dwords, fences 1…24, one configure, CE 0/CPU 24), the pre-`end` counter and fence, `main_b` 40 B-frames in decode order, `mbaff_tff` 30 frames, dropped-frame emit, temporal-processing flag, 2/4-byte prefixes, 1-byte prefix truncation |
| `tests/hevc_decode.rs` | 15 | real HEVC vectors end-to-end and **against the C oracle**: `hevc_ip` 24 pictures (74 dwords, one `configureHevc`, 420v), per-picture setup/push/`stream_len` hashes for `hevc_ip` (24), `hevc_b` (40) and `main_b_scaling` (20); DPB marks; picture index/fence; dropped frame; RASL skip; in-band VPS/SPS/PPS; a changed in-band size and a moved conformance window; a truncation sweep over an access unit; malformed length prefixes; the sample-size gate; a missing data buffer |
| `tests/avcc_format.rs` | 10 | `avcC` → format → start on the real SPS/PPS: 1/1, 2 SPS + 3 PPS, 3/3 with decode, every prefix of the real record, high-profile trailing bytes, 33 sets refused by both format and start, no sets, 3-byte length size, SPS-only record, length size drives sample framing |
| `tests/hevc_format.rs` | 13 | Main8 → `420v`/depth 8; Main10 → `x420`/depth 10/bps 2 and a doubled plan; 12-bit and unflagged-10-bit refused; dimensions from the SPS conformance window; the 32/33-set boundary; zero sets; a 1-byte set; a garbage SPS; `nalUnitHeaderLength` 0/3/5; an SPS+PPS format without a VPS; the format description's accessors |
| `tests/error_goldens.rs` | 7 | every `decode` rejection and its `OSStatus`: no block buffer, 2 samples, empty, copy failure, the `MAX_SAMPLE_BYTES` boundary (exact ± 1), zero/overrun/short length prefixes, in-band SPS/PPS, a PAFF slice, SPS/format size mismatch, and four wrong pixel-buffer shapes |
| `tests/dpb_plan.rs` | 10 | `h264_dpb_frames` level-table decisions (3.0→2, 5.1→16, 1.1 constrained→4/unconstrained→9), VUI override, `max_num_ref_frames` raise, degenerate SPS, the real vector's `dpb 2`; plan and address arithmetic for 176x144 and 1080p; detile round trip for 0,0, a 16-pixel crop and the odd-crop fallback; the exact 14-scalar CE request; no-IOSurface skip |
| `tests/emit_planes.rs` | 3 | per-plane pitch independence, 16-bit `width * bps` / `x0 * bps` arithmetic, unlock before emit, chroma rows = height/2 |
| `tests/registration.rs` | 7 | the default set is the source plist (both dicts, every field), `hvc1` advertised by default and excluded by `H264_ONLY`, the four sets expand consistently, both plists, bundle identity, the C debug string, the single supported property |

Fixtures (`tests/data/`): the H.264 vectors copied from
`C:\hw\src\tests\nvdec_h264\vectors` — `base_ip.h264` (24 pictures, I+P, 59 134 B),
`main_b.h264` (40, B-frames, 60 555 B), `mbaff_tff.h264` (30, MBAFF, 46 280 B) —
and the HEVC vectors from `C:\hw\src\tests\nvdec_hevc\vectors`:

| file | pictures | size | SHA-256 |
|---|---|---|---|
| `hevc_ip.h265` | 24, I+P, 176x144 Main | 35 017 B | `f865add9b0938ec21756cef4610a7baa0acb91b41d00d38fc08c4cd1aa484f93` |
| `hevc_b.h265` | 40, B-frames, 200x120 Main | 50 536 B | `fdec68b6364d6c49cfa83a36cde4f4e7da3f7fcbdfbc751ca363d156186b5f0f` |
| `main_b_scaling.h265` | 20, scaling lists, 208x120 Main | 6 115 B | `8a829d4f251c997468acc4e22da31b0490ad47290d8d503868e31136f382d1aa` |

`tests/data/hevc_oracle.golden` is the HEVC half of the C oracle's output,
extracted verbatim: 3 `CFG`, 3 `SPSCALE`, 84 `PIC`, 3 `OUT` and 3 `TOTAL`
lines. Regeneration is described in §10.

The PAFF and 10-bit H.264 cases use parameter sets generated at test time with
`nvgsp_video::bits::BitWriter`; the HEVC Main10 and cropped-window cases use
`tests/common::HevcBits` (a 2-byte-header bit writer — the `nvenc` writer emits
a 1-byte H.264 header).

Cross-checks against the C, rather than against this port:

- **84 HEVC pictures** each compare a 276-byte `nvdec_hevc_pic_s` FNV and a
  74-dword method-stream FNV with the values `tools/oracle/oracle.c` printed
  from `nvdec_hevc.c`; the method stream is compared after zeroing
  `SET_PICTURE_INDEX` and the semaphore value, because the oracle drives the C
  DPB directly and never advances `d.pictures`.
- `hevc_oracle.golden` was produced by rebuilding the oracle from the current
  C sources on this host (clang 23.1.6) and diffing the full 595-line output
  against `crates/nvgsp-video/tests/data/oracle.golden`: identical.
- plan values for `hevc_ip` (`luma 36864`, `surf 55296`, `coloc 39168`,
  `filter 840960`, `sao 92160`, `bsd 829440`) are the C `CFG` values.
- H.264 plan values for `base_ip` (`luma 30720`, `surf 46080`, `coloc 121856`,
  `mbhist 1280`, `hist 10240`, `dpb 2`) are the C oracle's.
- the access-unit split in `tests/common` is a transcription of
  `vt_decode_test.cpp`'s `loadH264`/`loadHevc`.
- `OSStatus`/`kIOReturn`/flags values were read out of
  `MacOSX.sdk/.../VTErrors.h` and `DriverKit.framework/.../IOReturn.h`, not
  remembered: `kVTParameterErr` is `-12902` and `kVTAllocationFailedErr` is
  `-12904` (the "obvious" `-12912`/`-12914` are a *different* pair of errors).

## 8. What was not verified

- **No real `CVPixelBuffer`, `CMSampleBuffer`, `CMFormatDescription` or
  `VTVideoDecoderSession`** was involved: the traits are exercised with the
  recording mocks. Byte-exactness of the emitted frames against the C is
  therefore *not* proven by this crate; `vt_decode_test`'s `.md5` per frame is
  the instrument for that, and it needs NVDEC hardware.
- **No registration in a live VideoToolbox**: `to_plist_for()` is compared
  against the source plist field by field, not loaded by CoreMedia;
  `VTIsHardwareDecodeSupported(kCMVideoCodecType_HEVC)` was not re-run.
- **No IOKit**: selector numbers, argument arrays and the retry policy are
  transcribed; the client itself is the shim's.
- **No HEVC on hardware from this crate.** The WORKLOG's 600/600 HEVC decode
  is the C plug-in's evidence, not this port's.
- **Main10 is not decoded end-to-end.** Every HEVC vector in the tree is Main
  8-bit (`hevc_ip`, `hevc_b`, `main_b_scaling` all have `general_profile_idc =
  1`); the 10-bit path is covered by `start`'s depth gate, `x420`/`bps = 2`, the
  doubled layout and the depth-mismatch rejection, but no 10-bit slice ever
  reaches `decode_hevc` here.
- **A non-zero HEVC conformance window is never decoded.** All three vectors
  are uncropped (`conf_* = 0`), so `x0`/`y0` are 0 in every end-to-end run; the
  window is exercised by synthetic SPS through `hevc_frame_matches_session`,
  `hevc_frame_origin` and the "moved origin is refused" test.
- The C's behaviour after a failed `start` (§2.2 item 3) is read off the code
  path; it was not reproduced on hardware (no VT client retries `start`).

## 9. Unresolved / open

1. **Which registration the deployed bundle should carry.** The crate defaults
   to the source plist (both codecs) and exposes `CodecSet::H264_ONLY`; picking
   one for a release is a product decision. The evidence table is §6.1.
2. **PAFF across a real stream.** The field-picture rejection is tested through
   a hand-built baseline SPS/PPS/slice (`common::synthetic_field_*`), because
   the tree has no PAFF vector.
3. **`kHevc10Shift`.** Measured as 0 on 2026-11-20 and kept as a constant. Only
   the 16-bit CPU detile arithmetic is tested (`tests/emit_planes.rs`) and the
   CE branch is taken for Main10; with the constant at 0 the shift loop is dead
   exactly as in C.
4. **Colour attachments.** The 2026-11-21 worklog records that attaching stream
   colour information at emit did *not* stop MediaToolbox from running a
   `VTPixelTransferSession` conform. That code is not in this snapshot
   (`emitSurface` passes no attachments) and is not ported.
5. **`NVVT_PLAIN_REGISTER`** (`:489`) selects `VTRegisterVideoDecoder` instead
   of `…WithInfo`. It is an environment switch around the registration call
   itself; the crate models the resulting registration (`Registration`), not
   the switch. The HEVC entry point (`:506-521`) has no such switch.
6. **Multi-session serialisation** (kernel 0.180.210/211 `45/7`+`45/8` holds)
   is a `NVGspControl` feature, not plug-in logic; `Engine` would grow
   `acquire`/`release` if a shim needs to model it.
7. **`build.sh`** — the dylib/bundle targets and the `vt_decode_test` link line
   are unchanged; the crate does not replace them.
8. **`nvgsp-video`'s `Error::Skipped`** is documented but never constructed;
   `begin` returns `Error::Unsupported` for the RASL skip (§5.9). A one-line fix
   in that crate would let the port match the spelling exactly; it is out of
   this lane's scope.

## 10. How to verify

```sh
cargo test -p nvvt
```

Expected: 149 passing tests + 1 doctest, under 0.3 s of test time (the vectors
are ~252 KiB and the mocks do no I/O). A layout, detile or golden failure is
usually about:

```sh
cargo test -p nvvt --test hevc_decode -- --nocapture
cargo test -p nvvt --test dpb_plan -- --nocapture
cargo test -p nvvt --test decode_vectors
```

To regenerate `tests/data/hevc_oracle.golden` from the shipped C sources:

```powershell
pwsh -File crates/nvgsp-video/tools/oracle/regen.ps1   # rewrites nvgsp-video's golden
# then re-extract the HEVC lines (keep the file's `#` provenance header):
Get-Content crates/nvgsp-video/tests/data/oracle.golden |
  Where-Object { $_ -match '^(CFG|SPSCALE|PIC|OUT|TOTAL) (hevc_ip|hevc_b|main_b_scaling) ' } |
  Select-Object -Unique |
  Add-Content crates/nvvt/tests/data/hevc_oracle.golden
```

The only environment variable the plug-in reads is `NVVT_CPU_DETILE`
(`Config::from_env`); tests never set it and use `Config::default()`, whose
codec set is `CodecSet::SOURCE_DEFAULT`.

## Main10 status (2026-11-28)

Synthetic gates cover depth 10 (attributes x420, doubled planes, depth mismatch refusal), but no 10-bit bitstream vector exists in the tree. Per GOAL rule 2 the session start is **fail-closed**: `TEN_BIT_HEVC_DECODE_VALIDATED = false` refuses depth 10 and lets VideoToolbox choose the software decoder. Flip the constant only after a real 10-bit stream decodes on hardware; the regression test asserts the current state.
