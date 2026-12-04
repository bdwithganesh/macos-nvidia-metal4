//! Typed errors.
//!
//! The C sources return bare `int` codes. Two families exist:
//!
//! | Source | Code | Meaning |
//! |---|---|---|
//! | `h264_parse.c` / `hevc_parse.c` | `-1` | bad syntax, truncated, out of range |
//! | `h264_parse.c` (`h264_parse_pps`) | `-2` | FMO (`num_slice_groups != 1`, unsupported) |
//! | `nvdec_h264.h` | `-1` | `NVDEC_H264_EPARAM` (missing/bad SPS or PPS) |
//! | `nvdec_h264.h` | `-2` | `NVDEC_H264_EFIELD` (field picture in a `frame_mbs_only` stream) |
//! | `nvdec_h264.h` | `-3` | `NVDEC_H264_EFORMAT` (not 4:2:0 8-bit) |
//! | `nvdec_h264.h` | `-4` | `NVDEC_H264_ENOSURF` (no free surface) |
//! | `nvdec_h264.h` | `-5` | `NVDEC_H264_ESPACE` (input buffer / slice table full) |
//! | `nvdec_hevc.h` | `1` | `NVDEC_HEVC_SKIP` (RASL picture after a CRA/BLA/EOS) |
//!
//! This enum keeps the distinctions the C code makes and adds the two cases the
//! C code folds into `-1`: [`Error::Truncated`] (the bit reader ran out of
//! data) and [`Error::TooLarge`] (a NAL larger than the fixed RBSP scratch
//! buffer, where the C code would silently truncate).
//!
//! [`Error::c_code`] maps back to the exact C `int` so a shim can forward the
//! value unchanged.

/// Every failure mode of the ported functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The NAL or RBSP ended before a syntax element was complete.
    ///
    /// C: `h264_bits.err` set, parser returns `-1`.
    Truncated,
    /// A syntax element is outside the range the C code accepts (an index, a
    /// codec limit, a size bound).
    ///
    /// C: parser returns `-1`.
    OutOfRange,
    /// Syntactically valid, but this driver does not support it: FMO
    /// (`h264_parse_pps` `-2`) or a 4:4:4 / >8-bit H.264 stream
    /// (`NVDEC_H264_EFORMAT`).
    Unsupported,
    /// The NAL does not fit the fixed RBSP scratch buffer (`RBSP_CAP` 4096 for
    /// H.264, 8192 for HEVC). The C code truncates instead of failing; see the
    /// crate documentation for why this port rejects.
    TooLarge,
    /// The destination slice is too small.
    ///
    /// C: `nvdec_h264_push` returns 0, `nvdec_h264_stream_slice` returns
    /// `-5` (`ESPACE`).
    NoSpace,
    /// No free frame store / surface (`NVDEC_H264_ENOSURF`, `-4`).
    NoSurface,
    /// Missing or invalid parameter set, or an unusable argument
    /// (`NVDEC_H264_EPARAM`, `-1`).
    Param,
    /// Field picture in a `frame_mbs_only` stream (`NVDEC_H264_EFIELD`, `-2`).
    Field,
    /// Unsupported pixel format (`NVDEC_H264_EFORMAT`, `-3`).
    Format,
    /// Not an error: the C code returns `+1` (`NVDEC_HEVC_SKIP`) when a RASL
    /// picture of a CRA/BLA that starts decoding must be neither decoded nor
    /// output (8.1.3). `begin` reports it through `Err` so the value can be
    /// forwarded unchanged.
    Skipped,
}

impl Error {
    /// The `int` the C implementation returns for this condition.
    pub const fn c_code(self) -> i32 {
        match self {
            // Parsers collapse truncation/range failures into -1, and the
            // callers in nvdec_h264.c/nvdec_hevc.c map that to EPARAM.
            Error::Truncated | Error::OutOfRange | Error::TooLarge | Error::Param => -1,
            Error::Unsupported | Error::Field => -2,
            Error::Format => -3,
            Error::Skipped => 1,
            Error::NoSurface => -4,
            Error::NoSpace => -5,
        }
    }
}

/// Result alias used throughout the crate.
pub type Result<T> = core::result::Result<T, Error>;
