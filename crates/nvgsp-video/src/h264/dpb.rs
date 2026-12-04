//! H.264 decoding-process state: POC (8.2.1), reference marking (8.2.5),
//! output order (C.4) and the NVDEC picture setup.
//!
//! Port of `nvdec/nvdec_h264.c` (`nvdec_h264_init`, `nvdec_h264_param_nal`,
//! `nvdec_h264_new_picture`, `nvdec_h264_begin`, `nvdec_h264_end`,
//! `nvdec_h264_flush` and every static helper above them).

use crate::error::{Error, Result};
use crate::h264::parse::{
    H264_MAX_PPS, H264_MAX_SPS, Mmco, NAL_PPS, NAL_SPS, Pps, Slice, Sps, dpb_frames, parse_pps,
    parse_sps,
};
use crate::h264::pic_setup::PicSetup;
use crate::nal::Nal;

/// C: `NVDEC_H264_SURFACES`.
pub const NVDEC_H264_SURFACES: usize = 17;
/// C: `NVDEC_H264_MAX_OUT`.
pub const NVDEC_H264_MAX_OUT: usize = 32;

/// C: `nvdec_h264_frame`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct H264Frame {
    /// Frame store occupied.
    pub used: i32,
    /// 0..16, -1 = non-existing frame (gap).
    pub surface: i32,
    /// Decoded fields: 1 top, 2 bottom, 3 both (frames).
    pub fields: i32,
    /// Decoded as field picture(s).
    pub field_coded: i32,
    /// Top, bottom: 0 unused, 1 short-term, 2 long-term.
    pub mark: [i32; 2],
    pub frame_num: i32,
    pub long_term_frame_idx: i32,
    /// Valid for the fields in `fields`.
    pub poc_top: i32,
    pub poc_bottom: i32,
    /// Needed for output.
    pub output: i32,
    /// NVDEC `dpb[]` position while a reference, else -1.
    pub dpb_slot: i32,
}

impl Default for H264Frame {
    fn default() -> Self {
        Self {
            used: 0,
            surface: -1,
            fields: 0,
            field_coded: 0,
            mark: [0, 0],
            frame_num: 0,
            long_term_frame_idx: 0,
            poc_top: 0,
            poc_bottom: 0,
            output: 0,
            dpb_slot: -1,
        }
    }
}

/// C: `nvdec_h264_dec`.
pub struct H264Decoder {
    pub sps: [Sps; H264_MAX_SPS],
    pub pps: [Pps; H264_MAX_PPS],
    /// Active SPS (-1 none).
    pub sps_id: i32,
    pub fs: [H264Frame; NVDEC_H264_SURFACES],
    pub dpb_frames: i32,
    pub reorder: i32,
    // POC / frame_num state
    pub(crate) prev_poc_msb: i32,
    pub(crate) prev_poc_lsb: i32,
    pub(crate) prev_frame_num_offset: i32,
    pub(crate) prev_frame_num: i32,
    pub(crate) prev_ref_frame_num: i32,
    pub(crate) prev_mmco5: i32,
    /// -1 = "no long-term frame indices".
    pub(crate) max_long_term_frame_idx: i32,
    /// `SET_PICTURE_INDEX` counter.
    pub pictures: u32,
    // current picture (between begin and end)
    pub(crate) cur: i32,
    /// Present in `nvdec_h264_dec` but never written by the C code either;
    /// kept so the state struct matches the header one-for-one.
    #[allow(dead_code)]
    pub(crate) cur_ref_idc: i32,
    #[allow(dead_code)]
    pub(crate) cur_idr: i32,
    pub(crate) cur_poc_msb: i32,
    pub(crate) cur_frame_num_offset: i32,
    /// Current picture is a second field.
    pub(crate) cur_second: i32,
    /// Store with a first field awaiting its pair, -1.
    pub(crate) open_field: i32,
    pub(crate) cur_slice: Slice,
    // output queue (display order), drained by the caller
    pub out_surface: [i32; NVDEC_H264_MAX_OUT],
    pub out_poc: [i32; NVDEC_H264_MAX_OUT],
    pub n_out: i32,
}

impl Default for H264Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl H264Decoder {
    /// C: `nvdec_h264_init`. The C decoder is a large static (≈170 KiB with the
    /// parameter-set tables), so callers usually keep it in a `Box`; the
    /// integration tests do the same.
    pub fn new() -> Self {
        let mut d = Self {
            sps: [Sps::default(); H264_MAX_SPS],
            pps: [Pps::default(); H264_MAX_PPS],
            sps_id: -1,
            fs: [H264Frame::default(); NVDEC_H264_SURFACES],
            dpb_frames: 0,
            reorder: 0,
            prev_poc_msb: 0,
            prev_poc_lsb: 0,
            prev_frame_num_offset: 0,
            prev_frame_num: 0,
            prev_ref_frame_num: 0,
            prev_mmco5: 0,
            max_long_term_frame_idx: -1,
            pictures: 0,
            cur: -1,
            cur_ref_idc: 0,
            cur_idr: 0,
            cur_poc_msb: 0,
            cur_frame_num_offset: 0,
            cur_second: 0,
            open_field: -1,
            cur_slice: Slice::default(),
            out_surface: [0; NVDEC_H264_MAX_OUT],
            out_poc: [0; NVDEC_H264_MAX_OUT],
            n_out: 0,
        };
        for f in d.fs.iter_mut() {
            f.surface = -1;
            f.dpb_slot = -1;
        }
        d
    }

    /// C: `nvdec_h264_param_nal` — SPS / PPS NALs (other types ignored).
    pub fn param_nal(&mut self, nal: &Nal<'_>) -> Result<()> {
        if nal.nal_type == NAL_SPS {
            let mut s = Sps::default();
            parse_sps(nal.data, &mut s)?;
            if s.id < 0 || s.id >= H264_MAX_SPS as i32 {
                return Err(Error::Param);
            }
            self.sps[s.id as usize] = s;
        } else if nal.nal_type == NAL_PPS {
            let mut p = Pps::default();
            parse_pps(nal.data, &self.sps, &mut p)?;
            if p.id < 0 || p.id >= H264_MAX_PPS as i32 {
                return Err(Error::Param);
            }
            self.pps[p.id as usize] = p;
        }
        Ok(())
    }

    /// C: `nvdec_h264_new_picture` — 7.4.1.2.4: does slice `b` start a new
    /// picture after slice `a`? `None` for `a` means "no previous slice" and
    /// returns `true`, like the C NULL check.
    pub fn new_picture(&self, a: Option<&Slice>, b: &Slice) -> bool {
        let Some(a) = a else { return true };
        if a.pps_id < 0
            || a.pps_id >= H264_MAX_PPS as i32
            || b.pps_id < 0
            || b.pps_id >= H264_MAX_PPS as i32
        {
            return true;
        }
        let pa = &self.pps[a.pps_id as usize];
        let pb = &self.pps[b.pps_id as usize];
        if pa.sps_id < 0
            || pa.sps_id >= H264_MAX_SPS as i32
            || pb.sps_id < 0
            || pb.sps_id >= H264_MAX_SPS as i32
        {
            return true;
        }
        if b.first_mb_in_slice == 0 {
            return true;
        }
        if a.frame_num != b.frame_num
            || a.pps_id != b.pps_id
            || a.field_pic_flag != b.field_pic_flag
            || a.bottom_field_flag != b.bottom_field_flag
            || (a.nal_ref_idc == 0) != (b.nal_ref_idc == 0)
            || a.idr != b.idr
            || (a.idr && a.idr_pic_id != b.idr_pic_id)
        {
            return true;
        }
        let s = &self.sps[pb.sps_id as usize];
        if s.poc_type == 0
            && (a.pic_order_cnt_lsb != b.pic_order_cnt_lsb
                || a.delta_pic_order_cnt_bottom != b.delta_pic_order_cnt_bottom)
        {
            return true;
        }
        if s.poc_type == 1
            && (a.delta_pic_order_cnt[0] != b.delta_pic_order_cnt[0]
                || a.delta_pic_order_cnt[1] != b.delta_pic_order_cnt[1])
        {
            return true;
        }
        false
    }

    /// C: `nvdec_h264_begin` — POC, gaps, IDR flush, surface and pic setup.
    /// Returns the surface index.
    pub fn begin(&mut self, sl: &Slice, setup: &mut PicSetup) -> Result<i32> {
        if sl.pps_id < 0 || sl.pps_id >= H264_MAX_PPS as i32 || !self.pps[sl.pps_id as usize].valid
        {
            return Err(Error::Param);
        }
        let p = self.pps[sl.pps_id as usize];
        if p.sps_id < 0 || p.sps_id >= H264_MAX_SPS as i32 || !self.sps[p.sps_id as usize].valid {
            return Err(Error::Param);
        }
        let s = self.sps[p.sps_id as usize];
        if sl.field_pic_flag != 0 && s.frame_mbs_only_flag != 0 {
            return Err(Error::Field);
        }
        if s.chroma_format_idc != 1 || s.bit_depth_luma != 8 || s.bit_depth_chroma != 8 {
            return Err(Error::Format);
        }
        if self.sps_id != p.sps_id {
            self.activate(p.sps_id);
        }
        self.n_out = 0;
        let field = sl.field_pic_flag != 0;
        let parity = if field {
            if sl.bottom_field_flag != 0 { 2 } else { 1 }
        } else {
            3
        };
        // 7.4.1.2.4 / C.4.5: the second field of a pair goes into the frame
        // store of the first field that was decoded just before it.
        let mut second = false;
        if field && self.open_field >= 0 {
            let o = self.fs[self.open_field as usize];
            second = o.used != 0
                && o.fields == (3 ^ parity)
                && !sl.idr
                && o.frame_num == sl.frame_num
                && is_ref(&o) == (sl.nal_ref_idc != 0);
        }
        let first_slot = self.open_field;
        self.open_field = -1; // an unpaired first field stays a single field
        let max_fn = 1i32 << s.log2_max_frame_num;
        if second {
            // same frame_num: no gap, no IDR
        } else if sl.idr {
            self.unmark_all();
            if sl.no_output_of_prior_pics_flag != 0 {
                for f in self.fs.iter_mut() {
                    f.output = 0;
                }
            }
            self.bump_all(-1);
            self.cleanup();
            self.prev_ref_frame_num = 0;
            self.prev_frame_num = 0;
            self.prev_frame_num_offset = 0;
            self.prev_mmco5 = 0;
        } else if sl.frame_num != self.prev_ref_frame_num
            && sl.frame_num != (self.prev_ref_frame_num + 1) % max_fn
        {
            self.fill_gap(&s, sl.frame_num)?;
        }
        let (top, bottom) = self.compute_poc(&s, sl);
        let f_index;
        if second {
            let slot = first_slot;
            let f = &mut self.fs[slot as usize];
            if parity == 1 {
                f.poc_top = top;
            } else {
                f.poc_bottom = bottom;
            }
            f.fields = 3;
            f_index = slot;
        } else {
            let slot = self.free_slot();
            let surf = self.free_surface();
            if slot < 0 || surf < 0 {
                return Err(Error::NoSurface);
            }
            let f = &mut self.fs[slot as usize];
            *f = H264Frame::default();
            f.used = 1;
            f.surface = surf;
            f.frame_num = sl.frame_num;
            f.fields = parity;
            f.field_coded = field as i32;
            f.poc_top = if parity & 1 != 0 { top } else { 0 };
            f.poc_bottom = if parity & 2 != 0 { bottom } else { 0 };
            f.output = 1;
            f.dpb_slot = -1;
            if field {
                self.open_field = slot; // until the next picture's begin
            }
            f_index = slot;
        }
        self.cur = f_index;
        self.cur_second = second as i32;
        self.cur_slice = *sl;
        // stable NVDEC dpb[] slots for the references
        for i in 0..NVDEC_H264_SURFACES {
            let r = self.fs[i];
            if r.used == 0 || !is_ref(&r) || r.dpb_slot >= 0 {
                continue;
            }
            for k in 0..16 {
                let mut taken = false;
                for j in 0..NVDEC_H264_SURFACES {
                    taken = self.fs[j].used != 0 && is_ref(&self.fs[j]) && self.fs[j].dpb_slot == k;
                    if taken {
                        break;
                    }
                }
                if !taken {
                    self.fs[i].dpb_slot = k;
                    break;
                }
            }
        }
        let f = self.fs[f_index as usize];
        self.fill_setup(&s, &p, sl, &f, setup);
        Ok(f.surface)
    }

    /// C: `d->cur` — index of the picture between `begin` and `end`, -1 when
    /// no picture is open. The C tests read it directly.
    pub fn current(&self) -> i32 {
        self.cur
    }

    /// C: `nvdec_h264_end` — reference marking and output bumping.
    pub fn end(&mut self) {
        if self.cur < 0 {
            return;
        }
        let sl = self.cur_slice;
        let s = self.active_sps();
        let cur = self.cur;
        let field = sl.field_pic_flag != 0;
        let par: i32 = if field {
            if sl.bottom_field_flag != 0 { 1 } else { 0 }
        } else {
            -1
        };
        let mut mmco5 = false;
        {
            let mut f = self.fs[cur as usize];
            if sl.nal_ref_idc != 0 {
                if sl.idr {
                    if sl.long_term_reference_flag != 0 {
                        set_mark(&mut f, par, 2);
                        f.long_term_frame_idx = 0;
                        self.max_long_term_frame_idx = 0;
                    } else {
                        set_mark(&mut f, par, 1);
                        self.max_long_term_frame_idx = -1;
                    }
                } else {
                    let mut made_long = false;
                    if sl.adaptive_ref_pic_marking_mode_flag != 0 {
                        let cur_pic_num = if field {
                            2 * sl.frame_num + 1
                        } else {
                            sl.frame_num
                        };
                        for k in 0..sl.n_mmco as usize {
                            let m: Mmco = sl.mmco[k];
                            let pic_num_x = cur_pic_num - (m.diff_pic_nums_minus1 + 1);
                            match m.op {
                                1 => {
                                    if let Some((t, fld)) = self.find_pic(&sl, false, pic_num_x) {
                                        set_mark(&mut self.fs[t], fld, 0);
                                    }
                                }
                                2 => {
                                    if let Some((t, fld)) =
                                        self.find_pic(&sl, true, m.long_term_pic_num)
                                    {
                                        set_mark(&mut self.fs[t], fld, 0);
                                    }
                                }
                                3 => {
                                    if let Some((t, fld)) = self.find_pic(&sl, false, pic_num_x) {
                                        self.free_long_idx(m.long_term_frame_idx, t as i32);
                                        let mut r = self.fs[t];
                                        // a field joining a long-term field of
                                        // another index
                                        if has_mark(&r, 2)
                                            && r.long_term_frame_idx != m.long_term_frame_idx
                                        {
                                            unmark(&mut r, 2);
                                        }
                                        set_mark(&mut r, fld, 2);
                                        r.long_term_frame_idx = m.long_term_frame_idx;
                                        self.fs[t] = r;
                                    }
                                }
                                4 => {
                                    for i in 0..NVDEC_H264_SURFACES {
                                        let mut r = self.fs[i];
                                        if r.used != 0
                                            && has_mark(&r, 2)
                                            && r.long_term_frame_idx
                                                > m.max_long_term_frame_idx_plus1 - 1
                                        {
                                            unmark(&mut r, 2);
                                            self.fs[i] = r;
                                        }
                                    }
                                    self.max_long_term_frame_idx =
                                        m.max_long_term_frame_idx_plus1 - 1;
                                }
                                5 => {
                                    self.unmark_all();
                                    mmco5 = true;
                                    self.max_long_term_frame_idx = -1;
                                }
                                6 => {
                                    self.free_long_idx(m.long_term_frame_idx, self.cur);
                                    if has_mark(&f, 2)
                                        && f.long_term_frame_idx != m.long_term_frame_idx
                                    {
                                        unmark(&mut f, 2);
                                    }
                                    set_mark(&mut f, par, 2);
                                    f.long_term_frame_idx = m.long_term_frame_idx;
                                    made_long = true;
                                }
                                _ => {}
                            }
                        }
                    } else if !(self.cur_second != 0 && f.mark[(1 - par) as usize] == 1) {
                        // 8.2.5.3 is skipped for the second field of a pair
                        // whose first field is short-term.
                        self.sliding_window(&s, sl.frame_num, self.cur);
                    }
                    if !made_long {
                        set_mark(&mut f, par, 1);
                    }
                }
                if mmco5 {
                    if field {
                        if par == 0 {
                            f.poc_top = 0;
                        } else {
                            f.poc_bottom = 0;
                        }
                    } else {
                        let t = if f.poc_top < f.poc_bottom {
                            f.poc_top
                        } else {
                            f.poc_bottom
                        };
                        f.poc_top -= t;
                        f.poc_bottom -= t;
                    }
                    f.frame_num = 0;
                }
                self.prev_ref_frame_num = if mmco5 { 0 } else { sl.frame_num };
                self.prev_poc_msb = if mmco5 { 0 } else { self.cur_poc_msb };
                self.prev_poc_lsb = if !mmco5 {
                    sl.pic_order_cnt_lsb
                } else if par == 1 {
                    0
                } else {
                    f.poc_top
                };
            }
            self.fs[cur as usize] = f;
        }
        if mmco5 {
            self.bump_all(self.cur); // C.4.5.3: prior pictures all go out first
        }
        self.prev_frame_num_offset = if mmco5 { 0 } else { self.cur_frame_num_offset };
        self.prev_frame_num = if mmco5 { 0 } else { sl.frame_num };
        self.prev_mmco5 = mmco5 as i32;
        self.cur = -1;
        self.cleanup();
        while (self.count(1) > self.reorder || self.count(0) > self.dpb_frames) && self.bump_one(-1)
        {
        }
        self.pictures = self.pictures.wrapping_add(1);
    }

    /// C: `nvdec_h264_flush`.
    pub fn flush(&mut self) {
        self.n_out = 0;
        self.open_field = -1;
        self.bump_all(-1);
        self.cleanup();
    }

    // ------------------------------------------------------------------
    // helpers (static functions of nvdec_h264.c)
    // ------------------------------------------------------------------

    /// The active SPS, or a zeroed one when none is active. The C code indexes
    /// `sps[sps_id]` unchecked (UB with `sps_id < 0`); callers of this helper
    /// are only reached after `begin` activated one.
    pub(crate) fn active_sps(&self) -> Sps {
        usize::try_from(self.sps_id)
            .ok()
            .and_then(|i| self.sps.get(i))
            .copied()
            .unwrap_or_default()
    }

    fn free_long_idx(&mut self, idx: i32, keep: i32) {
        for i in 0..NVDEC_H264_SURFACES {
            let mut r = self.fs[i];
            if i as i32 != keep && r.used != 0 && has_mark(&r, 2) && r.long_term_frame_idx == idx {
                unmark(&mut r, 2);
                self.fs[i] = r;
            }
        }
    }

    fn find_pic(&self, sl: &Slice, long_term: bool, num: i32) -> Option<(usize, i32)> {
        let s = self.active_sps();
        let max_fn = 1i32 << s.log2_max_frame_num;
        let want = if long_term { 2 } else { 1 };
        let par = if sl.bottom_field_flag != 0 { 1 } else { 0 };
        for i in 0..NVDEC_H264_SURFACES {
            let r = &self.fs[i];
            if r.used == 0 {
                continue;
            }
            let base = if long_term {
                r.long_term_frame_idx
            } else {
                frame_num_wrap(r.frame_num, sl.frame_num, max_fn)
            };
            if sl.field_pic_flag == 0 {
                if i as i32 != self.cur && r.mark[0] == want && r.mark[1] == want && base == num {
                    return Some((i, -1));
                }
                continue;
            }
            for k in 0..2 {
                if r.mark[k] == want && 2 * base + ((k as i32) == par) as i32 == num {
                    return Some((i, k as i32));
                }
            }
        }
        None
    }

    fn bump_one(&mut self, skip: i32) -> bool {
        let mut best: i32 = -1;
        for i in 0..NVDEC_H264_SURFACES {
            let f = &self.fs[i];
            if i as i32 == skip || i as i32 == self.open_field || f.used == 0 || f.output == 0 {
                continue;
            }
            if best < 0 || frame_poc(f) < frame_poc(&self.fs[best as usize]) {
                best = i as i32;
            }
        }
        if best < 0 {
            return false;
        }
        let f = &mut self.fs[best as usize];
        if (self.n_out as usize) < NVDEC_H264_MAX_OUT {
            self.out_surface[self.n_out as usize] = f.surface;
            self.out_poc[self.n_out as usize] = frame_poc(f);
            self.n_out += 1;
        }
        f.output = 0;
        if !is_ref(f) {
            f.used = 0;
        }
        true
    }

    fn bump_all(&mut self, skip: i32) {
        while self.bump_one(skip) {}
    }

    fn cleanup(&mut self) {
        for i in 0..NVDEC_H264_SURFACES {
            let mut f = self.fs[i];
            if f.used != 0 && !is_ref(&f) && f.output == 0 && i as i32 != self.cur {
                f.used = 0;
            }
            if f.used == 0 || !is_ref(&f) {
                f.dpb_slot = -1;
            }
            self.fs[i] = f;
        }
    }

    /// `what`: 0 used, 1 output, 2 ref.
    fn count(&self, what: i32) -> i32 {
        let mut n = 0;
        for f in self.fs.iter() {
            n += (f.used != 0
                && (what == 0 || (what == 1 && f.output != 0) || (what == 2 && is_ref(f))))
                as i32;
        }
        n
    }

    fn sliding_window(&mut self, s: &Sps, cur_fn: i32, skip: i32) {
        let max_refs = if s.max_num_ref_frames > 1 {
            s.max_num_ref_frames
        } else {
            1
        };
        let max_fn = 1i32 << s.log2_max_frame_num;
        loop {
            let mut refs = 0;
            let mut oldest: i32 = -1;
            for i in 0..NVDEC_H264_SURFACES {
                let f = &self.fs[i];
                if i as i32 == skip || f.used == 0 || !is_ref(f) {
                    continue;
                }
                refs += 1;
                if has_mark(f, 1)
                    && (oldest < 0
                        || frame_num_wrap(f.frame_num, cur_fn, max_fn)
                            < frame_num_wrap(self.fs[oldest as usize].frame_num, cur_fn, max_fn))
                {
                    oldest = i as i32;
                }
            }
            if refs < max_refs || oldest < 0 {
                return;
            }
            let mut f = self.fs[oldest as usize];
            unmark(&mut f, 1);
            self.fs[oldest as usize] = f;
        }
    }

    fn free_slot(&mut self) -> i32 {
        loop {
            for i in 0..NVDEC_H264_SURFACES {
                if self.fs[i].used == 0 {
                    return i as i32;
                }
            }
            if !self.bump_one(-1) {
                return -1;
            }
        }
    }

    fn free_surface(&self) -> i32 {
        for s in 0..NVDEC_H264_SURFACES {
            let mut busy = false;
            for i in 0..NVDEC_H264_SURFACES {
                if self.fs[i].used != 0 && self.fs[i].surface == s as i32 {
                    busy = true;
                    break;
                }
            }
            if !busy {
                return s as i32;
            }
        }
        -1
    }

    fn unmark_all(&mut self) {
        for f in self.fs.iter_mut() {
            f.mark = [0, 0];
        }
    }

    /// Activate an SPS: a new sequence (size / DPB change) starts from empty.
    fn activate(&mut self, sps_id: i32) {
        if sps_id < 0 || sps_id >= H264_MAX_SPS as i32 {
            return;
        }
        let s = self.sps[sps_id as usize];
        if self.sps_id >= 0 {
            let o = self.sps[self.sps_id as usize];
            if o.pic_width_in_mbs != s.pic_width_in_mbs
                || o.frame_height_in_mbs != s.frame_height_in_mbs
            {
                self.unmark_all();
                self.open_field = -1;
                self.bump_all(-1);
                self.cleanup();
            }
        }
        self.sps_id = sps_id;
        self.dpb_frames = dpb_frames(&s);
        self.reorder = if s.bitstream_restriction_flag != 0 {
            s.num_reorder_frames
        } else {
            self.dpb_frames
        };
        if self.reorder > self.dpb_frames {
            self.reorder = self.dpb_frames;
        }
    }

    /// 8.2.1. Frames: both field POCs; field pictures: the POC of the coded
    /// field in both slots (the caller stores it under its parity).
    fn compute_poc(&mut self, s: &Sps, sl: &Slice) -> (i32, i32) {
        let field = sl.field_pic_flag != 0;
        if s.poc_type == 0 {
            let max_lsb = 1i32 << s.log2_max_poc_lsb;
            let lsb = sl.pic_order_cnt_lsb;
            let pmsb = if sl.idr { 0 } else { self.prev_poc_msb };
            let plsb = if sl.idr { 0 } else { self.prev_poc_lsb };
            let mut msb = pmsb;
            if lsb < plsb && plsb - lsb >= max_lsb / 2 {
                msb = pmsb + max_lsb;
            } else if lsb > plsb && lsb - plsb > max_lsb / 2 {
                msb = pmsb - max_lsb;
            }
            self.cur_poc_msb = msb;
            let top = msb + lsb;
            let bottom = if field {
                top
            } else {
                top + sl.delta_pic_order_cnt_bottom
            };
            return (top, bottom);
        }
        let max_fn = 1i32 << s.log2_max_frame_num;
        let prev_off = if self.prev_mmco5 != 0 {
            0
        } else {
            self.prev_frame_num_offset
        };
        let mut off = 0;
        if !sl.idr {
            off = if self.prev_frame_num > sl.frame_num {
                prev_off + max_fn
            } else {
                prev_off
            };
        }
        self.cur_frame_num_offset = off;
        if s.poc_type == 1 {
            let mut abs = if s.num_ref_frames_in_poc_cycle != 0 {
                off + sl.frame_num
            } else {
                0
            };
            if sl.nal_ref_idc == 0 && abs > 0 {
                abs -= 1;
            }
            let mut expected = 0;
            if abs > 0 {
                let mut delta_cycle = 0;
                for i in 0..s.num_ref_frames_in_poc_cycle as usize {
                    delta_cycle += s.offset_for_ref_frame[i];
                }
                let cycles = (abs - 1) / s.num_ref_frames_in_poc_cycle;
                let in_cycle = (abs - 1) % s.num_ref_frames_in_poc_cycle;
                expected = cycles * delta_cycle;
                for i in 0..=in_cycle as usize {
                    expected += s.offset_for_ref_frame[i];
                }
            }
            if sl.nal_ref_idc == 0 {
                expected += s.offset_for_non_ref_pic;
            }
            if field {
                let v = expected
                    + sl.delta_pic_order_cnt[0]
                    + if sl.bottom_field_flag != 0 {
                        s.offset_for_top_to_bottom_field
                    } else {
                        0
                    };
                (v, v)
            } else {
                let top = expected + sl.delta_pic_order_cnt[0];
                let bottom = top + s.offset_for_top_to_bottom_field + sl.delta_pic_order_cnt[1];
                (top, bottom)
            }
        } else {
            let mut t = 0;
            if !sl.idr {
                t = 2 * (off + sl.frame_num) - (sl.nal_ref_idc == 0) as i32;
            }
            (t, t)
        }
    }

    /// 8.2.5.2: frame_num gap -> "non-existing" short-term frames.
    fn fill_gap(&mut self, s: &Sps, frame_num: i32) -> Result<()> {
        let max_fn = 1i32 << s.log2_max_frame_num;
        let mut unused = (self.prev_ref_frame_num + 1) % max_fn;
        let mut guard = 0;
        while unused != frame_num && guard < max_fn {
            self.sliding_window(s, unused, -1);
            self.cleanup();
            let slot = self.free_slot();
            if slot < 0 {
                return Err(Error::NoSurface);
            }
            let f = &mut self.fs[slot as usize];
            *f = H264Frame::default();
            f.used = 1;
            f.surface = -1;
            f.fields = 3;
            f.mark = [1, 1];
            f.frame_num = unused;
            f.dpb_slot = -1;
            if self.prev_frame_num > unused {
                self.prev_frame_num_offset += max_fn;
            }
            self.prev_frame_num = unused;
            self.prev_mmco5 = 0;
            self.prev_ref_frame_num = unused;
            unused = (unused + 1) % max_fn;
            guard += 1;
            while self.count(0) > self.dpb_frames && self.bump_one(-1) {}
        }
        Ok(())
    }
}

fn is_ref(f: &H264Frame) -> bool {
    f.mark[0] != 0 || f.mark[1] != 0
}

fn has_mark(f: &H264Frame, m: i32) -> bool {
    f.mark[0] == m || f.mark[1] == m
}

fn unmark(f: &mut H264Frame, m: i32) {
    for k in 0..2 {
        if f.mark[k] == m {
            f.mark[k] = 0;
        }
    }
}

fn frame_poc(f: &H264Frame) -> i32 {
    if f.fields == 1 {
        return f.poc_top;
    }
    if f.fields == 2 {
        return f.poc_bottom;
    }
    if f.poc_top < f.poc_bottom {
        f.poc_top
    } else {
        f.poc_bottom
    }
}

fn frame_num_wrap(fn_: i32, cur_fn: i32, max_fn: i32) -> i32 {
    if fn_ > cur_fn { fn_ - max_fn } else { fn_ }
}

fn set_mark(f: &mut H264Frame, field: i32, m: i32) {
    if field < 0 {
        f.mark = [m, m];
    } else {
        f.mark[field as usize] = m;
    }
}
