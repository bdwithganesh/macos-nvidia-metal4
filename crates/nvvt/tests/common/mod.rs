//! Shared harness: real H.264 vectors, an `avcC` builder, and a session wired
//! to the recording mocks.
//!
//! The vectors are the project's own NVDEC test clips
//! (`C:\hw\src\tests\nvdec_h264\vectors`, x264 encodes with a `.md5` per
//! frame). `base_ip` is I+P (24 pictures), `main_b` has B-frames (40
//! pictures), `mbaff_tff` is MBAFF (`frame_mbs_only_flag == 0`, 30 pictures),
//! so the parse/DPB conditions the plug-in keys on are all reachable.

#![allow(dead_code)]

use std::cell::RefCell;
use std::rc::Rc;

use nvgsp_video::h264::{H264Decoder, parse_slice};
use nvgsp_video::hevc;
use nvgsp_video::nal::next_nal;

use nvvt::mock::{EngineLog, MockClock, MockEngine, MockVtSession, VtLog};
use nvvt::osstatus::{NO_ERR, Status};
use nvvt::{Config, FrameToken, H264FormatDescription, HevcFormatDescription, Object};

pub const BASE_IP: &[u8] = include_bytes!("../data/base_ip.h264");
pub const MAIN_B: &[u8] = include_bytes!("../data/main_b.h264");
pub const MBAFF_TFF: &[u8] = include_bytes!("../data/mbaff_tff.h264");

/// `C:\hw\src\tests\nvdec_hevc\vectors\hevc_ip.h265` — 24 pictures, I+P,
/// 176x144 Main 8-bit.
pub const HEVC_IP: &[u8] = include_bytes!("../data/hevc_ip.h265");
/// `C:\hw\src\tests\nvdec_hevc\vectors\hevc_b.h265` — 40 pictures with
/// B-frames, 200x120 Main 8-bit.
pub const HEVC_B: &[u8] = include_bytes!("../data/hevc_b.h265");
/// `main_b_scaling.h265` — 20 pictures, 208x120, scaling lists present.
pub const MAIN_B_SCALING: &[u8] = include_bytes!("../data/main_b_scaling.h265");

pub const H264_FOURCC: u32 = 0x6176_6331;
pub const HEVC_FOURCC: u32 = 0x6876_6331;

/// The SPS and PPS of an Annex B stream (whole NAL units, header byte
/// included, no start code) — the framing an `avcC` carries.
pub fn parameter_sets(stream: &[u8]) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let mut sps = Vec::new();
    let mut pps = Vec::new();
    let mut pos = 0;
    while let Some(nal) = next_nal(stream, &mut pos) {
        match nal.nal_type {
            7 if !sps.iter().any(|s: &Vec<u8>| s == &nal.data.to_vec()) => {
                sps.push(nal.data.to_vec())
            }
            8 if !pps.iter().any(|p: &Vec<u8>| p == &nal.data.to_vec()) => {
                pps.push(nal.data.to_vec())
            }
            _ => {}
        }
    }
    assert!(!sps.is_empty(), "vector has no SPS");
    assert!(!pps.is_empty(), "vector has no PPS");
    (sps, pps)
}

/// Build an `avcC` payload.
pub fn avcc(sps: &[Vec<u8>], pps: &[Vec<u8>], length_size: u8, trailing: &[u8]) -> Vec<u8> {
    let low = match length_size {
        1 => 0u8,
        2 => 1,
        4 => 3,
        other => panic!("no NAL length size {other}"),
    };
    let mut v = vec![1, 0x64, 0x00, 0x1f, 0xfc | low, 0xe0 | sps.len() as u8];
    for s in sps {
        v.extend_from_slice(&(s.len() as u16).to_be_bytes());
        v.extend_from_slice(s);
    }
    v.push(pps.len() as u8);
    for p in pps {
        v.extend_from_slice(&(p.len() as u16).to_be_bytes());
        v.extend_from_slice(p);
    }
    v.extend_from_slice(trailing);
    v
}

/// The format description a `.h264` file carries, via `avcC`.
pub fn format_of(stream: &[u8], length_size: u8) -> H264FormatDescription {
    let (sps, pps) = parameter_sets(stream);
    let record = nvvt::avcc::parse(&avcc(&sps, &pps, length_size, &[])).expect("avcC parses");
    H264FormatDescription::from_avcc(&record).expect("format")
}

/// Split an Annex B stream into length-prefixed access units, the way
/// `tools/videotoolbox/vt_decode_test.cpp` (`loadH264`) does: parameter sets
/// stay out of the samples and go into the harness's own DPB.
pub fn access_units(stream: &[u8], length_size: u8) -> Vec<Vec<u8>> {
    let mut decoder = Box::new(H264Decoder::new());
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut packet: Vec<u8> = Vec::new();
    let mut prev = nvgsp_video::h264::Slice::default();
    let mut has_prev = false;
    let mut pos = 0;
    while let Some(nal) = next_nal(stream, &mut pos) {
        let slice = nal.nal_type == 1 || nal.nal_type == 5;
        if !slice {
            if (6..=9).contains(&nal.nal_type) && !packet.is_empty() {
                packets.push(std::mem::take(&mut packet));
            }
            decoder.param_nal(&nal).expect("parameter set");
            continue;
        }
        let mut current = nvgsp_video::h264::Slice::default();
        parse_slice(nal.data, &decoder.sps, &decoder.pps, &mut current).expect("slice header");
        if has_prev && decoder.new_picture(Some(&prev), &current) && !packet.is_empty() {
            packets.push(std::mem::take(&mut packet));
        }
        let bytes = (nal.data.len() as u32).to_be_bytes();
        match length_size {
            4 => packet.extend_from_slice(&bytes),
            2 => packet.extend_from_slice(&bytes[2..]),
            1 => packet.push(bytes[3]),
            other => panic!("no NAL length size {other}"),
        }
        packet.extend_from_slice(nal.data);
        prev = current;
        has_prev = true;
    }
    if !packet.is_empty() {
        packets.push(packet);
    }
    packets
}

/// The first access unit only — enough to reach the first decoded picture.
pub fn first_access_unit(stream: &[u8], length_size: u8) -> Vec<u8> {
    access_units(stream, length_size).remove(0)
}

// --- synthetic parameter sets ----------------------------------------------

/// Strip the 4-byte start code `BitWriter::nal` writes.
fn strip_start_code(buf: &[u8], n: usize) -> Vec<u8> {
    assert_eq!(&buf[..4], &[0, 0, 0, 1], "BitWriter::nal start code");
    buf[4..n].to_vec()
}

/// A baseline SPS with `frame_mbs_only_flag = 0` (field coding allowed),
/// 176x128, no crop, no VUI.
pub fn synthetic_field_sps() -> Vec<u8> {
    use nvgsp_video::bits::BitWriter;
    let mut w = BitWriter::new();
    w.bits(66, 8); // profile_idc: baseline
    w.bits(0, 8); // constraint flags
    w.bits(11, 8); // level_idc: 1.1
    w.ue(0); // seq_parameter_set_id
    w.ue(0); // log2_max_frame_num_minus4
    w.ue(0); // pic_order_cnt_type
    w.ue(0); // log2_max_pic_order_cnt_lsb_minus4
    w.ue(1); // max_num_ref_frames
    w.bit(0); // gaps_in_frame_num_value_allowed_flag
    w.ue(10); // pic_width_in_mbs_minus1 -> 11 mbs = 176
    w.ue(3); // pic_height_in_map_units_minus1 -> 4 map units = 8 mbs = 128
    w.bit(0); // frame_mbs_only_flag = 0
    w.bit(0); // mb_adaptive_frame_field_flag
    w.bit(1); // direct_8x8_inference_flag
    w.bit(0); // frame_cropping_flag
    w.bit(0); // vui_parameters_present_flag
    let mut out = [0u8; 64];
    let n = w.nal(0x67, &mut out);
    strip_start_code(&out, n)
}

/// A High-profile SPS with 10-bit 4:2:0 samples — the depth gate must refuse it
/// (`start` answers `kVTVideoDecoderUnsupportedDataFormatErr`).
pub fn synthetic_10bit_sps() -> Vec<u8> {
    use nvgsp_video::bits::BitWriter;
    let mut w = BitWriter::new();
    w.bits(100, 8); // profile_idc: High
    w.bits(0, 8); // constraint flags
    w.bits(40, 8); // level_idc: 4.0
    w.ue(0); // seq_parameter_set_id
    w.ue(1); // chroma_format_idc: 4:2:0
    w.ue(2); // bit_depth_luma_minus8 -> 10
    w.ue(2); // bit_depth_chroma_minus8 -> 10
    w.bit(0); // qpprime_y_zero_transform_bypass_flag
    w.bit(0); // seq_scaling_matrix_present_flag
    w.ue(0); // log2_max_frame_num_minus4
    w.ue(0); // pic_order_cnt_type
    w.ue(0); // log2_max_pic_order_cnt_lsb_minus4
    w.ue(1); // max_num_ref_frames
    w.bit(0); // gaps_in_frame_num_value_allowed_flag
    w.ue(10); // pic_width_in_mbs_minus1 -> 176
    w.ue(8); // pic_height_in_map_units_minus1 -> 9 map units = 144
    w.bit(1); // frame_mbs_only_flag
    w.bit(1); // direct_8x8_inference_flag
    w.bit(0); // frame_cropping_flag
    w.bit(0); // vui_parameters_present_flag
    let mut out = [0u8; 64];
    let n = w.nal(0x67, &mut out);
    strip_start_code(&out, n)
}

/// A PPS that references SPS 0 with every optional syntax element off.
pub fn synthetic_pps() -> Vec<u8> {
    use nvgsp_video::bits::BitWriter;
    let mut w = BitWriter::new();
    w.ue(0); // pic_parameter_set_id
    w.ue(0); // seq_parameter_set_id
    w.bit(0); // entropy_coding_mode_flag
    w.bit(0); // bottom_field_pic_order_in_frame_present_flag
    w.ue(0); // num_slice_groups_minus1
    w.ue(0); // num_ref_idx_l0_default_active_minus1
    w.ue(0); // num_ref_idx_l1_default_active_minus1
    w.bit(0); // weighted_pred_flag
    w.bits(0, 2); // weighted_bipred_idc
    w.se(0); // pic_init_qp_minus26
    w.se(0); // pic_init_qs_minus26
    w.se(0); // chroma_qp_index_offset
    w.bit(0); // deblocking_filter_control_present_flag
    w.bit(0); // constrained_intra_pred_flag
    w.bit(0); // redundant_pic_cnt_present_flag
    let mut out = [0u8; 64];
    let n = w.nal(0x68, &mut out);
    strip_start_code(&out, n)
}

/// A non-reference I slice with `field_pic_flag = 1` — the PAFF case the
/// plug-in refuses with `kVTVideoDecoderUnsupportedDataFormatErr`.
pub fn synthetic_field_slice() -> Vec<u8> {
    use nvgsp_video::bits::BitWriter;
    let mut w = BitWriter::new();
    w.ue(0); // first_mb_in_slice
    w.ue(2); // slice_type: I
    w.ue(0); // pic_parameter_set_id
    w.bits(0, 4); // frame_num (log2_max_frame_num = 4)
    w.bit(1); // field_pic_flag
    w.bit(0); // bottom_field_flag
    w.bits(0, 4); // pic_order_cnt_lsb (log2_max_poc_lsb = 4)
    let mut out = [0u8; 64];
    let n = w.nal(0x01, &mut out); // nal_ref_idc = 0, type = 1 (non-IDR)
    strip_start_code(&out, n)
}

/// Length-prefix a list of NAL units into one access unit.
pub fn length_prefixed(nals: &[&[u8]], length_size: u8) -> Vec<u8> {
    let mut v = Vec::new();
    for nal in nals {
        let bytes = (nal.len() as u32).to_be_bytes();
        match length_size {
            4 => v.extend_from_slice(&bytes),
            2 => v.extend_from_slice(&bytes[2..]),
            1 => v.push(bytes[3]),
            other => panic!("no NAL length size {other}"),
        }
        v.extend_from_slice(nal);
    }
    v
}

// --- custom sessions -------------------------------------------------------

/// A clock that advances `step_ns` on every read, so a fence that never comes
/// still reaches the 2 s timeout in a bounded number of iterations.
pub struct TickingClock {
    pub step_ns: u64,
    calls: std::cell::Cell<u64>,
}

impl TickingClock {
    pub fn new(step_ns: u64) -> Self {
        Self {
            step_ns,
            calls: std::cell::Cell::new(0),
        }
    }

    pub fn calls(&self) -> u64 {
        self.calls.get()
    }
}

impl nvvt::Clock for TickingClock {
    fn now_ns(&self) -> u64 {
        self.calls.set(self.calls.get() + 1);
        self.calls.get() * self.step_ns
    }

    fn sleep_us(&self, us: u32) {
        self.calls
            .set(self.calls.get() + (us as u64 * 1_000).div_ceil(self.step_ns));
    }
}

/// `Rc<MockClock>` behind the trait object the session wants.
pub struct SharedClock(pub Rc<MockClock>);

impl nvvt::Clock for SharedClock {
    fn now_ns(&self) -> u64 {
        self.0.now_ns()
    }

    fn sleep_us(&self, us: u32) {
        self.0.sleep_us(us)
    }
}

/// `Object::new` + `start` with every boundary object under test control.
pub fn start_custom(
    format: &H264FormatDescription,
    engine: MockEngine,
    vt: MockVtSession,
    clock: Box<dyn nvvt::Clock>,
) -> (Object, Status) {
    let mut object = Object::new(H264_FOURCC, Box::new(engine), clock).expect("create");
    let status = object.start(Box::new(vt), format);
    (object, status)
}

/// A started object plus the logs to inspect it.
pub struct Harness {
    pub object: Object,
    pub vt: Rc<RefCell<VtLog>>,
    pub engine: Rc<RefCell<EngineLog>>,
    pub clock: Rc<MockClock>,
}

impl Harness {
    /// `create` + `start` for `stream`'s format.
    pub fn start(stream: &[u8], length_size: u8) -> Self {
        Self::start_format(&format_of(stream, length_size))
    }

    /// `create` + `start` with an explicit format.
    pub fn start_format(format: &H264FormatDescription) -> Self {
        Self::start_with(format, MockEngine::new())
    }

    /// `create` + `start` with a prepared engine (surface contents, failures).
    pub fn start_with(format: &H264FormatDescription, engine: MockEngine) -> Self {
        let vt = Rc::new(RefCell::new(VtLog::default()));
        let engine_log = engine.log.clone();
        let clock = Rc::new(MockClock::new());
        let mut object = Object::new(
            H264_FOURCC,
            Box::new(engine),
            Box::new(SharedClock(clock.clone())),
        )
        .expect("create");
        let status = object.start(Box::new(MockVtSession::with_log(vt.clone())), format);
        assert_eq!(status, NO_ERR, "start: {status}");
        Self {
            object,
            vt,
            engine: engine_log,
            clock,
        }
    }

    /// Decode `packets` in order; panics on the first non-zero status.
    pub fn decode_all(&mut self, packets: &[Vec<u8>], flags: nvvt::DecodeFlags) -> usize {
        let mut n = 0;
        for (i, packet) in packets.iter().enumerate() {
            let sample = nvvt::mock::MockSampleBuffer::new(packet.clone());
            let (status, info) = self
                .object
                .decode_frame(FrameToken(i as u64), &sample, flags);
            assert_eq!(status, NO_ERR, "frame {i}: {status}");
            assert_eq!(info.bits(), 0, "decode never sets info flags");
            n += 1;
        }
        n
    }

    pub fn session(&self) -> &nvvt::Session {
        self.object.session().expect("live session")
    }

    /// `start`'s answer for a format, without asserting.
    pub fn try_start(format: &H264FormatDescription) -> (Object, Status) {
        let clock = Rc::new(MockClock::new());
        let mut object = Object::new(
            H264_FOURCC,
            Box::new(MockEngine::new()),
            Box::new(SharedClock(clock)),
        )
        .expect("create");
        let status = object.start(
            Box::new(MockVtSession::with_log(Rc::new(RefCell::new(
                VtLog::default(),
            )))),
            format,
        );
        (object, status)
    }

    /// `create` + `start` for an HEVC stream's format.
    pub fn start_hevc(stream: &[u8], length_size: u8) -> Self {
        Self::start_hevc_config(
            &hevc_format_of(stream, length_size),
            MockEngine::new(),
            Config::default(),
        )
    }

    /// `create` + `start` for an HEVC format, with an engine and a config.
    pub fn start_hevc_config(
        format: &HevcFormatDescription,
        engine: MockEngine,
        config: Config,
    ) -> Self {
        Self::start_hevc_vt(format, engine, MockVtSession::new(), config)
    }

    /// The same, with a prepared `VTDecoderSession` (pool shape, emit status).
    pub fn start_hevc_vt(
        format: &HevcFormatDescription,
        engine: MockEngine,
        vt: MockVtSession,
        config: Config,
    ) -> Self {
        let log = vt.log.clone();
        let engine_log = engine.log.clone();
        let clock = Rc::new(MockClock::new());
        let mut object = Object::new(
            HEVC_FOURCC,
            Box::new(engine),
            Box::new(SharedClock(clock.clone())),
        )
        .expect("create")
        .with_config(config);
        let status = object.start(Box::new(vt), format);
        assert_eq!(status, NO_ERR, "start: {status}");
        Self {
            object,
            vt: log,
            engine: engine_log,
            clock,
        }
    }
}

/// `create` + `start` for an HEVC format, without asserting; the config is
/// explicit so the H.264-only mode can be exercised.
pub fn try_start_hevc(format: &HevcFormatDescription, config: Config) -> (Object, Status) {
    let clock = Rc::new(MockClock::new());
    let mut object = Object::new(
        HEVC_FOURCC,
        Box::new(MockEngine::new()),
        Box::new(SharedClock(clock)),
    )
    .expect("create")
    .with_config(config);
    let status = object.start(
        Box::new(MockVtSession::with_log(Rc::new(RefCell::new(
            VtLog::default(),
        )))),
        format,
    );
    (object, status)
}

// --- HEVC parameter sets and access units -----------------------------------

/// VPS, SPS, PPS of an Annex B HEVC stream — whole NAL units with their 2-byte
/// headers, no start code, in the order
/// `CMVideoFormatDescriptionCreateFromHEVCParameterSets` wants them.
///
/// Mirrors `vt_decode_test.cpp`'s `loadHevc`: the first value of each type is
/// kept and a conflicting second value is a hard error (the C client refuses
/// those streams too).
pub fn hevc_parameter_sets(stream: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let mut vps = Vec::new();
    let mut sps = Vec::new();
    let mut pps = Vec::new();
    let mut pos = 0;
    while let Some(nal) = next_nal(stream, &mut pos) {
        if nal.data.len() < 2 {
            continue;
        }
        let t = (nal.data[0] >> 1) & 0x3f;
        let slot = match t {
            hevc::NAL_VPS => &mut vps,
            hevc::NAL_SPS => &mut sps,
            hevc::NAL_PPS => &mut pps,
            _ => continue,
        };
        if slot.is_empty() {
            *slot = nal.data.to_vec();
        } else {
            assert_eq!(
                slot.as_slice(),
                nal.data,
                "parameter changes need a separate session"
            );
        }
    }
    assert!(!vps.is_empty(), "vector has no VPS");
    assert!(!sps.is_empty(), "vector has no SPS");
    assert!(!pps.is_empty(), "vector has no PPS");
    (vps, sps, pps)
}

/// The format description `vt_decode_test.cpp` builds for a `.h265` file.
pub fn hevc_format_of(stream: &[u8], length_size: u8) -> HevcFormatDescription {
    let (vps, sps, pps) = hevc_parameter_sets(stream);
    HevcFormatDescription::from_parameter_sets(vec![vps, sps, pps], length_size as usize)
}

/// Split an Annex B HEVC stream into length-prefixed access units — a
/// transcription of `vt_decode_test.cpp:32-61` (`loadHevc`): slices only,
/// grouped by `first_slice_segment_in_pic_flag`, parameter sets kept apart.
pub fn hevc_access_units(stream: &[u8], length_size: u8) -> Vec<Vec<u8>> {
    let mut decoder = Box::new(hevc::HevcDecoder::new());
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut packet: Vec<u8> = Vec::new();
    let mut pos = 0;
    while let Some(nal) = next_nal(stream, &mut pos) {
        if nal.data.len() < 2 {
            continue;
        }
        let t = (nal.data[0] >> 1) & 0x3f;
        if !nvgsp_video::nal::hevc_is_slice(t) {
            if t == hevc::NAL_VPS || t == hevc::NAL_SPS || t == hevc::NAL_PPS {
                decoder.param_nal(nal.data).expect("parameter set");
            }
            continue;
        }
        let mut sl = hevc::Slice::default();
        hevc::parse_slice(nal.data, &decoder.sps, &decoder.pps, &mut sl).expect("slice header");
        if sl.first_slice_segment_in_pic_flag != 0 && !packet.is_empty() {
            packets.push(std::mem::take(&mut packet));
        }
        packet.extend_from_slice(&length_prefix(nal.data.len(), length_size));
        packet.extend_from_slice(nal.data);
    }
    if !packet.is_empty() {
        packets.push(packet);
    }
    packets
}

/// The first HEVC access unit only.
pub fn first_hevc_access_unit(stream: &[u8], length_size: u8) -> Vec<u8> {
    hevc_access_units(stream, length_size).remove(0)
}

fn length_prefix(len: usize, length_size: u8) -> Vec<u8> {
    let bytes = (len as u32).to_be_bytes();
    match length_size {
        4 => bytes.to_vec(),
        2 => bytes[2..].to_vec(),
        1 => vec![bytes[3]],
        other => panic!("no NAL length size {other}"),
    }
}

/// `(nal_type, start, len)` of every length-prefixed NAL in `packet`.
pub fn hevc_nals(packet: &[u8], length_size: u8) -> Vec<(u8, usize, usize)> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + length_size as usize <= packet.len() {
        let mut len = 0usize;
        for _ in 0..length_size {
            len = (len << 8) | packet[pos] as usize;
            pos += 1;
        }
        if len < 2 || pos + len > packet.len() {
            break;
        }
        out.push(((packet[pos] >> 1) & 0x3f, pos, len));
        pos += len;
    }
    out
}

/// Rewrite the first NAL of type `from` to `to`, leaving the rest of the
/// access unit untouched. The slice header syntax of `TRAIL_R` (1) and
/// `RASL_R` (9) is identical, so this turns a decodable picture into the RASL
/// that `NVDEC_HEVC_SKIP` is about.
pub fn retype_first_nal(packet: &[u8], from: u8, to: u8, length_size: u8) -> Vec<u8> {
    let mut out = packet.to_vec();
    let nals = hevc_nals(packet, length_size);
    let (_, at, _) = nals
        .iter()
        .copied()
        .find(|(t, _, _)| *t == from)
        .unwrap_or_else(|| panic!("no NAL type {from}"));
    out[at] = (out[at] & 0x81) | (to << 1);
    out
}

// --- C oracle goldens -------------------------------------------------------

/// FNV-1a 32, identical to `fnv()` in `tools/oracle/oracle.c`.
pub fn fnv(bytes: &[u8]) -> u32 {
    let mut h: u32 = 2166136261;
    for &b in bytes {
        h ^= b as u32;
        h = h.wrapping_mul(16777619);
    }
    h
}

/// FNV-1a 32 over the little-endian bytes of `words` (`fnv(push, n * 4)`).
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

/// `CFG <name> …` from the C oracle.
#[derive(Clone, Copy, Debug)]
pub struct HevcCfg {
    pub width: i32,
    pub height: i32,
    pub ctb_width: i32,
    pub ctb_height: i32,
    pub log2_max_cb: i32,
    pub log2_max_poc_lsb: i32,
    pub dpb: i32,
    pub reorder: i32,
    pub luma_bytes: u32,
    pub surface_bytes: u32,
    pub coloc_bytes: u32,
    pub filter_bytes: u32,
    pub sao_offset: u32,
    pub bsd_offset: u32,
}

/// `PIC <name> …` from the C oracle — one decoded picture.
#[derive(Clone, Copy, Debug)]
pub struct HevcPicGolden {
    /// `d->pictures` at the time of the push (the oracle never advances it).
    pub pictures: u32,
    pub surface: i32,
    pub poc: i32,
    pub mark: i32,
    pub output: i32,
    pub skip_bits: u32,
    pub refs: (usize, usize, usize),
    pub setup_fnv: u32,
    pub push_fnv: u32,
    pub words: usize,
    pub slices: u32,
    pub stream_len: u32,
}

/// One vector's worth of C goldens.
#[derive(Clone, Debug)]
pub struct HevcGolden {
    pub cfg: HevcCfg,
    pub pics: Vec<HevcPicGolden>,
    pub out: Vec<(i32, i32)>,
    pub total_pics: usize,
    /// The oracle's `TOTAL … pictures`.
    pub total_pictures: u32,
}

fn num<T: std::str::FromStr>(s: &str) -> T {
    s.parse().unwrap_or_else(|_| panic!("not a number: {s:?}"))
}

fn hex(s: &str) -> u32 {
    u32::from_str_radix(s, 16).unwrap_or_else(|_| panic!("not hex: {s:?}"))
}

/// Parse `tests/data/hevc_oracle.golden` for one vector.
pub fn hevc_golden(name: &str) -> HevcGolden {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/hevc_oracle.golden");
    let text = std::fs::read_to_string(&path).expect("hevc_oracle.golden");
    let mut cfg: Option<HevcCfg> = None;
    let mut pics = Vec::new();
    let mut out = Vec::new();
    let mut total = None;
    for line in text.lines() {
        let f: Vec<&str> = line.split_whitespace().collect();
        if f.len() < 3 || f[1] != name {
            continue;
        }
        match f[0] {
            "CFG" => {
                let (w, h) = f[2].split_once('x').expect("WxH");
                let (cw, ch) = f[4].split_once('x').expect("CTBxCTB");
                cfg = Some(HevcCfg {
                    width: num(w),
                    height: num(h),
                    ctb_width: num(cw),
                    ctb_height: num(ch),
                    log2_max_cb: num(f[6]),
                    log2_max_poc_lsb: num(f[8]),
                    dpb: num(f[10]),
                    reorder: num(f[12]),
                    luma_bytes: num(f[14]),
                    surface_bytes: num(f[16]),
                    coloc_bytes: num(f[18]),
                    filter_bytes: num(f[20]),
                    sao_offset: num(f[22]),
                    bsd_offset: num(f[24]),
                });
            }
            "PIC" => pics.push(HevcPicGolden {
                pictures: num(f[2]),
                surface: num(f[4]),
                poc: num(f[6]),
                mark: num(f[8]),
                output: num(f[10]),
                skip_bits: num(f[12]),
                refs: (num(f[14]), num(f[15]), num(f[16])),
                setup_fnv: hex(f[18]),
                push_fnv: hex(f[20]),
                words: num(f[22]),
                slices: num(f[24]),
                stream_len: num(f[26]),
            }),
            "OUT" => {
                out = f[2..]
                    .iter()
                    .map(|s| {
                        let (a, b) = s.split_once('/').expect("surface/poc");
                        (num(a), num(b))
                    })
                    .collect();
            }
            "TOTAL" => {
                total = Some((num::<usize>(f[3]), num::<u32>(f[7])));
            }
            _ => {}
        }
    }
    let (total_pics, total_pictures) = total.expect("TOTAL line");
    HevcGolden {
        cfg: cfg.expect("CFG line"),
        pics,
        out,
        total_pics,
        total_pictures,
    }
}

// --- synthetic HEVC parameter sets -----------------------------------------

/// MSB-first bit writer with an explicit bit count, for the HEVC syntax the
/// `nvenc` writer (`nvgsp_video::bits::BitWriter`) cannot emit: it writes a
/// one-byte NAL header and HEVC needs two.
pub struct HevcBits {
    bytes: Vec<u8>,
    bits: usize,
}

impl HevcBits {
    pub fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bits: 0,
        }
    }

    pub fn bit(&mut self, v: u32) {
        if self.bits % 8 == 0 {
            self.bytes.push(0);
        }
        if v & 1 != 0 {
            let i = self.bits / 8;
            self.bytes[i] |= 1 << (7 - self.bits % 8);
        }
        self.bits += 1;
    }

    pub fn bits(&mut self, v: u32, n: u32) {
        for i in (0..n).rev() {
            // `n` can exceed 32 (the profile_tier_level reserved bits), so a
            // plain `v >> i` would overflow.
            self.bit(if i < 32 { (v >> i) & 1 } else { 0 });
        }
    }

    pub fn ue(&mut self, v: u32) {
        let n = v as u64 + 1;
        let width = 63 - n.leading_zeros(); // floor(log2(n))
        for _ in 0..width {
            self.bit(0);
        }
        self.bits(n as u32, width + 1);
    }

    pub fn se(&mut self, v: i32) {
        if v <= 0 {
            self.ue((-2i64 * v as i64) as u32);
        } else {
            self.ue((2 * v - 1) as u32);
        }
    }

    /// `rbsp_trailing_bits`, prefix the 2-byte NAL header and insert
    /// emulation-prevention bytes.
    pub fn nal(&mut self, nal_type: u8) -> Vec<u8> {
        self.bit(1);
        while self.bits % 8 != 0 {
            self.bit(0);
        }
        let mut out = vec![nal_type << 1, 1]; // layer 0, TemporalId 0
        let mut zeros = 0u32;
        for &b in &self.bytes {
            if zeros >= 2 && b <= 3 {
                out.push(3);
                zeros = 0;
            }
            out.push(b);
            zeros = if b != 0 { 0 } else { zeros + 1 };
        }
        out
    }
}

impl Default for HevcBits {
    fn default() -> Self {
        Self::new()
    }
}

/// A 4:2:0 SPS with the given `general_profile_idc` and bit depth, 176x144,
/// no conformance window, three DPB slots, no tiles and no scaling lists.
/// `profile_idc == 2` is Main10.
pub fn synthetic_hevc_sps(profile_idc: u8, bit_depth: u32) -> Vec<u8> {
    synthetic_hevc_sps_cropped(profile_idc, bit_depth, 176, 144, (0, 0, 0, 0))
}

/// The same SPS at an explicit coded size — used to make an in-band parameter
/// set change the layout the session already pinned.
pub fn synthetic_hevc_sps_sized(
    profile_idc: u8,
    bit_depth: u32,
    width: u32,
    height: u32,
) -> Vec<u8> {
    synthetic_hevc_sps_cropped(profile_idc, bit_depth, width, height, (0, 0, 0, 0))
}

/// The same SPS with a conformance window (`left`, `right`, `top`, `bottom` in
/// luma samples), i.e. a display size of `width - l - r` x `height - t - b`.
pub fn synthetic_hevc_sps_cropped(
    profile_idc: u8,
    bit_depth: u32,
    width: u32,
    height: u32,
    window: (u32, u32, u32, u32),
) -> Vec<u8> {
    let mut w = HevcBits::new();
    // sps_video_parameter_set_id(4), sps_max_sub_layers_minus1(3),
    // sps_temporal_id_nesting_flag(1)
    w.bits(0, 4);
    w.bits(0, 3);
    w.bit(1);
    // profile_tier_level: 88 bits + general_level_idc
    w.bits(0, 2); // general_profile_space
    w.bit(0); // general_tier_flag
    w.bits(profile_idc as u32, 5); // general_profile_idc
    w.bits(0, 32); // general_profile_compatibility_flags
    w.bits(0, 4); // progressive/interlaced/non-packed/frame-only
    w.bits(0, 43); // general_reserved_zero_43bits
    w.bit(0); // general_inbld_flag
    w.bits(120, 8); // general_level_idc 4.0
    w.ue(0); // sps_seq_parameter_set_id
    w.ue(1); // chroma_format_idc 4:2:0
    w.ue(width); // pic_width_in_luma_samples
    w.ue(height); // pic_height_in_luma_samples
    if window == (0, 0, 0, 0) {
        w.bit(0); // conformance_window_flag
    } else {
        w.bit(1);
        w.ue(window.0 / 2); // conf_win_left_offset (4:2:0: *2 luma samples)
        w.ue(window.1 / 2);
        w.ue(window.2 / 2);
        w.ue(window.3 / 2);
    }
    w.ue(bit_depth - 8); // bit_depth_luma_minus8
    w.ue(bit_depth - 8); // bit_depth_chroma_minus8
    w.ue(4); // log2_max_pic_order_cnt_lsb_minus4 -> 8
    w.bit(0); // sps_sub_layer_ordering_info_present_flag
    w.ue(2); // sps_max_dec_pic_buffering_minus1 -> 3
    w.ue(0); // sps_max_num_reorder_pics
    w.ue(0); // sps_max_latency_increase_plus1
    w.ue(0); // log2_min_luma_coding_block_size_minus3 -> 3
    w.ue(3); // log2_diff_max_min_luma_coding_block_size -> 6
    w.ue(0); // log2_min_luma_transform_block_size_minus2 -> 2
    w.ue(3); // log2_diff_max_min_luma_transform_block_size -> 5
    w.ue(0); // max_transform_hierarchy_depth_inter
    w.ue(0); // max_transform_hierarchy_depth_intra
    w.bit(0); // scaling_list_enabled_flag
    w.bit(0); // amp_enabled_flag
    w.bit(0); // sample_adaptive_offset_enabled_flag
    w.bit(0); // pcm_enabled_flag
    w.ue(0); // num_short_term_ref_pic_sets
    w.bit(0); // long_term_ref_pics_present_flag
    w.bit(0); // sps_temporal_mvp_enabled_flag
    w.bit(0); // strong_intra_smoothing_enabled_flag
    w.nal(hevc::NAL_SPS)
}

/// A PPS that references SPS 0 with every optional tool off (one tile, no
/// scaling list, no deblocking overrides).
pub fn synthetic_hevc_pps() -> Vec<u8> {
    let mut w = HevcBits::new();
    w.ue(0); // pps_pic_parameter_set_id
    w.ue(0); // pps_seq_parameter_set_id
    w.bit(0); // dependent_slice_segments_enabled_flag
    w.bit(0); // output_flag_present_flag
    w.bits(0, 3); // num_extra_slice_header_bits
    w.bit(0); // sign_data_hiding_enabled_flag
    w.bit(0); // cabac_init_present_flag
    w.ue(0); // num_ref_idx_l0_default_active_minus1
    w.ue(0); // num_ref_idx_l1_default_active_minus1
    w.se(0); // init_qp_minus26
    w.bit(0); // constrained_intra_pred_flag
    w.bit(0); // transform_skip_enabled_flag
    w.bit(0); // cu_qp_delta_enabled_flag
    w.se(0); // pps_cb_qp_offset
    w.se(0); // pps_cr_qp_offset
    w.bit(0); // pps_slice_chroma_qp_offsets_present_flag
    w.bit(0); // weighted_pred_flag
    w.bit(0); // weighted_bipred_flag
    w.bit(0); // transquant_bypass_enabled_flag
    w.bit(0); // tiles_enabled_flag
    w.bit(0); // entropy_coding_sync_enabled_flag
    w.bit(0); // loop_filter_across_slices_enabled_flag
    w.bit(0); // deblocking_filter_control_present_flag
    w.bit(0); // pps_scaling_list_data_present_flag
    w.bit(0); // lists_modification_present_flag
    w.ue(0); // log2_parallel_merge_level_minus2 -> 2
    w.bit(0); // slice_segment_header_extension_present_flag
    w.nal(hevc::NAL_PPS)
}

/// A VPS. The plug-in never parses it (`nvdec_hevc_param_nal` ignores the
/// type), but VideoToolbox's format description carries one, so the tests do
/// too.
pub fn synthetic_hevc_vps() -> Vec<u8> {
    vec![
        hevc::NAL_VPS << 1,
        1,
        0x0c,
        0x01,
        0xff,
        0xff,
        0x01,
        0x60,
        0x00,
        0x00,
        0x03,
        0x00,
        0x90,
        0x00,
        0x00,
        0x03,
        0x00,
        0x00,
        0x03,
        0x00,
        0x78,
        0x99,
        0x98,
        0x09,
    ]
}

/// A format description over the synthetic VPS/SPS (Main or Main10) and PPS.
pub fn synthetic_hevc_format(profile_idc: u8, bit_depth: u32) -> HevcFormatDescription {
    let vps = synthetic_hevc_vps();
    let sps = synthetic_hevc_sps(profile_idc, bit_depth);
    let pps = synthetic_hevc_pps();
    HevcFormatDescription::from_parameter_sets(vec![vps, sps, pps], 4)
}
