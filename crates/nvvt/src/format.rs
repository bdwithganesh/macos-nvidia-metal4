//! Format-description policy: parameter-set validation, depth/dimension gates,
//! the pixel-buffer attributes the session asks for, the DPB picture count and
//! the per-frame SPS check — for both codecs.
//!
//! Sources: `NVVTDecoder.cpp:190-264` (`start`), `:417-437` (the per-frame
//! H.264 SPS checks), `:340-344` (the per-frame HEVC checks) and
//! `nvdec/h264_parse.c:447-474` (`h264_dpb_frames`).
//!
//! The C code obtains the parameter sets from
//! `CMVideoFormatDescriptionGetH264ParameterSetAtIndex` (HEVC:
//! `…GetHEVCParameterSetAtIndex`) and then parses them with
//! `nvdec_h264_param_nal` / `nvdec_hevc_param_nal` — the same functions the
//! port gets from `nvgsp-video`. Nothing about SPS/PPS syntax is duplicated
//! here.

use nvgsp_video::h264::{H264_MAX_SPS, NVDEC_H264_SURFACES, Sps, dpb_frames, parse_sps};
use nvgsp_video::hevc::{HEVC_MAX_SPS, HevcDecoder, Sps as HevcSps, parse_sps as hevc_parse_sps};

use crate::avcc::{AvccConfig, AvccError};
use crate::codec::{CODEC_TYPE_H264, CODEC_TYPE_HEVC};
use crate::traits::{Dimensions, FormatDescription};

/// `start`: `d->width > 4096` refuses the format (`NVVTDecoder.cpp:240`).
pub const MAX_WIDTH: i32 = 4096;
/// `start`: `d->height > 2304` refuses the format (`NVVTDecoder.cpp:240`).
pub const MAX_HEIGHT: i32 = 2304;
/// `start`: `nsets > 32` is `kVTVideoDecoderBadDataErr`.
pub const MAX_PARAMETER_SETS: usize = 32;

/// `kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange` — `'420v'`.
pub const PIXEL_FORMAT_420V: u32 = 0x3432_3076;
/// `kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange` — `'x420'`.
pub const PIXEL_FORMAT_X420: u32 = 0x7834_3230;

/// `NVDEC_H264_SURFACES` — 17 decode surfaces, fixed by the driver.
pub const SURFACE_COUNT: usize = NVDEC_H264_SURFACES;

/// `NVDEC_HEVC_SURFACES` — 16 HEVC DPB slots (`nvdec_hevc.h:20`).
pub const HEVC_SURFACE_COUNT: usize = nvgsp_video::hevc::NVDEC_HEVC_SURFACES;

/// `sizeof(nvdec_hevc_pic_s)` — the 276-byte HEVC setup block.
pub const HEVC_PIC_SETUP_BYTES: usize = nvgsp_video::hevc::PIC_SETUP_BYTES;

/// `kHevc10Shift` (`NVVTDecoder.cpp:23`).
///
/// Measured 2026-11-20: NVDEC writes HEVC Main10 samples in the upper 10 bits
/// (P010), so the CE detile needs no shift. Only the HEVC path reads it; the
/// H.264 path never has `bps == 2`. Kept so the CPU detile branch stays
/// byte-identical to C.
pub const HEVC_10BIT_SHIFT: u32 = 0;

/// The attributes `start` passes to `VTDecoderSessionSetPixelBufferAttributes`.
///
/// C builds a 4-key `CFDictionary`
/// (`kCVPixelBufferWidthKey`, `HeightKey`, `PixelFormatTypeKey`,
/// `IOSurfacePropertiesKey`, the last with an empty dictionary), then releases
/// it (`NVVTDecoder.cpp:242-256`). The shim rebuilds exactly those keys from
/// this struct.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelBufferAttributes {
    /// `kCVPixelBufferWidthKey` — display width, not the coded width.
    pub width: i32,
    /// `kCVPixelBufferHeightKey` — display height.
    pub height: i32,
    /// `kCVPixelBufferPixelFormatTypeKey`.
    pub pixel_format: u32,
    /// `kCVPixelBufferIOSurfacePropertiesKey` present with an empty dictionary.
    /// Always `true` in C.
    pub iosurface_properties: bool,
}

/// C: `d->depth == 10 ? 'x420' : '420v'`.
///
/// The format descriptor is capable of Main10, but the Rust decode path has no
/// validated 10-bit bitstream yet (all fixtures are 8-bit). Session start
/// therefore refuses depth 10 until [`TEN_BIT_HEVC_DECODE_VALIDATED`] is set by
/// a hardware run (GOAL §3 rule 2: never advertise an untested path).
pub const TEN_BIT_HEVC_DECODE_VALIDATED: bool = false;
///
/// The H.264 path only ever reaches 8 (see [`h264_depth`]); `x420` is for HEVC
/// Main10 (`:242-243`).
pub const fn pixel_format_for_depth(depth: i32) -> u32 {
    if depth == 10 {
        PIXEL_FORMAT_X420
    } else {
        PIXEL_FORMAT_420V
    }
}

/// `start`'s `depthOf` for H.264 (`NVVTDecoder.cpp:221-233`).
///
/// Returns 8 only when **every valid SPS** is 4:2:0 8-bit and at least one SPS
/// is valid; any other valid SPS, or no valid SPS at all, gives 0 and `start`
/// refuses the format with `kVTVideoDecoderUnsupportedDataFormatErr`.
pub fn h264_depth(sps: &[Sps; H264_MAX_SPS]) -> i32 {
    let mut valid = 0;
    let mut depth = 0;
    for s in sps.iter() {
        if !s.valid {
            continue;
        }
        let v = if s.chroma_format_idc == 1 && s.bit_depth_luma == 8 && s.bit_depth_chroma == 8 {
            8
        } else {
            0
        };
        if v == 0 || (valid > 0 && v != depth) {
            return 0;
        }
        valid += 1;
        depth = v;
    }
    depth
}

/// `start`'s `depthOf` for HEVC (`NVVTDecoder.cpp:231-233`) with
/// `nvdec_hevc_sps_depth` (`nvdec_hevc.c`): 8 or 10 for a supported 4:2:0
/// format, 0 otherwise.
///
/// All valid SPS must agree; mixed 8-bit and Main10 parameter sets are
/// refused, and a 4:4:4 or 12-bit SPS returns 0.
pub fn hevc_depth(sps: &[HevcSps; HEVC_MAX_SPS]) -> i32 {
    let mut valid = 0;
    let mut depth = 0;
    for s in sps.iter() {
        if !s.valid {
            continue;
        }
        let v = HevcDecoder::sps_depth(s);
        if v == 0 || (valid > 0 && v != depth) {
            return 0;
        }
        valid += 1;
        depth = v;
    }
    depth
}

/// `start`'s dimension gate (`NVVTDecoder.cpp:240`).
pub const fn dimensions_accepted(d: Dimensions) -> bool {
    d.width > 0 && d.height > 0 && d.width <= MAX_WIDTH && d.height <= MAX_HEIGHT
}

/// `h264_dpb_frames` (`nvdec/h264_parse.c:447`) — DPB capacity in frames.
///
/// `bitstream_restriction_flag` gives `max_dec_frame_buffering`; otherwise the
/// level (Table A-1) gives the maximum frame size in macroblocks and the
/// picture's macroblock count divides it. The result is raised to
/// `max_num_ref_frames` and clamped to `1..=16`.
///
/// This is the count the driver's DPB (`nvdec_h264.c`) keeps, not the number of
/// decoder surfaces: that is always [`SURFACE_COUNT`] (17, one more than the
/// 16 reference slots).
pub fn dpb_picture_count(sps: &Sps) -> u8 {
    dpb_frames(sps).clamp(1, 16) as u8
}

/// The crop origin the first picture pins (`d->x0`, `d->y0`).
pub const fn frame_origin(sps: &Sps) -> (i32, i32) {
    (sps.crop_left, sps.crop_top)
}

/// The HEVC crop origin the first picture pins (`d->x0`, `d->y0`,
/// `NVVTDecoder.cpp:346`).
pub const fn hevc_frame_origin(sps: &HevcSps) -> (i32, i32) {
    (sps.conf_left, sps.conf_top)
}

/// The per-frame SPS gate (`NVVTDecoder.cpp:424-429`).
///
/// Returns `false` when `decode` must answer
/// `kVTVideoDecoderUnsupportedDataFormatErr`: not 4:2:0 8-bit, coded size over
/// 4096x2304, negative crop, a display size that is not exactly
/// `coded - crop_left - crop_right` x `coded - crop_top - crop_bottom`, or odd
/// display width/height/crop (the CE detile and the plane shifts need even
/// values).
pub fn frame_matches_session(sps: &Sps, width: i32, height: i32) -> bool {
    if sps.chroma_format_idc != 1 || sps.bit_depth_luma != 8 || sps.bit_depth_chroma != 8 {
        return false;
    }
    if sps.width > MAX_WIDTH || sps.height > MAX_HEIGHT {
        return false;
    }
    if sps.crop_left < 0 || sps.crop_top < 0 {
        return false;
    }
    if sps.width - sps.crop_left - sps.crop_right != width {
        return false;
    }
    if sps.height - sps.crop_top - sps.crop_bottom != height {
        return false;
    }
    ((width | height | sps.crop_left | sps.crop_top) & 1) == 0
}

/// Parse one H.264 SPS NAL (header byte included) into an [`Sps`].
pub fn sps_of(nal: &[u8]) -> Option<Sps> {
    let mut s = Sps::default();
    parse_sps(nal, &mut s).ok()?;
    s.valid.then_some(s)
}

/// Parse one HEVC SPS NAL (2-byte header) into an [`HevcSps`].
pub fn hevc_sps_of(nal: &[u8]) -> Option<HevcSps> {
    let mut s = HevcSps::default();
    hevc_parse_sps(nal, &mut s).ok()?;
    s.valid.then_some(s)
}

/// The per-frame HEVC SPS gate (`NVVTDecoder.cpp:342-344`).
///
/// Returns `false` when `decodeHevc` must answer
/// `kVTVideoDecoderUnsupportedDataFormatErr`: coded size over 4096x2304, a
/// display size that is not exactly
/// `coded - conf_left - conf_right` x `coded - conf_top - conf_bottom`, or odd
/// display width/height/origin (the CE detile and the plane shifts need even
/// values). The bit depth is checked separately, against the session's
/// (`:341`), because C compares it with `nvdec_hevc_sps_depth`.
pub fn hevc_frame_matches_session(sps: &HevcSps, width: i32, height: i32) -> bool {
    if sps.width > MAX_WIDTH || sps.height > MAX_HEIGHT {
        return false;
    }
    if sps.width - sps.conf_left - sps.conf_right != width {
        return false;
    }
    if sps.height - sps.conf_top - sps.conf_bottom != height {
        return false;
    }
    ((width | height | sps.conf_left | sps.conf_top) & 1) == 0
}

/// A `CMVideoFormatDescription` for H.264, as the plug-in sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct H264FormatDescription {
    /// SPS list followed by PPS list, whole NAL units, no start codes — the
    /// order `CMVideoFormatDescriptionGetH264ParameterSetAtIndex` uses.
    pub parameter_sets: Vec<Vec<u8>>,
    /// `nalUnitHeaderLength`: 1, 2 or 4.
    pub length_bytes: usize,
    /// `CMVideoFormatDescriptionGetDimensions`.
    pub dimensions: Dimensions,
}

impl H264FormatDescription {
    /// Build from an `avcC` record, taking the dimensions from the first SPS
    /// that parses (coded size minus crop), which is what CoreMedia reports
    /// for a format description created from parameter sets.
    ///
    /// Rejects more than [`MAX_PARAMETER_SETS`] sets — `start` would answer
    /// `kVTVideoDecoderBadDataErr` for those, and the limit belongs to the
    /// format, not to a frame.
    pub fn from_avcc(config: &AvccConfig) -> Result<Self, AvccError> {
        let count = config.parameter_set_count();
        if count > MAX_PARAMETER_SETS {
            return Err(AvccError::TooManyParameterSets(count));
        }
        let mut dimensions = Dimensions::default();
        if let Some(sps) = config.sps.iter().filter_map(|s| sps_of(s)).next() {
            dimensions = Dimensions {
                width: sps.width - sps.crop_left - sps.crop_right,
                height: sps.height - sps.crop_top - sps.crop_bottom,
            };
        }
        Ok(Self {
            parameter_sets: config.parameter_sets().map(<[u8]>::to_vec).collect(),
            length_bytes: config.length_size as usize,
            dimensions,
        })
    }

    /// Build directly, e.g. from `CMVideoFormatDescriptionCreateFromH264ParameterSets`
    /// inputs in a test.
    pub fn new(parameter_sets: Vec<Vec<u8>>, length_bytes: usize, dimensions: Dimensions) -> Self {
        Self {
            parameter_sets,
            length_bytes,
            dimensions,
        }
    }
}

impl FormatDescription for H264FormatDescription {
    fn media_subtype(&self) -> u32 {
        CODEC_TYPE_H264
    }

    fn dimensions(&self) -> Dimensions {
        self.dimensions
    }

    fn parameter_set_count(&self) -> Option<usize> {
        Some(self.parameter_sets.len())
    }

    fn nal_length_size(&self) -> Option<usize> {
        Some(self.length_bytes)
    }

    fn parameter_set(&self, index: usize) -> Option<&[u8]> {
        self.parameter_sets.get(index).map(|v| v.as_slice())
    }
}

/// A `CMVideoFormatDescription` for HEVC, as the plug-in sees it.
///
/// `CMVideoFormatDescriptionCreateFromHEVCParameterSets` takes the sets in
/// VPS, SPS, PPS order (`tools/videotoolbox/vt_decode_test.cpp:170-175`) and
/// `CMVideoFormatDescriptionGetHEVCParameterSetAtIndex` returns them in that
/// same order; `start` requires at least one set and every set to parse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HevcFormatDescription {
    /// VPS/SPS/PPS list, whole NAL units with their 2-byte headers, no start
    /// codes.
    pub parameter_sets: Vec<Vec<u8>>,
    /// `nalUnitHeaderLength`: 1, 2 or 4.
    pub length_bytes: usize,
    /// `CMVideoFormatDescriptionGetDimensions`.
    pub dimensions: Dimensions,
}

impl HevcFormatDescription {
    /// Build from the parameter sets, taking the dimensions from the first SPS
    /// that parses (coded size minus the conformance window), which is what
    /// CoreMedia reports for a format description made from parameter sets.
    pub fn from_parameter_sets(parameter_sets: Vec<Vec<u8>>, length_bytes: usize) -> Self {
        let mut dimensions = Dimensions::default();
        if let Some(sps) = parameter_sets
            .iter()
            .filter(|s| s.first().map(|b| (b >> 1) & 0x3f) == Some(nvgsp_video::hevc::NAL_SPS))
            .filter_map(|s| hevc_sps_of(s))
            .next()
        {
            dimensions = Dimensions {
                width: sps.width - sps.conf_left - sps.conf_right,
                height: sps.height - sps.conf_top - sps.conf_bottom,
            };
        }
        Self {
            parameter_sets,
            length_bytes,
            dimensions,
        }
    }

    /// Build directly, e.g. from `CMVideoFormatDescriptionCreateFromHEVCParameterSets`
    /// inputs in a test.
    pub fn new(parameter_sets: Vec<Vec<u8>>, length_bytes: usize, dimensions: Dimensions) -> Self {
        Self {
            parameter_sets,
            length_bytes,
            dimensions,
        }
    }
}

impl FormatDescription for HevcFormatDescription {
    fn media_subtype(&self) -> u32 {
        CODEC_TYPE_HEVC
    }

    fn dimensions(&self) -> Dimensions {
        self.dimensions
    }

    fn parameter_set_count(&self) -> Option<usize> {
        Some(self.parameter_sets.len())
    }

    fn nal_length_size(&self) -> Option<usize> {
        Some(self.length_bytes)
    }

    fn parameter_set(&self, index: usize) -> Option<&[u8]> {
        self.parameter_sets.get(index).map(|v| v.as_slice())
    }

    fn hevc_parameter_set_count(&self) -> Option<usize> {
        Some(self.parameter_sets.len())
    }

    fn hevc_nal_length_size(&self) -> Option<usize> {
        Some(self.length_bytes)
    }
}

/// `start`'s pixel-buffer attributes for an accepted format.
pub const fn attributes_for(width: i32, height: i32, depth: i32) -> PixelBufferAttributes {
    PixelBufferAttributes {
        width,
        height,
        pixel_format: pixel_format_for_depth(depth),
        iosurface_properties: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sps_420_8bit(width_mbs: i32, height_mbs: i32) -> Sps {
        let mut s = Sps {
            valid: true,
            chroma_format_idc: 1,
            bit_depth_luma: 8,
            bit_depth_chroma: 8,
            pic_width_in_mbs: width_mbs,
            frame_height_in_mbs: height_mbs,
            width: width_mbs * 16,
            height: height_mbs * 16,
            ..Sps::default()
        };
        s.frame_mbs_only_flag = 1;
        s
    }

    #[test]
    fn depth_requires_every_valid_sps_to_be_420_8bit() {
        let mut table = [Sps::default(); H264_MAX_SPS];
        assert_eq!(h264_depth(&table), 0, "no valid SPS means no depth");
        table[0] = sps_420_8bit(11, 9);
        assert_eq!(h264_depth(&table), 8);
        table[1] = sps_420_8bit(11, 9);
        assert_eq!(h264_depth(&table), 8);
        table[1].bit_depth_luma = 10;
        assert_eq!(h264_depth(&table), 0);
        table[1] = sps_420_8bit(11, 9);
        table[1].chroma_format_idc = 2;
        assert_eq!(h264_depth(&table), 0);
    }

    #[test]
    fn dimension_gate() {
        assert!(dimensions_accepted(Dimensions {
            width: 1920,
            height: 1080
        }));
        assert!(dimensions_accepted(Dimensions {
            width: 4096,
            height: 2304
        }));
        assert!(!dimensions_accepted(Dimensions {
            width: 4097,
            height: 1080
        }));
        assert!(!dimensions_accepted(Dimensions {
            width: 1920,
            height: 2305
        }));
        assert!(!dimensions_accepted(Dimensions {
            width: 0,
            height: 1080
        }));
        assert!(!dimensions_accepted(Dimensions {
            width: 1920,
            height: -2
        }));
    }

    #[test]
    fn frame_gate() {
        let mut s = sps_420_8bit(120, 68);
        assert!(frame_matches_session(&s, 1920, 1088));
        // 1080 display height with 4+4 crop.
        s.crop_top = 4;
        s.crop_bottom = 4;
        assert!(frame_matches_session(&s, 1920, 1080));
        // Odd crop is refused even when the arithmetic closes.
        s.crop_top = 3;
        s.crop_bottom = 5;
        assert!(!frame_matches_session(&s, 1920, 1080));
        // Display size must be coded - crop.
        s.crop_top = 4;
        s.crop_bottom = 4;
        assert!(!frame_matches_session(&s, 1920, 1078));
        // 10-bit is refused by the H.264 frame gate.
        s.bit_depth_luma = 10;
        assert!(!frame_matches_session(&s, 1920, 1080));
    }

    #[test]
    fn attributes_follow_depth() {
        let a = attributes_for(1920, 1080, 8);
        assert_eq!(a.pixel_format, PIXEL_FORMAT_420V);
        assert_eq!(a.pixel_format, u32::from_be_bytes(*b"420v"));
        assert!(a.iosurface_properties);
        let b = attributes_for(1920, 1080, 10);
        assert_eq!(b.pixel_format, PIXEL_FORMAT_X420);
        assert_eq!(b.pixel_format, u32::from_be_bytes(*b"x420"));
    }

    #[test]
    fn origin_is_the_sps_crop() {
        let mut s = sps_420_8bit(120, 68);
        s.crop_left = 0;
        s.crop_top = 4;
        assert_eq!(frame_origin(&s), (0, 4));
    }

    fn hevc_sps(width: i32, height: i32, depth: i32) -> HevcSps {
        HevcSps {
            valid: true,
            chroma_format_idc: 1,
            bit_depth_luma: depth,
            bit_depth_chroma: depth,
            main10_profile: (depth == 10) as i32,
            width,
            height,
            ..HevcSps::default()
        }
    }

    #[test]
    fn hevc_depth_requires_every_valid_sps_to_agree() {
        let mut table = [HevcSps::default(); HEVC_MAX_SPS];
        assert_eq!(hevc_depth(&table), 0, "no valid SPS means no depth");
        table[0] = hevc_sps(176, 144, 8);
        assert_eq!(hevc_depth(&table), 8);
        table[1] = hevc_sps(1280, 720, 10);
        assert_eq!(hevc_depth(&table), 0, "mixed depths are refused");
        table[1] = hevc_sps(1280, 720, 8);
        assert_eq!(hevc_depth(&table), 8);
        table[1] = hevc_sps(1280, 720, 10);
        table[0] = hevc_sps(176, 144, 10);
        assert_eq!(hevc_depth(&table), 10, "Main10 is accepted");
        // 12-bit, 4:2:2 and 4:4:4 are not NVDEC HEVC formats.
        let mut twelve = hevc_sps(176, 144, 12);
        twelve.main10_profile = 1;
        table[0] = twelve;
        assert_eq!(hevc_depth(&table), 0);
        let mut chroma422 = hevc_sps(176, 144, 8);
        chroma422.chroma_format_idc = 2;
        table[0] = chroma422;
        assert_eq!(hevc_depth(&table), 0);
        // Main10 needs the profile flag: 10-bit samples alone are not enough.
        let mut unflagged = hevc_sps(176, 144, 10);
        unflagged.main10_profile = 0;
        table[0] = unflagged;
        table[1] = unflagged;
        assert_eq!(hevc_depth(&table), 0);
    }

    #[test]
    fn hevc_frame_gate() {
        let mut s = hevc_sps(176, 144, 8);
        assert!(hevc_frame_matches_session(&s, 176, 144));
        // Conformance window: 192x160 coded, 176x144 displayed, origin 8/8.
        s.width = 192;
        s.height = 160;
        s.conf_left = 8;
        s.conf_right = 8;
        s.conf_top = 8;
        s.conf_bottom = 8;
        assert!(hevc_frame_matches_session(&s, 176, 144));
        assert_eq!(hevc_frame_origin(&s), (8, 8));
        // Display size must be coded - window.
        assert!(!hevc_frame_matches_session(&s, 176, 152));
        // Odd origin is refused (the CE detile and the plane shifts need even).
        s.conf_left = 7;
        s.conf_right = 9;
        s.width = 192;
        assert!(!hevc_frame_matches_session(&s, 176, 144));
        // Odd display height.
        s.conf_left = 8;
        s.conf_right = 8;
        s.conf_top = 7;
        s.conf_bottom = 9;
        assert!(!hevc_frame_matches_session(&s, 176, 144));
        // Size gate.
        let big = hevc_sps(4097, 144, 8);
        assert!(!hevc_frame_matches_session(&big, 4097, 144));
        let tall = hevc_sps(176, 2305, 8);
        assert!(!hevc_frame_matches_session(&tall, 176, 2305));
    }
}
