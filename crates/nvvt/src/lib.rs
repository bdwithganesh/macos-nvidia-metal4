//! Safe Rust port of the `NVVTDecoder` VideoToolbox plug-in — both codecs the
//! source registers: H.264 (`avc1`) and HEVC (`hvc1`).
//!
//! Source of truth: `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVVTDecoder\`
//! (`NVVTDecoder.cpp`, `NVVTDecoder.h`, `Info.plist`, `build.sh`,
//! `spi/CMBaseObjectSPI.h`, `spi/VTVideoDecoderSPI.h`). The bitstream parsers,
//! the DPBs, the picture setups, the method streams and the block-linear detile
//! are **not** duplicated: they come from `nvgsp-video`, which already ports
//! `nvdec/h264_parse.c`, `nvdec/nvdec_h264.c`, `nvdec/hevc_parse.c` and
//! `nvdec/nvdec_hevc.c` one-for-one.
//!
//! # What the plug-in is
//!
//! A `VTVideoDecoder` `CMBaseObject` that VideoToolbox loads from
//! `/Library/Video/Plug-Ins/NVVTDecoder.bundle` for `avc1` and `hvc1`
//! (hardware, rating 400) and drives as
//!
//! ```text
//! create → start(session, format) → decode(frame, sample, flags)* → invalidate
//! ```
//!
//! `decode` copies the sample's `CMBlockBuffer`, walks the length-prefixed NAL
//! units, refuses in-band H.264 parameter sets and field pictures, lets the DPB
//! pick a surface, fills the NVDEC input buffer and push stream, submits
//! selector 45 op 5, waits for the fence at `input + 0x500`, and copies the
//! decoded surface into a pooled `CVPixelBuffer` — on the copy engine
//! (selector 45 op 6) or on the CPU (`nvdec_detile_crop`, falling back to a full
//! detile plus a row copy). An `hvc1` session takes the `decodeHevc` branch:
//! in-band VPS/SPS/PPS/EOS are accepted, a RASL picture of a CRA/BLA that
//! starts decoding is emitted as a dropped frame, and a changed layout is
//! refused.
//!
//! # Module map
//!
//! | module | C source |
//! |---|---|
//! | [`osstatus`] | the `OSStatus` values `NVVTDecoder.cpp` returns |
//! | [`iokit`] | `kIOReturn` tests and the 500 × 20 ms client-open retry |
//! | [`codec`] | `Info.plist` `CMClassImplementations`, [`codec::CodecSet`], the factory symbol and codec ids |
//! | [`avcc`] | the `avcC` record behind `CMVideoFormatDescription…H264ParameterSetAtIndex` |
//! | [`mod@format`] | `start`'s depth/dimension/attribute policy, `h264_dpb_frames`, the per-frame SPS gates |
//! | [`handoff`] | `configure`/`configureHevc`/`ceDetile`/`execute`: buffer geometry, selector arguments, [`handoff::Engine`] |
//! | [`session`] | `start`, `decode`, `decodeHevc`, `invalidate`: the state machine |
//! | [`traits`] | the CoreMedia/CoreVideo/VideoToolbox boundary as traits |
//! | [`mock`] | test doubles for every trait |
//! | [`stats`] | `NVVTGetStats` counters |
//!
//! # Deliberate deviations
//!
//! 1. **Registration is data, not a constant.** [`codec::CodecSet`] holds the
//!    two flags; the default ([`codec::CodecSet::SOURCE_DEFAULT`]) is what the C
//!    plist and both register functions ship, and
//!    [`codec::CodecSet::H264_ONLY`] is the interim mode D4 recorded. `start`
//!    refuses a codec outside the configured set before it claims the slot.
//! 2. **A failed `start` poisons the object** instead of leaving a decoder with
//!    no buffers installed that a later `decode` would run on (C line 198); see
//!    [`session::Object`] and `docs/PORT-nvvt.md` §2.2.
//! 3. **`invalidate` is final.** C's `start` would allocate a fresh decoder
//!    after `invalidate` because it only tests `st->decoder`; a `CMBaseObject`
//!    is not callable after `finalize`, so the port answers
//!    `kVTVideoDecoderUnsupportedDataFormatErr` instead.
//! 4. **Counters are per object**, not file-scope atomics (see [`stats`]).
//! 5. **Sticky failure is a phase, and emit errors on a dropped frame stay
//!    non-sticky**, exactly as in C (lines 338, 368/454 do not call `fail`).
//! 6. **No `unsafe`, no Objective-C.** Every pointer is a trait: plane writes
//!    go through [`traits::PixelBuffer::plane`], the kernel's CE op gets plain
//!    numbers, and the shim owns the real objects.
//!
//! `cargo test -p nvvt` runs the whole matrix on the Windows host; nothing here
//! needs a Mac, a GPU or IOKit.

#![forbid(unsafe_code)]
#![deny(rust_2018_idioms, unused_qualifications)]
#![allow(
    clippy::needless_range_loop,
    clippy::too_many_arguments,
    clippy::unusual_byte_groupings,
    clippy::possible_missing_else,
    clippy::derivable_impls,
    clippy::needless_late_init,
    clippy::manual_memcpy,
    clippy::collapsible_if,
    clippy::field_reassign_with_default
)]
// The port keeps the C argument order and the C names so both can be read side
// by side; that occasionally trips a style lint that is not worth renaming for.
#![allow(clippy::upper_case_acronyms, clippy::new_without_default)]

pub mod avcc;
pub mod codec;
pub mod flags;
pub mod format;
pub mod handoff;
pub mod iokit;
pub mod mock;
pub mod osstatus;
pub mod session;
pub mod stats;
pub mod traits;

pub use avcc::{AvccConfig, AvccError};
pub use codec::{
    BUNDLE, BundleMetadata, Codec, CodecSet, H264_REGISTRATION, HEVC_REGISTRATION, Registration,
};
pub use flags::{DecodeFlags, InfoFlags};
pub use format::{H264FormatDescription, HevcFormatDescription, PixelBufferAttributes};
pub use handoff::{CeDetileRequest, DetileGeometry, Engine, HevcSurfacePlan, SurfacePlan};
pub use osstatus::{PropertyKey, PropertyValue, Status};
pub use session::{Config, DecodeParams, Object, Phase, Session};
pub use stats::Stats;
pub use traits::{
    BlockBuffer, Clock, Dimensions, FormatDescription, FrameToken, PixelBuffer, SampleBuffer,
    StdClock, VtSession,
};

/// The plug-in version this port tracks (`Info.plist` `CFBundleVersion`).
///
/// The `C:\hw\src` snapshot says `0.3.3`; the newer `C:\hw\opennvda\repo` copy
/// says `0.3.4` and renames the bundle ids to `org.local.OpenNVDA.*`. The port
/// follows `C:\hw\src`, which is the source of truth for this crate.
pub const PLUGIN_VERSION: &str = "0.3.3";
