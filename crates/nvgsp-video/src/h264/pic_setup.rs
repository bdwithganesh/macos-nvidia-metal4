//! NVDEC H.264 picture setup (`nvdec_h264_pic_s`), surface layout and the
//! per-picture field fill.
//!
//! Source: `nvdec/nvdec_h264.c` `nvdec_h264_layout_for` (lines 264-279) and
//! `fill_setup` (lines 282-352); structure `nvdec_drv.h` lines 857-962.
//!
//! The 764-byte layout was measured, not guessed: clang
//! `-target x86_64-apple-darwin -fdump-record-layouts` on `nvdec_drv.h` prints
//! `[sizeof=764, align=4]` and the exact bit offsets used by the constants
//! below (`tests/h264_setup.rs` re-asserts them field by field).

use crate::h264::dpb::{H264Decoder, H264Frame, NVDEC_H264_SURFACES};
use crate::h264::parse::{Pps, Slice, Sps};
use crate::util::{bit_at, put_u32, set_bits, set_bits_signed};

/// `sizeof(nvdec_h264_pic_s)`.
pub const PIC_SETUP_BYTES: usize = 764;
/// `sizeof(nvdec_dpb_entry_s)`.
pub const DPB_ENTRY_BYTES: usize = 16;

// --- nvdec_dpb_entry_s ------------------------------------------------------
/// C: `nvdec_dpb_entry_s` (16 bytes).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DpbEntry {
    /// Uncompressed frame buffer index (7 bits).
    pub index: u32,
    /// Index of associated co-located motion data buffer (5 bits).
    pub col_idx: u32,
    /// bit0: top field used for reference, bit1: bottom field (2 bits).
    pub state: u32,
    pub is_long_term: u32,
    pub not_existing: u32,
    pub is_field: u32,
    /// 1 short-term, 2 long-term (4 bits each).
    pub top_field_marking: u32,
    pub bottom_field_marking: u32,
    /// NV12 / NV24 (1 bit).
    pub output_memory_layout: u32,
    pub field_order_cnt: [u32; 2],
    /// Short-term: FrameNum; long-term: LongTermFrameIdx.
    pub frame_idx: i32,
}

impl DpbEntry {
    /// Absolute bit offsets inside `nvdec_h264_pic_s.dpb[i]`.
    const BIT_INDEX: usize = 0;
    const BIT_COL_IDX: usize = 7;
    const BIT_STATE: usize = 12;
    const BIT_IS_LONG_TERM: usize = 14;
    const BIT_NOT_EXISTING: usize = 15;
    const BIT_IS_FIELD: usize = 16;
    const BIT_TOP_MARK: usize = 17;
    const BIT_BOTTOM_MARK: usize = 21;
    const BIT_OUTPUT_LAYOUT: usize = 25;

    fn write_into(&self, out: &mut [u8; DPB_ENTRY_BYTES]) {
        set_bits(out, Self::BIT_INDEX, 7, self.index);
        set_bits(out, Self::BIT_COL_IDX, 5, self.col_idx);
        set_bits(out, Self::BIT_STATE, 2, self.state);
        set_bits(out, Self::BIT_IS_LONG_TERM, 1, self.is_long_term);
        set_bits(out, Self::BIT_NOT_EXISTING, 1, self.not_existing);
        set_bits(out, Self::BIT_IS_FIELD, 1, self.is_field);
        set_bits(out, Self::BIT_TOP_MARK, 4, self.top_field_marking);
        set_bits(out, Self::BIT_BOTTOM_MARK, 4, self.bottom_field_marking);
        set_bits(out, Self::BIT_OUTPUT_LAYOUT, 1, self.output_memory_layout);
        put_u32(out, 4, self.field_order_cnt[0]);
        put_u32(out, 8, self.field_order_cnt[1]);
        put_u32(out, 12, self.frame_idx as u32);
    }
}

// --- nvdec_h264_pic_s -------------------------------------------------------
/// C: `nvdec_h264_pic_s` — one picture in flight, written to
/// `NVDEC_IN_SETUP` (offset 0) of the input buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PicSetup {
    // encryption_params (52 B) + eos[16] + explicitEOSPresentFlag +
    // hint_dump_en + reserved0[2] are never touched by the driver: left zero.
    pub stream_len: u32,
    pub slice_count: u32,
    pub mbhist_buffer_size: u32,
    /// C leaves 0 ("driver may or may not use"; ucode default 1<<27).
    pub gptimer_timeout_value: u32,
    pub log2_max_pic_order_cnt_lsb_minus4: i32,
    pub delta_pic_order_always_zero_flag: i32,
    pub frame_mbs_only_flag: i32,
    pub pic_width_in_mbs: i32,
    pub frame_height_in_mbs: i32,
    /// 0 TBL, 1 KBL, 2 tile 16x16.
    pub tile_format: u32,
    /// 0 GOB_2, 1 GOB_4, 2 GOB_8, 3 GOB_16, 4 GOB_32.
    pub gob_height: u32,
    pub entropy_coding_mode_flag: i32,
    pub pic_order_present_flag: i32,
    pub num_ref_idx_l0_active_minus1: i32,
    pub num_ref_idx_l1_active_minus1: i32,
    pub deblocking_filter_control_present_flag: i32,
    pub redundant_pic_cnt_present_flag: i32,
    pub transform_8x8_mode_flag: i32,
    pub pitch_luma: u32,
    pub pitch_chroma: u32,
    /// Field/frame offsets in 256-byte units; C leaves all six 0 because the
    /// surfaces are selected by `curr_pic_idx` / `dpb[].index`.
    pub luma_top_offset: u32,
    pub luma_bot_offset: u32,
    pub luma_frame_offset: u32,
    pub chroma_top_offset: u32,
    pub chroma_bot_offset: u32,
    pub chroma_frame_offset: u32,
    /// In units of 256.
    pub hist_buffer_size: u32,
    pub mbaff_frame_flag: u32,
    pub direct_8x8_inference_flag: u32,
    pub weighted_pred_flag: u32,
    pub constrained_intra_pred_flag: u32,
    pub ref_pic_flag: u32,
    pub field_pic_flag: u32,
    pub bottom_field_flag: u32,
    pub second_field: u32,
    pub log2_max_frame_num_minus4: u32,
    pub chroma_format_idc: u32,
    pub pic_order_cnt_type: u32,
    pub pic_init_qp_minus26: i32,
    pub chroma_qp_index_offset: i32,
    pub second_chroma_qp_index_offset: i32,
    pub weighted_bipred_idc: u32,
    pub curr_pic_idx: u32,
    pub curr_col_idx: u32,
    pub frame_num: u32,
    pub frame_surfaces: u32,
    pub output_memory_layout: u32,
    pub curr_field_order_cnt: [i32; 2],
    pub dpb: [DpbEntry; 16],
    /// `[matrix][row][col]`, raster order.
    pub weight_scale: [[[u8; 4]; 4]; 6],
    pub weight_scale8x8: [[[u8; 8]; 8]; 2],
    pub lossless_ipred8x8_filter_enable: u32,
    pub qpprime_y_zero_transform_bypass_flag: u32,
}

impl Default for PicSetup {
    fn default() -> Self {
        Self {
            stream_len: 0,
            slice_count: 0,
            mbhist_buffer_size: 0,
            gptimer_timeout_value: 0,
            log2_max_pic_order_cnt_lsb_minus4: 0,
            delta_pic_order_always_zero_flag: 0,
            frame_mbs_only_flag: 0,
            pic_width_in_mbs: 0,
            frame_height_in_mbs: 0,
            tile_format: 0,
            gob_height: 0,
            entropy_coding_mode_flag: 0,
            pic_order_present_flag: 0,
            num_ref_idx_l0_active_minus1: 0,
            num_ref_idx_l1_active_minus1: 0,
            deblocking_filter_control_present_flag: 0,
            redundant_pic_cnt_present_flag: 0,
            transform_8x8_mode_flag: 0,
            pitch_luma: 0,
            pitch_chroma: 0,
            luma_top_offset: 0,
            luma_bot_offset: 0,
            luma_frame_offset: 0,
            chroma_top_offset: 0,
            chroma_bot_offset: 0,
            chroma_frame_offset: 0,
            hist_buffer_size: 0,
            mbaff_frame_flag: 0,
            direct_8x8_inference_flag: 0,
            weighted_pred_flag: 0,
            constrained_intra_pred_flag: 0,
            ref_pic_flag: 0,
            field_pic_flag: 0,
            bottom_field_flag: 0,
            second_field: 0,
            log2_max_frame_num_minus4: 0,
            chroma_format_idc: 0,
            pic_order_cnt_type: 0,
            pic_init_qp_minus26: 0,
            chroma_qp_index_offset: 0,
            second_chroma_qp_index_offset: 0,
            weighted_bipred_idc: 0,
            curr_pic_idx: 0,
            curr_col_idx: 0,
            frame_num: 0,
            frame_surfaces: 0,
            output_memory_layout: 0,
            curr_field_order_cnt: [0; 2],
            dpb: [DpbEntry::default(); 16],
            weight_scale: [[[0u8; 4]; 4]; 6],
            weight_scale8x8: [[[0u8; 8]; 8]; 2],
            lossless_ipred8x8_filter_enable: 0,
            qpprime_y_zero_transform_bypass_flag: 0,
        }
    }
}

/// Byte offsets inside `nvdec_h264_pic_s` (from the measured LP64 layout).
pub mod off {
    pub const STREAM_LEN: usize = 72;
    pub const SLICE_COUNT: usize = 76;
    pub const MBHIST_BUFFER_SIZE: usize = 80;
    pub const GPTIMER_TIMEOUT: usize = 84;
    pub const LOG2_MAX_POC_LSB_MINUS4: usize = 88;
    pub const DELTA_PIC_ORDER_ALWAYS_ZERO: usize = 92;
    pub const FRAME_MBS_ONLY: usize = 96;
    pub const PIC_WIDTH_IN_MBS: usize = 100;
    pub const FRAME_HEIGHT_IN_MBS: usize = 104;
    pub const TILE_FORMAT_BITS: usize = 108;
    pub const ENTROPY_CODING_MODE: usize = 112;
    pub const PIC_ORDER_PRESENT: usize = 116;
    pub const NUM_REF_L0_MINUS1: usize = 120;
    pub const NUM_REF_L1_MINUS1: usize = 124;
    pub const DEBLOCKING_PRESENT: usize = 128;
    pub const REDUNDANT_PIC_CNT: usize = 132;
    pub const TRANSFORM_8X8: usize = 136;
    pub const PITCH_LUMA: usize = 140;
    pub const PITCH_CHROMA: usize = 144;
    pub const LUMA_TOP_OFFSET: usize = 148;
    pub const LUMA_BOT_OFFSET: usize = 152;
    pub const LUMA_FRAME_OFFSET: usize = 156;
    pub const CHROMA_TOP_OFFSET: usize = 160;
    pub const CHROMA_BOT_OFFSET: usize = 164;
    pub const CHROMA_FRAME_OFFSET: usize = 168;
    pub const HIST_BUFFER_SIZE: usize = 172;
    /// Bit field block at byte 176 (flags), 177 (log2/chroma/poc type),
    /// 178 (init QP / chroma offset), 179 (second chroma offset),
    /// 180..183 (bipred, indices, frame_num).
    pub const FLAGS: usize = 176;
    pub const LOG2_CHROMA_POC: usize = 177;
    pub const QP_OFFSETS: usize = 178;
    pub const SECOND_CHROMA_OFFSET: usize = 179;
    pub const BIPRED_PIC_FRAME: usize = 180;
    pub const CURR_FIELD_ORDER_CNT: usize = 184;
    pub const DPB: usize = 192;
    pub const WEIGHT_SCALE: usize = 448;
    pub const WEIGHT_SCALE_8X8: usize = 544;
    pub const LOSSELESS_FLAGS: usize = 720;
}

impl PicSetup {
    /// Serialize into the 764-byte buffer the engine reads.
    pub fn write_into(&self, out: &mut [u8; PIC_SETUP_BYTES]) {
        *out = [0u8; PIC_SETUP_BYTES];
        put_u32(out, off::STREAM_LEN, self.stream_len);
        put_u32(out, off::SLICE_COUNT, self.slice_count);
        put_u32(out, off::MBHIST_BUFFER_SIZE, self.mbhist_buffer_size);
        put_u32(out, off::GPTIMER_TIMEOUT, self.gptimer_timeout_value);
        put_u32(
            out,
            off::LOG2_MAX_POC_LSB_MINUS4,
            self.log2_max_pic_order_cnt_lsb_minus4 as u32,
        );
        put_u32(
            out,
            off::DELTA_PIC_ORDER_ALWAYS_ZERO,
            self.delta_pic_order_always_zero_flag as u32,
        );
        put_u32(out, off::FRAME_MBS_ONLY, self.frame_mbs_only_flag as u32);
        put_u32(out, off::PIC_WIDTH_IN_MBS, self.pic_width_in_mbs as u32);
        put_u32(
            out,
            off::FRAME_HEIGHT_IN_MBS,
            self.frame_height_in_mbs as u32,
        );
        set_bits(out, bit_at(off::TILE_FORMAT_BITS, 0), 2, self.tile_format);
        set_bits(out, bit_at(off::TILE_FORMAT_BITS, 2), 3, self.gob_height);
        put_u32(
            out,
            off::ENTROPY_CODING_MODE,
            self.entropy_coding_mode_flag as u32,
        );
        put_u32(
            out,
            off::PIC_ORDER_PRESENT,
            self.pic_order_present_flag as u32,
        );
        put_u32(
            out,
            off::NUM_REF_L0_MINUS1,
            self.num_ref_idx_l0_active_minus1 as u32,
        );
        put_u32(
            out,
            off::NUM_REF_L1_MINUS1,
            self.num_ref_idx_l1_active_minus1 as u32,
        );
        put_u32(
            out,
            off::DEBLOCKING_PRESENT,
            self.deblocking_filter_control_present_flag as u32,
        );
        put_u32(
            out,
            off::REDUNDANT_PIC_CNT,
            self.redundant_pic_cnt_present_flag as u32,
        );
        put_u32(out, off::TRANSFORM_8X8, self.transform_8x8_mode_flag as u32);
        put_u32(out, off::PITCH_LUMA, self.pitch_luma);
        put_u32(out, off::PITCH_CHROMA, self.pitch_chroma);
        put_u32(out, off::LUMA_TOP_OFFSET, self.luma_top_offset);
        put_u32(out, off::LUMA_BOT_OFFSET, self.luma_bot_offset);
        put_u32(out, off::LUMA_FRAME_OFFSET, self.luma_frame_offset);
        put_u32(out, off::CHROMA_TOP_OFFSET, self.chroma_top_offset);
        put_u32(out, off::CHROMA_BOT_OFFSET, self.chroma_bot_offset);
        put_u32(out, off::CHROMA_FRAME_OFFSET, self.chroma_frame_offset);
        put_u32(out, off::HIST_BUFFER_SIZE, self.hist_buffer_size);
        // byte 176, bits 0..7
        let flags = [
            self.mbaff_frame_flag,
            self.direct_8x8_inference_flag,
            self.weighted_pred_flag,
            self.constrained_intra_pred_flag,
            self.ref_pic_flag,
            self.field_pic_flag,
            self.bottom_field_flag,
            self.second_field,
        ];
        for (i, v) in flags.iter().enumerate() {
            set_bits(out, bit_at(off::FLAGS, i as u32), 1, *v);
        }
        // byte 177: log2_max_frame_num_minus4:4, chroma_format_idc:2,
        // pic_order_cnt_type:2
        set_bits(
            out,
            bit_at(off::LOG2_CHROMA_POC, 0),
            4,
            self.log2_max_frame_num_minus4,
        );
        set_bits(
            out,
            bit_at(off::LOG2_CHROMA_POC, 4),
            2,
            self.chroma_format_idc,
        );
        set_bits(
            out,
            bit_at(off::LOG2_CHROMA_POC, 6),
            2,
            self.pic_order_cnt_type,
        );
        // byte 178: pic_init_qp_minus26:6, chroma_qp_index_offset:5 (both signed)
        set_bits_signed(out, bit_at(off::QP_OFFSETS, 0), 6, self.pic_init_qp_minus26);
        set_bits_signed(
            out,
            bit_at(off::QP_OFFSETS, 6),
            5,
            self.chroma_qp_index_offset,
        );
        // byte 179 bits 3..7: second_chroma_qp_index_offset (signed)
        set_bits_signed(
            out,
            bit_at(off::SECOND_CHROMA_OFFSET, 3),
            5,
            self.second_chroma_qp_index_offset,
        );
        // byte 180: weighted_bipred_idc:2, CurrPicIdx:7, then CurrColIdx:5
        set_bits(
            out,
            bit_at(off::BIPRED_PIC_FRAME, 0),
            2,
            self.weighted_bipred_idc,
        );
        set_bits(out, bit_at(off::BIPRED_PIC_FRAME, 2), 7, self.curr_pic_idx);
        set_bits(out, bit_at(off::BIPRED_PIC_FRAME, 9), 5, self.curr_col_idx);
        set_bits(out, bit_at(off::BIPRED_PIC_FRAME, 14), 16, self.frame_num);
        set_bits(
            out,
            bit_at(off::BIPRED_PIC_FRAME, 30),
            1,
            self.frame_surfaces,
        );
        set_bits(
            out,
            bit_at(off::BIPRED_PIC_FRAME, 31),
            1,
            self.output_memory_layout,
        );
        put_u32(
            out,
            off::CURR_FIELD_ORDER_CNT,
            self.curr_field_order_cnt[0] as u32,
        );
        put_u32(
            out,
            off::CURR_FIELD_ORDER_CNT + 4,
            self.curr_field_order_cnt[1] as u32,
        );
        for (i, e) in self.dpb.iter().enumerate() {
            let mut buf = [0u8; DPB_ENTRY_BYTES];
            e.write_into(&mut buf);
            let at = off::DPB + i * DPB_ENTRY_BYTES;
            out[at..at + DPB_ENTRY_BYTES].copy_from_slice(&buf);
        }
        for m in 0..6 {
            for r in 0..4 {
                out[off::WEIGHT_SCALE + m * 16 + r * 4..off::WEIGHT_SCALE + m * 16 + r * 4 + 4]
                    .copy_from_slice(&self.weight_scale[m][r]);
            }
        }
        for m in 0..2 {
            for r in 0..8 {
                out[off::WEIGHT_SCALE_8X8 + m * 64 + r * 8
                    ..off::WEIGHT_SCALE_8X8 + m * 64 + r * 8 + 8]
                    .copy_from_slice(&self.weight_scale8x8[m][r]);
            }
        }
        set_bits(
            out,
            bit_at(off::LOSSELESS_FLAGS, 0),
            1,
            self.lossless_ipred8x8_filter_enable,
        );
        set_bits(
            out,
            bit_at(off::LOSSELESS_FLAGS, 1),
            1,
            self.qpprime_y_zero_transform_bypass_flag,
        );
    }

    /// Serialize to an owned buffer (convenience for tests and shims).
    pub fn to_bytes(&self) -> [u8; PIC_SETUP_BYTES] {
        let mut b = [0u8; PIC_SETUP_BYTES];
        self.write_into(&mut b);
        b
    }
}

// --- nvdec_h264_layout ------------------------------------------------------
/// C: `nvdec_h264_layout`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Layout {
    pub width_mbs: u32,
    pub height_mbs: u32,
    pub width: u32,
    pub height: u32,
    /// Block-linear luma plane pitch.
    pub pitch: u32,
    pub aligned_height: u32,
    pub luma_bytes: u32,
    pub surface_bytes: u32,
    pub coloc_frame_bytes: u32,
    pub coloc_bytes: u32,
    pub mbhist_bytes: u32,
    pub history_bytes: u32,
}

/// C: `nvdec_h264_layout_for`.
pub fn layout_for(sps: &Sps) -> Layout {
    let mut l = Layout::default();
    l.width_mbs = sps.pic_width_in_mbs as u32;
    l.height_mbs = sps.frame_height_in_mbs as u32;
    l.width = l.width_mbs * 16;
    l.height = l.height_mbs * 16;
    l.pitch = (l.width + 63) & !63u32; // whole GOBs
    l.aligned_height = (l.height + 31) & !31u32; // whole blocks for luma and chroma
    l.luma_bytes = l.pitch * l.aligned_height;
    l.surface_bytes = (l.luma_bytes + l.luma_bytes / 2 + 0xff) & !0xffu32;
    let hmbs2 = (l.height_mbs + 1) & !1u32;
    l.coloc_frame_bytes = (hmbs2 * l.width_mbs * 64 - 63 + 0xff) & !0xffu32;
    l.coloc_bytes = l.coloc_frame_bytes * NVDEC_H264_SURFACES as u32;
    l.mbhist_bytes = (l.width_mbs * 104 + 0xff) & !0xffu32;
    l.history_bytes = (l.width_mbs * 0x200 + 0x1100 + 0x1ff) & !0x1ffu32;
    l
}

impl H264Decoder {
    /// C: `fill_setup`.
    pub(crate) fn fill_setup(
        &self,
        s: &Sps,
        p: &Pps,
        sl: &Slice,
        cur: &H264Frame,
        o: &mut PicSetup,
    ) {
        let l = layout_for(s);
        *o = PicSetup::default();
        o.mbhist_buffer_size = l.mbhist_bytes;
        o.log2_max_pic_order_cnt_lsb_minus4 = if s.poc_type == 0 {
            s.log2_max_poc_lsb - 4
        } else {
            0
        };
        o.delta_pic_order_always_zero_flag = s.delta_pic_order_always_zero_flag;
        o.frame_mbs_only_flag = s.frame_mbs_only_flag;
        o.pic_width_in_mbs = s.pic_width_in_mbs;
        o.frame_height_in_mbs = s.frame_height_in_mbs;
        o.tile_format = 1; // KBL: desktop block linear (0 = Tegra TBL)
        o.gob_height = 0; // GOB_2
        o.entropy_coding_mode_flag = p.entropy_coding_mode_flag;
        o.pic_order_present_flag = p.bottom_field_pic_order_in_frame_present_flag;
        o.num_ref_idx_l0_active_minus1 = p.num_ref_idx_l0_default_active - 1;
        o.num_ref_idx_l1_active_minus1 = p.num_ref_idx_l1_default_active - 1;
        o.deblocking_filter_control_present_flag = p.deblocking_filter_control_present_flag;
        o.redundant_pic_cnt_present_flag = p.redundant_pic_cnt_present_flag;
        o.transform_8x8_mode_flag = p.transform_8x8_mode_flag;
        o.pitch_luma = l.pitch;
        o.pitch_chroma = l.pitch;
        o.hist_buffer_size = l.history_bytes / 256;
        o.mbaff_frame_flag = (s.mb_adaptive_frame_field_flag != 0 && sl.field_pic_flag == 0) as u32;
        o.direct_8x8_inference_flag = s.direct_8x8_inference_flag as u32;
        o.weighted_pred_flag = p.weighted_pred_flag as u32;
        o.constrained_intra_pred_flag = p.constrained_intra_pred_flag as u32;
        o.ref_pic_flag = (sl.nal_ref_idc != 0) as u32;
        o.field_pic_flag = sl.field_pic_flag as u32;
        o.bottom_field_flag = (sl.field_pic_flag != 0 && sl.bottom_field_flag != 0) as u32;
        o.second_field = self.cur_second as u32;
        o.log2_max_frame_num_minus4 = (s.log2_max_frame_num - 4) as u32;
        o.chroma_format_idc = s.chroma_format_idc as u32;
        o.pic_order_cnt_type = s.poc_type as u32;
        o.pic_init_qp_minus26 = p.pic_init_qp - 26;
        o.chroma_qp_index_offset = p.chroma_qp_index_offset;
        o.second_chroma_qp_index_offset = p.second_chroma_qp_index_offset;
        o.weighted_bipred_idc = p.weighted_bipred_idc as u32;
        o.curr_pic_idx = cur.surface as u32;
        o.curr_col_idx = cur.surface as u32;
        o.frame_num = sl.frame_num as u32;
        o.output_memory_layout = 0; // NV12
        // a field not decoded (yet) reads 0
        o.curr_field_order_cnt[0] = if cur.fields & 1 != 0 { cur.poc_top } else { 0 };
        o.curr_field_order_cnt[1] = if cur.fields & 2 != 0 {
            cur.poc_bottom
        } else {
            0
        };
        // every frame store with a reference field, incl. the current frame's
        // first field while its second field is decoded
        for f in self.fs.iter() {
            let is_ref = f.mark[0] != 0 || f.mark[1] != 0;
            if f.used == 0 || !is_ref || f.dpb_slot < 0 {
                continue;
            }
            let e = &mut o.dpb[f.dpb_slot as usize];
            let surf = if f.surface >= 0 {
                f.surface
            } else {
                cur.surface
            };
            e.index = surf as u32;
            e.col_idx = surf as u32;
            e.state = (f.mark[0] != 0) as u32 | (((f.mark[1] != 0) as u32) << 1);
            e.is_long_term = (f.mark[0] == 2 || f.mark[1] == 2) as u32;
            e.not_existing = (f.surface < 0) as u32;
            e.is_field = f.field_coded as u32;
            e.top_field_marking = f.mark[0] as u32; // 1 short, 2 long
            e.bottom_field_marking = f.mark[1] as u32;
            e.output_memory_layout = 0;
            e.field_order_cnt[0] = if f.fields & 1 != 0 {
                f.poc_top as u32
            } else {
                0
            };
            e.field_order_cnt[1] = if f.fields & 2 != 0 {
                f.poc_bottom as u32
            } else {
                0
            };
            e.frame_idx = if f.mark[0] == 2 || f.mark[1] == 2 {
                f.long_term_frame_idx
            } else {
                f.frame_num
            };
        }
        for m in 0..6 {
            for r in 0..4 {
                o.weight_scale[m][r].copy_from_slice(&p.scaling4[m][r * 4..r * 4 + 4]);
            }
        }
        for m in 0..2 {
            o.weight_scale8x8[m] = [
                [
                    p.scaling8[m][0],
                    p.scaling8[m][1],
                    p.scaling8[m][2],
                    p.scaling8[m][3],
                    p.scaling8[m][4],
                    p.scaling8[m][5],
                    p.scaling8[m][6],
                    p.scaling8[m][7],
                ],
                [
                    p.scaling8[m][8],
                    p.scaling8[m][9],
                    p.scaling8[m][10],
                    p.scaling8[m][11],
                    p.scaling8[m][12],
                    p.scaling8[m][13],
                    p.scaling8[m][14],
                    p.scaling8[m][15],
                ],
                [
                    p.scaling8[m][16],
                    p.scaling8[m][17],
                    p.scaling8[m][18],
                    p.scaling8[m][19],
                    p.scaling8[m][20],
                    p.scaling8[m][21],
                    p.scaling8[m][22],
                    p.scaling8[m][23],
                ],
                [
                    p.scaling8[m][24],
                    p.scaling8[m][25],
                    p.scaling8[m][26],
                    p.scaling8[m][27],
                    p.scaling8[m][28],
                    p.scaling8[m][29],
                    p.scaling8[m][30],
                    p.scaling8[m][31],
                ],
                [
                    p.scaling8[m][32],
                    p.scaling8[m][33],
                    p.scaling8[m][34],
                    p.scaling8[m][35],
                    p.scaling8[m][36],
                    p.scaling8[m][37],
                    p.scaling8[m][38],
                    p.scaling8[m][39],
                ],
                [
                    p.scaling8[m][40],
                    p.scaling8[m][41],
                    p.scaling8[m][42],
                    p.scaling8[m][43],
                    p.scaling8[m][44],
                    p.scaling8[m][45],
                    p.scaling8[m][46],
                    p.scaling8[m][47],
                ],
                [
                    p.scaling8[m][48],
                    p.scaling8[m][49],
                    p.scaling8[m][50],
                    p.scaling8[m][51],
                    p.scaling8[m][52],
                    p.scaling8[m][53],
                    p.scaling8[m][54],
                    p.scaling8[m][55],
                ],
                [
                    p.scaling8[m][56],
                    p.scaling8[m][57],
                    p.scaling8[m][58],
                    p.scaling8[m][59],
                    p.scaling8[m][60],
                    p.scaling8[m][61],
                    p.scaling8[m][62],
                    p.scaling8[m][63],
                ],
            ];
        }
        o.lossless_ipred8x8_filter_enable = 1;
        o.qpprime_y_zero_transform_bypass_flag = s.qpprime_y_zero_transform_bypass_flag as u32;
    }
}
