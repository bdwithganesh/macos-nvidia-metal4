//! H.264 (ITU-T H.264 / ISO 14496-10) syntax parser.
//!
//! Port of `nvdec/h264_parse.c` (SPS, PPS, slice header up to and including
//! `dec_ref_pic_marking`, scaling lists, DPB size) with the field set of
//! `nvdec/h264_parse.h`. Only the fields the driver uses are parsed; slice
//! data and the rest of the slice header belong to the NVDEC firmware.

use crate::bits::{BitReader, H264_RBSP_CAP};
use crate::error::{Error, Result};
use crate::nal;

pub const H264_MAX_SPS: usize = 32;
pub const H264_MAX_PPS: usize = 256;
pub const H264_MAX_MMCO: usize = 66;

// NAL unit types (C: h264_parse.h lines 16-25).
pub const NAL_SLICE: u8 = 1;
pub const NAL_IDR: u8 = 5;
pub const NAL_SEI: u8 = 6;
pub const NAL_SPS: u8 = 7;
pub const NAL_PPS: u8 = 8;
pub const NAL_AUD: u8 = 9;
pub const NAL_EOSEQ: u8 = 10;
pub const NAL_EOSTREAM: u8 = 11;

// Slice types (C: h264_parse.h line 27).
pub const SLICE_P: i32 = 0;
pub const SLICE_B: i32 = 1;
pub const SLICE_I: i32 = 2;
pub const SLICE_SP: i32 = 3;
pub const SLICE_SI: i32 = 4;

// ---------------------------------------------------------------------------
// Scaling lists (C: h264_parse.c lines 96-170)
// ---------------------------------------------------------------------------

const ZIGZAG4: [u8; 16] = [0, 1, 4, 8, 5, 2, 3, 6, 9, 12, 13, 10, 7, 11, 14, 15];

const ZIGZAG8: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

const DEFAULT4_INTRA: [u8; 16] = [
    6, 13, 13, 20, 20, 20, 28, 28, 28, 28, 32, 32, 32, 37, 37, 42,
];
const DEFAULT4_INTER: [u8; 16] = [
    10, 14, 14, 20, 20, 20, 24, 24, 24, 24, 27, 27, 27, 30, 30, 34,
];

const DEFAULT8_INTRA: [u8; 64] = [
    6, 10, 10, 13, 11, 13, 16, 16, 16, 16, 18, 18, 18, 18, 18, 23, 23, 23, 23, 23, 23, 25, 25, 25,
    25, 25, 25, 25, 27, 27, 27, 27, 27, 27, 27, 27, 29, 29, 29, 29, 29, 29, 29, 31, 31, 31, 31, 31,
    31, 33, 33, 33, 33, 33, 36, 36, 36, 36, 38, 38, 38, 40, 40, 42,
];

const DEFAULT8_INTER: [u8; 64] = [
    9, 13, 13, 15, 13, 15, 17, 17, 17, 17, 19, 19, 19, 19, 19, 21, 21, 21, 21, 21, 21, 22, 22, 22,
    22, 22, 22, 22, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 27, 27, 27, 27, 27,
    27, 28, 28, 28, 28, 28, 30, 30, 30, 30, 32, 32, 32, 33, 33, 35,
];

/// C: `to_raster` — zig-zag ordered list to raster order.
fn to_raster(zz: &[u8], scan: &[u8], n: usize, out: &mut [u8]) {
    for i in 0..n {
        out[scan[i] as usize] = zz[i];
    }
}

/// C: `parse_scaling_list` — `true` = parsed, `false` = use the default list.
fn parse_scaling_list(b: &mut BitReader<'_>, n: usize, scan: &[u8], raster: &mut [u8]) -> bool {
    let mut zz = [0u8; 64];
    let mut last: i32 = 8;
    let mut next: i32 = 8;
    for j in 0..n {
        if next != 0 {
            let delta = b.se() as i64;
            next = (last as i64 + delta + 256).rem_euclid(256) as i32;
            if j == 0 && next == 0 {
                return false;
            }
        }
        zz[j] = if next != 0 { next as u8 } else { last as u8 };
        last = zz[j] as i32;
    }
    to_raster(&zz, scan, n, raster);
    true
}

/// C: `parse_scaling_matrix`. `seq4`/`seq8` are the sequence-level lists
/// (fall-back rule B) or `None` for rule A.
fn parse_scaling_matrix(
    b: &mut BitReader<'_>,
    count: usize,
    s4: &mut [[u8; 16]; 6],
    s8: &mut [[u8; 64]; 6],
    seq4: Option<&[[u8; 16]; 6]>,
    seq8: Option<&[[u8; 64]; 6]>,
) {
    for i in 0..12 {
        let present = i < count && b.u(1) != 0;
        if i < 6 {
            if present && parse_scaling_list(b, 16, &ZIGZAG4, &mut s4[i]) {
                continue;
            }
            if present {
                // useDefaultScalingMatrixFlag
                let defaults = if i < 3 {
                    &DEFAULT4_INTRA
                } else {
                    &DEFAULT4_INTER
                };
                to_raster(defaults, &ZIGZAG4, 16, &mut s4[i]);
            } else if i == 0 || i == 3 {
                match seq4 {
                    Some(q) => s4[i] = q[i],
                    None => {
                        let defaults = if i == 0 {
                            &DEFAULT4_INTRA
                        } else {
                            &DEFAULT4_INTER
                        };
                        to_raster(defaults, &ZIGZAG4, 16, &mut s4[i]);
                    }
                }
            } else {
                s4[i] = s4[i - 1];
            }
        } else {
            let k = i - 6;
            if present && parse_scaling_list(b, 64, &ZIGZAG8, &mut s8[k]) {
                continue;
            }
            if present {
                let defaults = if k & 1 != 0 {
                    &DEFAULT8_INTER
                } else {
                    &DEFAULT8_INTRA
                };
                to_raster(defaults, &ZIGZAG8, 64, &mut s8[k]);
            } else if k < 2 {
                match seq8 {
                    Some(q) => s8[k] = q[k],
                    None => {
                        let defaults = if k != 0 {
                            &DEFAULT8_INTER
                        } else {
                            &DEFAULT8_INTRA
                        };
                        to_raster(defaults, &ZIGZAG8, 64, &mut s8[k]);
                    }
                }
            } else {
                s8[k] = s8[k - 2];
            }
        }
    }
}

/// C: `flat_matrix`.
fn flat_matrix(s4: &mut [[u8; 16]; 6], s8: &mut [[u8; 64]; 6]) {
    for m in s4.iter_mut() {
        *m = [16u8; 16];
    }
    for m in s8.iter_mut() {
        *m = [16u8; 64];
    }
}

// ---------------------------------------------------------------------------
// SPS
// ---------------------------------------------------------------------------

/// C: `h264_sps`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Sps {
    pub valid: bool,
    pub profile_idc: i32,
    pub constraint_flags: i32,
    pub level_idc: i32,
    pub id: i32,
    pub chroma_format_idc: i32,
    pub separate_colour_plane_flag: i32,
    pub bit_depth_luma: i32,
    pub bit_depth_chroma: i32,
    pub qpprime_y_zero_transform_bypass_flag: i32,
    pub seq_scaling_matrix_present_flag: i32,
    pub scaling4: [[u8; 16]; 6],
    pub scaling8: [[u8; 64]; 6],
    pub log2_max_frame_num: i32,
    pub poc_type: i32,
    pub log2_max_poc_lsb: i32,
    pub delta_pic_order_always_zero_flag: i32,
    pub offset_for_non_ref_pic: i32,
    pub offset_for_top_to_bottom_field: i32,
    pub num_ref_frames_in_poc_cycle: i32,
    pub offset_for_ref_frame: [i32; 256],
    pub max_num_ref_frames: i32,
    pub gaps_in_frame_num_allowed_flag: i32,
    pub pic_width_in_mbs: i32,
    pub pic_height_in_map_units: i32,
    pub frame_mbs_only_flag: i32,
    pub mb_adaptive_frame_field_flag: i32,
    pub direct_8x8_inference_flag: i32,
    /// Crop in luma samples.
    pub crop_left: i32,
    pub crop_right: i32,
    pub crop_top: i32,
    pub crop_bottom: i32,
    pub bitstream_restriction_flag: i32,
    pub num_reorder_frames: i32,
    pub max_dec_frame_buffering: i32,
    // derived
    pub frame_height_in_mbs: i32,
    pub width: i32,
    pub height: i32,
}

impl Default for Sps {
    fn default() -> Self {
        Self {
            valid: false,
            profile_idc: 0,
            constraint_flags: 0,
            level_idc: 0,
            id: 0,
            chroma_format_idc: 1,
            separate_colour_plane_flag: 0,
            bit_depth_luma: 8,
            bit_depth_chroma: 8,
            qpprime_y_zero_transform_bypass_flag: 0,
            seq_scaling_matrix_present_flag: 0,
            scaling4: [[16u8; 16]; 6],
            scaling8: [[16u8; 64]; 6],
            log2_max_frame_num: 0,
            poc_type: 0,
            log2_max_poc_lsb: 0,
            delta_pic_order_always_zero_flag: 0,
            offset_for_non_ref_pic: 0,
            offset_for_top_to_bottom_field: 0,
            num_ref_frames_in_poc_cycle: 0,
            offset_for_ref_frame: [0i32; 256],
            max_num_ref_frames: 0,
            gaps_in_frame_num_allowed_flag: 0,
            pic_width_in_mbs: 0,
            pic_height_in_map_units: 0,
            frame_mbs_only_flag: 0,
            mb_adaptive_frame_field_flag: 0,
            direct_8x8_inference_flag: 0,
            crop_left: 0,
            crop_right: 0,
            crop_top: 0,
            crop_bottom: 0,
            bitstream_restriction_flag: 0,
            num_reorder_frames: 0,
            max_dec_frame_buffering: 0,
            frame_height_in_mbs: 0,
            width: 0,
            height: 0,
        }
    }
}

impl core::fmt::Debug for Sps {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "Sps{{valid:{},id:{},profile:{},level:{},{}x{} mbs {}x{},chroma:{},depth:{} poc_type:{},refs:{},crop:{},{},{},{} }}",
            self.valid,
            self.id,
            self.profile_idc,
            self.level_idc,
            self.width,
            self.height,
            self.pic_width_in_mbs,
            self.frame_height_in_mbs,
            self.chroma_format_idc,
            self.bit_depth_luma,
            self.poc_type,
            self.max_num_ref_frames,
            self.crop_left,
            self.crop_right,
            self.crop_top,
            self.crop_bottom
        )
    }
}

/// C: `h264_parse_sps`.
pub fn parse_sps(nal_data: &[u8], out: &mut Sps) -> Result<()> {
    let mut rbsp = [0u8; H264_RBSP_CAP];
    let payload = nal_data.get(1..).ok_or(Error::Truncated)?;
    // The C code unescapes into a fixed 4 KiB buffer and ignores the rest; a
    // real SPS is < 1 KiB, so an oversized one is rejected instead.
    if nal::unescape_len(payload) > H264_RBSP_CAP {
        return Err(Error::TooLarge);
    }
    let n = nal::unescape_into(payload, &mut rbsp);
    let mut b = BitReader::new(&rbsp[..n]);
    let mut s = Sps::default();
    let mut s4 = [[16u8; 16]; 6];
    let mut s8 = [[16u8; 64]; 6];
    s.profile_idc = b.u(8) as i32;
    s.constraint_flags = b.u(8) as i32;
    s.level_idc = b.u(8) as i32;
    s.id = b.ue() as i32;
    if s.id < 0 || s.id >= H264_MAX_SPS as i32 {
        return Err(Error::OutOfRange);
    }
    s.chroma_format_idc = 1;
    s.bit_depth_luma = 8;
    s.bit_depth_chroma = 8;
    flat_matrix(&mut s4, &mut s8);
    if high_profile(s.profile_idc) {
        let chroma = b.ue() as i64;
        if !(0..=3).contains(&chroma) {
            return Err(Error::OutOfRange);
        }
        s.chroma_format_idc = chroma as i32;
        if s.chroma_format_idc == 3 {
            s.separate_colour_plane_flag = b.u(1) as i32;
        }
        s.bit_depth_luma = (b.ue() as i64 + 8) as i32;
        s.bit_depth_chroma = (b.ue() as i64 + 8) as i32;
        s.qpprime_y_zero_transform_bypass_flag = b.u(1) as i32;
        s.seq_scaling_matrix_present_flag = b.u(1) as i32;
        if s.seq_scaling_matrix_present_flag != 0 {
            let count = if s.chroma_format_idc != 3 { 8 } else { 12 };
            parse_scaling_matrix(&mut b, count, &mut s4, &mut s8, None, None);
        }
    }
    s.scaling4 = s4;
    s.scaling8 = s8;
    let log2_max_frame_num = b.ue() as i64 + 4;
    if !(4..=16).contains(&log2_max_frame_num) {
        return Err(Error::OutOfRange);
    }
    s.log2_max_frame_num = log2_max_frame_num as i32;
    s.poc_type = b.ue() as i32;
    if s.poc_type == 0 {
        let log2_max_poc_lsb = b.ue() as i64 + 4;
        if !(4..=16).contains(&log2_max_poc_lsb) {
            return Err(Error::OutOfRange);
        }
        s.log2_max_poc_lsb = log2_max_poc_lsb as i32;
    } else if s.poc_type == 1 {
        s.delta_pic_order_always_zero_flag = b.u(1) as i32;
        s.offset_for_non_ref_pic = b.se();
        s.offset_for_top_to_bottom_field = b.se();
        let cycles = b.ue() as i64;
        if !(0..=255).contains(&cycles) {
            return Err(Error::OutOfRange);
        }
        s.num_ref_frames_in_poc_cycle = cycles as i32;
        for i in 0..s.num_ref_frames_in_poc_cycle as usize {
            s.offset_for_ref_frame[i] = b.se();
        }
    } else if s.poc_type != 2 {
        return Err(Error::OutOfRange);
    }
    s.max_num_ref_frames = b.ue() as i32;
    s.gaps_in_frame_num_allowed_flag = b.u(1) as i32;
    let pic_width_in_mbs = b.ue() as i64 + 1;
    let pic_height_in_map_units = b.ue() as i64 + 1;
    if !(1..=512).contains(&pic_width_in_mbs) || !(1..=512).contains(&pic_height_in_map_units) {
        return Err(Error::OutOfRange);
    }
    s.pic_width_in_mbs = pic_width_in_mbs as i32;
    s.pic_height_in_map_units = pic_height_in_map_units as i32;
    s.frame_mbs_only_flag = b.u(1) as i32;
    if s.frame_mbs_only_flag == 0 {
        s.mb_adaptive_frame_field_flag = b.u(1) as i32;
    }
    s.direct_8x8_inference_flag = b.u(1) as i32;
    s.frame_height_in_mbs = (2 - s.frame_mbs_only_flag) * s.pic_height_in_map_units;
    s.width = s.pic_width_in_mbs * 16;
    s.height = s.frame_height_in_mbs * 16;
    if b.u(1) != 0 {
        let cat = if s.separate_colour_plane_flag != 0 {
            0
        } else {
            s.chroma_format_idc
        };
        let ux: i64 = if cat == 0 || cat == 3 { 1 } else { 2 };
        let uy: i64 = (if cat == 1 { 2 } else { 1 }) * (2 - s.frame_mbs_only_flag) as i64;
        let l = b.ue() as i64 * ux;
        let r = b.ue() as i64 * ux;
        let t = b.ue() as i64 * uy;
        let bo = b.ue() as i64 * uy;
        if [l, r, t, bo].iter().any(|&v| v > i32::MAX as i64) {
            return Err(Error::OutOfRange);
        }
        s.crop_left = l as i32;
        s.crop_right = r as i32;
        s.crop_top = t as i32;
        s.crop_bottom = bo as i32;
    }
    if b.u(1) != 0 {
        parse_vui(&mut b, &mut s);
    }
    let bad = s.max_num_ref_frames < 0
        || s.max_num_ref_frames > 16
        || s.pic_width_in_mbs <= 0
        || s.pic_width_in_mbs > 512
        || s.pic_height_in_map_units <= 0
        || s.frame_height_in_mbs <= 0
        || s.frame_height_in_mbs > 512
        || s.width <= 0
        || s.height <= 0
        || s.crop_left < 0
        || s.crop_right < 0
        || s.crop_top < 0
        || s.crop_bottom < 0
        || s.crop_left as i64 > s.width as i64
        || s.crop_right as i64 > s.width as i64 - s.crop_left as i64
        || s.crop_top as i64 > s.height as i64
        || s.crop_bottom as i64 > s.height as i64 - s.crop_top as i64;
    if b.error() {
        return Err(Error::Truncated);
    }
    if bad {
        return Err(Error::OutOfRange);
    }
    s.valid = true;
    *out = s;
    Ok(())
}

/// C: `high_profile`.
fn high_profile(p: i32) -> bool {
    matches!(
        p,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    )
}

/// C: `skip_hrd`.
fn skip_hrd(b: &mut BitReader<'_>) {
    let cnt = b.ue() + 1;
    b.skip(8);
    for _ in 0..cnt.min(32) {
        if b.error() {
            break;
        }
        b.ue();
        b.ue();
        b.skip(1);
    }
    b.skip(20);
}

/// C: `parse_vui`.
fn parse_vui(b: &mut BitReader<'_>, s: &mut Sps) {
    if b.u(1) != 0 && b.u(8) == 255 {
        b.skip(32); // aspect ratio, SAR
    }
    if b.u(1) != 0 {
        b.skip(1); // overscan
    }
    if b.u(1) != 0 {
        // video signal type
        b.skip(4);
        if b.u(1) != 0 {
            b.skip(24);
        }
    }
    if b.u(1) != 0 {
        b.ue();
        b.ue(); // chroma loc
    }
    if b.u(1) != 0 {
        b.skip(32);
        b.skip(32);
        b.skip(1); // timing
    }
    let nal_hrd = b.u(1) != 0;
    if nal_hrd {
        skip_hrd(b);
    }
    let vcl_hrd = b.u(1) != 0;
    if vcl_hrd {
        skip_hrd(b);
    }
    if nal_hrd || vcl_hrd {
        b.skip(1); // low_delay_hrd
    }
    b.skip(1); // pic_struct_present
    s.bitstream_restriction_flag = b.u(1) as i32;
    if s.bitstream_restriction_flag != 0 {
        b.skip(1);
        b.ue();
        b.ue();
        b.ue();
        b.ue();
        s.num_reorder_frames = b.ue() as i32;
        s.max_dec_frame_buffering = b.ue() as i32;
    }
}

// ---------------------------------------------------------------------------
// PPS
// ---------------------------------------------------------------------------

/// C: `h264_pps`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pps {
    pub valid: bool,
    pub id: i32,
    pub sps_id: i32,
    pub entropy_coding_mode_flag: i32,
    pub bottom_field_pic_order_in_frame_present_flag: i32,
    pub num_slice_groups: i32,
    pub num_ref_idx_l0_default_active: i32,
    pub num_ref_idx_l1_default_active: i32,
    pub weighted_pred_flag: i32,
    pub weighted_bipred_idc: i32,
    pub pic_init_qp: i32,
    pub pic_init_qs: i32,
    pub chroma_qp_index_offset: i32,
    pub deblocking_filter_control_present_flag: i32,
    pub constrained_intra_pred_flag: i32,
    pub redundant_pic_cnt_present_flag: i32,
    pub transform_8x8_mode_flag: i32,
    pub pic_scaling_matrix_present_flag: i32,
    pub second_chroma_qp_index_offset: i32,
    pub scaling4: [[u8; 16]; 6],
    pub scaling8: [[u8; 64]; 6],
}

impl Default for Pps {
    fn default() -> Self {
        Self {
            valid: false,
            id: 0,
            sps_id: 0,
            entropy_coding_mode_flag: 0,
            bottom_field_pic_order_in_frame_present_flag: 0,
            num_slice_groups: 1,
            num_ref_idx_l0_default_active: 0,
            num_ref_idx_l1_default_active: 0,
            weighted_pred_flag: 0,
            weighted_bipred_idc: 0,
            pic_init_qp: 0,
            pic_init_qs: 0,
            chroma_qp_index_offset: 0,
            deblocking_filter_control_present_flag: 0,
            constrained_intra_pred_flag: 0,
            redundant_pic_cnt_present_flag: 0,
            transform_8x8_mode_flag: 0,
            pic_scaling_matrix_present_flag: 0,
            second_chroma_qp_index_offset: 0,
            scaling4: [[16u8; 16]; 6],
            scaling8: [[16u8; 64]; 6],
        }
    }
}

impl core::fmt::Debug for Pps {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "Pps{{valid:{},id:{},sps:{},cabac:{},l0:{},l1:{},wp:{},wb:{},init_qp:{},deblock:{},t8x8:{},second_chroma_off:{}}}",
            self.valid,
            self.id,
            self.sps_id,
            self.entropy_coding_mode_flag,
            self.num_ref_idx_l0_default_active,
            self.num_ref_idx_l1_default_active,
            self.weighted_pred_flag,
            self.weighted_bipred_idc,
            self.pic_init_qp,
            self.deblocking_filter_control_present_flag,
            self.transform_8x8_mode_flag,
            self.second_chroma_qp_index_offset
        )
    }
}

/// C: `h264_parse_pps`. Needs the SPS table for the scaling fall-back and the
/// chroma format.
pub fn parse_pps(nal_data: &[u8], sps_table: &[Sps; H264_MAX_SPS], out: &mut Pps) -> Result<()> {
    let mut rbsp = [0u8; H264_RBSP_CAP];
    let payload = nal_data.get(1..).ok_or(Error::Truncated)?;
    if nal::unescape_len(payload) > H264_RBSP_CAP {
        return Err(Error::TooLarge);
    }
    let n = nal::unescape_into(payload, &mut rbsp);
    let mut b = BitReader::new(&rbsp[..n]);
    let mut p = Pps::default();
    p.id = b.ue() as i32;
    p.sps_id = b.ue() as i32;
    if p.id < 0
        || p.id >= H264_MAX_PPS as i32
        || p.sps_id < 0
        || p.sps_id >= H264_MAX_SPS as i32
        || !sps_table[p.sps_id as usize].valid
    {
        return Err(Error::Param);
    }
    let s = sps_table
        .get(p.sps_id as usize)
        .filter(|s| s.valid)
        .ok_or(Error::Param)?;
    p.entropy_coding_mode_flag = b.u(1) as i32;
    p.bottom_field_pic_order_in_frame_present_flag = b.u(1) as i32;
    let num_slice_groups = b.ue() as i64 + 1;
    if num_slice_groups != 1 {
        return Err(Error::Unsupported); // FMO: baseline/extended only
    }
    p.num_slice_groups = 1;
    let l0 = b.ue() as i64 + 1;
    let l1 = b.ue() as i64 + 1;
    if !(1..=32).contains(&l0) || !(1..=32).contains(&l1) {
        return Err(Error::OutOfRange);
    }
    p.num_ref_idx_l0_default_active = l0 as i32;
    p.num_ref_idx_l1_default_active = l1 as i32;
    p.weighted_pred_flag = b.u(1) as i32;
    p.weighted_bipred_idc = b.u(2) as i32;
    p.pic_init_qp = 26 + b.se();
    p.pic_init_qs = 26 + b.se();
    p.chroma_qp_index_offset = b.se();
    p.deblocking_filter_control_present_flag = b.u(1) as i32;
    p.constrained_intra_pred_flag = b.u(1) as i32;
    p.redundant_pic_cnt_present_flag = b.u(1) as i32;
    p.second_chroma_qp_index_offset = p.chroma_qp_index_offset;
    p.scaling4 = s.scaling4;
    p.scaling8 = s.scaling8;
    if b.more_rbsp_data() {
        p.transform_8x8_mode_flag = b.u(1) as i32;
        p.pic_scaling_matrix_present_flag = b.u(1) as i32;
        if p.pic_scaling_matrix_present_flag != 0 {
            let n = 6 + (if s.chroma_format_idc != 3 { 2 } else { 6 }) * p.transform_8x8_mode_flag;
            let rule_b = s.seq_scaling_matrix_present_flag != 0;
            let seq4 = if rule_b { Some(&s.scaling4) } else { None };
            let seq8 = if rule_b { Some(&s.scaling8) } else { None };
            parse_scaling_matrix(
                &mut b,
                n as usize,
                &mut p.scaling4,
                &mut p.scaling8,
                seq4,
                seq8,
            );
        }
        p.second_chroma_qp_index_offset = b.se();
    }
    if b.error() {
        return Err(Error::Truncated);
    }
    if !(0..=51).contains(&p.pic_init_qp) {
        return Err(Error::OutOfRange);
    }
    p.valid = true;
    *out = p;
    Ok(())
}

// ---------------------------------------------------------------------------
// Slice header
// ---------------------------------------------------------------------------

/// C: `h264_mmco`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mmco {
    pub op: i32,
    pub diff_pic_nums_minus1: i32,
    pub long_term_pic_num: i32,
    pub long_term_frame_idx: i32,
    pub max_long_term_frame_idx_plus1: i32,
}

/// C: `h264_slice` — slice header up to and including `dec_ref_pic_marking`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Slice {
    pub nal_type: i32,
    pub nal_ref_idc: i32,
    pub idr: bool,
    pub first_mb_in_slice: i32,
    pub slice_type: i32,
    pub pps_id: i32,
    pub frame_num: i32,
    pub field_pic_flag: i32,
    pub bottom_field_flag: i32,
    pub idr_pic_id: i32,
    pub pic_order_cnt_lsb: i32,
    pub delta_pic_order_cnt_bottom: i32,
    pub delta_pic_order_cnt: [i32; 2],
    pub redundant_pic_cnt: i32,
    pub num_ref_idx_active: [i32; 2],
    pub no_output_of_prior_pics_flag: i32,
    pub long_term_reference_flag: i32,
    pub adaptive_ref_pic_marking_mode_flag: i32,
    pub n_mmco: i32,
    pub mmco: [Mmco; H264_MAX_MMCO],
}

impl Default for Slice {
    fn default() -> Self {
        Self {
            nal_type: 0,
            nal_ref_idc: 0,
            idr: false,
            first_mb_in_slice: 0,
            slice_type: 0,
            pps_id: 0,
            frame_num: 0,
            field_pic_flag: 0,
            bottom_field_flag: 0,
            idr_pic_id: 0,
            pic_order_cnt_lsb: 0,
            delta_pic_order_cnt_bottom: 0,
            delta_pic_order_cnt: [0; 2],
            redundant_pic_cnt: 0,
            num_ref_idx_active: [0; 2],
            no_output_of_prior_pics_flag: 0,
            long_term_reference_flag: 0,
            adaptive_ref_pic_marking_mode_flag: 0,
            n_mmco: 0,
            mmco: [Mmco {
                op: 0,
                diff_pic_nums_minus1: 0,
                long_term_pic_num: 0,
                long_term_frame_idx: 0,
                max_long_term_frame_idx_plus1: 0,
            }; H264_MAX_MMCO],
        }
    }
}

impl core::fmt::Debug for Slice {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "Slice{{type:{},ref:{},idr:{},first_mb:{},slice_type:{},pps:{},frame_num:{},field:{},bottom:{},idr_pic_id:{},poc_lsb:{},dpoc:{:?},n_ref:{:?},mmco:{}}}",
            self.nal_type,
            self.nal_ref_idc,
            self.idr,
            self.first_mb_in_slice,
            self.slice_type,
            self.pps_id,
            self.frame_num,
            self.field_pic_flag,
            self.bottom_field_flag,
            self.idr_pic_id,
            self.pic_order_cnt_lsb,
            self.delta_pic_order_cnt,
            self.num_ref_idx_active,
            self.n_mmco
        )
    }
}

/// C: `skip_ref_list_mod`.
fn skip_ref_list_mod(b: &mut BitReader<'_>) {
    if b.u(1) == 0 {
        return;
    }
    for _ in 0..100 {
        if b.error() {
            break;
        }
        let idc = b.ue();
        if idc == 3 {
            return;
        }
        if idc > 5 {
            b.force_error();
            return;
        }
        b.ue();
    }
    b.force_error();
}

/// C: `skip_pred_weight`.
fn skip_pred_weight(b: &mut BitReader<'_>, sl: &Slice, chroma: i32) {
    b.ue();
    if chroma != 0 {
        b.ue();
    }
    let lists = if sl.slice_type == SLICE_B { 2 } else { 1 };
    for l in 0..lists {
        for _ in 0..sl.num_ref_idx_active[l] {
            if b.error() {
                return;
            }
            if b.u(1) != 0 {
                b.se();
                b.se();
            }
            if chroma != 0 && b.u(1) != 0 {
                for _ in 0..4 {
                    b.se();
                }
            }
        }
    }
}

/// C: `h264_parse_slice`.
pub fn parse_slice(
    nal_data: &[u8],
    sps_table: &[Sps; H264_MAX_SPS],
    pps_table: &[Pps; H264_MAX_PPS],
    out: &mut Slice,
) -> Result<()> {
    if nal_data.is_empty() {
        return Err(Error::Param);
    }
    // The header fits in the first bytes; bound the unescape work like the C
    // code does (`size < RBSP_CAP ? size : RBSP_CAP`).
    let limit = nal_data.len().min(H264_RBSP_CAP);
    let mut rbsp = [0u8; H264_RBSP_CAP];
    let n = if limit > 1 {
        nal::unescape_into(&nal_data[1..limit], &mut rbsp)
    } else {
        0
    };
    let mut b = BitReader::new(&rbsp[..n]);
    let mut sl = Slice::default();
    sl.nal_type = (nal_data[0] & 0x1f) as i32;
    sl.nal_ref_idc = ((nal_data[0] >> 5) & 3) as i32;
    sl.idr = sl.nal_type == NAL_IDR as i32;
    sl.first_mb_in_slice = b.ue() as i32;
    sl.slice_type = (b.ue() % 5) as i32;
    sl.pps_id = b.ue() as i32;
    if sl.first_mb_in_slice < 0
        || sl.pps_id < 0
        || sl.pps_id >= H264_MAX_PPS as i32
        || !pps_table[sl.pps_id as usize].valid
    {
        return Err(Error::Param);
    }
    let p = *pps_table.get(sl.pps_id as usize).ok_or(Error::Param)?;
    let s = *sps_table.get(p.sps_id as usize).ok_or(Error::Param)?;
    if !s.valid {
        return Err(Error::Param);
    }
    if s.separate_colour_plane_flag != 0 {
        b.skip(2);
    }
    sl.frame_num = b.u(s.log2_max_frame_num as u32) as i32;
    if s.frame_mbs_only_flag == 0 {
        sl.field_pic_flag = b.u(1) as i32;
        if sl.field_pic_flag != 0 {
            sl.bottom_field_flag = b.u(1) as i32;
        }
    }
    if sl.idr {
        sl.idr_pic_id = b.ue() as i32;
    }
    if s.poc_type == 0 {
        sl.pic_order_cnt_lsb = b.u(s.log2_max_poc_lsb as u32) as i32;
        if p.bottom_field_pic_order_in_frame_present_flag != 0 && sl.field_pic_flag == 0 {
            sl.delta_pic_order_cnt_bottom = b.se();
        }
    }
    if s.poc_type == 1 && s.delta_pic_order_always_zero_flag == 0 {
        sl.delta_pic_order_cnt[0] = b.se();
        if p.bottom_field_pic_order_in_frame_present_flag != 0 && sl.field_pic_flag == 0 {
            sl.delta_pic_order_cnt[1] = b.se();
        }
    }
    if p.redundant_pic_cnt_present_flag != 0 {
        sl.redundant_pic_cnt = b.ue() as i32;
    }
    sl.num_ref_idx_active[0] = p.num_ref_idx_l0_default_active;
    sl.num_ref_idx_active[1] = p.num_ref_idx_l1_default_active;
    let st = sl.slice_type;
    if st == SLICE_B {
        b.skip(1); // direct_spatial_mv_pred_flag
    }
    if st == SLICE_P || st == SLICE_SP || st == SLICE_B {
        if b.u(1) != 0 {
            let l0 = b.ue() as i64 + 1;
            let mut l1v = sl.num_ref_idx_active[1] as i64;
            if st == SLICE_B {
                l1v = b.ue() as i64 + 1;
            }
            if !(1..=32).contains(&l0) || !(1..=32).contains(&l1v) {
                return Err(Error::OutOfRange);
            }
            sl.num_ref_idx_active[0] = l0 as i32;
            sl.num_ref_idx_active[1] = l1v as i32;
        }
    }
    if !(1..=32).contains(&sl.num_ref_idx_active[0])
        || !(1..=32).contains(&sl.num_ref_idx_active[1])
    {
        return Err(Error::OutOfRange);
    }
    if st != SLICE_I && st != SLICE_SI {
        skip_ref_list_mod(&mut b);
    }
    if st == SLICE_B {
        skip_ref_list_mod(&mut b);
    }
    if (p.weighted_pred_flag != 0 && (st == SLICE_P || st == SLICE_SP))
        || (p.weighted_bipred_idc == 1 && st == SLICE_B)
    {
        let chroma = if s.separate_colour_plane_flag != 0 {
            0
        } else {
            s.chroma_format_idc
        };
        skip_pred_weight(&mut b, &sl, chroma);
    }
    if sl.nal_ref_idc != 0 {
        if sl.idr {
            sl.no_output_of_prior_pics_flag = b.u(1) as i32;
            sl.long_term_reference_flag = b.u(1) as i32;
        } else {
            sl.adaptive_ref_pic_marking_mode_flag = b.u(1) as i32;
            while sl.adaptive_ref_pic_marking_mode_flag != 0 && !b.error() {
                let op = b.ue() as i32;
                if op == 0 {
                    break;
                }
                if op > 6 || sl.n_mmco >= H264_MAX_MMCO as i32 {
                    return Err(Error::OutOfRange);
                }
                let mut m = Mmco {
                    op,
                    ..Default::default()
                };
                if op == 1 || op == 3 {
                    m.diff_pic_nums_minus1 = b.ue() as i32;
                }
                if op == 2 {
                    m.long_term_pic_num = b.ue() as i32;
                }
                if op == 3 || op == 6 {
                    m.long_term_frame_idx = b.ue() as i32;
                }
                if op == 4 {
                    m.max_long_term_frame_idx_plus1 = b.ue() as i32;
                }
                sl.mmco[sl.n_mmco as usize] = m;
                sl.n_mmco += 1;
            }
        }
    }
    if b.error() {
        return Err(Error::Truncated);
    }
    *out = sl;
    Ok(())
}

// ---------------------------------------------------------------------------
// DPB size
// ---------------------------------------------------------------------------

/// C: `h264_dpb_frames` — DPB capacity in frames for the SPS level/size
/// (Table A-1), or `max_dec_frame_buffering` when the VUI gives it.
pub fn dpb_frames(s: &Sps) -> i32 {
    if s.pic_width_in_mbs <= 0 || s.frame_height_in_mbs <= 0 {
        return 1;
    }
    let mut frames;
    if s.bitstream_restriction_flag != 0 {
        frames = s.max_dec_frame_buffering;
    } else {
        let mbs: i64 = match s.level_idc {
            9 | 10 => 396,
            11 => {
                if (s.constraint_flags & 0x10) != 0 && s.profile_idc != 100 {
                    396
                } else {
                    900
                }
            }
            12 | 13 | 20 => 2376,
            21 => 4752,
            22 | 30 => 8100,
            31 => 18000,
            32 => 20480,
            40 | 41 => 32768,
            42 => 34816,
            50 => 110400,
            51 | 52 => 184320,
            _ => 696320, // 6.x and unknown: largest
        };
        let denom = s.pic_width_in_mbs as i64 * s.frame_height_in_mbs as i64;
        frames = if denom > 0 { (mbs / denom) as i32 } else { 1 };
    }
    if frames < s.max_num_ref_frames {
        frames = s.max_num_ref_frames;
    }
    if frames < 1 {
        frames = 1;
    }
    if frames > 16 { 16 } else { frames }
}
