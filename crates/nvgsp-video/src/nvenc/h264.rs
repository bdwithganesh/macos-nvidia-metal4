//! NVIDIA NVENC (NVC9B7) H.264 bring-up: layout, picture setup, NV12 surface
//! packing, SPS/PPS headers, method stream and status decoding.
//!
//! One-for-one port of `nvenc/nvenc_h264.c` with the structures of
//! `nvenc/nvenc_drv.h` (NVENC 8.2, `NV_NVENC_DRV_MAGIC_VALUE 0xC9B70006`).
//! Scope matches the C file: progressive NV12, constant QP, one IDR slice per
//! frame.
//!
//! Byte offsets of the 512-byte `nvenc_h264_drv_pic_setup_s` and of the
//! per-slice/ME/MD/quant/pred-weight blocks were measured with clang
//! `-target x86_64-apple-darwin -fdump-record-layouts` (the LP64 ABI the
//! `_Static_assert`s in `nvenc_h264.c` assert: 512/128/192/128/192, status 128,
//! setup <= 2048). `tests/nvenc_golden.rs` compares the whole serialized setup
//! against the C implementation.

use crate::bits::BitWriter;
use crate::error::{Error, Result};
use crate::util::{bit_at, put_u16, put_u32, set_bits, set_bits_signed};

/// C: `NVENC_CLASS`.
pub const CLASS: u32 = 0xc9b7;
/// C: `NVENC_SETUP_BYTES`.
pub const SETUP_BUFFER_BYTES: usize = 2048;
/// C: `NVENC_STATUS_BYTES`.
pub const STATUS_BUFFER_BYTES: usize = 4096;
/// C: `NVENC_SEM_OFFSET`.
pub const SEM_OFFSET: usize = 2048;
/// `sizeof(nvenc_h264_drv_pic_setup_s)`.
pub const PIC_SETUP_BYTES: usize = 512;
/// `sizeof(nvenc_pic_stat_s)`.
pub const PIC_STAT_BYTES: usize = 128;
/// `sizeof(nvenc_slice_stat_s)`.
pub const SLICE_STAT_BYTES: usize = 16;
/// `sizeof(nvenc_h264_coloc_mb_s)`.
pub const COLOC_MB_BYTES: usize = 64;
/// `H264_HIST_BLOCK_SIZE`.
pub const H264_HIST_BLOCK_SIZE: u32 = 224;
/// `NV_NVENC_DRV_MAGIC_VALUE` (NVENC 8.2).
pub const MAGIC: u32 = 0xC9B7_0006;

/// Offsets of the sub-structures inside `nvenc_h264_setup` (and therefore the
/// values `pic_control.*_control_offset` carry).
pub const SLICE_OFF: u32 = 512;
pub const ME_OFF: u32 = 640;
pub const MD_OFF: u32 = 832;
pub const QUANT_OFF: u32 = 960;
pub const WP_OFF: u32 = 1152;
/// Bytes `setup_init` fills (the three sub-structures are 1604 B in total).
pub const SETUP_BYTES: usize = 1604;

/// Bytes `push` writes at most (`2 * 13 + 2 * 4 + 2 * 2 + 2 + 4` M-pairs).
pub const PUSH_MAX_WORDS: usize = 2 * 26;

/// Optional "drop doubtful writes" hook (C: `nvenc_h264_push_skip`, a global).
///
/// The C file documents the bits as a bring-up hook: 1 = 0x740..0x74c,
/// 2 = ctrl bit 14, 4 = 0x204 watchdog, 8 = ctrl GPTIMER bit 12, 16 = no
/// mepred, 32 = mepred out only, 64 = mepred in only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PushSkip(pub u32);

impl PushSkip {
    pub const DROP_0740: u32 = 1;
    pub const DROP_CTRL_BIT14: u32 = 2;
    pub const DROP_WATCHDOG: u32 = 4;
    pub const DROP_GPTIMER: u32 = 8;
    pub const NO_MEPRED: u32 = 16;
    pub const MEPRED_OUT_ONLY: u32 = 32;
    pub const MEPRED_IN_ONLY: u32 = 64;

    #[inline]
    fn has(self, bit: u32) -> bool {
        self.0 & bit != 0
    }
}

/// C: `nvenc_h264_config`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub width: u32,
    pub height: u32,
    pub qp: u32,
    pub fps: u32,
    /// 1 = force IPCM macroblocks.
    pub ipcm: u32,
    /// Block-linear block height in GOBs (0..5).
    pub block_height: u32,
}

/// C: `nvenc_h264_layout`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Layout {
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub padded_width: u32,
    pub padded_height: u32,
    pub block_height: u32,
    pub luma_bytes: u32,
    pub surface_bytes: u32,
    pub bitstream_bytes: u32,
    pub history_bytes: u32,
    pub coloc_bytes: u32,
}

#[inline]
const fn align_up(n: u32, a: u32) -> u32 {
    (n + a - 1) & !(a - 1)
}

/// C: `nvenc_h264_layout_init`.
pub fn layout_init(c: &Config) -> Result<Layout> {
    if c.width < 16
        || c.height < 16
        || c.width > 4096
        || c.height > 4096
        || ((c.width | c.height) & 1) != 0
        || c.qp > 51
        || c.fps == 0
        || c.fps > 60
        || c.ipcm > 1
        || c.block_height > 5
    {
        return Err(Error::Param);
    }
    let mut l = Layout::default();
    l.width = c.width;
    l.height = c.height;
    l.padded_width = align_up(c.width, 16);
    l.padded_height = align_up(c.height, 16);
    l.pitch = align_up(c.width, 64);
    l.block_height = c.block_height;
    let rows = 8u32 << c.block_height;
    l.luma_bytes = l.pitch * align_up(l.padded_height, rows);
    l.surface_bytes = l.luma_bytes + l.pitch * align_up(l.padded_height / 2, rows);
    let mbs = (l.padded_width / 16) * (l.padded_height / 16);
    if mbs > 36864 || mbs as u64 * c.fps as u64 > 2073600 {
        return Err(Error::Param); // Level 5.2
    }
    // IPCM is 384 bytes/MB. Leave room for headers and emulation prevention.
    l.bitstream_bytes = align_up(mbs * 768 + 4096, 4096);
    // H264_HIST_BLOCK_SIZE 224 (HIST_BLOCK_SIZE 192 and the 128 in the 2.3
    // text are older); bigger is safe.
    l.history_bytes = align_up((l.padded_width / 16 + 16) * H264_HIST_BLOCK_SIZE, 4096);
    l.coloc_bytes = align_up(mbs * COLOC_MB_BYTES as u32, 4096);
    Ok(l)
}

// --- nvenc_h264_surface_cfg_s (32 bytes) ------------------------------------
/// C: `nvenc_h264_surface_cfg_s`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SurfaceCfg {
    pub frame_width_minus1: u16,
    pub frame_height_minus1: u16,
    pub sfc_pitch: u16,
    pub sfc_pitch_chroma: u16,
    pub luma_top_frm_offset: u32,
    pub luma_bot_offset: u32,
    pub chroma_top_frm_offset: u32,
    pub chroma_bot_offset: u32,
    pub block_height: u32,
    pub tiled_16x16: u32,
    pub memory_mode: u32,
    pub nv21_enable: u32,
    pub input_bl_mode: u32,
}

/// C: `surface`.
pub fn surface(l: &Layout, tiled: bool) -> SurfaceCfg {
    SurfaceCfg {
        frame_width_minus1: (l.width - 1) as u16,
        frame_height_minus1: (l.height - 1) as u16,
        sfc_pitch: l.pitch as u16,
        sfc_pitch_chroma: l.pitch as u16,
        chroma_top_frm_offset: l.luma_bytes >> 8,
        block_height: l.block_height,
        tiled_16x16: tiled as u32,
        ..Default::default()
    }
}

fn write_surface_cfg(out: &mut [u8], base: usize, s: &SurfaceCfg) {
    put_u16(out, base, s.frame_width_minus1);
    put_u16(out, base + 2, s.frame_height_minus1);
    put_u16(out, base + 4, s.sfc_pitch);
    put_u16(out, base + 6, s.sfc_pitch_chroma);
    put_u16(out, base + 8, 0); // sfc_trans_mode
    put_u16(out, base + 10, 0); // reserved2
    put_u32(out, base + 12, s.luma_top_frm_offset);
    put_u32(out, base + 16, s.luma_bot_offset);
    put_u32(out, base + 20, s.chroma_top_frm_offset);
    put_u32(out, base + 24, s.chroma_bot_offset);
    // 32-bit bit-field block at +28
    let b = (base + 28) * 8;
    set_bits(out, b, 7, s.block_height);
    set_bits(out, b + 7, 1, s.tiled_16x16);
    set_bits(out, b + 8, 2, s.memory_mode);
    set_bits(out, b + 10, 1, s.nv21_enable);
    set_bits(out, b + 11, 2, s.input_bl_mode);
}

/// C: `nvenc_h264_sps_data_s` (4 bytes).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpsData {
    pub profile_idc: u32,
    pub level_idc: u32,
    pub chroma_format_idc: u32,
    pub pic_order_cnt_type: u32,
    pub log2_max_frame_num_minus4: u32,
    pub log2_max_pic_order_cnt_lsb_minus4: u32,
    pub frame_mbs_only: u32,
    pub stereo_mvc_enable: u32,
    pub separate_colour_plane_flag: u32,
    pub lossless_qpprime_flag: u32,
}

fn write_sps_data(out: &mut [u8], base: usize, s: &SpsData) {
    let b = base * 8;
    set_bits(out, b, 8, s.profile_idc);
    set_bits(out, b + 8, 8, s.level_idc);
    set_bits(out, b + 16, 2, s.chroma_format_idc);
    set_bits(out, b + 18, 2, s.pic_order_cnt_type);
    set_bits(out, b + 20, 4, s.log2_max_frame_num_minus4);
    set_bits(out, b + 24, 4, s.log2_max_pic_order_cnt_lsb_minus4);
    set_bits(out, b + 28, 1, s.frame_mbs_only);
    set_bits(out, b + 29, 1, s.stereo_mvc_enable);
    set_bits(out, b + 30, 1, s.separate_colour_plane_flag);
    set_bits(out, b + 31, 1, s.lossless_qpprime_flag);
}

/// C: `nvenc_h264_pps_data_s` (8 bytes).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PpsData {
    pub pic_param_set_id: u32,
    pub entropy_coding_mode_flag: u32,
    pub num_ref_idx_l0_active_minus1: u32,
    pub num_ref_idx_l1_active_minus1: u32,
    pub weighted_bipred_idc: u32,
    pub pic_init_qp_minus26: i32,
    pub chroma_qp_index_offset: i32,
    pub second_chroma_qp_index_offset: i32,
    pub constrained_intra_pred_flag: u32,
    pub deblocking_filter_control_present_flag: u32,
    pub transform_8x8_mode_flag: u32,
    pub pic_order_present_flag: u32,
    pub weighted_pred_flag: u32,
}

fn write_pps_data(out: &mut [u8], base: usize, p: &PpsData) {
    let b = base * 8;
    set_bits(out, b, 8, p.pic_param_set_id);
    set_bits(out, b + 8, 1, p.entropy_coding_mode_flag);
    set_bits(out, b + 9, 5, p.num_ref_idx_l0_active_minus1);
    set_bits(out, b + 14, 5, p.num_ref_idx_l1_active_minus1);
    // The measured layout puts weighted_bipred_idc at 106:3-4, i.e. bit
    // 104*8 + 19. The three fields above already covered 104:0-18.
    set_bits(out, b + 19, 2, p.weighted_bipred_idc);
    set_bits_signed(out, b + 21, 6, p.pic_init_qp_minus26);
    set_bits_signed(out, b + 27, 5, p.chroma_qp_index_offset);
    set_bits_signed(out, b + 32, 5, p.second_chroma_qp_index_offset);
    set_bits(out, b + 37, 1, p.constrained_intra_pred_flag);
    set_bits(out, b + 38, 1, p.deblocking_filter_control_present_flag);
    set_bits(out, b + 39, 1, p.transform_8x8_mode_flag);
    set_bits(out, b + 40, 1, p.pic_order_present_flag);
    set_bits(out, b + 41, 1, p.weighted_pred_flag);
}

/// C: `nvenc_h264_rc_s` (88 bytes) — only the constant-QP fields are written.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RateControl {
    pub qp: [u8; 3],
    pub min_qp: [u8; 3],
    pub max_qp: [u8; 3],
    pub rhopbi: [i32; 3],
    pub framerate: i32,
    pub gop_length: u32,
    pub session_max_qp: u8,
}

/// C: `nvenc_h264_pic_control_s` (276 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PicControl {
    /// `l0[8]`, filled with -1.
    pub l0: [i8; 8],
    pub l1: [i8; 8],
    pub max_byte_count_before_resid_zero: u32,
    pub idr_pic_id: u16,
    pub slice_control_offset: u32,
    pub me_control_offset: u32,
    pub md_control_offset: u32,
    pub q_control_offset: u32,
    pub hist_buf_size: u32,
    pub bitstream_buf_size: u32,
    /// 0 = P, 1 = B, 2 = I, 3 = IDR.
    pub pic_type: u32,
    /// 0 = frame, 1 = top/first field, 2 = bot/second field.
    pub pic_struct: u32,
    pub ref_pic_flag: u32,
    /// 0 dynamic, 1 static slice insertion.
    pub slice_mode: u32,
    pub ipcm_rewind_enable: u32,
    /// 3 = H.264 (C sets `codec = 3`).
    pub codec: u32,
    pub e4byte_start_code: u32,
    pub slice_stat_offset: u32,
    pub mpec_stat_offset: u32,
    pub wp_control_offset: u32,
    /// Offset of the AQ statistics array (`nvenc_aq_stat_s`), 512 in C.
    pub aq_stat_offset: u32,
    /// Offset of the per-MB short stats FIFO, 768 in C.
    pub stats_fifo_offset: u32,
    pub strips_in_frame: u8,
    pub slice_encoding_row_start: u16,
    pub slice_encoding_row_num: u16,
}

impl Default for PicControl {
    fn default() -> Self {
        Self {
            l0: [0; 8],
            l1: [0; 8],
            max_byte_count_before_resid_zero: 0,
            idr_pic_id: 0,
            slice_control_offset: 0,
            me_control_offset: 0,
            md_control_offset: 0,
            q_control_offset: 0,
            hist_buf_size: 0,
            bitstream_buf_size: 0,
            pic_type: 0,
            pic_struct: 0,
            ref_pic_flag: 0,
            slice_mode: 0,
            ipcm_rewind_enable: 0,
            codec: 0,
            e4byte_start_code: 0,
            slice_stat_offset: 0,
            mpec_stat_offset: 0,
            wp_control_offset: 0,
            aq_stat_offset: 0,
            stats_fifo_offset: 0,
            strips_in_frame: 0,
            slice_encoding_row_start: 0,
            slice_encoding_row_num: 0,
        }
    }
}

/// C: `nvenc_h264_slice_control_s` (128 bytes) — the fields `setup_init` sets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SliceControl {
    pub num_mb: u32,
    pub qp_avr: u32,
    pub qp_slice_min: u8,
    pub qp_slice_max: u8,
    pub force_intra: u32,
    pub disable_deblocking_filter_idc: u32,
}

/// C: `nvenc_h264_md_control_s` (128 bytes) — the fields `setup_init` sets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MdControl {
    pub intra_luma4x4_mode_enable: u32,
    pub intra_luma16x16_mode_enable: u32,
    pub intra_chroma_mode_enable: u32,
    pub intra_most_prob_force_on: u32,
    pub early_intra_mode_control: u32,
    pub ip_search_mode: u32,
    pub force_ipcm: u32,
}

/// C: `nvenc_h264_me_control_s` (192 bytes) — the hint types `setup_init` sets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MeControl {
    pub hint_type0: u32,
    pub hint_type1: u32,
    pub hint_type2: u32,
    pub hint_type3: u32,
    pub hint_type4: u32,
    pub pyramidal_hint_order: u32,
}

/// C: `nvenc_h264_setup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    pub magic: u32,
    pub refpic_cfg: SurfaceCfg,
    pub input_cfg: SurfaceCfg,
    pub outputpic_cfg: SurfaceCfg,
    pub sps_data: SpsData,
    pub pps_data: PpsData,
    pub rate_control: RateControl,
    pub pic_control: PicControl,
    pub gp_timer_timeout_val: u32,
    pub slice: SliceControl,
    pub me: MeControl,
    pub md: MdControl,
}

impl Setup {
    /// Serialize the 1604 bytes the C `nvenc_h264_setup` occupies.
    pub fn write_into(&self, out: &mut [u8]) -> bool {
        if out.len() < SETUP_BYTES {
            return false;
        }
        out[..SETUP_BYTES].fill(0);
        put_u32(out, 0, self.magic);
        write_surface_cfg(out, 4, &self.refpic_cfg);
        write_surface_cfg(out, 36, &self.input_cfg);
        write_surface_cfg(out, 68, &self.outputpic_cfg);
        write_sps_data(out, 100, &self.sps_data);
        write_pps_data(out, 104, &self.pps_data);
        // rate_control at 112
        out[112] = 0; // hrd_type
        out[113..116].copy_from_slice(&self.rate_control.qp);
        out[116..119].copy_from_slice(&self.rate_control.min_qp);
        out[119..122].copy_from_slice(&self.rate_control.max_qp);
        out[122] = 0; // maxQPD
        out[123] = 0; // baseQPD
        for (i, v) in self.rate_control.rhopbi.iter().enumerate() {
            put_u32(out, 124 + i * 4, *v as u32);
        }
        put_u32(out, 136, self.rate_control.framerate as u32);
        put_u32(out, 140, 0); // buffersize
        put_u32(out, 160, self.rate_control.gop_length);
        out[197] = self.rate_control.session_max_qp;
        // pic_control at 200
        let p = &self.pic_control;
        for i in 0..8 {
            out[200 + i] = p.l0[i] as u8;
            out[208 + i] = p.l1[i] as u8;
        }
        put_u32(out, 372, p.max_byte_count_before_resid_zero);
        put_u16(out, 384, p.idr_pic_id);
        put_u32(out, 396, p.slice_control_offset);
        put_u32(out, 400, p.me_control_offset);
        put_u32(out, 404, p.md_control_offset);
        put_u32(out, 408, p.q_control_offset);
        put_u32(out, 412, p.hist_buf_size);
        put_u32(out, 416, p.bitstream_buf_size);
        let b = 424 * 8;
        set_bits(out, b, 2, p.pic_struct);
        set_bits(out, b + 2, 2, p.pic_type);
        set_bits(out, b + 4, 1, p.ref_pic_flag);
        set_bits(out, b + 5, 1, p.slice_mode);
        set_bits(out, b + 6, 1, p.ipcm_rewind_enable);
        set_bits(out, b + 7, 1, 0); // cabac_zero_word_enable
        let b = 430 * 8;
        set_bits(out, b, 3, p.codec);
        set_bits(out, b + 3, 1, p.e4byte_start_code);
        set_bits(out, b + 4, 1, 0); // qpfifo
        put_u32(out, 436, p.slice_stat_offset);
        put_u32(out, 440, p.mpec_stat_offset);
        put_u32(out, 444, p.wp_control_offset);
        out[448] = 0; // num_wp_controls_minus1
        out[451] = p.strips_in_frame;
        put_u16(out, 452, p.slice_encoding_row_start);
        put_u16(out, 454, p.slice_encoding_row_num);
        put_u32(out, 464, p.aq_stat_offset);
        put_u32(out, 472, p.stats_fifo_offset);
        put_u32(out, 508, self.gp_timer_timeout_val);
        // slice_control at 512
        let s = &self.slice;
        let b = SLICE_OFF as usize * 8;
        set_bits(out, b, 19, s.num_mb);
        set_bits(out, b + 19, 8, s.qp_avr);
        out[521] = s.qp_slice_min;
        let b = 522 * 8;
        set_bits(out, b, 8, s.qp_slice_max as u32);
        set_bits(out, b + 8, 1, s.force_intra);
        set_bits(out, b + 9, 2, s.disable_deblocking_filter_idc);
        // me_control at 640: hint types at 794/795
        let m = &self.me;
        let b = 794 * 8;
        set_bits(out, b, 3, m.hint_type0);
        set_bits(out, b + 3, 3, m.hint_type1);
        set_bits(out, b + 6, 3, m.hint_type2);
        let b = 795 * 8;
        set_bits(out, b + 1, 3, m.hint_type3);
        set_bits(out, b + 4, 3, m.hint_type4);
        set_bits(out, b + 7, 1, m.pyramidal_hint_order);
        // md_control at 832
        let d = &self.md;
        set_bits(out, bit_at(836, 0), 9, d.intra_luma4x4_mode_enable);
        set_bits(out, bit_at(838, 2), 4, d.intra_luma16x16_mode_enable);
        set_bits(out, bit_at(838, 6), 4, d.intra_chroma_mode_enable);
        set_bits(out, bit_at(886, 2), 1, d.intra_most_prob_force_on);
        set_bits(out, bit_at(886, 3), 2, d.early_intra_mode_control);
        set_bits(out, bit_at(887, 2), 3, d.ip_search_mode);
        set_bits(out, bit_at(887, 6), 1, d.force_ipcm);
        true
    }

    /// Serialize to an owned buffer.
    pub fn to_bytes(&self) -> [u8; SETUP_BYTES] {
        let mut b = [0u8; SETUP_BYTES];
        let _ = self.write_into(&mut b);
        b
    }
}

/// C: `nvenc_h264_setup_init`.
pub fn setup_init(c: &Config, l: &Layout, picture: u32) -> Result<Setup> {
    let expected = layout_init(c)?;
    if *l != expected {
        return Err(Error::Param);
    }
    let mut s = Setup {
        magic: MAGIC,
        refpic_cfg: surface(l, true),
        input_cfg: surface(l, false),
        outputpic_cfg: surface(l, true),
        sps_data: SpsData {
            profile_idc: 66,
            level_idc: 52,
            chroma_format_idc: 1,
            pic_order_cnt_type: 2,
            frame_mbs_only: 1,
            ..Default::default()
        },
        pps_data: PpsData {
            pic_init_qp_minus26: c.qp as i32 - 26,
            deblocking_filter_control_present_flag: 1,
            ..Default::default()
        },
        rate_control: RateControl {
            qp: [c.qp as u8; 3],
            min_qp: [c.qp as u8; 3],
            max_qp: [c.qp as u8; 3],
            rhopbi: [256; 3],
            framerate: c.fps as i32,
            gop_length: 1,
            session_max_qp: 51,
        },
        pic_control: PicControl {
            l0: [-1; 8],
            l1: [-1; 8],
            max_byte_count_before_resid_zero: l.bitstream_bytes,
            idr_pic_id: (picture & 1) as u16,
            slice_control_offset: SLICE_OFF,
            me_control_offset: ME_OFF,
            md_control_offset: MD_OFF,
            q_control_offset: QUANT_OFF,
            hist_buf_size: l.history_bytes,
            bitstream_buf_size: l.bitstream_bytes,
            pic_type: 3, // IDR: no dependency on a preceding frame
            pic_struct: 0,
            ref_pic_flag: 1,
            slice_mode: 1,
            ipcm_rewind_enable: 1,
            codec: 3,
            e4byte_start_code: 1,
            slice_stat_offset: PIC_STAT_BYTES as u32,
            mpec_stat_offset: 256,
            wp_control_offset: WP_OFF,
            aq_stat_offset: 512,
            stats_fifo_offset: 768,
            strips_in_frame: 1,
            slice_encoding_row_start: 0,
            slice_encoding_row_num: (l.padded_height / 16) as u16,
        },
        gp_timer_timeout_val: 0xffff_ffff,
        slice: SliceControl {
            num_mb: (l.padded_width / 16) * (l.padded_height / 16),
            qp_avr: c.qp,
            qp_slice_min: c.qp as u8,
            qp_slice_max: c.qp as u8,
            force_intra: 1,
            disable_deblocking_filter_idc: 1,
        },
        me: MeControl {
            hint_type0: 0,
            hint_type1: 1,
            hint_type2: 2,
            hint_type3: 3,
            hint_type4: 4,
            pyramidal_hint_order: 0,
        },
        md: MdControl {
            intra_luma4x4_mode_enable: 0x1ff,
            intra_luma16x16_mode_enable: 0xf,
            intra_chroma_mode_enable: 0xf,
            intra_most_prob_force_on: 1,
            early_intra_mode_control: 3,
            ip_search_mode: 5, // 4x4 and 16x16; baseline has no 8x8 transform
            force_ipcm: c.ipcm,
        },
    };
    s.slice.disable_deblocking_filter_idc = 1;
    Ok(s)
}

/// GPU block-linear GOB swizzle, with `2^block_height` GOBs per block.
/// (C: `bl_offset` in `nvenc_h264.c`.)
#[inline]
pub fn bl_offset(x: u32, y: u32, l: &Layout) -> usize {
    let bh = 1u32 << l.block_height;
    (y / (8 * bh)) as usize * l.pitch as usize * 8 * bh as usize
        + (x / 64) as usize * 512 * bh as usize
        + ((y / 8) % bh) as usize * 512
        + ((x & 63) / 32) as usize * 256
        + ((y & 7) / 4) as usize * 128
        + ((x & 31) / 16) as usize * 64
        + (y & 3) as usize * 16
        + (x & 15) as usize
}

/// C: `nvenc_h264_pack` — a complete NV12 frame; padding repeats the nearest
/// edge sample.
pub fn pack(l: &Layout, raw: &[u8], out: &mut [u8]) -> Result<()> {
    if l.width == 0
        || l.height == 0
        || l.block_height > 5
        || l.pitch < l.padded_width
        || (l.pitch & 63) != 0
        || raw.len() != (l.width as usize * l.height as usize * 3 / 2)
        || out.len() < l.surface_bytes as usize
    {
        return Err(Error::Param);
    }
    out[..l.surface_bytes as usize].fill(0);
    for plane in 0..2usize {
        let (src_off, dst_off) = if plane == 1 {
            (l.width as usize * l.height as usize, l.luma_bytes as usize)
        } else {
            (0, 0)
        };
        let h = l.height >> plane;
        let ph = l.padded_height >> plane;
        for y in 0..ph {
            let sy = if y < h { y } else { h - 1 };
            for x in 0..l.padded_width {
                let sx = if x < l.width {
                    x
                } else if plane == 1 {
                    // replicate the last chroma pair
                    l.width - 2 + (x % 2)
                } else {
                    l.width - 1
                };
                let si = src_off + sy as usize * l.width as usize + sx as usize;
                let di = dst_off + bl_offset(x, y, l);
                out[di] = raw[si];
            }
        }
    }
    Ok(())
}

/// C: `nvenc_h264_headers` — parameter sets only (slice data comes from NVENC).
/// Returns the number of bytes written into `out`, or 0 when `out` is too small
/// (C returns 0 too).
pub fn headers(c: &Config, out: &mut [u8]) -> usize {
    let Ok(l) = layout_init(c) else { return 0 };
    let mut s = BitWriter::new();
    let mut p = BitWriter::new();
    // SPS
    s.bits(66, 8);
    s.bits(0xc0, 8);
    s.bits(52, 8);
    s.ue(0); // sps_id
    s.ue(0); // log2_max_frame_num_minus4
    s.ue(2); // pic_order_cnt_type
    s.ue(1); // max_num_ref_frames
    s.bit(0); // gaps_in_frame_num_allowed_flag
    s.ue(l.padded_width / 16 - 1); // pic_width_in_mbs_minus1
    s.ue(l.padded_height / 16 - 1); // pic_height_in_map_units_minus1
    s.bit(1); // frame_mbs_only_flag
    s.bit(1); // direct_8x8_inference_flag
    let crop = l.padded_width != l.width || l.padded_height != l.height;
    s.bit(crop as u32);
    if crop {
        s.ue(0); // crop_left
        s.ue((l.padded_width - l.width) / 2); // crop_right
        s.ue(0); // crop_top
        s.ue((l.padded_height - l.height) / 2); // crop_bottom
    }
    s.bit(1); // VUI with fixed timing
    s.bit(0); // aspect_ratio_info_present_flag
    s.bit(0); // overscan_info_present_flag
    s.bit(0); // video_signal_type_present_flag
    s.bit(0); // chroma_loc_info_present_flag
    s.bit(1); // timing_info_present_flag
    s.bits(1, 32); // num_units_in_tick
    s.bits(2 * c.fps, 32); // time_scale
    s.bit(1); // fixed_frame_rate_flag
    s.bit(0); // nal_hrd_parameters_present_flag
    s.bit(0); // vcl_hrd_parameters_present_flag
    s.bit(0); // pic_struct_present_flag
    s.bit(0); // bitstream_restriction_flag
    // PPS
    p.ue(0); // pps_id
    p.ue(0); // sps_id
    p.bit(0); // entropy_coding_mode_flag
    p.bit(0); // bottom_field_pic_order_in_frame_present_flag
    p.ue(0); // num_slice_groups_minus1
    p.ue(0); // num_ref_idx_l0_default_active_minus1
    p.ue(0); // num_ref_idx_l1_default_active_minus1
    p.bit(0); // weighted_pred_flag
    p.bits(0, 2); // weighted_bipred_idc
    p.se(c.qp as i32 - 26); // pic_init_qp_minus26
    p.se(0); // pic_init_qs_minus26
    p.se(0); // chroma_qp_index_offset
    p.bit(1); // deblocking_filter_control_present_flag
    p.bit(0); // constrained_intra_pred_flag
    p.bit(0); // redundant_pic_cnt_present_flag
    let mut temp = [0u8; 512];
    let mut n = s.nal(0x67, &mut temp);
    let cap = temp.len();
    if n > 0 && n < cap {
        n += p.nal(0x68, &mut temp[n..]);
    } else {
        n = 0;
    }
    match out.get_mut(..n) {
        Some(dst) if n > 0 => {
            dst.copy_from_slice(&temp[..n]);
            n
        }
        _ => 0,
    }
}

/// C: `nvenc_h264_addresses`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Addresses {
    pub setup: u64,
    pub status: u64,
    pub bitstream: u64,
    pub input: u64,
    pub recon: u64,
    pub history: u64,
    pub coloc: u64,
    pub scratch: u64,
    /// ME predictor in/out (ucode `E_MEPRED_OFFSET` when 0).
    pub mepred: u64,
    pub subchannel: u32,
}

/// C: `addr_ok` — non-zero, 256-byte aligned, below 40 bits.
#[inline]
pub fn addr_ok(a: u64) -> bool {
    a != 0 && (a & 255) == 0 && a < (1u64 << 40)
}

/// C: `nvenc_h264_push` — the NVC9B7 method stream for one picture.
pub fn push(
    a: &Addresses,
    l: &Layout,
    picture: u32,
    fence: u32,
    skip: PushSkip,
    out: &mut [u32],
) -> Result<usize> {
    if out.len() < 64 || a.subchannel > 7 || fence == 0 {
        return Err(Error::Param);
    }
    let addresses = [
        a.setup,
        a.status,
        a.bitstream,
        a.input,
        a.recon,
        a.history,
        a.coloc,
        a.scratch,
        a.mepred,
        a.status + SEM_OFFSET as u64,
        a.input + l.luma_bytes as u64,
        a.recon + l.luma_bytes as u64,
    ];
    if addresses.iter().any(|&x| !addr_ok(x)) {
        return Err(Error::Param);
    }
    let mut w = [0u32; PUSH_MAX_WORDS];
    let mut n = 0usize;
    macro_rules! m {
        ($mthd:expr, $v:expr) => {{
            w[n] = 0x2000_0000u32 | (1u32 << 16) | (a.subchannel << 13) | (($mthd as u32) >> 2);
            w[n + 1] = $v as u32;
            n += 2;
        }};
    }
    m!(0x000, CLASS);
    m!(0x200, 1); // Application H.264
    if !skip.has(PushSkip::DROP_WATCHDOG) {
        // SET_WATCHDOG_TIMER is not in nvenc_drv.h; max assumed, GPTIMER below
        // is not smaller as the header asks.
        m!(0x204, 0xffff_ffffu32);
    }
    // Defined bits: codec H.264, SLICE_STAT_ON, GPTIMER_ON; bit 14 is
    // undefined in nvenc_drv.h (RC_MODE 0 = constant QP is the default).
    m!(
        0x700,
        3u32 | (1u32 << 11)
            | (if skip.has(PushSkip::DROP_GPTIMER) {
                0
            } else {
                1u32 << 12
            })
            | (if skip.has(PushSkip::DROP_CTRL_BIT14) {
                0
            } else {
                1u32 << 14
            })
    );
    m!(0x704, picture);
    m!(0x710, a.setup >> 8);
    m!(0x718, a.status >> 8);
    m!(0x71c, a.bitstream >> 8);
    m!(0x720, a.history >> 8);
    m!(0x724, a.scratch >> 8);
    m!(0x72c, a.coloc >> 8);
    m!(0x730, a.recon >> 8);
    m!(0x734, a.input >> 8);
    // 0x740/0x744/0x748/0x74c are not defined by nvenc_drv.h (methods end at
    // 0x73c); kept as first written.
    if !skip.has(PushSkip::DROP_0740) {
        m!(0x740, a.input >> 8);
        m!(0x744, a.input >> 8);
        m!(0x74c, a.recon >> 8);
        m!(0x748, 0u32);
    }
    m!(
        0x738,
        if skip.has(PushSkip::NO_MEPRED) || skip.has(PushSkip::MEPRED_OUT_ONLY) {
            0
        } else {
            a.mepred >> 8
        }
    );
    // measured: offset 0 is refused with E_MEPRED_OFFSET
    m!(
        0x73c,
        if skip.has(PushSkip::NO_MEPRED) || skip.has(PushSkip::MEPRED_IN_ONLY) {
            0
        } else {
            (a.mepred + (512u64 << 10)) >> 8
        }
    );
    m!(0x714, 0u32);
    m!(0x728, 0u32);
    m!(0x300, 1u32 << 8);
    let sem = a.status + SEM_OFFSET as u64;
    m!(0x240, sem >> 32);
    m!(0x244, sem);
    m!(0x248, fence);
    m!(0x304, 0u32);
    out[..n].copy_from_slice(&w[..n]);
    Ok(n)
}

/// C: `nvenc_h264_result` — validate the status block after the fences and
/// return `(offset, bytes)` of the slice inside the bitstream buffer.
pub fn result(status: &[u8], picture: u32, bs: &[u8]) -> Result<(usize, usize)> {
    if status.len() < PIC_STAT_BYTES + SLICE_STAT_BYTES {
        return Err(Error::Param);
    }
    let picture_index = crate::util::u32_at(status, 0).ok_or(Error::Param)?;
    let err_flags = crate::util::u32_at(status, 4).ok_or(Error::Param)?;
    let error_status = err_flags & 3;
    let ucode_error_status = err_flags >> 2;
    let total_bit_count = crate::util::u32_at(status, 8).ok_or(Error::Param)?;
    let pic_type = crate::util::u16_at(status, 16).ok_or(Error::Param)?;
    let num_slices = crate::util::u16_at(status, 18).ok_or(Error::Param)?;
    let slice_offset = crate::util::u32_at(status, PIC_STAT_BYTES).ok_or(Error::Param)? as usize;
    let slice_size = crate::util::u32_at(status, PIC_STAT_BYTES + 4).ok_or(Error::Param)? as usize;
    if picture_index != picture
        || error_status != 0
        || ucode_error_status != 0
        || pic_type != 3
        || num_slices != 1
        || total_bit_count == 0
        || slice_size == 0
        || slice_offset > bs.len()
        || slice_size > bs.len() - slice_offset
        || total_bit_count as u64 > bs.len() as u64 * 8
    {
        return Err(Error::Param);
    }
    let nal_start = &bs[slice_offset..slice_offset + slice_size];
    let mut prefix = 0usize;
    if slice_size >= 4 && nal_start.starts_with(&[0, 0, 1]) {
        prefix = 3;
    }
    if slice_size >= 5 && nal_start.starts_with(&[0, 0, 0, 1]) {
        prefix = 4;
    }
    if prefix == 0 || (nal_start[prefix] & 0x9f) != 5 || (nal_start[prefix] & 0x60) == 0 {
        return Err(Error::Param);
    }
    Ok((slice_offset, slice_size))
}
