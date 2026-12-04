//! Video engine layer of the macOS NVIDIA driver, ported to safe Rust.
//!
//! Three blocks, each derived one-for-one from the C/C++ sources under
//! `C:\hw\src\drivers\nvidia-metal-drivers-macos`:
//!
//! - [`h264`] — NVDEC H.264 front end: Annex B split, SPS/PPS/slice parser,
//!   DPB (POC 8.2.1, marking 8.2.5, output C.4), picture setup, input buffer
//!   and method stream (`nvdec/h264_parse.*`, `nvdec/nvdec_h264.*`).
//! - [`hevc`] — NVDEC HEVC front end: SPS/PPS/slice-segment parser, DPB
//!   (8.3.1/8.3.2/C.5.2), picture setup, scaling/tile tables and method stream
//!   (`nvdec/hevc_parse.*`, `nvdec/nvdec_hevc.*`).
//! - [`nvenc`] — NVC9B7 H.264 encoder bring-up: layout, 512-byte picture setup,
//!   NV12 packing, SPS/PPS writer, method stream, status decoding
//!   (`nvenc/nvenc_h264.*`).
//! - [`engine`] — engine ids, chids, handle bases, chunk/PB layout, falcon
//!   promote payloads, channel allocation and runlist/CHRAM constants
//!   (`NVGspCore/NVGspVideo.hpp`, `NVGspChannel.hpp`,
//!   `NVGspControl/NVGspControl.cpp` video sections).
//!
//! # Design
//!
//! The crate is `#![no_std]` and allocation-free, like the C code: parsers
//! borrow the bitstream, the decoders live in caller-owned storage and every
//! builder writes into a caller-provided slice. No `unsafe` is used; all
//! multi-byte accesses go through explicit little-endian helpers and all
//! bit-fields through [`util::set_bits`], so the LP64 C layouts are reproduced
//! without pointer casts.
//!
//! # Deliberate deviations from the C code
//!
//! 1. Truncation is a typed error ([`Error::Truncated`]) instead of the C
//!    `b->err` + `return -1` pair; [`Error::c_code`] maps every variant back to
//!    the exact C `int`.
//! 2. A NAL larger than the fixed RBSP scratch buffer is
//!    [`Error::TooLarge`]. The C code unescapes into `uint8_t rbsp[4096]`
//!    (`hevc_parse.c`: 8192) and silently drops the rest; a real SPS/PPS never
//!    comes close, and silently parsing truncated syntax would be worse.
//! 3. `int` arithmetic that would overflow in C (undefined behaviour) is done
//!    in `i64` and range-checked, or truncated with an explicit cast. Malformed
//!    input therefore fails with [`Error::OutOfRange`] instead of panicking.
//! 4. `nvenc_h264_push_skip` (a mutable global in C) is a
//!    [`nvenc::PushSkip`] argument.
//!
//! See `docs/PORT-nvgsp-video.md` for the source map and per-function status.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]
#![deny(rust_2018_idioms, unused_qualifications)]
// The DPB, parser and builder code is a line-by-line port of C: index loops,
// long argument lists, explicit `Default` bodies and register-constant digit
// grouping are kept so the two sources can be read side by side.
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

pub mod bits;
pub mod engine;
pub mod error;
pub mod h264;
pub mod hevc;
pub mod nal;
pub mod nvenc;
pub mod util;

pub use error::{Error, Result};
