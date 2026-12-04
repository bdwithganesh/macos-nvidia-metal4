//! HEVC (ITU-T H.265) syntax parser.
//!
//! Port of `nvdec/hevc_parse.c` and the structure set of
//! `nvdec/hevc_parse.h`: SPS (incl. scaling lists, short/long-term RPS,
//! PCM/VUI-less subset), PPS (incl. tiles) and the first part of the slice
//! segment header up to the long-term RPS, which is what the driver supplies to
//! NVDEC (`sw_hdr_skip_length`).
//!
//! There is **no VPS parser** in the C code: `nvdec_hevc_param_nal` ignores
//! `HEVC_NAL_VPS` (type 32) entirely. This port keeps that behaviour instead of
//! inventing a VPS field set.

use crate::bits::{BitReader, HEVC_RBSP_CAP};
use crate::error::{Error, Result};
use crate::nal;

pub const HEVC_MAX_SPS: usize = 16;
pub const HEVC_MAX_PPS: usize = 64;
/// 64 in the SPS + 1 in a slice header.
pub const HEVC_MAX_ST_RPS: usize = 65;
pub const HEVC_MAX_DPB: usize = 16;

// NAL unit types (C: hevc_parse.h lines 19-24).
pub const NAL_TRAIL_N: u8 = 0;
pub const NAL_RASL_N: u8 = 8;
pub const NAL_RASL_R: u8 = 9;
pub const NAL_BLA_W_LP: u8 = 16;
pub const NAL_BLA_N_LP: u8 = 18;
pub const NAL_IDR_W_RADL: u8 = 19;
pub const NAL_IDR_N_LP: u8 = 20;
pub const NAL_CRA: u8 = 21;
pub const NAL_VPS: u8 = 32;
pub const NAL_SPS: u8 = 33;
pub const NAL_PPS: u8 = 34;
pub const NAL_AUD: u8 = 35;
pub const NAL_EOS: u8 = 36;
pub const NAL_EOB: u8 = 37;

// Slice types (C: hevc_parse.h line 25).
pub const SLICE_B: i32 = 0;
pub const SLICE_P: i32 = 1;
pub const SLICE_I: i32 = 2;

// --- fixed default tables (C: hevc_parse.c lines 26-33) ---------------------

const INTRA8: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 16, 17, 16, 17, 18, 17, 18, 18, 17, 18, 21, 19, 20,
    21, 20, 19, 21, 24, 22, 22, 24, 24, 22, 22, 24, 25, 25, 27, 30, 27, 25, 25, 29, 31, 35, 35, 31,
    29, 36, 41, 44, 41, 36, 47, 54, 54, 47, 65, 70, 65, 88, 88, 115,
];

const INTER8: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 20, 20, 20,
    20, 20, 20, 20, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 28, 28, 28, 28, 28,
    28, 33, 33, 33, 33, 33, 41, 41, 41, 41, 54, 54, 54, 71, 71, 91,
];

/// 6.5.3 up-right diagonal scan: scan position -> raster index in an `n x n`
/// block (C: `diag_scan`).
pub fn diag_scan(n: usize, pos: &mut [u8]) {
    let mut i = 0usize;
    let mut x = 0i32;
    let mut y = 0i32;
    while i < n * n {
        while y >= 0 {
            if x < n as i32 && y < n as i32 {
                pos[i] = (y as usize * n + x as usize) as u8;
                i += 1;
            }
            y -= 1;
            x += 1;
        }
        y = x;
        x = 0;
    }
}

/// C: `hevc_st_rps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StRps {
    pub num_negative: i32,
    pub num_positive: i32,
    pub delta_poc_s0: [i32; 16],
    pub used_s0: [i32; 16],
    pub delta_poc_s1: [i32; 16],
    pub used_s1: [i32; 16],
}

impl Default for StRps {
    fn default() -> Self {
        Self {
            num_negative: 0,
            num_positive: 0,
            delta_poc_s0: [0; 16],
            used_s0: [0; 16],
            delta_poc_s1: [0; 16],
            used_s1: [0; 16],
        }
    }
}

/// C: `hevc_scaling`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Scaling {
    /// Raster order.
    pub list4x4: [[u8; 16]; 6],
    pub list8x8: [[u8; 64]; 6],
    /// 8x8 base matrices, raster.
    pub list16x16: [[u8; 64]; 6],
    /// matrixId 0 and 3 used for 4:2:0.
    pub list32x32: [[u8; 64]; 6],
    pub dc16x16: [u8; 6],
    pub dc32x32: [u8; 6],
}

impl Default for Scaling {
    fn default() -> Self {
        let mut s = Self {
            list4x4: [[16u8; 16]; 6],
            list8x8: [[0u8; 64]; 6],
            list16x16: [[0u8; 64]; 6],
            list32x32: [[0u8; 64]; 6],
            dc16x16: [16u8; 6],
            dc32x32: [16u8; 6],
        };
        scaling_default(&mut s);
        s
    }
}

impl core::fmt::Debug for Scaling {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "Scaling{{dc16:{:?},dc32:{:?}}}",
            self.dc16x16, self.dc32x32
        )
    }
}

/// C: `scaling_default`.
pub fn scaling_default(s: &mut Scaling) {
    let mut d8 = [0u8; 64];
    diag_scan(8, &mut d8);
    for m in s.list4x4.iter_mut() {
        *m = [16u8; 16];
    }
    for m in 0..6 {
        let def = if m < 3 { &INTRA8 } else { &INTER8 };
        for i in 0..64 {
            let at = d8[i] as usize;
            s.list8x8[m][at] = def[i];
            s.list16x16[m][at] = def[i];
            s.list32x32[m][at] = def[i];
        }
        s.dc16x16[m] = 16;
        s.dc32x32[m] = 16;
    }
}

/// C: `parse_scaling` (7.3.4 `scaling_list_data()`).
fn parse_scaling(b: &mut BitReader<'_>, s: &mut Scaling) -> Result<()> {
    let mut d4 = [0u8; 16];
    let mut d8 = [0u8; 64];
    diag_scan(4, &mut d4);
    diag_scan(8, &mut d8);
    scaling_default(s);
    for size in 0..4usize {
        let mut m = 0usize;
        while m < 6 {
            let n = if size == 0 { 16 } else { 64 };
            if b.u(1) == 0 {
                // scaling_list_pred_mode_flag == 0
                let delta = b.ue() as i64 * if size == 3 { 3 } else { 1 };
                if delta > m as i64 {
                    return Err(Error::OutOfRange);
                }
                if delta != 0 {
                    let r = m - delta as usize;
                    let src: [u8; 64] = match size {
                        0 => {
                            let mut v = [0u8; 64];
                            v[..16].copy_from_slice(&s.list4x4[r]);
                            v
                        }
                        1 => s.list8x8[r],
                        2 => s.list16x16[r],
                        _ => s.list32x32[r],
                    };
                    if size == 0 {
                        s.list4x4[m].copy_from_slice(&src[..16]);
                    } else if size == 1 {
                        s.list8x8[m] = src;
                    } else if size == 2 {
                        s.list16x16[m] = src;
                    } else {
                        s.list32x32[m] = src;
                    }
                    if size == 2 {
                        s.dc16x16[m] = s.dc16x16[r];
                    } else if size == 3 {
                        s.dc32x32[m] = s.dc32x32[r];
                    }
                } // delta 0: default list, already there
            } else {
                let mut next: i32 = 8;
                if size > 1 {
                    let v = b.se() as i64 + 8;
                    if !(1..=255).contains(&v) {
                        return Err(Error::OutOfRange);
                    }
                    next = v as i32;
                    if size == 2 {
                        s.dc16x16[m] = next as u8;
                    } else {
                        s.dc32x32[m] = next as u8;
                    }
                }
                for i in 0..n {
                    let delta = b.se() as i64;
                    next = (next as i64 + delta + 256).rem_euclid(256) as i32;
                    let at = if size == 0 { d4[i] } else { d8[i] } as usize;
                    if size == 0 {
                        s.list4x4[m][at] = next as u8;
                    } else if size == 1 {
                        s.list8x8[m][at] = next as u8;
                    } else if size == 2 {
                        s.list16x16[m][at] = next as u8;
                    } else {
                        s.list32x32[m][at] = next as u8;
                    }
                }
            }
            m += if size == 3 { 3 } else { 1 };
        }
    }
    // 4:2:0: 32x32 chroma lists (1,2,4,5) follow 16x16 ones (unused by NVDEC here)
    for m in 1..6 {
        if m != 3 {
            s.list32x32[m] = s.list16x16[m];
            s.dc32x32[m] = s.dc16x16[m];
        }
    }
    if b.error() {
        return Err(Error::Truncated);
    }
    Ok(())
}

/// 7.3.7 `st_ref_pic_set(idx)` + 7.4.8 derivation; `sets` holds `0..idx-1`.
fn parse_st_rps(
    b: &mut BitReader<'_>,
    idx: usize,
    num_sets: usize,
    sets: &[StRps],
    out: &mut StRps,
) -> Result<()> {
    *out = StRps::default();
    if idx > num_sets || num_sets > 64 {
        return Err(Error::Param);
    }
    if idx != 0 && b.u(1) != 0 {
        // inter_ref_pic_set_prediction_flag
        let mut delta_idx = 1usize;
        if idx == num_sets {
            delta_idx = b.ue() as usize + 1;
        }
        if delta_idx < 1 || delta_idx > idx {
            return Err(Error::OutOfRange);
        }
        let r = *sets.get(idx - delta_idx).ok_or(Error::OutOfRange)?;
        if !(0..=16).contains(&r.num_negative) || !(0..=16).contains(&r.num_positive) {
            return Err(Error::OutOfRange);
        }
        let sign = b.u(1) as i32;
        let abs_delta = b.ue() as i64 + 1;
        if abs_delta <= 0 {
            return Err(Error::OutOfRange);
        }
        let delta_rps = (1 - 2 * sign) as i64 * abs_delta;
        let nd = r.num_negative + r.num_positive;
        if !(0..=32).contains(&nd) {
            return Err(Error::OutOfRange);
        }
        let mut used = [0i32; 33];
        let mut use_delta = [0i32; 33];
        for j in 0..=nd as usize {
            used[j] = b.u(1) as i32;
            use_delta[j] = if used[j] != 0 { 1 } else { b.u(1) as i32 };
        }
        let mut i = 0usize;
        let mut j = r.num_positive - 1;
        while j >= 0 {
            let d = r.delta_poc_s1[j as usize] as i64 + delta_rps;
            if d < 0 && use_delta[(r.num_negative + j) as usize] != 0 && i < 16 {
                out.delta_poc_s0[i] = d as i32;
                out.used_s0[i] = used[(r.num_negative + j) as usize];
                i += 1;
            }
            j -= 1;
        }
        if delta_rps < 0 && use_delta[nd as usize] != 0 && i < 16 {
            out.delta_poc_s0[i] = delta_rps as i32;
            out.used_s0[i] = used[nd as usize];
            i += 1;
        }
        for j in 0..r.num_negative as usize {
            let d = r.delta_poc_s0[j] as i64 + delta_rps;
            if d < 0 && use_delta[j] != 0 && i < 16 {
                out.delta_poc_s0[i] = d as i32;
                out.used_s0[i] = used[j];
                i += 1;
            }
        }
        out.num_negative = i as i32;
        i = 0;
        let mut j = r.num_negative - 1;
        while j >= 0 {
            let d = r.delta_poc_s0[j as usize] as i64 + delta_rps;
            if d > 0 && use_delta[j as usize] != 0 && i < 16 {
                out.delta_poc_s1[i] = d as i32;
                out.used_s1[i] = used[j as usize];
                i += 1;
            }
            j -= 1;
        }
        if delta_rps > 0 && use_delta[nd as usize] != 0 && i < 16 {
            out.delta_poc_s1[i] = delta_rps as i32;
            out.used_s1[i] = used[nd as usize];
            i += 1;
        }
        for j in 0..r.num_positive as usize {
            let d = r.delta_poc_s1[j] as i64 + delta_rps;
            if d > 0 && use_delta[(r.num_negative as usize) + j] != 0 && i < 16 {
                out.delta_poc_s1[i] = d as i32;
                out.used_s1[i] = used[(r.num_negative as usize) + j];
                i += 1;
            }
        }
        out.num_positive = i as i32;
    } else {
        let nn = b.ue() as i64;
        let np = b.ue() as i64;
        if !(0..=16).contains(&nn) || !(0..=16).contains(&np) || nn + np > 16 {
            return Err(Error::OutOfRange);
        }
        out.num_negative = nn as i32;
        out.num_positive = np as i32;
        let mut poc = 0i64;
        for i in 0..nn as usize {
            poc -= b.ue() as i64 + 1;
            out.delta_poc_s0[i] = poc as i32;
            out.used_s0[i] = b.u(1) as i32;
        }
        poc = 0;
        for i in 0..np as usize {
            poc += b.ue() as i64 + 1;
            out.delta_poc_s1[i] = poc as i32;
            out.used_s1[i] = b.u(1) as i32;
        }
    }
    if b.error() {
        return Err(Error::Truncated);
    }
    Ok(())
}

/// C: `skip_ptl` — skips `profile_tier_level`; `true` when `general_profile_idc`
/// is 2 (Main 10) or compatibility flag 2 is set.
fn skip_ptl(b: &mut BitReader<'_>, max_sub_layers_minus1: u32) -> bool {
    let w0 = b.u(32);
    b.skip(32);
    b.skip(24); // general profile: 88 bits in all
    let main10 = ((w0 >> 24) & 31) == 2 || ((w0 >> 21) & 1) != 0;
    b.skip(8); // general_level_idc
    let mut prof = [0u32; 8];
    let mut lev = [0u32; 8];
    for i in 0..max_sub_layers_minus1 as usize {
        prof[i] = b.u(1);
        lev[i] = b.u(1);
    }
    if max_sub_layers_minus1 > 0 {
        for _ in max_sub_layers_minus1..8 {
            b.skip(2);
        }
    }
    for i in 0..max_sub_layers_minus1 as usize {
        if prof[i] != 0 {
            b.skip(32);
            b.skip(32);
            b.skip(24);
        }
        if lev[i] != 0 {
            b.skip(8);
        }
    }
    main10
}

/// C: `hevc_sps`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Sps {
    pub valid: bool,
    pub id: i32,
    pub chroma_format_idc: i32,
    pub separate_colour_plane_flag: i32,
    pub main10_profile: i32,
    /// `pic_width_in_luma_samples`.
    pub width: i32,
    /// `pic_height_in_luma_samples`.
    pub height: i32,
    /// Conformance window, in luma samples.
    pub conf_left: i32,
    pub conf_right: i32,
    pub conf_top: i32,
    pub conf_bottom: i32,
    pub bit_depth_luma: i32,
    pub bit_depth_chroma: i32,
    pub log2_max_poc_lsb: i32,
    /// Highest sub-layer.
    pub max_dec_pic_buffering: i32,
    pub max_num_reorder: i32,
    pub max_latency_increase: i32,
    pub log2_min_cb: i32,
    pub log2_max_cb: i32,
    pub log2_min_tb: i32,
    pub log2_max_tb: i32,
    pub max_th_depth_inter: i32,
    pub max_th_depth_intra: i32,
    pub scaling_list_enabled_flag: i32,
    pub scaling: Scaling,
    pub amp_enabled_flag: i32,
    pub sao_enabled_flag: i32,
    pub pcm_enabled_flag: i32,
    pub pcm_bit_depth_luma: i32,
    pub pcm_bit_depth_chroma: i32,
    pub log2_min_pcm_cb: i32,
    pub log2_max_pcm_cb: i32,
    pub pcm_loop_filter_disabled_flag: i32,
    pub num_short_term_ref_pic_sets: i32,
    pub st_rps: [StRps; HEVC_MAX_ST_RPS],
    pub long_term_ref_pics_present_flag: i32,
    pub num_long_term_ref_pics_sps: i32,
    pub lt_ref_pic_poc_lsb_sps: [i32; 33],
    pub used_by_curr_pic_lt_sps: [i32; 33],
    pub temporal_mvp_enabled_flag: i32,
    pub strong_intra_smoothing_enabled_flag: i32,
    // derived
    pub ctb_width: i32,
    pub ctb_height: i32,
}

impl Default for Sps {
    fn default() -> Self {
        Self {
            valid: false,
            id: 0,
            chroma_format_idc: 0,
            separate_colour_plane_flag: 0,
            main10_profile: 0,
            width: 0,
            height: 0,
            conf_left: 0,
            conf_right: 0,
            conf_top: 0,
            conf_bottom: 0,
            bit_depth_luma: 0,
            bit_depth_chroma: 0,
            log2_max_poc_lsb: 0,
            max_dec_pic_buffering: 0,
            max_num_reorder: 0,
            max_latency_increase: 0,
            log2_min_cb: 0,
            log2_max_cb: 0,
            log2_min_tb: 0,
            log2_max_tb: 0,
            max_th_depth_inter: 0,
            max_th_depth_intra: 0,
            scaling_list_enabled_flag: 0,
            scaling: Scaling::default(),
            amp_enabled_flag: 0,
            sao_enabled_flag: 0,
            pcm_enabled_flag: 0,
            pcm_bit_depth_luma: 0,
            pcm_bit_depth_chroma: 0,
            log2_min_pcm_cb: 0,
            log2_max_pcm_cb: 0,
            pcm_loop_filter_disabled_flag: 0,
            num_short_term_ref_pic_sets: 0,
            st_rps: [StRps::default(); HEVC_MAX_ST_RPS],
            long_term_ref_pics_present_flag: 0,
            num_long_term_ref_pics_sps: 0,
            lt_ref_pic_poc_lsb_sps: [0; 33],
            used_by_curr_pic_lt_sps: [0; 33],
            temporal_mvp_enabled_flag: 0,
            strong_intra_smoothing_enabled_flag: 0,
            ctb_width: 0,
            ctb_height: 0,
        }
    }
}

impl core::fmt::Debug for Sps {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "HevcSps{{valid:{},id:{},{}x{},chroma:{},depth:{} (main10:{}),poc_lsb:{},dpb:{} reorder:{} latency:{},cb:{}..{},tb:{}..{},th:{}:{},scale:{},amp:{},sao:{},pcm:{},st_rps:{},lt:{}/{},tmvp:{},smooth:{},ctb:{}x{}}}",
            self.valid,
            self.id,
            self.width,
            self.height,
            self.chroma_format_idc,
            self.bit_depth_luma,
            self.main10_profile,
            self.log2_max_poc_lsb,
            self.max_dec_pic_buffering,
            self.max_num_reorder,
            self.max_latency_increase,
            self.log2_min_cb,
            self.log2_max_cb,
            self.log2_min_tb,
            self.log2_max_tb,
            self.max_th_depth_inter,
            self.max_th_depth_intra,
            self.scaling_list_enabled_flag,
            self.amp_enabled_flag,
            self.sao_enabled_flag,
            self.pcm_enabled_flag,
            self.num_short_term_ref_pic_sets,
            self.long_term_ref_pics_present_flag,
            self.num_long_term_ref_pics_sps,
            self.temporal_mvp_enabled_flag,
            self.strong_intra_smoothing_enabled_flag,
            self.ctb_width,
            self.ctb_height
        )
    }
}

/// C: `hevc_parse_sps`.
pub fn parse_sps(nal_data: &[u8], out: &mut Sps) -> Result<()> {
    let payload = nal_data.get(2..).ok_or(Error::Truncated)?;
    if nal::unescape_len(payload) > HEVC_RBSP_CAP {
        return Err(Error::TooLarge);
    }
    let mut rbsp = [0u8; HEVC_RBSP_CAP];
    let n = nal::unescape_into(payload, &mut rbsp);
    let mut b = BitReader::new(&rbsp[..n]);
    let mut s = Sps::default();
    b.skip(4); // sps_video_parameter_set_id
    let max_sub_layers_minus1 = b.u(3);
    b.skip(1);
    if max_sub_layers_minus1 > 6 {
        return Err(Error::OutOfRange);
    }
    s.main10_profile = skip_ptl(&mut b, max_sub_layers_minus1) as i32;
    s.id = b.ue() as i32;
    if s.id < 0 || s.id >= HEVC_MAX_SPS as i32 {
        return Err(Error::OutOfRange);
    }
    s.chroma_format_idc = b.ue() as i32;
    if !(0..=3).contains(&s.chroma_format_idc) {
        return Err(Error::OutOfRange);
    }
    if s.chroma_format_idc == 3 {
        s.separate_colour_plane_flag = b.u(1) as i32;
    }
    s.width = b.ue() as i32;
    s.height = b.ue() as i32;
    if s.width <= 0 || s.height <= 0 || s.width > 65536 || s.height > 65536 {
        return Err(Error::OutOfRange);
    }
    if b.u(1) != 0 {
        let ux: i64 = if s.chroma_format_idc == 1 || s.chroma_format_idc == 2 {
            2
        } else {
            1
        };
        let uy: i64 = if s.chroma_format_idc == 1 { 2 } else { 1 };
        let l = b.ue() as i64 * ux;
        let r = b.ue() as i64 * ux;
        let t = b.ue() as i64 * uy;
        let bo = b.ue() as i64 * uy;
        if [l, r, t, bo].iter().any(|&v| v > i32::MAX as i64) {
            return Err(Error::OutOfRange);
        }
        s.conf_left = l as i32;
        s.conf_right = r as i32;
        s.conf_top = t as i32;
        s.conf_bottom = bo as i32;
        let (w, h) = (s.width as i64, s.height as i64);
        if s.conf_left < 0
            || s.conf_right < 0
            || s.conf_top < 0
            || s.conf_bottom < 0
            || s.conf_left as i64 > w
            || s.conf_right as i64 > w - s.conf_left as i64
            || s.conf_top as i64 > h
            || s.conf_bottom as i64 > h - s.conf_top as i64
        {
            return Err(Error::OutOfRange);
        }
    }
    s.bit_depth_luma = (b.ue() as i64 + 8) as i32;
    s.bit_depth_chroma = (b.ue() as i64 + 8) as i32;
    let log2_max_poc_lsb = b.ue() as i64 + 4;
    if !(4..=16).contains(&log2_max_poc_lsb) {
        return Err(Error::OutOfRange);
    }
    s.log2_max_poc_lsb = log2_max_poc_lsb as i32;
    if !(8..=16).contains(&s.bit_depth_luma) || !(8..=16).contains(&s.bit_depth_chroma) {
        return Err(Error::OutOfRange);
    }
    let ordering_all = b.u(1) != 0;
    let start = if ordering_all {
        0
    } else {
        max_sub_layers_minus1
    };
    for _ in start..=max_sub_layers_minus1 {
        let dpb = b.ue() as i64 + 1;
        let reorder = b.ue() as i64;
        let latency = b.ue() as i64;
        if !(1..=32).contains(&dpb) || reorder < 0 || latency < 0 {
            return Err(Error::OutOfRange);
        }
        s.max_dec_pic_buffering = dpb as i32;
        s.max_num_reorder = reorder as i32;
        s.max_latency_increase = latency as i32;
    }
    let log2_min_cb = b.ue() as i64 + 3;
    let log2_max_cb = log2_min_cb + b.ue() as i64;
    let log2_min_tb = b.ue() as i64 + 2;
    let log2_max_tb = log2_min_tb + b.ue() as i64;
    if !(3..=6).contains(&log2_min_cb)
        || log2_max_cb < log2_min_cb
        || log2_max_cb > 6
        || !(2..=5).contains(&log2_min_tb)
        || log2_max_tb < log2_min_tb
        || log2_max_tb > 5
    {
        return Err(Error::OutOfRange);
    }
    s.log2_min_cb = log2_min_cb as i32;
    s.log2_max_cb = log2_max_cb as i32;
    s.log2_min_tb = log2_min_tb as i32;
    s.log2_max_tb = log2_max_tb as i32;
    s.max_th_depth_inter = b.ue() as i32;
    s.max_th_depth_intra = b.ue() as i32;
    s.scaling_list_enabled_flag = b.u(1) as i32;
    scaling_default(&mut s.scaling);
    if s.scaling_list_enabled_flag != 0 && b.u(1) != 0 {
        parse_scaling(&mut b, &mut s.scaling)?;
    }
    s.amp_enabled_flag = b.u(1) as i32;
    s.sao_enabled_flag = b.u(1) as i32;
    s.pcm_enabled_flag = b.u(1) as i32;
    if s.pcm_enabled_flag != 0 {
        s.pcm_bit_depth_luma = b.u(4) as i32 + 1;
        s.pcm_bit_depth_chroma = b.u(4) as i32 + 1;
        let min = b.ue() as i64 + 3;
        let max = min + b.ue() as i64;
        s.log2_min_pcm_cb = min as i32;
        s.log2_max_pcm_cb = max as i32;
        s.pcm_loop_filter_disabled_flag = b.u(1) as i32;
    }
    let num_sets = b.ue() as i64;
    if !(0..=64).contains(&num_sets) {
        return Err(Error::OutOfRange);
    }
    s.num_short_term_ref_pic_sets = num_sets as i32;
    for i in 0..num_sets as usize {
        let mut rps = StRps::default();
        parse_st_rps(&mut b, i, num_sets as usize, &s.st_rps, &mut rps)?;
        s.st_rps[i] = rps;
    }
    s.long_term_ref_pics_present_flag = b.u(1) as i32;
    if s.long_term_ref_pics_present_flag != 0 {
        let n_lt = b.ue() as i64;
        if n_lt > 32 {
            return Err(Error::OutOfRange);
        }
        s.num_long_term_ref_pics_sps = n_lt as i32;
        for i in 0..n_lt as usize {
            s.lt_ref_pic_poc_lsb_sps[i] = b.u(s.log2_max_poc_lsb as u32) as i32;
            s.used_by_curr_pic_lt_sps[i] = b.u(1) as i32;
        }
    }
    s.temporal_mvp_enabled_flag = b.u(1) as i32;
    s.strong_intra_smoothing_enabled_flag = b.u(1) as i32;
    // VUI and extensions: not needed by the driver
    if b.error() {
        return Err(Error::Truncated);
    }
    if s.width <= 0
        || s.height <= 0
        || s.width > 8192
        || s.height > 8192
        || s.log2_max_cb > 6
        || s.log2_min_cb > s.log2_max_cb
        || s.max_dec_pic_buffering > 16
    {
        return Err(Error::OutOfRange);
    }
    let ctb = 1i32 << s.log2_max_cb;
    s.ctb_width = (s.width + ctb - 1) / ctb;
    s.ctb_height = (s.height + ctb - 1) / ctb;
    s.valid = true;
    *out = s;
    Ok(())
}

/// C: `hevc_pps`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pps {
    pub valid: bool,
    pub id: i32,
    pub sps_id: i32,
    pub dependent_slice_segments_enabled_flag: i32,
    pub output_flag_present_flag: i32,
    pub num_extra_slice_header_bits: i32,
    pub sign_data_hiding_enabled_flag: i32,
    pub cabac_init_present_flag: i32,
    pub num_ref_idx_l0_default_active: i32,
    pub num_ref_idx_l1_default_active: i32,
    pub init_qp_minus26: i32,
    pub constrained_intra_pred_flag: i32,
    pub transform_skip_enabled_flag: i32,
    pub cu_qp_delta_enabled_flag: i32,
    pub diff_cu_qp_delta_depth: i32,
    pub cb_qp_offset: i32,
    pub cr_qp_offset: i32,
    pub slice_chroma_qp_offsets_present_flag: i32,
    pub weighted_pred_flag: i32,
    pub weighted_bipred_flag: i32,
    pub transquant_bypass_enabled_flag: i32,
    pub tiles_enabled_flag: i32,
    pub entropy_coding_sync_enabled_flag: i32,
    pub num_tile_columns: i32,
    pub num_tile_rows: i32,
    pub uniform_spacing_flag: i32,
    /// In CTBs, filled after the SPS is known.
    pub column_width: [i32; 20],
    pub row_height: [i32; 22],
    pub loop_filter_across_tiles_enabled_flag: i32,
    pub loop_filter_across_slices_enabled_flag: i32,
    pub deblocking_filter_control_present_flag: i32,
    pub deblocking_filter_override_enabled_flag: i32,
    pub pps_deblocking_filter_disabled_flag: i32,
    /// Offsets x2.
    pub beta_offset: i32,
    pub tc_offset: i32,
    pub scaling_list_data_present_flag: i32,
    pub scaling: Scaling,
    pub lists_modification_present_flag: i32,
    pub log2_parallel_merge_level: i32,
    pub slice_segment_header_extension_present_flag: i32,
}

impl Default for Pps {
    fn default() -> Self {
        Self {
            valid: false,
            id: 0,
            sps_id: 0,
            dependent_slice_segments_enabled_flag: 0,
            output_flag_present_flag: 0,
            num_extra_slice_header_bits: 0,
            sign_data_hiding_enabled_flag: 0,
            cabac_init_present_flag: 0,
            num_ref_idx_l0_default_active: 0,
            num_ref_idx_l1_default_active: 0,
            init_qp_minus26: 0,
            constrained_intra_pred_flag: 0,
            transform_skip_enabled_flag: 0,
            cu_qp_delta_enabled_flag: 0,
            diff_cu_qp_delta_depth: 0,
            cb_qp_offset: 0,
            cr_qp_offset: 0,
            slice_chroma_qp_offsets_present_flag: 0,
            weighted_pred_flag: 0,
            weighted_bipred_flag: 0,
            transquant_bypass_enabled_flag: 0,
            tiles_enabled_flag: 0,
            entropy_coding_sync_enabled_flag: 0,
            num_tile_columns: 1,
            num_tile_rows: 1,
            uniform_spacing_flag: 0,
            column_width: [0; 20],
            row_height: [0; 22],
            loop_filter_across_tiles_enabled_flag: 0,
            loop_filter_across_slices_enabled_flag: 0,
            deblocking_filter_control_present_flag: 0,
            deblocking_filter_override_enabled_flag: 0,
            pps_deblocking_filter_disabled_flag: 0,
            beta_offset: 0,
            tc_offset: 0,
            scaling_list_data_present_flag: 0,
            scaling: Scaling::default(),
            lists_modification_present_flag: 0,
            log2_parallel_merge_level: 0,
            slice_segment_header_extension_present_flag: 0,
        }
    }
}

impl core::fmt::Debug for Pps {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "HevcPps{{valid:{},id:{},sps:{},dep_slices:{},out_flag:{},extra_bits:{},sign_hide:{},cabac_init:{},l0:{},l1:{},init_qp_minus26:{},constrained:{},tskip:{},cu_qp_delta:{}/{},cb:{},cr:{},chroma_off:{},wp:{},wbp:{},tqbypass:{},tiles:{} {}x{} uniform:{},lf_tiles:{},lf_slices:{},deblock:{}/{} disabled:{},beta:{},tc:{},scale_data:{},lm:{}",
            self.valid,
            self.id,
            self.sps_id,
            self.dependent_slice_segments_enabled_flag,
            self.output_flag_present_flag,
            self.num_extra_slice_header_bits,
            self.sign_data_hiding_enabled_flag,
            self.cabac_init_present_flag,
            self.num_ref_idx_l0_default_active,
            self.num_ref_idx_l1_default_active,
            self.init_qp_minus26,
            self.constrained_intra_pred_flag,
            self.transform_skip_enabled_flag,
            self.cu_qp_delta_enabled_flag,
            self.diff_cu_qp_delta_depth,
            self.cb_qp_offset,
            self.cr_qp_offset,
            self.slice_chroma_qp_offsets_present_flag,
            self.weighted_pred_flag,
            self.weighted_bipred_flag,
            self.transquant_bypass_enabled_flag,
            self.tiles_enabled_flag,
            self.num_tile_columns,
            self.num_tile_rows,
            self.uniform_spacing_flag,
            self.loop_filter_across_tiles_enabled_flag,
            self.loop_filter_across_slices_enabled_flag,
            self.deblocking_filter_control_present_flag,
            self.deblocking_filter_override_enabled_flag,
            self.pps_deblocking_filter_disabled_flag,
            self.beta_offset,
            self.tc_offset,
            self.scaling_list_data_present_flag,
            self.lists_modification_present_flag
        )
    }
}

/// C: `hevc_pps_tiles` — tile column/row sizes in CTBs (uniform spacing
/// resolved).
pub fn pps_tiles(p: &mut Pps, s: &Sps) {
    if p.tiles_enabled_flag == 0 {
        p.num_tile_columns = 1;
        p.num_tile_rows = 1;
        p.column_width[0] = s.ctb_width;
        p.row_height[0] = s.ctb_height;
        return;
    }
    if p.uniform_spacing_flag != 0 {
        for i in 0..p.num_tile_columns as usize {
            p.column_width[i] = ((i as i32 + 1) * s.ctb_width) / p.num_tile_columns
                - (i as i32 * s.ctb_width) / p.num_tile_columns;
        }
        for i in 0..p.num_tile_rows as usize {
            p.row_height[i] = ((i as i32 + 1) * s.ctb_height) / p.num_tile_rows
                - (i as i32 * s.ctb_height) / p.num_tile_rows;
        }
    } else {
        // last column / row takes the rest
        let mut sum = 0;
        for i in 0..p.num_tile_columns as usize - 1 {
            sum += p.column_width[i];
        }
        p.column_width[p.num_tile_columns as usize - 1] = s.ctb_width - sum;
        sum = 0;
        for i in 0..p.num_tile_rows as usize - 1 {
            sum += p.row_height[i];
        }
        p.row_height[p.num_tile_rows as usize - 1] = s.ctb_height - sum;
    }
}

/// C: `hevc_parse_pps`.
pub fn parse_pps(nal_data: &[u8], sps_table: &[Sps; HEVC_MAX_SPS], out: &mut Pps) -> Result<()> {
    let payload = nal_data.get(2..).ok_or(Error::Truncated)?;
    if nal::unescape_len(payload) > HEVC_RBSP_CAP {
        return Err(Error::TooLarge);
    }
    let mut rbsp = [0u8; HEVC_RBSP_CAP];
    let n = nal::unescape_into(payload, &mut rbsp);
    let mut b = BitReader::new(&rbsp[..n]);
    let mut p = Pps::default();
    p.id = b.ue() as i32;
    p.sps_id = b.ue() as i32;
    if p.id < 0 || p.id >= HEVC_MAX_PPS as i32 || p.sps_id < 0 || p.sps_id >= HEVC_MAX_SPS as i32 {
        return Err(Error::Param);
    }
    let s = *sps_table.get(p.sps_id as usize).ok_or(Error::Param)?;
    if !s.valid {
        return Err(Error::Param);
    }
    p.dependent_slice_segments_enabled_flag = b.u(1) as i32;
    p.output_flag_present_flag = b.u(1) as i32;
    p.num_extra_slice_header_bits = b.u(3) as i32;
    p.sign_data_hiding_enabled_flag = b.u(1) as i32;
    p.cabac_init_present_flag = b.u(1) as i32;
    let l0 = b.ue() as i64 + 1;
    let l1 = b.ue() as i64 + 1;
    if !(1..=32).contains(&l0) || !(1..=32).contains(&l1) {
        return Err(Error::OutOfRange);
    }
    p.num_ref_idx_l0_default_active = l0 as i32;
    p.num_ref_idx_l1_default_active = l1 as i32;
    p.init_qp_minus26 = b.se();
    p.constrained_intra_pred_flag = b.u(1) as i32;
    p.transform_skip_enabled_flag = b.u(1) as i32;
    p.cu_qp_delta_enabled_flag = b.u(1) as i32;
    if p.cu_qp_delta_enabled_flag != 0 {
        p.diff_cu_qp_delta_depth = b.ue() as i32;
    }
    p.cb_qp_offset = b.se();
    p.cr_qp_offset = b.se();
    p.slice_chroma_qp_offsets_present_flag = b.u(1) as i32;
    p.weighted_pred_flag = b.u(1) as i32;
    p.weighted_bipred_flag = b.u(1) as i32;
    p.transquant_bypass_enabled_flag = b.u(1) as i32;
    p.tiles_enabled_flag = b.u(1) as i32;
    p.entropy_coding_sync_enabled_flag = b.u(1) as i32;
    if p.tiles_enabled_flag != 0 {
        let cols = b.ue() as i64 + 1;
        let rows = b.ue() as i64 + 1;
        if !(1..=20).contains(&cols) || !(1..=22).contains(&rows) {
            return Err(Error::OutOfRange);
        }
        p.num_tile_columns = cols as i32;
        p.num_tile_rows = rows as i32;
        p.uniform_spacing_flag = b.u(1) as i32;
        if p.uniform_spacing_flag == 0 {
            let mut sum = 0i64;
            for i in 0..p.num_tile_columns as usize - 1 {
                let w = b.ue() as i64 + 1;
                if w < 1 || w > s.ctb_width as i64 {
                    return Err(Error::OutOfRange);
                }
                p.column_width[i] = w as i32;
                sum += w;
                if sum > s.ctb_width as i64 {
                    return Err(Error::OutOfRange);
                }
            }
            sum = 0;
            for i in 0..p.num_tile_rows as usize - 1 {
                let h = b.ue() as i64 + 1;
                if h < 1 || h > s.ctb_height as i64 {
                    return Err(Error::OutOfRange);
                }
                p.row_height[i] = h as i32;
                sum += h;
                if sum > s.ctb_height as i64 {
                    return Err(Error::OutOfRange);
                }
            }
        }
        p.loop_filter_across_tiles_enabled_flag = b.u(1) as i32;
    }
    p.loop_filter_across_slices_enabled_flag = b.u(1) as i32;
    p.deblocking_filter_control_present_flag = b.u(1) as i32;
    if p.deblocking_filter_control_present_flag != 0 {
        p.deblocking_filter_override_enabled_flag = b.u(1) as i32;
        p.pps_deblocking_filter_disabled_flag = b.u(1) as i32;
        if p.pps_deblocking_filter_disabled_flag == 0 {
            p.beta_offset = (b.se() as i64 * 2) as i32;
            p.tc_offset = (b.se() as i64 * 2) as i32;
        }
    }
    p.scaling = s.scaling;
    p.scaling_list_data_present_flag = b.u(1) as i32;
    if p.scaling_list_data_present_flag != 0 {
        parse_scaling(&mut b, &mut p.scaling)?;
    }
    p.lists_modification_present_flag = b.u(1) as i32;
    p.log2_parallel_merge_level = (b.ue() as i64 + 2) as i32;
    p.slice_segment_header_extension_present_flag = b.u(1) as i32;
    if b.error() {
        return Err(Error::Truncated);
    }
    pps_tiles(&mut p, &s);
    p.valid = true;
    *out = p;
    Ok(())
}

/// C: `hevc_slice`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Slice {
    pub nal_type: u8,
    pub tid: i32,
    pub first_slice_segment_in_pic_flag: i32,
    pub no_output_of_prior_pics_flag: i32,
    pub pps_id: i32,
    pub dependent_slice_segment_flag: i32,
    pub slice_segment_address: i32,
    pub slice_type: i32,
    pub pic_output_flag: i32,
    pub pic_order_cnt_lsb: i32,
    pub short_term_ref_pic_set_sps_flag: i32,
    pub short_term_ref_pic_set_idx: i32,
    /// The one in use.
    pub st_rps: StRps,
    /// SPS + slice entries.
    pub num_long_term: i32,
    pub poc_lsb_lt: [i32; 33],
    pub used_by_curr_pic_lt: [i32; 33],
    pub delta_poc_msb_present: [i32; 33],
    /// Accumulated (7-52).
    pub delta_poc_msb_cycle_lt: [i32; 33],
    /// `sw_hdr_skip_length`: after `slice_type` .. end of LT RPS.
    pub skip_bits: u32,
}

impl Default for Slice {
    fn default() -> Self {
        Self {
            nal_type: 0,
            tid: 0,
            first_slice_segment_in_pic_flag: 0,
            no_output_of_prior_pics_flag: 0,
            pps_id: 0,
            dependent_slice_segment_flag: 0,
            slice_segment_address: 0,
            slice_type: 0,
            pic_output_flag: 1,
            pic_order_cnt_lsb: 0,
            short_term_ref_pic_set_sps_flag: 0,
            short_term_ref_pic_set_idx: 0,
            st_rps: StRps::default(),
            num_long_term: 0,
            poc_lsb_lt: [0; 33],
            used_by_curr_pic_lt: [0; 33],
            delta_poc_msb_present: [0; 33],
            delta_poc_msb_cycle_lt: [0; 33],
            skip_bits: 0,
        }
    }
}

impl core::fmt::Debug for Slice {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(
            f,
            "HevcSlice{{nal_type:{},tid:{},first:{},no_out_prior:{},pps:{},dep:{},addr:{},slice_type:{},out:{},poc_lsb:{},rps_from_sps:{},rps_idx:{},st_rps:{}/{},n_lt:{},skip_bits:{}}}",
            self.nal_type,
            self.tid,
            self.first_slice_segment_in_pic_flag,
            self.no_output_of_prior_pics_flag,
            self.pps_id,
            self.dependent_slice_segment_flag,
            self.slice_segment_address,
            self.slice_type,
            self.pic_output_flag,
            self.pic_order_cnt_lsb,
            self.short_term_ref_pic_set_sps_flag,
            self.short_term_ref_pic_set_idx,
            self.st_rps.num_negative,
            self.st_rps.num_positive,
            self.num_long_term,
            self.skip_bits
        )
    }
}

/// C: `ceil_log2`.
fn ceil_log2(v: u32) -> u32 {
    let mut n = 0u32;
    while (1u32 << n) < v {
        n += 1;
    }
    n
}

/// C: `hevc_parse_slice`.
pub fn parse_slice(
    nal_data: &[u8],
    sps_table: &[Sps; HEVC_MAX_SPS],
    pps_table: &[Pps; HEVC_MAX_PPS],
    out: &mut Slice,
) -> Result<()> {
    if nal_data.len() < 2 {
        return Err(Error::Truncated);
    }
    let limit = nal_data.len().min(HEVC_RBSP_CAP);
    let mut rbsp = [0u8; HEVC_RBSP_CAP];
    let n = nal::unescape_into(&nal_data[2..limit], &mut rbsp);
    let mut b = BitReader::new(&rbsp[..n]);
    let mut sl = Slice::default();
    sl.nal_type = (nal_data[0] >> 1) & 0x3f;
    sl.tid = (nal_data[1] & 7) as i32 - 1;
    sl.first_slice_segment_in_pic_flag = b.u(1) as i32;
    if nal::hevc_is_irap(sl.nal_type) {
        sl.no_output_of_prior_pics_flag = b.u(1) as i32;
    }
    sl.pps_id = b.ue() as i32;
    if sl.pps_id < 0 || sl.pps_id >= HEVC_MAX_PPS as i32 {
        return Err(Error::Param);
    }
    let p = *pps_table.get(sl.pps_id as usize).ok_or(Error::Param)?;
    if !p.valid {
        return Err(Error::Param);
    }
    if p.sps_id < 0 || p.sps_id >= HEVC_MAX_SPS as i32 {
        return Err(Error::Param);
    }
    let s = *sps_table.get(p.sps_id as usize).ok_or(Error::Param)?;
    if !s.valid || s.ctb_width <= 0 || s.ctb_height <= 0 {
        return Err(Error::Param);
    }
    if sl.first_slice_segment_in_pic_flag == 0 {
        if p.dependent_slice_segments_enabled_flag != 0 {
            sl.dependent_slice_segment_flag = b.u(1) as i32;
        }
        let ctbs64 = s.ctb_width as u64 * s.ctb_height as u64;
        if ctbs64 == 0 || ctbs64 > 0xffff_ffff {
            return Err(Error::OutOfRange);
        }
        sl.slice_segment_address = b.u(ceil_log2(ctbs64 as u32)) as i32;
    }
    sl.pic_output_flag = 1;
    if sl.dependent_slice_segment_flag != 0 {
        // header copied from the previous segment
        if b.error() {
            return Err(Error::Truncated);
        }
        *out = sl;
        return Ok(());
    }
    b.skip(p.num_extra_slice_header_bits as u32);
    sl.slice_type = b.ue() as i32;
    if sl.slice_type > 2 {
        return Err(Error::OutOfRange);
    }
    let skip_start = b.pos();
    if p.output_flag_present_flag != 0 {
        sl.pic_output_flag = b.u(1) as i32;
    }
    if s.separate_colour_plane_flag != 0 {
        b.skip(2);
    }
    if !nal::hevc_is_idr(sl.nal_type) {
        sl.pic_order_cnt_lsb = b.u(s.log2_max_poc_lsb as u32) as i32;
        sl.short_term_ref_pic_set_sps_flag = b.u(1) as i32;
        if sl.short_term_ref_pic_set_sps_flag == 0 {
            let idx = s.num_short_term_ref_pic_sets as usize;
            let mut rps = StRps::default();
            parse_st_rps(&mut b, idx, idx, &s.st_rps, &mut rps)?;
            sl.st_rps = rps;
            sl.short_term_ref_pic_set_idx = s.num_short_term_ref_pic_sets;
        } else {
            if s.num_short_term_ref_pic_sets == 0 {
                return Err(Error::OutOfRange);
            }
            let bits = ceil_log2(s.num_short_term_ref_pic_sets as u32);
            sl.short_term_ref_pic_set_idx = if bits != 0 { b.u(bits) as i32 } else { 0 };
            if sl.short_term_ref_pic_set_idx >= s.num_short_term_ref_pic_sets {
                return Err(Error::OutOfRange);
            }
            sl.st_rps = s.st_rps[sl.short_term_ref_pic_set_idx as usize];
        }
        if s.long_term_ref_pics_present_flag != 0 {
            let mut num_lt_sps = 0i64;
            if s.num_long_term_ref_pics_sps > 0 {
                num_lt_sps = b.ue() as i64;
            }
            let num_lt_pics = b.ue() as i64;
            if num_lt_sps > s.num_long_term_ref_pics_sps as i64 || num_lt_sps + num_lt_pics > 32 {
                return Err(Error::OutOfRange);
            }
            sl.num_long_term = (num_lt_sps + num_lt_pics) as i32;
            for i in 0..sl.num_long_term as usize {
                if i < num_lt_sps as usize {
                    let bits = ceil_log2(s.num_long_term_ref_pics_sps as u32);
                    let idx = if bits != 0 { b.u(bits) as usize } else { 0 };
                    if idx >= 33 {
                        return Err(Error::OutOfRange);
                    }
                    sl.poc_lsb_lt[i] = s.lt_ref_pic_poc_lsb_sps[idx];
                    sl.used_by_curr_pic_lt[i] = s.used_by_curr_pic_lt_sps[idx];
                } else {
                    sl.poc_lsb_lt[i] = b.u(s.log2_max_poc_lsb as u32) as i32;
                    sl.used_by_curr_pic_lt[i] = b.u(1) as i32;
                }
                sl.delta_poc_msb_present[i] = b.u(1) as i32;
                let mut cycle = if sl.delta_poc_msb_present[i] != 0 {
                    b.ue() as i64
                } else {
                    0
                };
                if i != 0 && i != num_lt_sps as usize {
                    cycle += sl.delta_poc_msb_cycle_lt[i - 1] as i64;
                }
                sl.delta_poc_msb_cycle_lt[i] = cycle as i32;
            }
        }
    }
    sl.skip_bits = (b.pos() - skip_start) as u32;
    if b.error() {
        return Err(Error::Truncated);
    }
    *out = sl;
    Ok(())
}
