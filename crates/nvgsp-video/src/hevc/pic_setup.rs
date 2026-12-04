//! NVDEC HEVC picture setup (`nvdec_hevc_pic_s`), surface layout, scaling-list
//! and tile tables.
//!
//! Source: `nvdec/nvdec_hevc.c` `nvdec_hevc_layout_for` (lines 38-56),
//! `write_scaling` (101-114), `write_tiles` (116-133) and the setup half of
//! `nvdec_hevc_begin` (221-323); structure `nvdec_drv.h` lines 353-487.
//!
//! `sizeof(nvdec_hevc_pic_s)` is 276 bytes (`_Static_assert` in
//! `nvdec_hevc.c` checks it fits inside `NVDEC_IN_STATUS`); the offsets below
//! were measured with clang `-fdump-record-layouts` on the same header.

use crate::hevc::dpb::NVDEC_HEVC_SURFACES;
use crate::hevc::parse::{Pps, Scaling, Sps};
use crate::util::{bit_at, put_u16, put_u32, set_bits};

/// `sizeof(nvdec_hevc_pic_s)`.
pub const PIC_SETUP_BYTES: usize = 276;
/// Bytes of the scaling-list table (`NVDEC_HEVC_IN_SCALING` region).
pub const SCALING_BYTES: usize = 1008;
/// Bytes of the tile table (`NVDEC_HEVC_IN_TILES` region).
pub const TILES_BYTES: usize = 0x900;

/// C: `nvdec_hevc_layout`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Layout {
    /// Coded size (`pic_*_in_luma_samples`).
    pub width: u32,
    pub height: u32,
    /// 1, or 2 for 10-bit (16-bit words); the pitch is in bytes.
    pub bytes_per_sample: u32,
    /// Block-linear luma plane, height to 64.
    pub pitch: u32,
    pub aligned_height: u32,
    pub luma_bytes: u32,
    pub surface_bytes: u32,
    pub coloc_frame_bytes: u32,
    pub coloc_bytes: u32,
    pub filter_bytes: u32,
    pub sao_offset: u32,
    pub bsd_offset: u32,
}

/// C: `nvdec_hevc_layout_for`.
pub fn layout_for(s: &Sps) -> Layout {
    let mut l = Layout::default();
    l.width = s.width as u32;
    l.height = s.height as u32;
    l.bytes_per_sample = if s.bit_depth_luma > 8 { 2 } else { 1 };
    let w64 = (l.width + 63) & !63u32;
    let h64 = (l.height + 63) & !63u32;
    // whole GOBs; framestride (samples) stays a multiple of 64
    l.pitch = w64 * l.bytes_per_sample;
    l.aligned_height = h64; // whole CTBs; chroma rows stay whole 16-row blocks
    l.luma_bytes = l.pitch * l.aligned_height;
    l.surface_bytes = (l.luma_bytes + l.luma_bytes / 2 + 0xff) & !0xffu32;
    l.coloc_frame_bytes = (w64 * h64 / 16 + 0xff) & !0xffu32; // MVs of one picture
    l.coloc_bytes = l.coloc_frame_bytes * (NVDEC_HEVC_SURFACES as u32 + 1);
    // deblock | SAO | BSD control. The pixel line buffers are sized for 8-bit;
    // 10-bit scales them by the sample size (the C comment marks this as an
    // over-allocation, not a measured value).
    let bps = l.bytes_per_sample;
    l.sao_offset = 480 * bps * h64;
    l.bsd_offset = (480 + 3840) * bps * h64;
    l.filter_bytes = l.bsd_offset + 60 * h64;
    l
}

/// C: `write_scaling` — `GIP_ASIC_SCALING_LIST_SIZE`: 6 + 2 DC, 8 pad, 6x16,
/// 6x64, 6x64, 2x64 (raster).
pub fn write_scaling(sc: &Scaling, o: &mut [u8]) {
    let o = &mut o[..SCALING_BYTES];
    o.fill(0);
    for m in 0..6 {
        o[m] = sc.dc16x16[m];
    }
    o[6] = sc.dc32x32[0];
    o[7] = sc.dc32x32[3];
    for m in 0..6 {
        o[16 + m * 16..16 + m * 16 + 16].copy_from_slice(&sc.list4x4[m]);
        o[112 + m * 64..112 + m * 64 + 64].copy_from_slice(&sc.list8x8[m]);
        o[496 + m * 64..496 + m * 64 + 64].copy_from_slice(&sc.list16x16[m]);
    }
    o[880..944].copy_from_slice(&sc.list32x32[0]);
    o[944..1008].copy_from_slice(&sc.list32x32[3]);
}

/// C: `write_tiles`.
pub fn write_tiles(p: &Pps, s: &Sps, out: &mut [u8]) {
    let out = &mut out[..TILES_BYTES];
    out.fill(0);
    let mut put = |index: usize, v: u16| {
        put_u16(out, index * 2, v);
    };
    for r in 0..p.num_tile_rows as usize {
        for c in 0..p.num_tile_columns as usize {
            let at = 2 * (r * p.num_tile_columns as usize + c);
            put(at, p.column_width[c] as u16);
            put(at + 1, p.row_height[r] as u16);
        }
    }
    if p.tiles_enabled_flag == 0 {
        return;
    }
    // Tile boundary table layout (u16 at 0x700: column ends then row ends, in
    // 16-sample units) comes from the Tegra hwaccel and is untested here; the C
    // code carries the same caveat.
    let shift = s.log2_max_cb - 4;
    let mut at = 0x380usize;
    let mut sum: i32 = 0;
    for c in 0..p.num_tile_columns as usize {
        sum += p.column_width[c];
        let v = (sum << shift) as u16;
        put(at, v);
        at += 1;
    }
    sum = 0;
    for r in 0..p.num_tile_rows as usize {
        sum += p.row_height[r];
        let v = (sum << shift) as u16;
        put(at, v);
        at += 1;
    }
}

/// Byte offsets inside `nvdec_hevc_pic_s` (measured LP64 layout).
pub mod off {
    pub const STREAM_LEN: usize = 48;
    pub const GPTIMER_TIMEOUT: usize = 60;
    pub const TILE_FORMAT: usize = 64;
    pub const SW_START_CODE_E: usize = 65;
    pub const DISP_OUTPUT_MODE: usize = 66;
    pub const FRAMESTRIDE: usize = 68;
    pub const COL_MV_BUFFER_SIZE: usize = 76;
    pub const SAO_BUFFER_OFFSET: usize = 80;
    pub const BSD_CTRL_OFFSET: usize = 84;
    pub const PIC_WIDTH: usize = 88;
    pub const PIC_HEIGHT: usize = 90;
    /// 92..100: chroma/depth/log2 sizes and the flag cluster.
    pub const FORMAT_AND_DEPTH: usize = 92;
    pub const FLAGS_0: usize = 96;
    pub const FLAGS_1: usize = 97;
    pub const PCM_LOG2: usize = 98;
    pub const FLAGS_2: usize = 99;
    pub const PPS_FLAGS_0: usize = 100;
    pub const PPS_FLAGS_1: usize = 101;
    pub const PPS_FLAGS_2: usize = 102;
    pub const PPS_FLAGS_3: usize = 103;
    pub const CB_QP: usize = 104;
    pub const CR_QP: usize = 105;
    pub const BETA: usize = 106;
    pub const TC: usize = 107;
    pub const TILE_FLAGS: usize = 108;
    pub const TILE_ROWS: usize = 109;
    pub const FILTER_FLAGS: usize = 110;
    pub const SLICE_HDR_EXT: usize = 111;
    pub const NUM_REF_FRAMES: usize = 112;
    pub const LONGTERMFLAG: usize = 114;
    pub const INIT_REF_LIST_L0: usize = 116;
    pub const INIT_REF_LIST_L1: usize = 132;
    pub const REF_DIFF_POC: usize = 148;
    pub const IDR_FLAG: usize = 180;
    pub const RAP_FLAG: usize = 181;
    pub const CURR_PIC_IDX: usize = 182;
    pub const PATTERN_ID: usize = 183;
    pub const SW_HDR_SKIP_LENGTH: usize = 184;
    pub const ECDMA_CFG: usize = 188;
    pub const DXVA_FLAGS: usize = 212;
    pub const NUM_LT_SPS_BITS: usize = 213;
    pub const NUM_DELTA_POCS: usize = 214;
    pub const LT_FLAGS: usize = 215;
    pub const NUM_BITS_STRPS_SLICE: usize = 216;
    pub const V1: usize = 220;
    pub const V2: usize = 252;
    pub const V3: usize = 256;
    pub const SSM: usize = 264;
}

/// C: `nvdec_hevc_pic_s`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PicSetup {
    pub stream_len: u32,
    /// 0 (default) or the gptimer cycle count; C leaves 0.
    pub gptimer_timeout_value: u32,
    /// 0 TBL, 1 KBL, 2 tile 16x16.
    pub tileformat: u32,
    /// 0 GOB_2, 1 GOB_4, ...
    pub gob_height: u32,
    /// 0: no start codes, 1: start codes present.
    pub sw_start_code_e: u32,
    /// 0 Rec.709 8 bit, 1 Rec.709 10 bit, 2 10->8, 3 2020 10->8.
    pub disp_output_mode: u32,
    pub framestride: [u32; 2],
    /// In 256-byte units.
    pub col_mv_buffer_size: u32,
    pub hevc_sao_buffer_offset: u32,
    pub hevc_bsd_ctrl_offset: u32,
    pub pic_width_in_luma_samples: u16,
    pub pic_height_in_luma_samples: u16,
    pub chroma_format_idc: u32,
    pub bit_depth_luma: u32,
    pub bit_depth_chroma: u32,
    pub log2_min_luma_coding_block_size: u32,
    pub log2_max_luma_coding_block_size: u32,
    pub log2_min_transform_block_size: u32,
    pub log2_max_transform_block_size: u32,
    pub max_transform_hierarchy_depth_inter: u32,
    pub max_transform_hierarchy_depth_intra: u32,
    pub scaling_list_enable: u32,
    pub amp_enable_flag: u32,
    pub sample_adaptive_offset_enabled_flag: u32,
    pub pcm_enabled_flag: u32,
    pub pcm_sample_bit_depth_luma: u32,
    pub pcm_sample_bit_depth_chroma: u32,
    pub log2_min_pcm_luma_coding_block_size: u32,
    pub log2_max_pcm_luma_coding_block_size: u32,
    pub pcm_loop_filter_disabled_flag: u32,
    pub sps_temporal_mvp_enabled_flag: u32,
    pub strong_intra_smoothing_enabled_flag: u32,
    pub dependent_slice_segments_enabled_flag: u32,
    pub output_flag_present_flag: u32,
    pub num_extra_slice_header_bits: u32,
    pub sign_data_hiding_enabled_flag: u32,
    pub cabac_init_present_flag: u32,
    pub num_ref_idx_l0_default_active: u32,
    pub num_ref_idx_l1_default_active: u32,
    /// `26 + init_qp_minus26 + 6 * (bit_depth_luma - 8)`.
    pub init_qp: u32,
    pub constrained_intra_pred_flag: u32,
    pub transform_skip_enabled_flag: u32,
    pub cu_qp_delta_enabled_flag: u32,
    pub diff_cu_qp_delta_depth: u32,
    pub pps_cb_qp_offset: i8,
    pub pps_cr_qp_offset: i8,
    pub pps_beta_offset: i8,
    pub pps_tc_offset: i8,
    pub pps_slice_chroma_qp_offsets_present_flag: u32,
    pub weighted_pred_flag: u32,
    pub weighted_bipred_flag: u32,
    pub transquant_bypass_enabled_flag: u32,
    pub tiles_enabled_flag: u32,
    pub entropy_coding_sync_enabled_flag: u32,
    pub num_tile_columns: u32,
    pub num_tile_rows: u32,
    pub loop_filter_across_tiles_enabled_flag: u32,
    pub loop_filter_across_slices_enabled_flag: u32,
    pub deblocking_filter_control_present_flag: u32,
    pub deblocking_filter_override_enabled_flag: u32,
    pub pps_deblocking_filter_disabled_flag: u32,
    pub lists_modification_present_flag: u32,
    pub log2_parallel_merge_level: u32,
    pub slice_segment_header_extension_present_flag: u32,
    pub num_ref_frames: u8,
    /// bit 15 for picidx 0, bit 14 for picidx 1, ...
    pub longtermflag: u16,
    pub initreflistidxl0: [u8; 16],
    pub initreflistidxl1: [u8; 16],
    /// POC difference between current and reference pictures [-128, 127].
    pub ref_diff_pic_order_cnts: [i16; 16],
    pub idr_picture_flag: u8,
    pub rap_picture_flag: u8,
    pub curr_pic_idx: u8,
    pub pattern_id: u8,
    /// Bits of `reference picture initial related syntax elements` in the slice
    /// header that the firmware skips.
    pub sw_hdr_skip_length: u16,
    pub separate_colour_plane_flag: u32,
    pub log2_max_pic_order_cnt_lsb_minus4: u32,
    pub num_short_term_ref_pic_sets: u32,
    pub num_long_term_ref_pics_sps: u32,
    pub long_term_ref_pics_present_flag: u32,
    /// C leaves 0.
    pub num_bits_short_term_ref_pics_in_slice: u32,
}

impl Default for PicSetup {
    fn default() -> Self {
        Self {
            stream_len: 0,
            gptimer_timeout_value: 0,
            tileformat: 0,
            gob_height: 0,
            sw_start_code_e: 0,
            disp_output_mode: 0,
            framestride: [0; 2],
            col_mv_buffer_size: 0,
            hevc_sao_buffer_offset: 0,
            hevc_bsd_ctrl_offset: 0,
            pic_width_in_luma_samples: 0,
            pic_height_in_luma_samples: 0,
            chroma_format_idc: 0,
            bit_depth_luma: 0,
            bit_depth_chroma: 0,
            log2_min_luma_coding_block_size: 0,
            log2_max_luma_coding_block_size: 0,
            log2_min_transform_block_size: 0,
            log2_max_transform_block_size: 0,
            max_transform_hierarchy_depth_inter: 0,
            max_transform_hierarchy_depth_intra: 0,
            scaling_list_enable: 0,
            amp_enable_flag: 0,
            sample_adaptive_offset_enabled_flag: 0,
            pcm_enabled_flag: 0,
            pcm_sample_bit_depth_luma: 0,
            pcm_sample_bit_depth_chroma: 0,
            log2_min_pcm_luma_coding_block_size: 0,
            log2_max_pcm_luma_coding_block_size: 0,
            pcm_loop_filter_disabled_flag: 0,
            sps_temporal_mvp_enabled_flag: 0,
            strong_intra_smoothing_enabled_flag: 0,
            dependent_slice_segments_enabled_flag: 0,
            output_flag_present_flag: 0,
            num_extra_slice_header_bits: 0,
            sign_data_hiding_enabled_flag: 0,
            cabac_init_present_flag: 0,
            num_ref_idx_l0_default_active: 0,
            num_ref_idx_l1_default_active: 0,
            init_qp: 0,
            constrained_intra_pred_flag: 0,
            transform_skip_enabled_flag: 0,
            cu_qp_delta_enabled_flag: 0,
            diff_cu_qp_delta_depth: 0,
            pps_cb_qp_offset: 0,
            pps_cr_qp_offset: 0,
            pps_beta_offset: 0,
            pps_tc_offset: 0,
            pps_slice_chroma_qp_offsets_present_flag: 0,
            weighted_pred_flag: 0,
            weighted_bipred_flag: 0,
            transquant_bypass_enabled_flag: 0,
            tiles_enabled_flag: 0,
            entropy_coding_sync_enabled_flag: 0,
            num_tile_columns: 0,
            num_tile_rows: 0,
            loop_filter_across_tiles_enabled_flag: 0,
            loop_filter_across_slices_enabled_flag: 0,
            deblocking_filter_control_present_flag: 0,
            deblocking_filter_override_enabled_flag: 0,
            pps_deblocking_filter_disabled_flag: 0,
            lists_modification_present_flag: 0,
            log2_parallel_merge_level: 0,
            slice_segment_header_extension_present_flag: 0,
            num_ref_frames: 0,
            longtermflag: 0,
            initreflistidxl0: [0; 16],
            initreflistidxl1: [0; 16],
            ref_diff_pic_order_cnts: [0; 16],
            idr_picture_flag: 0,
            rap_picture_flag: 0,
            curr_pic_idx: 0,
            pattern_id: 0,
            sw_hdr_skip_length: 0,
            separate_colour_plane_flag: 0,
            log2_max_pic_order_cnt_lsb_minus4: 0,
            num_short_term_ref_pic_sets: 0,
            num_long_term_ref_pics_sps: 0,
            long_term_ref_pics_present_flag: 0,
            num_bits_short_term_ref_pics_in_slice: 0,
        }
    }
}

impl PicSetup {
    /// Serialize into the 276-byte buffer the engine reads.
    pub fn write_into(&self, out: &mut [u8; PIC_SETUP_BYTES]) {
        *out = [0u8; PIC_SETUP_BYTES];
        put_u32(out, off::STREAM_LEN, self.stream_len);
        put_u32(out, off::GPTIMER_TIMEOUT, self.gptimer_timeout_value);
        set_bits(out, bit_at(off::TILE_FORMAT, 0), 2, self.tileformat);
        set_bits(out, bit_at(off::TILE_FORMAT, 2), 3, self.gob_height);
        out[off::SW_START_CODE_E] = self.sw_start_code_e as u8;
        out[off::DISP_OUTPUT_MODE] = self.disp_output_mode as u8;
        put_u32(out, off::FRAMESTRIDE, self.framestride[0]);
        put_u32(out, off::FRAMESTRIDE + 4, self.framestride[1]);
        put_u32(out, off::COL_MV_BUFFER_SIZE, self.col_mv_buffer_size);
        put_u32(out, off::SAO_BUFFER_OFFSET, self.hevc_sao_buffer_offset);
        put_u32(out, off::BSD_CTRL_OFFSET, self.hevc_bsd_ctrl_offset);
        put_u16(out, off::PIC_WIDTH, self.pic_width_in_luma_samples);
        put_u16(out, off::PIC_HEIGHT, self.pic_height_in_luma_samples);
        set_bits(
            out,
            bit_at(off::FORMAT_AND_DEPTH, 0),
            4,
            self.chroma_format_idc,
        );
        set_bits(
            out,
            bit_at(off::FORMAT_AND_DEPTH, 4),
            4,
            self.bit_depth_luma,
        );
        set_bits(
            out,
            bit_at(off::FORMAT_AND_DEPTH + 1, 0),
            4,
            self.bit_depth_chroma,
        );
        set_bits(
            out,
            bit_at(off::FORMAT_AND_DEPTH + 1, 4),
            4,
            self.log2_min_luma_coding_block_size,
        );
        set_bits(
            out,
            bit_at(off::FORMAT_AND_DEPTH + 2, 0),
            4,
            self.log2_max_luma_coding_block_size,
        );
        set_bits(
            out,
            bit_at(off::FORMAT_AND_DEPTH + 2, 4),
            4,
            self.log2_min_transform_block_size,
        );
        set_bits(
            out,
            bit_at(off::FORMAT_AND_DEPTH + 3, 0),
            4,
            self.log2_max_transform_block_size,
        );
        set_bits(
            out,
            bit_at(off::FLAGS_0, 0),
            3,
            self.max_transform_hierarchy_depth_inter,
        );
        set_bits(
            out,
            bit_at(off::FLAGS_0, 3),
            3,
            self.max_transform_hierarchy_depth_intra,
        );
        set_bits(out, bit_at(off::FLAGS_0, 6), 1, self.scaling_list_enable);
        set_bits(out, bit_at(off::FLAGS_0, 7), 1, self.amp_enable_flag);
        set_bits(
            out,
            bit_at(off::FLAGS_1, 0),
            1,
            self.sample_adaptive_offset_enabled_flag,
        );
        set_bits(out, bit_at(off::FLAGS_1, 1), 1, self.pcm_enabled_flag);
        set_bits(
            out,
            bit_at(off::FLAGS_1, 2),
            4,
            self.pcm_sample_bit_depth_luma,
        );
        set_bits(
            out,
            bit_at(off::FLAGS_1, 6),
            4,
            self.pcm_sample_bit_depth_chroma,
        );
        set_bits(
            out,
            bit_at(off::PCM_LOG2, 2),
            4,
            self.log2_min_pcm_luma_coding_block_size,
        );
        set_bits(
            out,
            bit_at(off::PCM_LOG2, 6),
            4,
            self.log2_max_pcm_luma_coding_block_size,
        );
        set_bits(
            out,
            bit_at(off::FLAGS_2, 2),
            1,
            self.pcm_loop_filter_disabled_flag,
        );
        set_bits(
            out,
            bit_at(off::FLAGS_2, 3),
            1,
            self.sps_temporal_mvp_enabled_flag,
        );
        set_bits(
            out,
            bit_at(off::FLAGS_2, 4),
            1,
            self.strong_intra_smoothing_enabled_flag,
        );
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_0, 0),
            1,
            self.dependent_slice_segments_enabled_flag,
        );
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_0, 1),
            1,
            self.output_flag_present_flag,
        );
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_0, 2),
            3,
            self.num_extra_slice_header_bits,
        );
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_0, 5),
            1,
            self.sign_data_hiding_enabled_flag,
        );
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_0, 6),
            1,
            self.cabac_init_present_flag,
        );
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_0, 7),
            4,
            self.num_ref_idx_l0_default_active,
        );
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_1, 3),
            4,
            self.num_ref_idx_l1_default_active,
        );
        set_bits(out, bit_at(off::PPS_FLAGS_1, 7), 7, self.init_qp);
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_2, 6),
            1,
            self.constrained_intra_pred_flag,
        );
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_2, 7),
            1,
            self.transform_skip_enabled_flag,
        );
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_3, 0),
            1,
            self.cu_qp_delta_enabled_flag,
        );
        set_bits(
            out,
            bit_at(off::PPS_FLAGS_3, 1),
            2,
            self.diff_cu_qp_delta_depth,
        );
        out[off::CB_QP] = self.pps_cb_qp_offset as u8;
        out[off::CR_QP] = self.pps_cr_qp_offset as u8;
        out[off::BETA] = self.pps_beta_offset as u8;
        out[off::TC] = self.pps_tc_offset as u8;
        set_bits(
            out,
            bit_at(off::TILE_FLAGS, 0),
            1,
            self.pps_slice_chroma_qp_offsets_present_flag,
        );
        set_bits(out, bit_at(off::TILE_FLAGS, 1), 1, self.weighted_pred_flag);
        set_bits(
            out,
            bit_at(off::TILE_FLAGS, 2),
            1,
            self.weighted_bipred_flag,
        );
        set_bits(
            out,
            bit_at(off::TILE_FLAGS, 3),
            1,
            self.transquant_bypass_enabled_flag,
        );
        set_bits(out, bit_at(off::TILE_FLAGS, 4), 1, self.tiles_enabled_flag);
        set_bits(
            out,
            bit_at(off::TILE_FLAGS, 5),
            1,
            self.entropy_coding_sync_enabled_flag,
        );
        set_bits(out, bit_at(off::TILE_FLAGS, 6), 5, self.num_tile_columns);
        set_bits(out, bit_at(off::TILE_ROWS, 3), 5, self.num_tile_rows);
        set_bits(
            out,
            bit_at(off::FILTER_FLAGS, 0),
            1,
            self.loop_filter_across_tiles_enabled_flag,
        );
        set_bits(
            out,
            bit_at(off::FILTER_FLAGS, 1),
            1,
            self.loop_filter_across_slices_enabled_flag,
        );
        set_bits(
            out,
            bit_at(off::FILTER_FLAGS, 2),
            1,
            self.deblocking_filter_control_present_flag,
        );
        set_bits(
            out,
            bit_at(off::FILTER_FLAGS, 3),
            1,
            self.deblocking_filter_override_enabled_flag,
        );
        set_bits(
            out,
            bit_at(off::FILTER_FLAGS, 4),
            1,
            self.pps_deblocking_filter_disabled_flag,
        );
        set_bits(
            out,
            bit_at(off::FILTER_FLAGS, 5),
            1,
            self.lists_modification_present_flag,
        );
        set_bits(
            out,
            bit_at(off::FILTER_FLAGS, 6),
            3,
            self.log2_parallel_merge_level,
        );
        set_bits(
            out,
            bit_at(off::SLICE_HDR_EXT, 1),
            1,
            self.slice_segment_header_extension_present_flag,
        );
        out[off::NUM_REF_FRAMES] = self.num_ref_frames;
        put_u16(out, off::LONGTERMFLAG, self.longtermflag);
        out[off::INIT_REF_LIST_L0..off::INIT_REF_LIST_L0 + 16]
            .copy_from_slice(&self.initreflistidxl0);
        out[off::INIT_REF_LIST_L1..off::INIT_REF_LIST_L1 + 16]
            .copy_from_slice(&self.initreflistidxl1);
        for i in 0..16 {
            put_u16(
                out,
                off::REF_DIFF_POC + i * 2,
                self.ref_diff_pic_order_cnts[i] as u16,
            );
        }
        out[off::IDR_FLAG] = self.idr_picture_flag;
        out[off::RAP_FLAG] = self.rap_picture_flag;
        out[off::CURR_PIC_IDX] = self.curr_pic_idx;
        out[off::PATTERN_ID] = self.pattern_id;
        put_u16(out, off::SW_HDR_SKIP_LENGTH, self.sw_hdr_skip_length);
        set_bits(
            out,
            bit_at(off::DXVA_FLAGS, 0),
            1,
            self.separate_colour_plane_flag,
        );
        set_bits(
            out,
            bit_at(off::DXVA_FLAGS, 1),
            4,
            self.log2_max_pic_order_cnt_lsb_minus4,
        );
        set_bits(
            out,
            bit_at(off::DXVA_FLAGS, 5),
            7,
            self.num_short_term_ref_pic_sets,
        );
        set_bits(
            out,
            bit_at(off::NUM_LT_SPS_BITS, 4),
            6,
            self.num_long_term_ref_pics_sps,
        );
        set_bits(
            out,
            bit_at(off::LT_FLAGS, 3),
            1,
            self.long_term_ref_pics_present_flag,
        );
        put_u32(
            out,
            off::NUM_BITS_STRPS_SLICE,
            self.num_bits_short_term_ref_pics_in_slice,
        );
        // v1/v2/v3/ssm stay zero: main10-444 extensions, MV-HEVC and slice-level
        // decoding are not used by this driver (C memset 0 and never sets them).
    }

    /// Serialize to an owned buffer (convenience for tests and shims).
    pub fn to_bytes(&self) -> [u8; PIC_SETUP_BYTES] {
        let mut b = [0u8; PIC_SETUP_BYTES];
        self.write_into(&mut b);
        b
    }
}
