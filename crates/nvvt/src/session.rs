//! The decoder session state machine: `create` → `start` → `decode` → `flush`
//! → `invalidate`, with the C code's exact accept/reject rules, for H.264 and
//! HEVC.
//!
//! Source: `NVVTDecoder/NVVTDecoder.cpp`. Line references below are into that
//! file.
//!
//! # C object layout
//!
//! `CMDerivedObjectCreate` makes one object of `sizeof(Storage)` = one pointer.
//! `start` allocates a `Decoder` into it and every later call goes through
//! that pointer; `invalidate`/`finalize` delete it. The port keeps the same
//! shape: [`Object`] is the `CMBaseObject`, [`Session`] is the `Decoder`.
//!
//! `Decoder` holds both codec states (`nvdec_h264_dec h264` and
//! `nvdec_hevc_dec hdec`) and the `hevc` flag [`Session::codec`] replaces;
//! `decode` dispatches to `decodeHevc` for an `hvc1` session.
//!
//! # Transitions
//!
//! | state | event | next | answer |
//! |---|---|---|---|
//! | `Empty` | `start` (accepted) | `Live` | `noErr` |
//! | `Empty` | `start` (unknown codec, before the slot is claimed) | `Empty` | `-12910` |
//! | `Empty` | `start` (codec not in the configured [`CodecSet`]) | `Empty` | `-12910` |
//! | `Empty` | `start` (depth/size refused, after the slot is claimed) | `Poisoned` | `-12910` |
//! | `Empty` | `start` (params/length-size/attribute call failed) | `Poisoned` | `-12909` / the call's status |
//! | `Empty` | `start` (client open failed) | `Poisoned` | `-12913` |
//! | `Empty` | `decode` | `Empty` | `-12911` |
//! | `Empty` | `flush` / `wait` | `Empty` | `-12911` |
//! | `Live` | `decode` (frame) | `Live` | `noErr` |
//! | `Live` | `decode` (error) | `Live`, phase `Failed` | the error |
//! | `Live` | `decode` (RASL after CRA/BLA) | `Live` | `noErr`, dropped frame |
//! | `Live` | `decode` (after a failure) | `Live`, phase `Failed` | `-12911` |
//! | `Live` | `flush` / `wait` | `Live` | `noErr` (nothing is ever delayed) |
//! | `Live` | `start` | `Live` | `-12910` (`st->decoder` is not NULL) |
//! | `Poisoned` | `decode`, `flush`, `wait`, `start` | `Poisoned` | `-12911` / `-12911` / `-12911` / `-12910` |
//! | any | `invalidate` | `Invalid` | `noErr`, idempotent |
//! | `Invalid` | anything | `Invalid` | `-12911` (`start`: `-12910`) |
//!
//! `Poisoned` is the state the C code reaches when `start` fails *after*
//! `st->decoder = d` (line 198): the object keeps a decoder that was never
//! configured. C then lets `decode` run on it instead of answering "no
//! session": the buffers are missing, so the first picture's `configure` fails
//! (`kVTAllocationFailedErr`), or — if `start` died before the NAL length was
//! known — the length walk sees a zero prefix (`kVTVideoDecoderBadDataErr`).
//! The port reports `kVTVideoDecoderMalfunctionErr` instead; that is the one
//! behavioural deviation in the table.
//!
//! # Sticky failure
//!
//! `decode`'s `fail` lambda (lines 381-386) bumps the error counter and sets
//! `d->failed`; every later `decode` answers `kVTVideoDecoderMalfunctionErr`.
//! `start` does not clear it. Two paths deliberately do *not* go through
//! `fail`: emit errors on a dropped frame (`return
//! VTDecoderSessionEmitDecodedFrame(...)`, lines 338, 368 and 454) and
//! `emitSurface` itself is not sticky on their behalf — but every error
//! `emitSurface` returns is passed through `fail` by its caller.

use nvgsp_video::h264::push::push as push_methods;
use nvgsp_video::h264::{
    H264_MAX_PPS, H264_MAX_SPS, H264Decoder, PUSH_WORDS, PicSetup, Slice, Stream, layout_for,
    parse_slice, tile,
};
use nvgsp_video::hevc::push::push as hevc_push_methods;
use nvgsp_video::hevc::{
    self, HevcDecoder, PicSetup as HevcPicSetup, Slice as HevcSlice, layout_for as hevc_layout_for,
    parse_slice as hevc_parse_slice,
};
use nvgsp_video::nal::{Nal, hevc_is_slice};

use crate::codec::{Codec, CodecSet};
use crate::flags::{DecodeFlags, InfoFlags};
use crate::format::{
    HEVC_10BIT_SHIFT, MAX_PARAMETER_SETS, TEN_BIT_HEVC_DECODE_VALIDATED, attributes_for,
    dimensions_accepted, frame_matches_session, frame_origin, h264_depth, hevc_depth,
    hevc_frame_matches_session, hevc_frame_origin, pixel_format_for_depth,
};
use crate::handoff::{
    CeDetileRequest, DetileGeometry, Engine, FENCE_SLEEP_THRESHOLD_NS, FENCE_SLEEP_US,
    FENCE_TIMEOUT_NS, HevcSurfacePlan, MAX_SAMPLE_BYTES, PUSH_WORDS_CAP, SurfacePlan, plan_h264,
    plan_hevc,
};
use crate::osstatus::{
    ALLOCATION_FAILED, DECODER_BAD_DATA, DECODER_MALFUNCTION, DECODER_NOT_AVAILABLE_NOW,
    DECODER_UNSUPPORTED_FORMAT, NO_ERR, PARAM_ERR, Status,
};
use crate::stats::Stats;
use crate::traits::{
    Clock, Dimensions, FormatDescription, FrameToken, PixelBuffer, SampleBuffer, VtSession,
};

/// `NVVT_CPU_DETILE=1`, the fixed sample-path behaviour and the advertised
/// codec set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Config {
    /// `NVVT_CPU_DETILE` — never try selector 45 op 6, detile on the CPU.
    pub cpu_detile: bool,
    /// Which codecs this object serves. [`CodecSet::SOURCE_DEFAULT`] (both) is
    /// the C registration; [`CodecSet::H264_ONLY`] is the interim D4 mode and
    /// makes `start` refuse an `hvc1` format before the decoder slot is
    /// claimed.
    pub codecs: CodecSet,
}

impl Config {
    /// C: `const char *e = getenv("NVVT_CPU_DETILE"); return e && e[0] == '1';`
    /// (line 42). The codec set is [`CodecSet::SOURCE_DEFAULT`].
    pub fn from_env() -> Self {
        let cpu_detile = std::env::var("NVVT_CPU_DETILE")
            .map(|v| v.starts_with('1'))
            .unwrap_or(false);
        Self {
            cpu_detile,
            codecs: CodecSet::SOURCE_DEFAULT,
        }
    }

    /// Both codecs, as the source registers them. `Default` is the same.
    pub const fn source_default() -> Self {
        Self {
            cpu_detile: false,
            codecs: CodecSet::SOURCE_DEFAULT,
        }
    }

    /// The H.264-only interim configuration: HEVC is refused at `start`.
    pub const fn h264_only() -> Self {
        Self {
            cpu_detile: false,
            codecs: CodecSet::H264_ONLY,
        }
    }

    /// Replace the codec set.
    pub const fn with_codecs(mut self, codecs: CodecSet) -> Self {
        self.codecs = codecs;
        self
    }
}

/// `d->failed` as a phase.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Healthy.
    Decoding,
    /// A decode failed; every later decode answers
    /// `kVTVideoDecoderMalfunctionErr`.
    Failed,
}

/// `VTDecodeFrameFlags`, wrapped so the entry point can show what it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DecodeParams {
    /// The flags VideoToolbox passes to `decodeFrame`. Only
    /// [`DecodeFlags::DO_NOT_OUTPUT_FRAME`] changes behaviour.
    pub flags: DecodeFlags,
}

impl DecodeParams {
    /// No flags.
    pub const fn new() -> Self {
        Self {
            flags: DecodeFlags::empty(),
        }
    }

    /// With explicit flags.
    pub const fn with_flags(flags: DecodeFlags) -> Self {
        Self { flags }
    }
}

/// `Decoder` — one started session.
pub struct Session {
    /// Codec of the session's format description (`CMFormatDescriptionGetMediaSubType`).
    pub codec: Codec,
    /// 8 for an 8-bit format, 10 for HEVC Main10; `start` refuses everything
    /// else.
    pub depth: i32,
    /// Bytes per sample in the NVDEC surface and the pixel buffer (1 or 2).
    pub bps: u32,
    /// Display width, from the format description.
    pub width: i32,
    /// Display height, from the format description.
    pub height: i32,
    /// `nalUnitHeaderLength`: 1, 2 or 4.
    pub length_bytes: usize,
    /// Crop origin, pinned by the first decoded picture.
    pub x0: i32,
    /// Crop origin, pinned by the first decoded picture.
    pub y0: i32,
    /// `d->failed`, as a phase.
    pub phase: Phase,
    /// Frames detiled by the copy engine.
    pub ce_frames: u64,
    /// Frames detiled on the CPU.
    pub cpu_frames: u64,
    /// `NULL` until the first decoded H.264 picture allocates the buffers.
    pub plan: Option<SurfacePlan>,
    /// `NULL` until the first decoded HEVC picture allocates the buffers
    /// (`d->surfaces.handle`).
    pub hevc_plan: Option<HevcSurfacePlan>,
    /// The H.264 DPB / parser state (`nvgsp-video`); unused on an HEVC session.
    h264: Box<H264Decoder>,
    /// The HEVC DPB / parser state (`nvgsp-video`); unused on an H.264 session.
    hevc: Box<HevcDecoder>,
    /// `d->linear` — the CPU detile scratch, `plan.linear_bytes` long.
    linear: Vec<u8>,
    vt: Box<dyn VtSession>,
    engine: Box<dyn Engine>,
    clock: Box<dyn Clock>,
    stats: Stats,
    cpu_detile: bool,
}

impl Session {
    /// C: `start` (lines 190-264).
    ///
    /// `codec` comes from `format.media_subtype()`, not from `create`'s
    /// argument: the C code re-reads the subtype at line 193.
    pub fn start(
        codec: Codec,
        mut vt: Box<dyn VtSession>,
        mut engine: Box<dyn Engine>,
        clock: Box<dyn Clock>,
        config: Config,
        format: &dyn FormatDescription,
    ) -> Result<Self, Status> {
        // The configured registration gate. C's `start` does not consult the
        // plist — VideoToolbox only calls the codec it registered — so this is
        // the port's model of `CMClassImplementations`.
        if !config.codecs.contains(codec) {
            return Err(DECODER_UNSUPPORTED_FORMAT);
        }
        // C: `paramSet(0, &data, &size, &nsets, &d->lengthBytes)` with the
        // HEVC variant chosen by `d->hevc` (`:199-202`).
        let nsets = match codec {
            Codec::Hevc => format.hevc_parameter_set_count(),
            Codec::H264 => format.parameter_set_count(),
        }
        .ok_or(DECODER_BAD_DATA)?;
        if !(1..=MAX_PARAMETER_SETS).contains(&nsets) {
            return Err(DECODER_BAD_DATA);
        }
        let length_bytes = match codec {
            Codec::Hevc => format.hevc_nal_length_size(),
            Codec::H264 => format.nal_length_size(),
        }
        .ok_or(DECODER_BAD_DATA)?;
        if length_bytes != 1 && length_bytes != 2 && length_bytes != 4 {
            return Err(DECODER_BAD_DATA);
        }
        let mut h264 = Box::new(H264Decoder::new());
        let mut hevc = Box::new(HevcDecoder::new());
        for i in 0..nsets {
            let data = format.parameter_set(i).ok_or(DECODER_BAD_DATA)?;
            if data.is_empty() {
                return Err(DECODER_BAD_DATA);
            }
            match codec {
                Codec::Hevc => {
                    // `if (size < 2 || nvdec_hevc_param_nal(...))`
                    // (`:211-213`). The VPS is not parsed by the C either.
                    if data.len() < 2 || hevc.param_nal(data).is_err() {
                        return Err(DECODER_BAD_DATA);
                    }
                }
                Codec::H264 => {
                    let nal = Nal {
                        data,
                        nal_type: data[0] & 31,
                        ref_idc: (data[0] >> 5) & 3,
                    };
                    h264.param_nal(&nal).map_err(|_| DECODER_BAD_DATA)?;
                }
            }
        }
        // 0.3.1: refuse what NVDEC is not set up for at session start, so VT
        // picks the software decoder instead of stalling on the first frame.
        let depth = match codec {
            Codec::Hevc => hevc_depth(&hevc.sps),
            Codec::H264 => h264_depth(&h264.sps),
        };
        if depth == 0 {
            return Err(DECODER_UNSUPPORTED_FORMAT);
        }
        if depth == 10 && !TEN_BIT_HEVC_DECODE_VALIDATED {
            // GOAL §3 rule 2: the Main10 decoder path has synthetic coverage
            // only (no 10-bit bitstream vector). Fail closed and let VT pick
            // the software decoder instead of advertising an untested path.
            return Err(DECODER_UNSUPPORTED_FORMAT);
        }
        let Dimensions { width, height } = format.dimensions();
        if !dimensions_accepted(Dimensions { width, height }) {
            return Err(DECODER_UNSUPPORTED_FORMAT);
        }
        let attributes = attributes_for(width, height, depth);
        let status = vt.set_pixel_buffer_attributes(&attributes);
        if !status.is_ok() {
            return Err(status);
        }
        if !engine.open() {
            return Err(DECODER_NOT_AVAILABLE_NOW);
        }
        let bps = if depth == 10 { 2 } else { 1 };
        Ok(Self {
            codec,
            depth,
            bps,
            width,
            height,
            length_bytes,
            x0: 0,
            y0: 0,
            phase: Phase::Decoding,
            ce_frames: 0,
            cpu_frames: 0,
            plan: None,
            hevc_plan: None,
            h264,
            hevc,
            linear: Vec::new(),
            vt,
            engine,
            clock,
            stats: Stats {
                sessions: 1,
                ..Stats::default()
            },
            cpu_detile: config.cpu_detile,
        })
    }

    /// C: `decode` (lines 374-458). The returned info flags are always empty —
    /// the C code writes `*info = 0` once and never touches it again; a dropped
    /// frame is signalled in the emit call instead.
    pub fn decode(
        &mut self,
        frame: FrameToken,
        sample: &dyn SampleBuffer,
        flags: DecodeFlags,
    ) -> (Status, InfoFlags) {
        if self.phase == Phase::Failed {
            return (DECODER_MALFUNCTION, InfoFlags::empty());
        }
        match self.decode_inner(frame, sample, flags) {
            Ok(status) => (status, InfoFlags::empty()),
            Err(status) => {
                self.phase = Phase::Failed;
                self.stats.errors += 1;
                (status, InfoFlags::empty())
            }
        }
    }

    /// `decode` with explicit [`DecodeParams`]; identical to
    /// [`Session::decode`] with `params.flags`.
    pub fn decode_frame_with_params(
        &mut self,
        frame: FrameToken,
        sample: &dyn SampleBuffer,
        params: DecodeParams,
    ) -> (Status, InfoFlags) {
        self.decode(frame, sample, params.flags)
    }

    /// `VTDecompressionSessionFinishDelayedFrames` against this decoder.
    ///
    /// The C vtable leaves `finishDelayedFrames` NULL (line 465): the plug-in
    /// never holds a frame, because every picture is emitted from inside
    /// `decode`. So there is nothing to flush and the answer is `noErr`.
    pub fn finish_delayed_frames(&self) -> Status {
        if self.phase == Phase::Failed {
            return DECODER_MALFUNCTION;
        }
        NO_ERR
    }

    /// `VTDecompressionSessionWaitForAsynchronousFrames`: everything is
    /// synchronous, so this returns at once.
    pub fn wait_for_asynchronous_frames(&self) -> Status {
        self.finish_delayed_frames()
    }

    /// Counters of this session (`NVVTGetStats`, process-wide in C).
    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// `d->h264.pictures` / `d->hdec.pictures` — pictures submitted to NVDEC,
    /// also the `SET_PICTURE_INDEX` value of the next push.
    ///
    /// C advances the H.264 counter inside `nvdec_h264_end`
    /// (`nvdec/nvdec_h264.c:588`), which `decode` calls *after* the submit
    /// (`NVVTDecoder.cpp:447-452`); the HEVC counter is advanced by
    /// `decodeHevc` itself (`:364`) because `nvdec_hevc_end` does not. Either
    /// way the push uses indices 0, 1, 2, … and fences 1, 2, 3, …, and the
    /// submitted stream matches C byte for byte.
    pub fn pictures(&self) -> u32 {
        match self.codec {
            Codec::H264 => self.h264.pictures,
            Codec::Hevc => self.hevc.pictures,
        }
    }

    /// The live H.264 DPB, for tests and diagnostics.
    pub fn dpb(&self) -> &H264Decoder {
        &self.h264
    }

    /// The live HEVC DPB / parser state (`d->hdec`).
    pub fn hevc(&self) -> &HevcDecoder {
        &self.hevc
    }

    fn decode_inner(
        &mut self,
        frame: FrameToken,
        sample: &dyn SampleBuffer,
        flags: DecodeFlags,
    ) -> Result<Status, Status> {
        // C: `CMBlockBufferRef block = CMSampleBufferGetDataBuffer(sample);
        //     if (!block || CMSampleBufferGetNumSamples(sample) != 1) fail(BadData);`
        let block = sample.data_buffer().ok_or(DECODER_BAD_DATA)?;
        if sample.num_samples() != 1 {
            return Err(DECODER_BAD_DATA);
        }
        let bytes = block.data_length();
        if bytes == 0 || bytes > MAX_SAMPLE_BYTES {
            return Err(DECODER_BAD_DATA);
        }
        let mut data = vec![0u8; bytes];
        if !block.copy_data(&mut data) {
            return Err(DECODER_BAD_DATA);
        }
        // C: `if (d->hevc) return decodeHevc(d, frame, data, flags, fail);`
        if self.codec == Codec::Hevc {
            return self.decode_hevc(frame, &data, flags);
        }
        let (slices, first) = self.parse_access_unit(&data)?;

        // The first slice's PPS/SPS chain.
        let pps_id = first.pps_id;
        if pps_id < 0 || pps_id >= H264_MAX_PPS as i32 {
            return Err(DECODER_BAD_DATA);
        }
        let pps = self.h264.pps[pps_id as usize];
        if !pps.valid {
            return Err(DECODER_BAD_DATA);
        }
        let sps_id = pps.sps_id;
        if sps_id < 0 || sps_id >= H264_MAX_SPS as i32 {
            return Err(DECODER_BAD_DATA);
        }
        let sps = self.h264.sps[sps_id as usize];
        if !sps.valid {
            return Err(DECODER_BAD_DATA);
        }
        if !frame_matches_session(&sps, self.width, self.height) {
            return Err(DECODER_UNSUPPORTED_FORMAT);
        }
        let plan = if let Some(existing) = self.plan {
            if layout_for(&sps) != existing.layout
                || self.x0 != sps.crop_left
                || self.y0 != sps.crop_top
            {
                return Err(DECODER_UNSUPPORTED_FORMAT);
            }
            existing
        } else {
            // First picture: pin the crop origin and allocate.
            self.x0 = frame_origin(&sps).0;
            self.y0 = frame_origin(&sps).1;
            let plan = plan_h264(&sps);
            if !self.engine.configure_h264(&plan) {
                return Err(ALLOCATION_FAILED);
            }
            self.linear = vec![0u8; plan.linear_bytes];
            self.plan = Some(plan);
            plan
        };

        let mut setup = PicSetup::default();
        let surface = self
            .h264
            .begin(&first, &mut setup)
            .map_err(|_| DECODER_BAD_DATA)?;
        self.h264.n_out = 0; // VT owns timestamps; frames go out in decode order.
        let pictures = self.h264.pictures;
        {
            let input = self.engine.input();
            let mut stream = Stream::new(input);
            for nal in &slices {
                stream.push_slice(nal).map_err(|_| DECODER_BAD_DATA)?;
            }
            stream.end(&mut setup).map_err(|_| DECODER_BAD_DATA)?;
        }
        let words = {
            let addrs = self.engine.addrs();
            let push = self.engine.push();
            let cap = push.len().min(PUSH_WORDS_CAP);
            push_methods(
                &addrs,
                &plan.layout,
                pictures,
                pictures + 1,
                &mut push[..cap],
            )
            .map_err(|_| DECODER_BAD_DATA)?
        };
        if words == 0 {
            return Err(DECODER_BAD_DATA);
        }
        debug_assert_eq!(words, PUSH_WORDS);
        self.execute(words, pictures + 1)?;
        self.h264.end();
        self.h264.n_out = 0;

        if flags.contains(DecodeFlags::DO_NOT_OUTPUT_FRAME) {
            // Not sticky: the C returns this status without calling fail().
            let status = self.vt.emit(frame, NO_ERR, InfoFlags::FRAME_DROPPED, None);
            return Ok(status);
        }
        self.emit_surface(frame, surface)
    }

    /// The length-prefixed NAL walk of `decode`, lines 395-422.
    fn parse_access_unit<'d>(&self, data: &'d [u8]) -> Result<(Vec<Nal<'d>>, Slice), Status> {
        let bytes = data.len();
        let mut slices: Vec<Nal<'d>> = Vec::new();
        let mut first = Slice::default();
        let mut prev = Slice::default();
        let mut pos = 0usize;
        while pos < bytes {
            if bytes - pos < self.length_bytes {
                return Err(DECODER_BAD_DATA);
            }
            let mut length = 0u32;
            for _ in 0..self.length_bytes {
                length = (length << 8) | data[pos] as u32;
                pos += 1;
            }
            if length == 0 || length as usize > bytes - pos {
                return Err(DECODER_BAD_DATA);
            }
            let nal_data = &data[pos..pos + length as usize];
            let nal = Nal {
                data: nal_data,
                nal_type: nal_data[0] & 31,
                ref_idc: (nal_data[0] >> 5) & 3,
            };
            if nal.nal_type == 1 || nal.nal_type == 5 {
                let mut slice = Slice::default();
                // A parse failure and a field picture both answer
                // "unsupported format", not "bad data" (line 405-406).
                if parse_slice(nal.data, &self.h264.sps, &self.h264.pps, &mut slice).is_err()
                    || slice.field_pic_flag != 0
                {
                    return Err(DECODER_UNSUPPORTED_FORMAT);
                }
                if slices.is_empty() {
                    first = slice;
                } else if self.h264.new_picture(Some(&prev), &slice) {
                    // A second picture inside one sample.
                    return Err(DECODER_BAD_DATA);
                }
                slices.push(nal);
                prev = slice;
            } else if nal.nal_type == 7 || nal.nal_type == 8 {
                // Parameter changes need a fresh session; do not mutate a live DPB.
                return Err(DECODER_UNSUPPORTED_FORMAT);
            }
            pos += length as usize;
        }
        if slices.is_empty() {
            return Err(DECODER_BAD_DATA);
        }
        Ok((slices, first))
    }

    /// C: `decodeHevc` (lines 306-372) — one HEVC access unit
    /// (length-prefixed NALs = one picture), emitted in decode order like
    /// H.264.
    ///
    /// Differences from the H.264 walk that matter:
    /// - a NAL shorter than 2 bytes is bad data (the HEVC header is 2 bytes);
    /// - in-band VPS/SPS/PPS/EOS are parsed, not refused (`:326-329`), and a
    ///   changed layout is caught by the plan comparison afterwards;
    /// - the first slice segment must come first
    ///   (`slices.empty() != first_slice_segment_in_pic_flag`, `:323`);
    /// - `nvdec_hevc_begin` can answer `NVDEC_HEVC_SKIP` (a RASL picture of a
    ///   CRA/BLA that starts decoding): that emits a dropped frame and is
    ///   **not** an error (`:337-338`);
    /// - `d->hdec.pictures` is advanced by this function, not by `end()`.
    fn decode_hevc(
        &mut self,
        frame: FrameToken,
        data: &[u8],
        flags: DecodeFlags,
    ) -> Result<Status, Status> {
        let bytes = data.len();
        let mut slices: Vec<Nal<'_>> = Vec::new();
        let mut first = HevcSlice::default();
        let mut pos = 0usize;
        while pos < bytes {
            if bytes - pos < self.length_bytes {
                return Err(DECODER_BAD_DATA);
            }
            let mut length = 0u32;
            for _ in 0..self.length_bytes {
                length = (length << 8) | data[pos] as u32;
                pos += 1;
            }
            if length < 2 || length as usize > bytes - pos {
                return Err(DECODER_BAD_DATA);
            }
            let nal_data = &data[pos..pos + length as usize];
            // C: `hevc_nal_type(nal)` = `(data[0] >> 1) & 0x3f`.
            let t = (nal_data[0] >> 1) & 0x3f;
            if hevc_is_slice(t) {
                let mut sl = HevcSlice::default();
                if hevc_parse_slice(nal_data, &self.hevc.sps, &self.hevc.pps, &mut sl).is_err() {
                    return Err(DECODER_BAD_DATA);
                }
                if slices.is_empty() != (sl.first_slice_segment_in_pic_flag != 0) {
                    return Err(DECODER_BAD_DATA);
                }
                if slices.is_empty() {
                    first = sl;
                }
                slices.push(Nal {
                    data: nal_data,
                    nal_type: t,
                    ref_idc: 0,
                });
            } else if t == hevc::NAL_VPS
                || t == hevc::NAL_SPS
                || t == hevc::NAL_PPS
                || t == hevc::NAL_EOS
            {
                // In-band parameter sets; a changed layout is refused below.
                if self.hevc.param_nal(nal_data).is_err() {
                    return Err(DECODER_BAD_DATA);
                }
            }
            pos += length as usize;
        }
        if slices.is_empty() {
            return Err(DECODER_BAD_DATA);
        }
        let mut setup = HevcPicSetup::default();
        let surface;
        let r = self.hevc.begin(&first, self.engine.input(), &mut setup);
        self.hevc.n_out = 0; // VT owns timestamps; frames go out in decode order.
        match r {
            Ok(s) => surface = s,
            // `NVDEC_HEVC_SKIP`. `nvgsp-video`'s `begin` reports the skip as
            // `Error::Unsupported` (its `Error::Skipped` is documented but not
            // constructed); accept both so the C rule survives either spelling.
            Err(nvgsp_video::Error::Skipped) | Err(nvgsp_video::Error::Unsupported) => {
                return Ok(self.vt.emit(frame, NO_ERR, InfoFlags::FRAME_DROPPED, None));
            }
            Err(nvgsp_video::Error::Format) => return Err(DECODER_UNSUPPORTED_FORMAT),
            Err(_) => return Err(DECODER_BAD_DATA),
        }
        let sps = self.hevc.sps[self.hevc.sps_id as usize];
        // `nvdec_hevc_sps_depth(&s) != d->depth` (`:341`).
        if HevcDecoder::sps_depth(&sps) != self.depth {
            return Err(DECODER_UNSUPPORTED_FORMAT);
        }
        if !hevc_frame_matches_session(&sps, self.width, self.height) {
            return Err(DECODER_UNSUPPORTED_FORMAT);
        }
        let plan = if let Some(existing) = self.hevc_plan {
            // `memcmp(&current, &d->hlayout, sizeof(current))` plus the crop
            // origin test (`:349-351`).
            if hevc_layout_for(&sps) != existing.layout
                || self.x0 != sps.conf_left
                || self.y0 != sps.conf_top
            {
                return Err(DECODER_UNSUPPORTED_FORMAT);
            }
            existing
        } else {
            // First picture: pin the crop origin and allocate.
            self.x0 = hevc_frame_origin(&sps).0;
            self.y0 = hevc_frame_origin(&sps).1;
            let plan = plan_hevc(&sps);
            if !self.engine.configure_hevc(&plan) {
                return Err(ALLOCATION_FAILED);
            }
            self.linear = vec![0u8; plan.linear_bytes];
            self.hevc_plan = Some(plan);
            plan
        };

        let pictures = self.hevc.pictures;
        let want = pictures + 1;
        {
            let input = self.engine.input();
            let mut stream = Stream::new(input);
            for nal in &slices {
                stream.push_slice(nal).map_err(|_| DECODER_BAD_DATA)?;
            }
            // `nvdec_hevc_stream_end` leaves `stream_len` *without* the 16
            // zero bytes it appends (unlike the H.264 end sequence).
            self.hevc
                .stream_end(&mut stream, &mut setup)
                .map_err(|_| DECODER_BAD_DATA)?;
        }
        let words = {
            let addrs = self.engine.hevc_addrs();
            let push = self.engine.push();
            let cap = push.len().min(PUSH_WORDS_CAP);
            hevc_push_methods(&addrs, &plan.layout, pictures, want, &mut push[..cap])
                .map_err(|_| DECODER_BAD_DATA)?
        };
        if words == 0 {
            return Err(DECODER_BAD_DATA);
        }
        self.execute(words, want)?;
        self.hevc.pictures += 1;
        let shown = self.hevc.cur_output != 0;
        self.hevc.end();
        self.hevc.n_out = 0;
        if flags.contains(DecodeFlags::DO_NOT_OUTPUT_FRAME) || !shown {
            // Not sticky: C returns this status without calling fail().
            let status = self.vt.emit(frame, NO_ERR, InfoFlags::FRAME_DROPPED, None);
            return Ok(status);
        }
        self.emit_surface_hevc(frame, surface, &plan)
    }

    /// C: `Decoder::execute` (lines 149-165) — submit, then poll the fence.
    fn execute(&mut self, words: usize, want: u32) -> Result<(), Status> {
        if !self.engine.submit(words, want) {
            return Err(DECODER_MALFUNCTION);
        }
        self.stats.submitted += 1;
        let start = self.clock.now_ns();
        let mut ns = 0u64;
        while self.engine.fence() != want && ns < FENCE_TIMEOUT_NS {
            ns = self.clock.now_ns().wrapping_sub(start);
            if ns > FENCE_SLEEP_THRESHOLD_NS {
                self.clock.sleep_us(FENCE_SLEEP_US);
            }
        }
        let elapsed = self.clock.now_ns().wrapping_sub(start);
        self.stats.gpu_ns += elapsed;
        if self.engine.fence() != want {
            return Err(DECODER_MALFUNCTION);
        }
        Ok(())
    }

    /// C: `emitSurface` (lines 267-304) for an H.264 session.
    fn emit_surface(&mut self, frame: FrameToken, surface: i32) -> Result<Status, Status> {
        let plan = self.plan.ok_or(DECODER_MALFUNCTION)?;
        let src_va = self
            .engine
            .addrs()
            .surface_va
            .get(surface as usize)
            .copied()
            .ok_or(DECODER_MALFUNCTION)?;
        self.emit_surface_geometry(
            frame,
            surface,
            plan.detile_geometry(),
            plan.surface_stride,
            src_va,
        )
    }

    /// The same `emitSurface` for an HEVC session: `hlayout.pitch`,
    /// `hlayout.width`, `hlayout.luma_bytes`, `hlayout.height` and the
    /// `surface * stride` base (`:369-370`).
    fn emit_surface_hevc(
        &mut self,
        frame: FrameToken,
        surface: i32,
        plan: &HevcSurfacePlan,
    ) -> Result<Status, Status> {
        let src_va = self
            .engine
            .hevc_addrs()
            .surface_va
            .get(surface as usize)
            .copied()
            .ok_or(DECODER_MALFUNCTION)?;
        self.emit_surface_geometry(
            frame,
            surface,
            plan.detile_geometry(),
            plan.surface_stride,
            src_va,
        )
    }

    /// One decoded surface into a pooled pixel buffer, on the copy engine or on
    /// the CPU. The codec only enters through `geometry` and `src_va`.
    fn emit_surface_geometry(
        &mut self,
        frame: FrameToken,
        surface: i32,
        geometry: DetileGeometry,
        surface_stride: u64,
        src_va: u64,
    ) -> Result<Status, Status> {
        let expected_format = pixel_format_for_depth(self.depth);
        let mut pixel = self.vt.create_pixel_buffer().ok_or(ALLOCATION_FAILED)?;
        if pixel.pixel_format() != expected_format
            || pixel.width() != self.width as usize
            || pixel.height() != self.height as usize
            || pixel.plane_count() != 2
            || !pixel.lock()
        {
            return Err(DECODER_MALFUNCTION);
        }
        let mut ce = false;
        if !self.cpu_detile && !(self.bps == 2 && HEVC_10BIT_SHIFT != 0) {
            if let Some(dst_tag) = pixel.iosurface_id() {
                let request = CeDetileRequest {
                    src_va,
                    src_stride: surface_stride,
                    luma_bytes: geometry.luma_bytes,
                    bl_pitch: geometry.pitch,
                    x0_bytes: self.x0 as u32 * self.bps,
                    y0: self.y0 as u32,
                    width_bytes: self.width as u32 * self.bps,
                    height: self.height as u32,
                    dst0_va: pixel.plane_address(0),
                    dst0_pitch: pixel.plane_pitch(0) as u64,
                    dst1_va: pixel.plane_address(1),
                    dst1_pitch: pixel.plane_pitch(1) as u64,
                    dst_tag,
                };
                ce = self.engine.ce_detile(&request);
            }
        }
        if ce {
            self.ce_frames += 1;
        } else {
            self.cpu_frames += 1;
            for plane in 0..2 {
                let Some(src) = self.engine.surface(surface) else {
                    return Err(DECODER_MALFUNCTION);
                };
                let offset = if plane == 1 {
                    geometry.luma_bytes as usize
                } else {
                    0
                };
                let Some(src) = src.get(offset..) else {
                    return Err(DECODER_MALFUNCTION);
                };
                detile_plane_geometry(
                    &mut self.linear,
                    src,
                    geometry,
                    plane,
                    self.x0,
                    self.y0,
                    self.width,
                    self.height,
                    self.bps,
                    &mut *pixel,
                );
            }
        }
        pixel.unlock();
        let status = self
            .vt
            .emit(frame, NO_ERR, InfoFlags::empty(), Some(&mut *pixel));
        if status.is_ok() {
            self.stats.emitted += 1;
            Ok(NO_ERR)
        } else {
            Err(status)
        }
    }
}

/// The CPU fallback half of `emitSurface`: `nvdec_detile_crop`, else a full
/// `nvdec_detile` into the scratch and a row copy.
///
/// Both helpers are the ported ones from `nvgsp-video`; only the offsets and
/// the byte-versus-sample arithmetic are the plug-in's:
///
/// ```text
/// rowBytes  = codedWidth  * bps
/// cropBytes = width       * bps     (the interleaved chroma row is as many bytes as luma)
/// x0Bytes   = x0          * bps
/// rows      = height >> plane       (y0 >> plane)
/// ```
///
/// Public so a test can drive the arithmetic without a session; `emitSurface`
/// is the only production caller.
pub fn detile_plane(
    linear: &mut [u8],
    src: &[u8],
    plan: &SurfacePlan,
    plane: usize,
    x0: i32,
    y0: i32,
    width: i32,
    height: i32,
    bps: u32,
    pixel: &mut dyn PixelBuffer,
) {
    detile_plane_geometry(
        linear,
        src,
        plan.detile_geometry(),
        plane,
        x0,
        y0,
        width,
        height,
        bps,
        pixel,
    )
}

/// [`detile_plane`] over the shared layout fields, so the HEVC surface
/// (`hlayout.luma_bytes`, KBL pitch) uses the same code as H.264.
pub fn detile_plane_geometry(
    linear: &mut [u8],
    src: &[u8],
    geometry: DetileGeometry,
    plane: usize,
    x0: i32,
    y0: i32,
    width: i32,
    height: i32,
    bps: u32,
    pixel: &mut dyn PixelBuffer,
) {
    let Some(dst) = pixel.plane(plane) else {
        return;
    };
    let pitch = dst.pitch as u32;
    let row_bytes = geometry.width * bps;
    let crop_bytes = width as u32 * bps;
    let x0_bytes = x0 as u32 * bps;
    let y0_rows = (y0 as u32) >> plane;
    let rows = (height as u32) >> plane;
    let direct = tile::detile_crop(
        src,
        geometry.pitch,
        dst.data,
        pitch,
        x0_bytes,
        y0_rows,
        crop_bytes,
        rows,
    );
    if direct.is_ok() {
        return;
    }
    // Odd crop: detile the whole plane, then copy the window out.
    let coded_rows = geometry.height >> plane;
    tile::detile(
        src,
        geometry.pitch,
        linear,
        row_bytes,
        row_bytes,
        coded_rows,
    );
    for y in 0..rows as usize {
        let s = (y + y0_rows as usize) * row_bytes as usize + x0_bytes as usize;
        let d = y * pitch as usize;
        let (Some(src_row), Some(dst_row)) = (
            linear.get(s..s + crop_bytes as usize),
            dst.data.get_mut(d..d + crop_bytes as usize),
        ) else {
            continue;
        };
        dst_row.copy_from_slice(src_row);
    }
}

/// The `CMBaseObject` + `VTVideoDecoderClass` pair.
pub struct Object {
    /// The codec `create` accepted. `start` re-reads the codec from the format
    /// description, exactly like C; this field only records the factory's
    /// argument.
    pub codec: Codec,
    engine: Option<Box<dyn Engine>>,
    clock: Option<Box<dyn Clock>>,
    config: Config,
    state: State,
    last_detile: Option<(u64, u64)>,
}

enum State {
    /// Created, no session.
    Empty,
    /// `start` failed after the decoder slot was claimed.
    Poisoned,
    /// Started.
    Live(Box<Session>),
    /// `invalidate`/`finalize` ran.
    Invalid,
}

impl Object {
    /// C: `create` (lines 469-474). `codec` is a `FourCharCode`; anything but
    /// `'avc1'`/`'hvc1'` is `kVTParameterErr`.
    pub fn new(codec: u32, engine: Box<dyn Engine>, clock: Box<dyn Clock>) -> Result<Self, Status> {
        let codec = Codec::from_fourcc(codec).ok_or(PARAM_ERR)?;
        Ok(Self {
            codec,
            engine: Some(engine),
            clock: Some(clock),
            config: Config::default(),
            state: State::Empty,
            last_detile: None,
        })
    }

    /// Set `NVVT_CPU_DETILE` behaviour without the environment.
    pub fn with_config(mut self, config: Config) -> Self {
        self.config = config;
        self
    }

    /// C: `start` (lines 190-264). The codec comes from the format
    /// description, so this is `start`'s whole contract.
    pub fn start(&mut self, vt: Box<dyn VtSession>, format: &dyn FormatDescription) -> Status {
        match self.state {
            // `st->decoder` is non-NULL.
            State::Live(_) | State::Poisoned => return DECODER_UNSUPPORTED_FORMAT,
            // The object was invalidated; C cannot be called again either.
            State::Invalid => return DECODER_UNSUPPORTED_FORMAT,
            State::Empty => {}
        }
        let Some(codec) = Codec::from_fourcc(format.media_subtype()) else {
            // Refused before the decoder slot is claimed: C leaves
            // `st->decoder` NULL, so a later start may still succeed.
            return DECODER_UNSUPPORTED_FORMAT;
        };
        if !self.config.codecs.contains(codec) {
            // The configured registration: an `hvc1` format against the
            // H.264-only set is refused exactly like C's unknown codec, before
            // the slot is claimed.
            return DECODER_UNSUPPORTED_FORMAT;
        }
        // The engine and the clock are installed and dropped together (`new`
        // and `invalidate`), so a partial pair is a hand-built or corrupt
        // object, not a request error. Both are checked before either is taken:
        // a failed start leaves the object exactly as it was (the caller can
        // install the missing half and retry) and the kext gets the same
        // `DECODER_MALFUNCTION` the engine-only check already returned instead
        // of aborting on `clock.take().expect(..)`.
        let (engine, clock) = match (self.engine.take(), self.clock.take()) {
            (Some(engine), Some(clock)) => (engine, clock),
            (engine, clock) => {
                self.engine = engine;
                self.clock = clock;
                return DECODER_MALFUNCTION;
            }
        };
        match Session::start(codec, vt, engine, clock, self.config, format) {
            Ok(session) => {
                self.state = State::Live(Box::new(session));
                NO_ERR
            }
            Err(status) => {
                // C has already stored the half-built decoder.
                self.state = State::Poisoned;
                status
            }
        }
    }

    /// C: `decode` (lines 374-458). `info` is always 0; see [`Session::decode`].
    pub fn decode_frame(
        &mut self,
        frame: FrameToken,
        sample: &dyn SampleBuffer,
        flags: DecodeFlags,
    ) -> (Status, InfoFlags) {
        match &mut self.state {
            State::Live(session) => session.decode(frame, sample, flags),
            _ => (DECODER_MALFUNCTION, InfoFlags::empty()),
        }
    }

    /// `decode` with explicit [`DecodeParams`] — "decode frame with params".
    pub fn decode_frame_with_params(
        &mut self,
        frame: FrameToken,
        sample: &dyn SampleBuffer,
        params: DecodeParams,
    ) -> (Status, InfoFlags) {
        self.decode_frame(frame, sample, params.flags)
    }

    /// `VTDecompressionSessionFinishDelayedFrames`.
    pub fn finish_delayed_frames(&self) -> Status {
        match &self.state {
            State::Live(session) => session.finish_delayed_frames(),
            _ => DECODER_MALFUNCTION,
        }
    }

    /// `VTDecompressionSessionWaitForAsynchronousFrames`.
    pub fn wait_for_asynchronous_frames(&self) -> Status {
        self.finish_delayed_frames()
    }

    /// C: `invalidate` (lines 171-178) and `finalize` (line 179). Idempotent;
    /// the CE/CPU frame counts survive for the caller that logs them.
    pub fn invalidate(&mut self) -> Status {
        if let State::Live(session) = &self.state {
            self.last_detile = Some((session.ce_frames, session.cpu_frames));
        }
        self.state = State::Invalid;
        self.engine = None;
        self.clock = None;
        NO_ERR
    }

    /// `NVVTGetStats` for this object: `None` before `start` and after
    /// `invalidate`.
    pub fn stats(&self) -> Option<Stats> {
        match &self.state {
            State::Live(session) => Some(session.stats()),
            _ => None,
        }
    }

    /// The started session, for diagnostics and tests.
    pub fn session(&self) -> Option<&Session> {
        match &self.state {
            State::Live(session) => Some(session),
            _ => None,
        }
    }

    /// Mutable session access (`None` outside the `Live` state).
    pub fn session_mut(&mut self) -> Option<&mut Session> {
        match &mut self.state {
            State::Live(session) => Some(session),
            _ => None,
        }
    }

    /// `(CE frames, CPU frames)` — live counts, or the last ones seen by
    /// `invalidate` (the C code logs them there).
    pub fn detile_counts(&self) -> Option<(u64, u64)> {
        match &self.state {
            State::Live(session) => Some((session.ce_frames, session.cpu_frames)),
            _ => self.last_detile,
        }
    }

    /// Whether the object is in the `Live` state.
    pub fn is_live(&self) -> bool {
        matches!(self.state, State::Live(_))
    }

    /// `CFSTR` answer of `copyDebugDescription`.
    pub fn debug_description(&self) -> &'static str {
        crate::codec::DEBUG_DESCRIPTION
    }
}

#[cfg(test)]
mod tests {
    //! Regression test for the checked engine/clock pair in [`Object::start`].

    use super::*;
    use crate::format::H264FormatDescription;
    use crate::mock::{MockEngine, MockVtSession};
    use crate::traits::Dimensions;

    #[test]
    fn start_without_a_clock_reports_a_malfunction_instead_of_panicking() {
        // `new` installs both halves together, so this partial state has to be
        // built by hand: it is exactly what
        // `self.clock.take().expect("clock is set with the engine")` aborted on.
        let mut object = Object {
            codec: Codec::H264,
            engine: Some(Box::new(MockEngine::new())),
            clock: None,
            config: Config::default(),
            state: State::Empty,
            last_detile: None,
        };
        let format = H264FormatDescription::new(Vec::new(), 4, Dimensions::default());

        assert_eq!(
            object.start(Box::new(MockVtSession::new()), &format),
            DECODER_MALFUNCTION
        );
        // The object is left untouched, so the engine is still installed for a
        // retry once the clock exists.
        assert!(object.engine.is_some());
        assert!(matches!(object.state, State::Empty));
        assert!(!object.is_live());
        assert_eq!(object.stats(), None);
    }
}
