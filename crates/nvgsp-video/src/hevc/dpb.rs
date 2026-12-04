//! HEVC decoding-process state on NVDEC: POC (8.3.1), RPS marking (8.3.2),
//! output/bumping (C.5.2), and the per-picture setup.
//!
//! Port of `nvdec/nvdec_hevc.c` (`nvdec_hevc_init`, `nvdec_hevc_param_nal`,
//! `nvdec_hevc_sps_depth`, the DPB helpers, `nvdec_hevc_begin`,
//! `nvdec_hevc_end`, `nvdec_hevc_flush`, `nvdec_hevc_stream_end`).

use crate::error::{Error, Result};
use crate::h264::stream::{NVDEC_IN_BITSTREAM, NVDEC_IN_SETUP, NVDEC_IN_SLICES, NVDEC_IN_STATUS};
use crate::hevc::parse::{
    HEVC_MAX_PPS, HEVC_MAX_SPS, NAL_EOB, NAL_EOS, NAL_PPS, NAL_SPS, Pps, Slice, Sps, parse_pps,
    parse_sps, pps_tiles,
};
use crate::hevc::pic_setup::{
    Layout, PicSetup, SCALING_BYTES, TILES_BYTES, write_scaling, write_tiles,
};
use crate::nal;

/// One per DPB slot = `curr_pic_idx` / reference index.
pub const NVDEC_HEVC_SURFACES: usize = 16;
pub const NVDEC_HEVC_MAX_OUT: usize = 32;

/// Input-buffer extras (the rest as `NVDEC_IN_*`: setup 0, status 0x400,
/// sem 0x500, slices 0x1000, bitstream 0x8000).
pub const NVDEC_HEVC_IN_SCALING: u32 = 0x0600; // 1008 B
pub const NVDEC_HEVC_IN_TILES: u32 = 0x5000; // 0x900 B
pub const NVDEC_HEVC_MISC_BYTES: u32 = 5 << 20;

/// C: `nvdec_hevc_frame`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HevcFrame {
    pub used: i32,
    pub poc: i32,
    /// 0 unused for reference, 1 short-term, 2 long-term.
    pub mark: i32,
    /// Needed for output.
    pub output: i32,
    /// `PicLatencyCount`.
    pub latency: i32,
}

/// C: `nvdec_hevc_dec`.
pub struct HevcDecoder {
    pub sps: [Sps; HEVC_MAX_SPS],
    pub pps: [Pps; HEVC_MAX_PPS],
    /// Index = surface.
    pub fs: [HevcFrame; NVDEC_HEVC_SURFACES],
    /// Active SPS of the current picture.
    pub sps_id: i32,
    /// No picture yet / after an end of sequence.
    pub first: i32,
    pub eos: i32,
    pub prev_tid0_poc: i32,
    pub irap_no_rasl: i32,
    /// `SET_PICTURE_INDEX` counter.
    pub pictures: u32,
    pub cur: i32,
    pub cur_output: i32,
    pub out_surface: [i32; NVDEC_HEVC_MAX_OUT],
    pub out_poc: [i32; NVDEC_HEVC_MAX_OUT],
    pub n_out: i32,
}

impl Default for HevcDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl HevcDecoder {
    /// C: `nvdec_hevc_init`.
    pub fn new() -> Self {
        Self {
            sps: [Sps::default(); HEVC_MAX_SPS],
            pps: [Pps::default(); HEVC_MAX_PPS],
            fs: [HevcFrame::default(); NVDEC_HEVC_SURFACES],
            sps_id: -1,
            first: 1,
            eos: 0,
            prev_tid0_poc: 0,
            irap_no_rasl: 0,
            pictures: 0,
            cur: -1,
            cur_output: 0,
            out_surface: [0; NVDEC_HEVC_MAX_OUT],
            out_poc: [0; NVDEC_HEVC_MAX_OUT],
            n_out: 0,
        }
    }

    /// C: `nvdec_hevc_param_nal` — VPS/SPS/PPS/EOS NALs (data starts at the
    /// 2-byte NAL header); others ignored. `HEVC_NAL_VPS` is deliberately not
    /// parsed: neither does the C code.
    pub fn param_nal(&mut self, nal_data: &[u8]) -> Result<()> {
        if nal_data.len() < 2 {
            return Err(Error::Param);
        }
        let t = (nal_data[0] >> 1) & 0x3f;
        if t == NAL_SPS {
            let mut s = Sps::default();
            parse_sps(nal_data, &mut s)?;
            if s.id < 0 || s.id >= HEVC_MAX_SPS as i32 {
                return Err(Error::Param);
            }
            self.sps[s.id as usize] = s;
        } else if t == NAL_PPS {
            let mut p = Pps::default();
            parse_pps(nal_data, &self.sps, &mut p)?;
            if p.id < 0 || p.id >= HEVC_MAX_PPS as i32 {
                return Err(Error::Param);
            }
            self.pps[p.id as usize] = p;
        } else if t == NAL_EOS || t == NAL_EOB {
            self.eos = 1;
        }
        Ok(())
    }

    /// C: `nvdec_hevc_sps_depth` — 8 or 10 for a supported 4:2:0 format, else 0.
    pub fn sps_depth(s: &Sps) -> i32 {
        if s.chroma_format_idc != 1 || s.bit_depth_luma != s.bit_depth_chroma {
            return 0;
        }
        if s.bit_depth_luma == 8 {
            return 8;
        }
        if s.bit_depth_luma == 10 && s.main10_profile != 0 {
            10
        } else {
            0
        }
    }

    /// C: `nvdec_hevc_begin` — first slice segment of a picture. Returns the
    /// surface index, or [`Error::NoSurface`].
    ///
    /// `buf` is the CPU view of the input buffer: the scaling-list table at
    /// `NVDEC_HEVC_IN_SCALING` and the tile table at `NVDEC_HEVC_IN_TILES` are
    /// written here, as in the C code.
    pub fn begin(&mut self, sl: &Slice, buf: &mut [u8], setup: &mut PicSetup) -> Result<i32> {
        if sl.first_slice_segment_in_pic_flag == 0 || sl.dependent_slice_segment_flag != 0 {
            return Err(Error::Param);
        }
        if sl.pps_id < 0 || sl.pps_id >= HEVC_MAX_PPS as i32 {
            return Err(Error::Param);
        }
        let mut p = self.pps[sl.pps_id as usize];
        if !p.valid || p.sps_id < 0 || p.sps_id >= HEVC_MAX_SPS as i32 {
            return Err(Error::Param);
        }
        let s = *self.sps.get(p.sps_id as usize).ok_or(Error::Param)?;
        if !s.valid {
            return Err(Error::Param);
        }
        if Self::sps_depth(&s) == 0 {
            return Err(Error::Format);
        }
        pps_tiles(&mut p, &s);
        self.pps[sl.pps_id as usize] = p;
        self.sps_id = p.sps_id;
        let t = sl.nal_type;
        let irap = nal::hevc_is_irap(t);
        let idr = nal::hevc_is_idr(t);
        let no_rasl = irap && (idr || nal::hevc_is_bla(t) || self.first != 0 || self.eos != 0);
        if irap {
            self.irap_no_rasl = no_rasl as i32;
        }
        if nal::hevc_is_rasl(t) && self.irap_no_rasl != 0 {
            // 8.1.3: not output, not decoded. This is a skip, not an
            // unsupported feature: the C caller drops the picture.
            return Err(Error::Skipped);
        }

        // 8.3.1 POC
        let max_lsb = 1i32 << s.log2_max_poc_lsb;
        let lsb = sl.pic_order_cnt_lsb;
        let mut msb = 0;
        if !(irap && no_rasl) {
            let prev_lsb = self.prev_tid0_poc & (max_lsb - 1);
            let prev_msb = self.prev_tid0_poc - prev_lsb;
            if lsb < prev_lsb && prev_lsb - lsb >= max_lsb / 2 {
                msb = prev_msb + max_lsb;
            } else if lsb > prev_lsb && lsb - prev_lsb > max_lsb / 2 {
                msb = prev_msb - max_lsb;
            } else {
                msb = prev_msb;
            }
        }
        let poc = msb + lsb;
        if sl.tid == 0 && !nal::hevc_is_rasl(t) && t != 6 && t != 7 && !nal::hevc_is_slnr(t) {
            self.prev_tid0_poc = poc;
        }

        // 8.3.2 RPS: slots of StCurrBefore / StCurrAfter / LtCurr (-1 = missing)
        let mut before = [0i32; 16];
        let mut after = [0i32; 16];
        let mut lt = [0i32; 32];
        let mut nb = 0usize;
        let mut na = 0usize;
        let mut nl = 0usize;
        let mut keep = [0i32; NVDEC_HEVC_SURFACES];
        let mut is_long = [0i32; NVDEC_HEVC_SURFACES];
        if !idr {
            for i in 0..sl.num_long_term as usize {
                let mut v = sl.poc_lsb_lt[i];
                let mut mask = max_lsb - 1;
                if sl.delta_poc_msb_present[i] != 0 {
                    v += poc - sl.delta_poc_msb_cycle_lt[i] * max_lsb - (poc & (max_lsb - 1));
                    mask = -1;
                }
                let f = self.find_poc(v, mask, true);
                if f >= 0 {
                    keep[f as usize] = 1;
                    is_long[f as usize] = 1;
                }
                if sl.used_by_curr_pic_lt[i] != 0 && nl < 32 {
                    lt[nl] = f;
                    nl += 1;
                }
            }
            let r = sl.st_rps;
            for i in 0..r.num_negative as usize {
                let f = self.find_poc(poc + r.delta_poc_s0[i], -1, false);
                if f >= 0 && is_long[f as usize] == 0 {
                    keep[f as usize] = 1;
                }
                if r.used_s0[i] != 0 && nb < 16 {
                    before[nb] = f;
                    nb += 1;
                }
            }
            for i in 0..r.num_positive as usize {
                let f = self.find_poc(poc + r.delta_poc_s1[i], -1, false);
                if f >= 0 && is_long[f as usize] == 0 {
                    keep[f as usize] = 1;
                }
                if r.used_s1[i] != 0 && na < 16 {
                    after[na] = f;
                    na += 1;
                }
            }
        }
        for i in 0..NVDEC_HEVC_SURFACES {
            if self.fs[i].used != 0 {
                self.fs[i].mark = if keep[i] != 0 {
                    if is_long[i] != 0 { 2 } else { 1 }
                } else {
                    0
                };
            }
        }

        // C.5.2.2 output / removal before the current picture
        self.cur = -1;
        if irap && no_rasl && self.first == 0 {
            if sl.no_output_of_prior_pics_flag != 0 {
                for f in self.fs.iter_mut() {
                    f.output = 0;
                }
            }
            self.flush();
        } else {
            self.drop_unneeded();
            while (self.count_output() > s.max_num_reorder
                || self.latency_hit(&s)
                || self.count_used() >= s.max_dec_pic_buffering)
                && self.bump()
            {}
            self.drop_unneeded();
        }
        let mut cur = -1i32;
        for (i, f) in self.fs.iter().enumerate() {
            if f.used == 0 {
                cur = i as i32;
                break;
            }
        }
        if cur < 0 {
            return Err(Error::NoSurface);
        }
        self.cur = cur;
        self.fs[cur as usize] = HevcFrame {
            used: 1,
            poc,
            mark: 0,
            output: 0,
            latency: 0,
        };
        self.cur_output =
            (sl.pic_output_flag != 0 && !(nal::hevc_is_rasl(t) && self.irap_no_rasl != 0)) as i32;
        self.first = 0;
        self.eos = 0;
        for v in before.iter_mut().take(nb) {
            if *v < 0 {
                *v = cur; // missing reference: no generated frame (8.3.3)
            }
        }
        for v in after.iter_mut().take(na) {
            if *v < 0 {
                *v = cur;
            }
        }
        for v in lt.iter_mut().take(nl) {
            if *v < 0 {
                *v = cur;
            }
        }

        // setup (C: lines 221-323)
        let l = Layout::from_sps(&s);
        *setup = PicSetup::default();
        setup.tileformat = 1;
        setup.gob_height = 0; // GOB_2
        setup.sw_start_code_e = 1;
        setup.framestride[0] = l.pitch / l.bytes_per_sample;
        setup.framestride[1] = l.pitch / l.bytes_per_sample;
        setup.disp_output_mode = if s.bit_depth_luma > 8 { 1 } else { 0 };
        setup.col_mv_buffer_size = l.coloc_frame_bytes >> 8;
        setup.hevc_sao_buffer_offset = l.sao_offset >> 8;
        setup.hevc_bsd_ctrl_offset = l.bsd_offset >> 8;
        setup.pic_width_in_luma_samples = s.width as u16;
        setup.pic_height_in_luma_samples = s.height as u16;
        setup.chroma_format_idc = 1;
        setup.bit_depth_luma = s.bit_depth_luma as u32;
        setup.bit_depth_chroma = s.bit_depth_chroma as u32;
        setup.log2_min_luma_coding_block_size = s.log2_min_cb as u32;
        setup.log2_max_luma_coding_block_size = s.log2_max_cb as u32;
        setup.log2_min_transform_block_size = s.log2_min_tb as u32;
        setup.log2_max_transform_block_size = s.log2_max_tb as u32;
        setup.max_transform_hierarchy_depth_inter = s.max_th_depth_inter as u32;
        setup.max_transform_hierarchy_depth_intra = s.max_th_depth_intra as u32;
        setup.scaling_list_enable = s.scaling_list_enabled_flag as u32;
        setup.amp_enable_flag = s.amp_enabled_flag as u32;
        setup.sample_adaptive_offset_enabled_flag = s.sao_enabled_flag as u32;
        setup.pcm_enabled_flag = s.pcm_enabled_flag as u32;
        if s.pcm_enabled_flag != 0 {
            setup.pcm_sample_bit_depth_luma = s.pcm_bit_depth_luma as u32;
            setup.pcm_sample_bit_depth_chroma = s.pcm_bit_depth_chroma as u32;
            setup.log2_min_pcm_luma_coding_block_size = s.log2_min_pcm_cb as u32;
            setup.log2_max_pcm_luma_coding_block_size = s.log2_max_pcm_cb as u32;
            setup.pcm_loop_filter_disabled_flag = s.pcm_loop_filter_disabled_flag as u32;
        }
        setup.sps_temporal_mvp_enabled_flag = s.temporal_mvp_enabled_flag as u32;
        setup.strong_intra_smoothing_enabled_flag = s.strong_intra_smoothing_enabled_flag as u32;
        setup.dependent_slice_segments_enabled_flag =
            p.dependent_slice_segments_enabled_flag as u32;
        setup.output_flag_present_flag = p.output_flag_present_flag as u32;
        setup.num_extra_slice_header_bits = p.num_extra_slice_header_bits as u32;
        setup.sign_data_hiding_enabled_flag = p.sign_data_hiding_enabled_flag as u32;
        setup.cabac_init_present_flag = p.cabac_init_present_flag as u32;
        setup.num_ref_idx_l0_default_active = p.num_ref_idx_l0_default_active as u32;
        setup.num_ref_idx_l1_default_active = p.num_ref_idx_l1_default_active as u32;
        setup.init_qp = (26 + p.init_qp_minus26 + 6 * (s.bit_depth_luma - 8)) as u32;
        setup.constrained_intra_pred_flag = p.constrained_intra_pred_flag as u32;
        setup.transform_skip_enabled_flag = p.transform_skip_enabled_flag as u32;
        setup.cu_qp_delta_enabled_flag = p.cu_qp_delta_enabled_flag as u32;
        setup.diff_cu_qp_delta_depth = p.diff_cu_qp_delta_depth as u32;
        setup.pps_cb_qp_offset = p.cb_qp_offset as i8;
        setup.pps_cr_qp_offset = p.cr_qp_offset as i8;
        setup.pps_beta_offset = p.beta_offset as i8;
        setup.pps_tc_offset = p.tc_offset as i8;
        setup.pps_slice_chroma_qp_offsets_present_flag =
            p.slice_chroma_qp_offsets_present_flag as u32;
        setup.weighted_pred_flag = p.weighted_pred_flag as u32;
        setup.weighted_bipred_flag = p.weighted_bipred_flag as u32;
        setup.transquant_bypass_enabled_flag = p.transquant_bypass_enabled_flag as u32;
        setup.tiles_enabled_flag = p.tiles_enabled_flag as u32;
        setup.entropy_coding_sync_enabled_flag = p.entropy_coding_sync_enabled_flag as u32;
        setup.num_tile_columns = p.num_tile_columns as u32;
        setup.num_tile_rows = p.num_tile_rows as u32;
        setup.loop_filter_across_tiles_enabled_flag =
            p.loop_filter_across_tiles_enabled_flag as u32;
        setup.loop_filter_across_slices_enabled_flag =
            p.loop_filter_across_slices_enabled_flag as u32;
        setup.deblocking_filter_control_present_flag =
            p.deblocking_filter_control_present_flag as u32;
        setup.deblocking_filter_override_enabled_flag =
            p.deblocking_filter_override_enabled_flag as u32;
        setup.pps_deblocking_filter_disabled_flag = p.pps_deblocking_filter_disabled_flag as u32;
        setup.lists_modification_present_flag = p.lists_modification_present_flag as u32;
        setup.log2_parallel_merge_level = p.log2_parallel_merge_level as u32;
        setup.slice_segment_header_extension_present_flag =
            p.slice_segment_header_extension_present_flag as u32;
        setup.num_ref_frames = (nb + na + nl) as u8;
        for i in 0..NVDEC_HEVC_SURFACES {
            let f = self.fs[i];
            if i as i32 == cur || f.used == 0 || f.mark == 0 {
                continue;
            }
            let diff = poc - f.poc;
            setup.ref_diff_pic_order_cnts[i] = diff.clamp(-128, 127) as i16;
            if f.mark == 2 {
                setup.longtermflag |= 1u16 << (15 - i);
            }
        }
        let total = nb + na + nl;
        let mut k = 0usize;
        while total != 0 && k < 16 {
            // 8.3.4 initial lists, repeated to 16 entries
            for i in 0..nb {
                if k < 16 {
                    setup.initreflistidxl0[k] = before[i] as u8;
                    k += 1;
                }
            }
            for i in 0..na {
                if k < 16 {
                    setup.initreflistidxl0[k] = after[i] as u8;
                    k += 1;
                }
            }
            for i in 0..nl {
                if k < 16 {
                    setup.initreflistidxl0[k] = lt[i] as u8;
                    k += 1;
                }
            }
        }
        let mut k = 0usize;
        while total != 0 && k < 16 {
            for i in 0..na {
                if k < 16 {
                    setup.initreflistidxl1[k] = after[i] as u8;
                    k += 1;
                }
            }
            for i in 0..nb {
                if k < 16 {
                    setup.initreflistidxl1[k] = before[i] as u8;
                    k += 1;
                }
            }
            for i in 0..nl {
                if k < 16 {
                    setup.initreflistidxl1[k] = lt[i] as u8;
                    k += 1;
                }
            }
        }
        setup.idr_picture_flag = idr as u8;
        setup.rap_picture_flag = irap as u8;
        setup.curr_pic_idx = cur as u8;
        setup.pattern_id = 2;
        setup.sw_hdr_skip_length = sl.skip_bits as u16;
        setup.separate_colour_plane_flag = s.separate_colour_plane_flag as u32;
        setup.log2_max_pic_order_cnt_lsb_minus4 = (s.log2_max_poc_lsb - 4) as u32;
        setup.num_short_term_ref_pic_sets = s.num_short_term_ref_pic_sets as u32;
        setup.num_long_term_ref_pics_sps = s.num_long_term_ref_pics_sps as u32;
        setup.long_term_ref_pics_present_flag = s.long_term_ref_pics_present_flag as u32;

        if s.scaling_list_enabled_flag != 0 {
            let table = if p.scaling_list_data_present_flag != 0 {
                &p.scaling
            } else {
                &s.scaling
            };
            match buf.get_mut(
                NVDEC_HEVC_IN_SCALING as usize..NVDEC_HEVC_IN_SCALING as usize + SCALING_BYTES,
            ) {
                Some(o) => write_scaling(table, o),
                None => return Err(Error::NoSpace),
            }
        }
        match buf.get_mut(NVDEC_HEVC_IN_TILES as usize..NVDEC_HEVC_IN_TILES as usize + TILES_BYTES)
        {
            Some(o) => write_tiles(&p, &s, o),
            None => return Err(Error::NoSpace),
        }
        Ok(cur)
    }

    /// C: `nvdec_hevc_end`.
    pub fn end(&mut self) {
        if self.cur < 0 {
            return;
        }
        let s = usize::try_from(self.sps_id)
            .ok()
            .and_then(|i| self.sps.get(i))
            .copied()
            .unwrap_or_default();
        // C.5.2.3
        for i in 0..NVDEC_HEVC_SURFACES {
            if i as i32 != self.cur && self.fs[i].used != 0 && self.fs[i].output != 0 {
                self.fs[i].latency += 1;
            }
        }
        self.fs[self.cur as usize].output = self.cur_output;
        self.fs[self.cur as usize].latency = 0;
        self.fs[self.cur as usize].mark = 1;
        self.cur = -1;
        while (self.count_output() > s.max_num_reorder || self.latency_hit(&s)) && self.bump() {}
    }

    /// C: `nvdec_hevc_flush`.
    pub fn flush(&mut self) {
        while self.bump() {}
        for f in self.fs.iter_mut() {
            f.mark = 0;
            f.used = 0;
        }
    }

    /// C: `nvdec_hevc_stream_end` — append 16 zero bytes and publish the setup.
    /// Note the C HEVC variant stores `stream_len` *without* those 16 bytes
    /// (unlike the H.264 end sequence).
    pub fn stream_end(
        &mut self,
        stream: &mut crate::h264::stream::Stream<'_>,
        setup: &mut PicSetup,
    ) -> Result<()> {
        let needed = NVDEC_IN_BITSTREAM as u64 + stream.len as u64 + 16;
        if stream.slices == 0 || needed > stream.buf.len() as u64 {
            return Err(Error::Param);
        }
        let at = (NVDEC_IN_BITSTREAM + stream.len) as usize;
        match stream.buf.get_mut(at..at + 16) {
            Some(s) => s.fill(0),
            None => return Err(Error::NoSpace),
        }
        setup.stream_len = stream.len;
        let bytes = setup.to_bytes();
        if !crate::util::put_bytes(stream.buf, NVDEC_IN_SETUP as usize, &bytes) {
            return Err(Error::NoSpace);
        }
        let status = NVDEC_IN_STATUS as usize;
        match stream
            .buf
            .get_mut(status..status + crate::h264::stream::NVDEC_STATUS_BYTES)
        {
            Some(s) => s.fill(0),
            None => return Err(Error::NoSpace),
        }
        let _ = NVDEC_IN_SLICES;
        Ok(())
    }

    // -- DPB helpers (C: lines 59-98) ----------------------------------

    fn count_output(&self) -> i32 {
        self.fs
            .iter()
            .map(|f| (f.used != 0 && f.output != 0) as i32)
            .sum()
    }

    fn count_used(&self) -> i32 {
        self.fs.iter().map(|f| (f.used != 0) as i32).sum()
    }

    fn drop_unneeded(&mut self) {
        for i in 0..NVDEC_HEVC_SURFACES {
            let f = &mut self.fs[i];
            if f.used != 0 && f.output == 0 && f.mark == 0 && i as i32 != self.cur {
                f.used = 0;
            }
        }
    }

    /// C.5.2.4: output the smallest-POC picture waiting for output.
    fn bump(&mut self) -> bool {
        let mut best = -1i32;
        for i in 0..NVDEC_HEVC_SURFACES {
            if self.fs[i].used != 0
                && self.fs[i].output != 0
                && (best < 0 || self.fs[i].poc < self.fs[best as usize].poc)
            {
                best = i as i32;
            }
        }
        if best < 0 {
            return false;
        }
        let b = best as usize;
        if (self.n_out as usize) < NVDEC_HEVC_MAX_OUT {
            self.out_surface[self.n_out as usize] = best;
            self.out_poc[self.n_out as usize] = self.fs[b].poc;
            self.n_out += 1;
        }
        self.fs[b].output = 0;
        if self.fs[b].mark == 0 && best != self.cur {
            self.fs[b].used = 0;
        }
        true
    }

    fn latency_hit(&self, s: &Sps) -> bool {
        if s.max_latency_increase == 0 {
            return false;
        }
        let limit = s.max_num_reorder + s.max_latency_increase - 1; // SpsMaxLatencyPictures
        self.fs
            .iter()
            .any(|f| f.used != 0 && f.output != 0 && f.latency >= limit)
    }

    fn find_poc(&self, poc: i32, mask: i32, want_long: bool) -> i32 {
        for (i, f) in self.fs.iter().enumerate() {
            if f.used == 0 || f.mark == 0 || (if want_long { false } else { f.mark != 1 }) {
                continue;
            }
            if (f.poc & mask) == poc {
                return i as i32;
            }
        }
        -1
    }
}

impl Layout {
    /// Convenience constructor matching `nvdec_hevc_layout_for`.
    pub fn from_sps(s: &Sps) -> Self {
        crate::hevc::pic_setup::layout_for(s)
    }
}
