//! Shared harness for the golden tests.
//!
//! Every function here replays the C driving code in
//! `C:\hw\src\tests\nvdec_h264\nvdec_h264_check.c` (and the equivalent HEVC
//! loop). The emitted text must equal `tests/data/oracle.golden`, which
//! `tools/oracle/oracle.c` produced from the shipped C sources.
#![allow(
    clippy::field_reassign_with_default,
    clippy::drop_non_drop,
    clippy::unnecessary_map_or
)]
#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;

use nvgsp_video::h264::push::{Addrs, PUSH_WORDS, push as h264_push};
use nvgsp_video::h264::stream::Stream;
use nvgsp_video::h264::{
    H264Decoder, NVDEC_H264_SURFACES, PicSetup, Slice, Sps, layout_for, parse_slice,
};
use nvgsp_video::hevc;
use nvgsp_video::nal::{Nal, next_nal};
use nvgsp_video::nvenc;

pub const H264_PIC_SETUP_BYTES: usize = 764;
pub const HEVC_PIC_SETUP_BYTES: usize = 276;
pub const STATUS_BYTES: usize = 56;
pub const DPB_ENTRY_BYTES: usize = 16;

/// FNV-1a 32 (identical to `fnv()` in the oracle).
pub fn fnv(bytes: &[u8]) -> u32 {
    let mut h: u32 = 2166136261;
    for &b in bytes {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    h
}

pub fn fnv_rows<const N: usize, const M: usize>(rows: &[[u8; N]; M]) -> u32 {
    let mut h: u32 = 2166136261;
    for row in rows {
        for &b in row {
            h ^= b as u32;
            h = h.wrapping_mul(16777619);
        }
    }
    h
}

pub fn fnv_words(words: &[u32]) -> u32 {
    let mut h: u32 = 2166136261;
    for w in words {
        for b in w.to_le_bytes() {
            h ^= b as u32;
            h = h.wrapping_mul(16777619);
        }
    }
    h
}

pub fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

pub fn read_data(name: &str) -> Vec<u8> {
    let p = data_dir().join(name);
    fs::read(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

pub fn golden_lines() -> Vec<String> {
    let text = fs::read_to_string(data_dir().join("oracle.golden")).expect("oracle.golden");
    text.lines()
        .map(|l| l.to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

pub fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

/// One Annex B cursor, exactly as `h264_next_nal` walks it.
pub struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }
    pub fn next(&mut self) -> Option<Nal<'a>> {
        next_nal(self.buf, &mut self.pos)
    }
}

// ---------------------------------------------------------------------------
// H.264
// ---------------------------------------------------------------------------

pub fn h264_run(name: &str, out: &mut Vec<String>) {
    use nvgsp_video::h264::{NAL_AUD, NAL_IDR, NAL_PPS, NAL_SEI, NAL_SLICE, NAL_SPS};
    let bs = read_data(&format!("{name}.h264"));
    let mut d = Box::new(H264Decoder::new());
    let mut surf_owner = [-1i32; NVDEC_H264_SURFACES];
    let mut out_order: Vec<i32> = Vec::new();
    let mut in_buf = vec![0u8; 4 << 20];
    let mut setup = PicSetup::default();
    let mut pushbuf = [0u32; 256];
    let mut cur = Cursor::new(&bs);
    // The open picture: its first slice plus the NALs streamed so far. NALs
    // borrow `bs`, so the input buffer stays free for `begin`/`Stream`.
    let mut first_slice: Option<Slice> = None;
    let mut pict_nals: Vec<Nal<'_>> = Vec::new();
    let mut prev: Option<Slice> = None;
    let mut pics = 0i32;
    let mut max_slices = 0u32;
    let mut mmco = 0i32;
    let mut cfg_done = false;
    let mut last_sl = Slice::default();
    loop {
        let nal = cur.next();
        let is_slice = nal
            .map(|n| n.nal_type == NAL_SLICE || n.nal_type == NAL_IDR)
            .unwrap_or(false);
        let mut newpic = false;
        let mut sl = Slice::default();
        if let Some(n) = nal {
            if is_slice {
                parse_slice(n.data, &d.sps, &d.pps, &mut sl)
                    .unwrap_or_else(|e| panic!("h264 slice parse {e:?}"));
                newpic = d.new_picture(prev.as_ref(), &sl);
            }
        }
        let param_break = match nal {
            None => true,
            Some(n) => !is_slice && n.nal_type >= NAL_SEI && n.nal_type <= NAL_AUD,
        };
        if first_slice.is_some() && (nal.is_none() || newpic || param_break) {
            let surface = d
                .begin(&first_slice.unwrap(), &mut setup)
                .unwrap_or_else(|e| panic!("h264 begin {e:?}"));
            surf_owner[surface as usize] = pics;
            let lay = layout_for(&d.sps[d.sps_id as usize]);
            let mut a = Addrs::default();
            a.in_va = 0x2b00_0000_00;
            a.coloc_va = 0x2b00_4000_00;
            a.mbhist_va = 0x2b00_8000_00;
            a.history_va = 0x2b00_9000_00;
            for i in 0..NVDEC_H264_SURFACES {
                a.surface_va[i] =
                    0x2c00_0000_00 + i as u64 * ((lay.surface_bytes as u64 + 0xffff) & !0xffffu64);
            }
            a.subch = 4;
            a.obj_class = 0xc9b0;
            let mut st = Stream::new(&mut in_buf);
            for n in &pict_nals {
                st.push_slice(n)
                    .unwrap_or_else(|e| panic!("h264 slice {e:?}"));
            }
            st.end(&mut setup)
                .unwrap_or_else(|e| panic!("h264 stream end {e:?}"));
            max_slices = max_slices.max(st.slices);
            let slices = st.slices;
            drop(st);
            let n = h264_push(&a, &lay, d.pictures, d.pictures + 1, &mut pushbuf)
                .unwrap_or_else(|e| panic!("h264 push {e:?}"));
            assert_eq!(n, PUSH_WORDS);
            let f = d.fs[d.current() as usize];
            let refs = setup.dpb.iter().filter(|e| e.state != 0).count();
            if !cfg_done {
                let s: Sps = d.sps[d.sps_id as usize];
                out.push(format!(
                    "CFG {name} {}x{} mbs {}x{} level {} poc {} refs {} dpb {} reorder {} luma {} surf {} coloc {} mbhist {} hist {}",
                    s.width,
                    s.height,
                    s.pic_width_in_mbs,
                    s.frame_height_in_mbs,
                    s.level_idc,
                    s.poc_type,
                    s.max_num_ref_frames,
                    d.dpb_frames,
                    d.reorder,
                    lay.luma_bytes,
                    lay.surface_bytes,
                    lay.coloc_bytes,
                    lay.mbhist_bytes,
                    lay.history_bytes
                ));
                out.push(format!(
                    "SPSSCALE {name} {:08x} {:08x}",
                    fnv_rows(&s.scaling4),
                    fnv_rows(&s.scaling8)
                ));
                let p = d.pps[last_sl.pps_id as usize];
                out.push(format!(
                    "PPSCALE {name} {:08x} {:08x}",
                    fnv_rows(&p.scaling4),
                    fnv_rows(&p.scaling8)
                ));
                cfg_done = true;
            }
            out.push(format!(
                "PIC {name} {} surf {} poc {} {} fields {} mark {} {} fnum {} refs {} setup {:08x} push {:08x} words {} slices {} stream {} curpic {} qp {}",
                d.pictures,
                f.surface,
                f.poc_top,
                f.poc_bottom,
                f.fields,
                f.mark[0],
                f.mark[1],
                f.frame_num,
                refs,
                fnv(&setup.to_bytes()),
                fnv_words(&pushbuf[..n]),
                n,
                slices,
                setup.stream_len,
                setup.curr_pic_idx,
                setup.pic_init_qp_minus26
            ));
            d.end();
            for i in 0..d.n_out as usize {
                out_order.push(surf_owner[d.out_surface[i] as usize]);
            }
            d.n_out = 0;
            first_slice = None;
            pict_nals.clear();
            pics += 1;
        }
        let Some(nal) = nal else { break };
        if !is_slice {
            if let Err(e) = d.param_nal(&nal) {
                if nal.nal_type == NAL_SPS || nal.nal_type == NAL_PPS {
                    panic!("h264 param nal type {} {e:?}", nal.nal_type);
                }
            }
            continue;
        }
        if first_slice.is_none() {
            first_slice = Some(sl);
        }
        pict_nals.push(nal);
        if sl.n_mmco != 0 {
            mmco += 1;
        }
        prev = Some(sl);
        last_sl = sl;
    }
    d.flush();
    for i in 0..d.n_out as usize {
        out_order.push(surf_owner[d.out_surface[i] as usize]);
    }
    d.n_out = 0;
    let mut line = format!("OUT {name}");
    for v in &out_order {
        line.push_str(&format!(" {v}"));
    }
    out.push(line);
    out.push(format!(
        "TOTAL {name} pics {pics} max_slices {max_slices} mmco {mmco} pictures {}",
        d.pictures
    ));
}

// ---------------------------------------------------------------------------
// HEVC
// ---------------------------------------------------------------------------

pub fn hevc_run(name: &str, out: &mut Vec<String>) {
    let bs = read_data(&format!("{name}.h265"));
    let mut d = Box::new(hevc::HevcDecoder::new());
    let mut in_buf = vec![0u8; 4 << 20];
    let mut setup = hevc::PicSetup::default();
    let mut pushbuf = [0u32; 512];
    let mut cur = Cursor::new(&bs);
    let mut first_slice: Option<hevc::Slice> = None;
    let mut pict_nals: Vec<Nal<'_>> = Vec::new();
    let mut pics = 0i32;
    let mut max_slices = 0u32;
    let mut cfg_done = false;
    let mut last_cur = -1i32;
    let mut last_poc = 0i32;
    let mut last_skip = 0u32;
    let (mut nb, mut na, mut nl) = (0usize, 0usize, 0usize);
    let mut lay = hevc::Layout::default();
    loop {
        let nal = cur.next();
        let mut is_slice = false;
        let mut first = false;
        let mut sl = hevc::Slice::default();
        if let Some(n) = nal {
            if n.data.len() >= 3 {
                let t = (n.data[0] >> 1) & 0x3f;
                is_slice = nvgsp_video::nal::hevc_is_slice(t);
                if is_slice {
                    hevc::parse_slice(n.data, &d.sps, &d.pps, &mut sl)
                        .unwrap_or_else(|e| panic!("hevc slice parse {e:?}"));
                    first = sl.first_slice_segment_in_pic_flag != 0;
                }
            }
        }
        if first_slice.is_some() && (nal.is_none() || !is_slice || first) {
            match d.begin(&first_slice.unwrap(), &mut in_buf, &mut setup) {
                Err(nvgsp_video::Error::Skipped) => {
                    // RASL of a CRA/BLA: the C driver opened the picture and
                    // skipped it; mirror that (no slices, no output).
                }
                Err(e) => panic!("hevc begin {e:?}"),
                Ok(surface) => {
                    last_cur = surface;
                    lay = hevc::layout_for(&d.sps[d.sps_id as usize]);
                }
            }
            if last_cur >= 0 {
                last_poc = d.fs[last_cur as usize].poc;
            }
            let mut st = Stream::new(&mut in_buf);
            for n in &pict_nals {
                st.push_slice(n)
                    .unwrap_or_else(|e| panic!("hevc slice {e:?}"));
            }
            d.stream_end(&mut st, &mut setup)
                .unwrap_or_else(|e| panic!("hevc stream end {e:?}"));
            max_slices = max_slices.max(st.slices);
            let slices = st.slices;
            drop(st);

            let mut a = hevc::Addrs::default();
            a.in_va = 0x2b00_0000_00;
            a.coloc_va = 0x2b00_4000_00;
            a.filter_va = 0x2b00_c000_00;
            a.misc_va = 0x2b01_0000_00;
            for i in 0..hevc::NVDEC_HEVC_SURFACES {
                a.surface_va[i] =
                    0x2c00_0000_00 + i as u64 * ((lay.surface_bytes as u64 + 0xffff) & !0xffffu64);
            }
            a.subch = 4;
            a.obj_class = 0xc9b0;
            let n = hevc::push::push(&a, &lay, d.pictures, d.pictures + 1, &mut pushbuf)
                .unwrap_or_else(|e| panic!("hevc push {e:?}"));
            assert_eq!(n, hevc::PUSH_WORDS);
            if !cfg_done {
                let s = d.sps[d.sps_id as usize];
                out.push(format!(
                    "CFG {name} {}x{} ctb {}x{} log2cb {} poc_lsb {} dpb {} reorder {} luma {} surf {} coloc {} filter {} sao {} bsd {}",
                    s.width,
                    s.height,
                    s.ctb_width,
                    s.ctb_height,
                    s.log2_max_cb,
                    s.log2_max_poc_lsb,
                    s.max_dec_pic_buffering,
                    s.max_num_reorder,
                    lay.luma_bytes,
                    lay.surface_bytes,
                    lay.coloc_bytes,
                    lay.filter_bytes,
                    lay.sao_offset,
                    lay.bsd_offset
                ));
                out.push(format!(
                    "SPSCALE {name} {:08x} {:08x}",
                    fnv_rows(&s.scaling.list8x8),
                    fnv_rows(&s.scaling.list32x32)
                ));
                cfg_done = true;
            }
            let f = d.fs[last_cur as usize];
            out.push(format!(
                "PIC {name} {} cur {} poc {} mark {} out {} skip {} refs {} {} {} setup {:08x} push {:08x} words {} slices {} stream {}",
                d.pictures,
                last_cur,
                last_poc,
                f.mark,
                f.output,
                last_skip,
                nb,
                na,
                nl,
                fnv(&setup.to_bytes()),
                fnv_words(&pushbuf[..n]),
                n,
                slices,
                setup.stream_len
            ));
            d.end();
            first_slice = None;
            pict_nals.clear();
            pics += 1;
        }
        let Some(nal) = nal else { break };
        if !is_slice {
            if nal.data.len() >= 2 {
                let t = (nal.data[0] >> 1) & 0x3f;
                let r = d.param_nal(nal.data);
                if r.is_err() && (t == hevc::NAL_SPS || t == hevc::NAL_PPS) {
                    panic!("hevc param nal type {t} {:?}", r.err());
                }
            }
            continue;
        }
        if first {
            first_slice = Some(sl);
            last_skip = sl.skip_bits;
            nb = sl.st_rps.num_negative as usize;
            na = sl.st_rps.num_positive as usize;
            nl = sl.num_long_term as usize;
        }
        pict_nals.push(nal);
    }
    d.flush();
    let mut line = format!("OUT {name}");
    for i in 0..d.n_out as usize {
        line.push_str(&format!(" {}/{}", d.out_surface[i], d.out_poc[i]));
    }
    out.push(line);
    out.push(format!(
        "TOTAL {name} pics {pics} max_slices {max_slices} pictures {}",
        d.pictures
    ));
}

// ---------------------------------------------------------------------------
// NVENC
// ---------------------------------------------------------------------------

fn sf(out: &mut Vec<String>, name: &str, v: i64) {
    out.push(format!("SF {name} {v}"));
}

pub fn nvenc_run(out: &mut Vec<String>) {
    use nvenc::h264 as e;
    let cfgs = [
        e::Config {
            width: 320,
            height: 240,
            qp: 26,
            fps: 30,
            ipcm: 0,
            block_height: 0,
        },
        e::Config {
            width: 1920,
            height: 1080,
            qp: 32,
            fps: 60,
            ipcm: 1,
            block_height: 2,
        },
    ];
    for (c, cfg) in cfgs.iter().enumerate() {
        let l = e::layout_init(cfg).expect("nvenc layout");
        out.push(format!(
            "CFG nvenc{c} {}x{} qp {} fps {} ipcm {} bh {} pad {}x{} pitch {} luma {} surf {} bs {} hist {} coloc {}",
            l.width,
            l.height,
            cfg.qp,
            cfg.fps,
            cfg.ipcm,
            l.block_height,
            l.padded_width,
            l.padded_height,
            l.pitch,
            l.luma_bytes,
            l.surface_bytes,
            l.bitstream_bytes,
            l.history_bytes,
            l.coloc_bytes
        ));
        let mut hdr = [0u8; 256];
        let hn = e::headers(cfg, &mut hdr);
        out.push(format!("HEADERS nvenc{c}{}", hex(&hdr[..hn])));
        // deterministic NV12 frame: luma = (x*3+y*5)&0xff, chroma = (x+y)&0xff
        let mut raw = vec![0u8; (l.width * l.height * 3 / 2) as usize];
        for y in 0..l.height {
            for x in 0..l.width {
                raw[(y * l.width + x) as usize] = ((x * 3 + y * 5) & 0xff) as u8;
            }
        }
        for y in 0..l.height / 2 {
            for x in 0..l.width / 2 {
                raw[(l.width * l.height + y * (l.width / 2) + x) as usize] = ((x + y) & 0xff) as u8;
            }
        }
        let mut packed = vec![0u8; l.surface_bytes as usize + 65536];
        e::pack(&l, &raw, &mut packed).expect("nvenc pack");
        out.push(format!(
            "PACK nvenc{c} {:08x} {}",
            fnv(&packed[..l.surface_bytes as usize]),
            l.surface_bytes
        ));
        for pic in 0..2u32 {
            let s = e::setup_init(cfg, &l, pic).expect("nvenc setup");
            out.push(format!("SETUP nvenc{c}/{pic}"));
            sf(out, "magic", s.magic as i64);
            sf(out, "refw", s.refpic_cfg.frame_width_minus1 as i64);
            sf(out, "refh", s.refpic_cfg.frame_height_minus1 as i64);
            sf(out, "refpitch", s.refpic_cfg.sfc_pitch as i64);
            sf(out, "refpitchc", s.refpic_cfg.sfc_pitch_chroma as i64);
            sf(
                out,
                "refchromaoff",
                s.refpic_cfg.chroma_top_frm_offset as i64,
            );
            sf(out, "refbh", s.refpic_cfg.block_height as i64);
            sf(out, "reftiled", s.refpic_cfg.tiled_16x16 as i64);
            sf(out, "inw", s.input_cfg.frame_width_minus1 as i64);
            sf(out, "inh", s.input_cfg.frame_height_minus1 as i64);
            sf(out, "inbh", s.input_cfg.block_height as i64);
            sf(out, "intiled", s.input_cfg.tiled_16x16 as i64);
            sf(out, "outw", s.outputpic_cfg.frame_width_minus1 as i64);
            sf(out, "outh", s.outputpic_cfg.frame_height_minus1 as i64);
            sf(
                out,
                "outchromaoff",
                s.outputpic_cfg.chroma_top_frm_offset as i64,
            );
            sf(out, "sps_profile", s.sps_data.profile_idc as i64);
            sf(out, "sps_level", s.sps_data.level_idc as i64);
            sf(out, "sps_chroma", s.sps_data.chroma_format_idc as i64);
            sf(out, "sps_poc", s.sps_data.pic_order_cnt_type as i64);
            sf(out, "sps_mbs_only", s.sps_data.frame_mbs_only as i64);
            sf(
                out,
                "pps_init_qp_minus26",
                s.pps_data.pic_init_qp_minus26 as i64,
            );
            sf(
                out,
                "pps_deblock",
                s.pps_data.deblocking_filter_control_present_flag as i64,
            );
            sf(out, "rc_qp", s.rate_control.qp[0] as i64);
            sf(out, "rc_minqp", s.rate_control.min_qp[0] as i64);
            sf(out, "rc_maxqp", s.rate_control.max_qp[0] as i64);
            sf(out, "rc_rhopbi", s.rate_control.rhopbi[0] as i64);
            sf(out, "rc_framerate", s.rate_control.framerate as i64);
            sf(out, "rc_gop", s.rate_control.gop_length as i64);
            sf(
                out,
                "rc_session_max_qp",
                s.rate_control.session_max_qp as i64,
            );
            sf(out, "pc_l0", s.pic_control.l0[0] as i64);
            sf(out, "pc_l1", s.pic_control.l1[0] as i64);
            sf(out, "pc_pic_type", s.pic_control.pic_type as i64);
            sf(out, "pc_ref", s.pic_control.ref_pic_flag as i64);
            sf(out, "pc_slice_mode", s.pic_control.slice_mode as i64);
            sf(out, "pc_codec", s.pic_control.codec as i64);
            sf(out, "pc_e4byte", s.pic_control.e4byte_start_code as i64);
            sf(
                out,
                "pc_ipcm_rewind",
                s.pic_control.ipcm_rewind_enable as i64,
            );
            sf(out, "pc_idr_pic_id", s.pic_control.idr_pic_id as i64);
            sf(
                out,
                "pc_slice_stat_off",
                s.pic_control.slice_stat_offset as i64,
            );
            sf(
                out,
                "pc_mpec_stat_off",
                s.pic_control.mpec_stat_offset as i64,
            );
            sf(out, "pc_aq_stat_off", s.pic_control.aq_stat_offset as i64);
            sf(
                out,
                "pc_stats_fifo_off",
                s.pic_control.stats_fifo_offset as i64,
            );
            sf(out, "pc_strips", s.pic_control.strips_in_frame as i64);
            sf(
                out,
                "pc_row_start",
                s.pic_control.slice_encoding_row_start as i64,
            );
            sf(
                out,
                "pc_row_num",
                s.pic_control.slice_encoding_row_num as i64,
            );
            sf(out, "pc_hist_buf", s.pic_control.hist_buf_size as i64);
            sf(
                out,
                "pc_bitstream_buf",
                s.pic_control.bitstream_buf_size as i64,
            );
            sf(
                out,
                "pc_max_byte",
                s.pic_control.max_byte_count_before_resid_zero as i64,
            );
            sf(out, "pc_pic_struct", s.pic_control.pic_struct as i64);
            sf(out, "sl_num_mb", s.slice.num_mb as i64);
            sf(out, "sl_qp_avr", s.slice.qp_avr as i64);
            sf(out, "sl_qp_min", s.slice.qp_slice_min as i64);
            sf(out, "sl_qp_max", s.slice.qp_slice_max as i64);
            sf(out, "sl_force_intra", s.slice.force_intra as i64);
            sf(
                out,
                "sl_disable_deblock",
                s.slice.disable_deblocking_filter_idc as i64,
            );
            sf(out, "me_hint0", s.me.hint_type0 as i64);
            sf(out, "me_hint1", s.me.hint_type1 as i64);
            sf(out, "me_hint2", s.me.hint_type2 as i64);
            sf(out, "me_hint3", s.me.hint_type3 as i64);
            sf(out, "me_hint4", s.me.hint_type4 as i64);
            sf(out, "md_4x4", s.md.intra_luma4x4_mode_enable as i64);
            sf(out, "md_16x16", s.md.intra_luma16x16_mode_enable as i64);
            sf(out, "md_chroma", s.md.intra_chroma_mode_enable as i64);
            sf(out, "md_most_prob", s.md.intra_most_prob_force_on as i64);
            sf(out, "md_early", s.md.early_intra_mode_control as i64);
            sf(out, "md_ip_search", s.md.ip_search_mode as i64);
            sf(out, "md_force_ipcm", s.md.force_ipcm as i64);
            sf(out, "gpt", s.gp_timer_timeout_val as i64);

            let mut a = e::Addresses::default();
            a.setup = 0x2b00_0000_00;
            a.status = 0x2b00_1000_00;
            a.bitstream = 0x2b00_2000_00;
            a.input = 0x2b01_0000_00;
            a.recon = 0x2b02_0000_00;
            a.history = 0x2b03_0000_00;
            a.coloc = 0x2b04_0000_00;
            a.scratch = 0x2b05_0000_00;
            a.mepred = 0x2b06_0000_00;
            a.subchannel = 3;
            let mut push = [0u32; 128];
            let n = e::push(&a, &l, pic, pic + 7, e::PushSkip(0), &mut push).unwrap();
            let mut line = format!("PUSH nvenc{c}/{pic} 0");
            for w in &push[..n] {
                line.push_str(&format!(" {w:08x}"));
            }
            out.push(line);
            for sk in 1..8u32 {
                let bits = if sk == 7 { 0x7f } else { sk };
                let m = e::push(&a, &l, pic, pic + 7, e::PushSkip(bits), &mut push).unwrap();
                let mut line = format!("PUSH nvenc{c}/{pic} {sk}");
                for w in &push[..m] {
                    line.push_str(&format!(" {w:08x}"));
                }
                out.push(line);
            }
        }
        // status decoding
        let mut status = vec![0u8; 4096];
        let mut bitstream = vec![0u8; 8192];
        let (s_off, s_size) = (64usize, 40usize);
        bitstream[s_off + 3] = 1;
        bitstream[s_off + 4] = 0x65;
        for i in 5..s_size {
            bitstream[s_off + i] = (i * 7) as u8;
        }
        let put_status = |status: &mut [u8], error: u32| {
            status[0..4].copy_from_slice(&5u32.to_le_bytes());
            status[4..8].copy_from_slice(&error.to_le_bytes());
            status[8..12].copy_from_slice(&((s_size as u32) * 8).to_le_bytes());
            status[16..18].copy_from_slice(&3u16.to_le_bytes());
            status[18..20].copy_from_slice(&1u16.to_le_bytes());
            status[128..132].copy_from_slice(&(s_off as u32).to_le_bytes());
            status[132..136].copy_from_slice(&(s_size as u32).to_le_bytes());
        };
        put_status(&mut status, 0);
        let (o, b) = e::result(&status, 5, &bitstream).expect("result ok");
        out.push(format!("RESULT ok 0 {o} {b}"));
        out.push(format!(
            "RESULT badpic {}",
            if e::result(&status, 6, &bitstream).is_ok() {
                0
            } else {
                -1
            }
        ));
        bitstream[s_off + 4] = 0x41;
        out.push(format!(
            "RESULT nonidr {}",
            if e::result(&status, 5, &bitstream).is_ok() {
                0
            } else {
                -1
            }
        ));
        bitstream[s_off + 4] = 0x05;
        out.push(format!(
            "RESULT noref {}",
            if e::result(&status, 5, &bitstream).is_ok() {
                0
            } else {
                -1
            }
        ));
        bitstream[s_off + 4] = 0x65;
        put_status(&mut status, 1);
        out.push(format!(
            "RESULT error {}",
            if e::result(&status, 5, &bitstream).is_ok() {
                0
            } else {
                -1
            }
        ));
        put_status(&mut status, 0);
        status[132..136].copy_from_slice(&9000u32.to_le_bytes());
        out.push(format!(
            "RESULT bounds {}",
            if e::result(&status, 5, &bitstream).is_ok() {
                0
            } else {
                -1
            }
        ));
    }
}
