//! The HEVC half of the session state machine: `create`/`start`/`decode`/
//! `invalidate` transitions, the codec-set gate, NVDEC failures, the CE detile
//! request and the CPU fallback — all with the C accept/reject rules
//! (`NVVTDecoder.cpp:190-264`, `:306-372`).

mod common;

use std::rc::Rc;

use common::{
    HEVC_IP, Harness, SharedClock, TickingClock, first_hevc_access_unit, hevc_access_units,
    hevc_format_of, length_prefixed,
};
use nvvt::format::HevcFormatDescription;
use nvvt::handoff::plan_hevc;
use nvvt::mock::{MockClock, MockEngine, MockSampleBuffer, MockVtSession, PixelTemplate};
use nvvt::osstatus::{
    ALLOCATION_FAILED, DECODER_BAD_DATA, DECODER_MALFUNCTION, DECODER_UNSUPPORTED_FORMAT, NO_ERR,
};
use nvvt::{Codec, Config, DecodeFlags, FrameToken, Object};

const LEN: u8 = 4;

fn format() -> HevcFormatDescription {
    hevc_format_of(HEVC_IP, LEN)
}

fn packet() -> Vec<u8> {
    first_hevc_access_unit(HEVC_IP, LEN)
}

#[test]
fn a_hevc_format_starts_by_default_and_takes_the_codec_from_the_format() {
    // `create` only validates its argument (`:470`); `start` re-reads
    // `CMFormatDescriptionGetMediaSubType` (`:193`). So an object created for
    // `avc1` serves an `hvc1` format.
    let log = Rc::new(std::cell::RefCell::new(nvvt::mock::VtLog::default()));
    let clock = Rc::new(MockClock::new());
    let mut object = Object::new(
        common::H264_FOURCC,
        Box::new(MockEngine::new()),
        Box::new(SharedClock(clock)),
    )
    .expect("create");
    assert_eq!(
        object.start(Box::new(MockVtSession::with_log(log.clone())), &format()),
        NO_ERR
    );
    assert!(object.is_live());
    let session = object.session().expect("live");
    assert_eq!(session.codec, Codec::Hevc);
    assert_eq!(session.depth, 8);
    assert_eq!(session.bps, 1);
    assert_eq!(session.length_bytes, LEN as usize);
    assert_eq!(
        log.borrow().attributes[0].pixel_format,
        u32::from_be_bytes(*b"420v")
    );
}

#[test]
fn the_h264_only_config_refuses_hevc_before_claiming_the_slot() {
    let (mut object, status) = common::try_start_hevc(&format(), Config::h264_only());
    assert_eq!(
        status, DECODER_UNSUPPORTED_FORMAT,
        "an hvc1 format against an H.264-only registration"
    );
    // Refused before `st->decoder` is set, so an H.264 format can start now.
    use nvvt::FormatDescription;
    let h264 = common::format_of(common::BASE_IP, LEN);
    assert_eq!(h264.media_subtype(), common::H264_FOURCC);
    assert_eq!(object.start(Box::new(MockVtSession::new()), &h264), NO_ERR);
    assert!(object.is_live());
}

#[test]
fn start_twice_is_unsupported_data_format() {
    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    assert_eq!(
        h.object.start(Box::new(MockVtSession::new()), &format()),
        DECODER_UNSUPPORTED_FORMAT
    );
    assert!(h.object.is_live());
    assert_eq!(h.session().width, 176);
}

#[test]
fn a_malformed_hevc_format_poisons_the_slot() {
    // One NAL that cannot be a parameter set: `start` fails after
    // `st->decoder = d` (`:198`), so the object never becomes usable.
    let bad = HevcFormatDescription::new(
        vec![vec![0x42]],
        LEN as usize,
        nvvt::Dimensions {
            width: 176,
            height: 144,
        },
    );
    let (mut object, status) = common::try_start_hevc(&bad, Config::default());
    assert_eq!(status, DECODER_BAD_DATA);
    assert_eq!(
        object.start(Box::new(MockVtSession::new()), &format()),
        DECODER_UNSUPPORTED_FORMAT,
        "the decoder slot is claimed"
    );
    assert_eq!(
        object
            .decode_frame(
                FrameToken(0),
                &MockSampleBuffer::new(packet()),
                DecodeFlags::empty()
            )
            .0,
        DECODER_MALFUNCTION
    );
    assert_eq!(object.stats(), None);
}

#[test]
fn a_hevc_size_refusal_also_claims_the_slot() {
    let (vps, sps, pps) = common::hevc_parameter_sets(HEVC_IP);
    let too_large = HevcFormatDescription::new(
        vec![vps, sps, pps],
        LEN as usize,
        nvvt::Dimensions {
            width: 5000,
            height: 144,
        },
    );
    let (mut object, status) = common::try_start_hevc(&too_large, Config::default());
    assert_eq!(status, DECODER_UNSUPPORTED_FORMAT);
    assert_eq!(
        object.start(Box::new(MockVtSession::new()), &format()),
        DECODER_UNSUPPORTED_FORMAT
    );
}

#[test]
fn invalidate_is_idempotent_and_final() {
    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    assert_eq!(
        h.object
            .decode_frame(
                FrameToken(0),
                &MockSampleBuffer::new(packet()),
                DecodeFlags::empty()
            )
            .0,
        NO_ERR
    );
    assert_eq!(h.object.detile_counts(), Some((0, 1)));
    assert_eq!(h.object.invalidate(), NO_ERR);
    assert_eq!(h.object.invalidate(), NO_ERR);
    assert!(!h.object.is_live());
    assert_eq!(h.object.stats(), None);
    assert_eq!(h.object.detile_counts(), Some((0, 1)), "counts survive");
    assert_eq!(
        h.object
            .decode_frame(
                FrameToken(1),
                &MockSampleBuffer::new(packet()),
                DecodeFlags::empty()
            )
            .0,
        DECODER_MALFUNCTION
    );
    assert_eq!(
        h.object.start(Box::new(MockVtSession::new()), &format()),
        DECODER_UNSUPPORTED_FORMAT
    );
}

#[test]
fn hevc_configure_failure_is_allocation_failed() {
    let mut engine = MockEngine::new();
    engine.configure_hevc_ok = false;
    let mut h = Harness::start_hevc_config(&format(), engine, Config::default());
    assert_eq!(
        h.object
            .decode_frame(
                FrameToken(0),
                &MockSampleBuffer::new(packet()),
                DecodeFlags::empty()
            )
            .0,
        ALLOCATION_FAILED
    );
    assert_eq!(h.object.stats().expect("stats").submitted, 0);
}

#[test]
fn hevc_submit_failure_is_a_malfunction() {
    let mut engine = MockEngine::new();
    engine.submit_ok = false;
    let mut h = Harness::start_hevc_config(&format(), engine, Config::default());
    assert_eq!(
        h.object
            .decode_frame(
                FrameToken(0),
                &MockSampleBuffer::new(packet()),
                DecodeFlags::empty()
            )
            .0,
        DECODER_MALFUNCTION
    );
    assert_eq!(h.object.stats().expect("stats").submitted, 0);
    assert_eq!(h.object.stats().expect("stats").errors, 1);
}

#[test]
fn hevc_fence_timeout_uses_the_shared_execute() {
    let mut engine = MockEngine::new();
    engine.fence_after_submit = false;
    let log = Rc::new(std::cell::RefCell::new(nvvt::mock::VtLog::default()));
    let mut object = Object::new(
        common::HEVC_FOURCC,
        Box::new(engine),
        Box::new(TickingClock::new(10_000_000)),
    )
    .expect("create");
    assert_eq!(
        object.start(Box::new(MockVtSession::with_log(log)), &format()),
        NO_ERR
    );
    assert_eq!(
        object
            .decode_frame(
                FrameToken(0),
                &MockSampleBuffer::new(packet()),
                DecodeFlags::empty()
            )
            .0,
        DECODER_MALFUNCTION
    );
    let stats = object.stats().expect("stats");
    assert_eq!(stats.submitted, 1, "the submit happened");
    assert!(
        stats.gpu_ns >= nvvt::handoff::FENCE_TIMEOUT_NS,
        "the wait ran to the 2 s timeout, got {} ns",
        stats.gpu_ns
    );
}

#[test]
fn the_ce_detile_request_uses_the_hevc_geometry() {
    let mut engine = MockEngine::new();
    engine.ce_ok = true;
    let mut h = Harness::start_hevc_config(&format(), engine, Config::default());
    assert_eq!(
        h.object
            .decode_frame(
                FrameToken(0),
                &MockSampleBuffer::new(packet()),
                DecodeFlags::empty()
            )
            .0,
        NO_ERR
    );
    let log = h.engine.borrow();
    assert_eq!(log.ce_calls.len(), 1);
    let r = log.ce_calls[0];
    assert_eq!(r.src_va, nvvt::mock::hevc_oracle_va::SURFACES);
    assert_eq!(r.src_stride, 0x1_0000);
    assert_eq!(r.luma_bytes, 36864);
    assert_eq!(r.bl_pitch, 192);
    assert_eq!(r.x0_bytes, 0);
    assert_eq!(r.y0, 0);
    assert_eq!(r.width_bytes, 176);
    assert_eq!(r.height, 144);
    assert_eq!(r.dst_tag, 7);
    drop(log);
    assert_eq!(h.session().ce_frames, 1);
    assert_eq!(h.session().cpu_frames, 0);
    assert_eq!(h.vt.borrow().shown().count(), 1);
}

/// Feed a tiled surface through the shared detile helper with the HEVC plan:
/// the chroma offset is `hlayout.luma_bytes`, not the H.264 one.
#[test]
fn the_cpu_detile_copies_a_tiled_surface() {
    let plan = plan_hevc(&sps_of(HEVC_IP));
    let (luma, chroma) = planes(176, 144);
    let mut surface = vec![0u8; plan.surface_stride as usize];
    nvgsp_video::h264::tile::tile(
        &luma,
        176,
        &mut surface[..plan.layout.luma_bytes as usize],
        plan.layout.pitch,
        176,
        144,
    );
    nvgsp_video::h264::tile::tile(
        &chroma,
        176,
        &mut surface[plan.layout.luma_bytes as usize..],
        plan.layout.pitch,
        176,
        72,
    );

    let mut pixel = nvvt::mock::MockPixelBuffer::nv12(0x3432_3076, 176, 144, 1);
    let mut linear = vec![0u8; plan.linear_bytes];
    for plane in 0..2usize {
        let offset = if plane == 1 {
            plan.layout.luma_bytes as usize
        } else {
            0
        };
        nvvt::session::detile_plane_geometry(
            &mut linear,
            &surface[offset..],
            plan.detile_geometry(),
            plane,
            0,
            0,
            176,
            144,
            1,
            &mut pixel,
        );
    }
    for y in 0..144usize {
        assert_eq!(
            &pixel.planes[0][y * 192..][..176],
            &luma[y * 176..][..176],
            "luma row {y}"
        );
    }
    for y in 0..72usize {
        assert_eq!(
            &pixel.planes[1][y * 192..][..176],
            &chroma[y * 176..][..176],
            "chroma row {y}"
        );
    }
}

fn sps_of(stream: &[u8]) -> nvgsp_video::hevc::Sps {
    let (_, sps, _) = common::hevc_parameter_sets(stream);
    nvvt::format::hevc_sps_of(&sps).expect("SPS parses")
}

fn planes(width: usize, height: usize) -> (Vec<u8>, Vec<u8>) {
    (
        (0..width * height).map(|i| (i * 3 + 1) as u8).collect(),
        (0..width * (height / 2))
            .map(|i| (i * 7 + 5) as u8)
            .collect(),
    )
}

#[test]
fn a_wrong_pixel_buffer_shape_is_a_malfunction() {
    let mut vt = MockVtSession::new();
    vt.template = Some(PixelTemplate {
        format: 0x3432_3076,
        width: 160,
        height: 144,
        plane_count: 2,
        iosurface: Some(7),
        lock_fails: false,
    });
    let mut h = Harness::start_hevc_vt(&format(), MockEngine::new(), vt, Config::default());
    assert_eq!(
        h.object
            .decode_frame(
                FrameToken(0),
                &MockSampleBuffer::new(packet()),
                DecodeFlags::empty()
            )
            .0,
        DECODER_MALFUNCTION
    );
}

#[test]
fn a_main10_picture_in_a_main8_session_is_unsupported() {
    // `start` accepted the 8-bit format; an in-band Main10 SPS makes the
    // picture's depth 10, and `nvdec_hevc_sps_depth(&s) != d->depth` (`:341`)
    // answers `kVTVideoDecoderUnsupportedDataFormatErr`.
    let main10 = common::synthetic_hevc_sps(2, 10);
    let mut sample = length_prefixed(&[main10.as_slice()], LEN);
    sample.extend_from_slice(&packet());
    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    assert_eq!(h.session().depth, 8);
    assert_eq!(
        h.object
            .decode_frame(
                FrameToken(0),
                &MockSampleBuffer::new(sample),
                DecodeFlags::empty()
            )
            .0,
        DECODER_UNSUPPORTED_FORMAT
    );
    assert_eq!(h.session().pictures(), 0, "nothing was submitted");
}

#[test]
fn two_pictures_in_one_sample_are_bad_data() {
    let packets = hevc_access_units(HEVC_IP, LEN);
    let mut merged = packets[0].clone();
    merged.extend_from_slice(&packets[1]);
    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    assert_eq!(
        h.object
            .decode_frame(
                FrameToken(0),
                &MockSampleBuffer::new(merged),
                DecodeFlags::empty()
            )
            .0,
        DECODER_BAD_DATA
    );
}

#[test]
fn a_parameter_set_only_sample_is_bad_data() {
    let (vps, _, _) = common::hevc_parameter_sets(HEVC_IP);
    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    assert_eq!(
        h.object
            .decode_frame(
                FrameToken(0),
                &MockSampleBuffer::new(length_prefixed(&[vps.as_slice()], LEN)),
                DecodeFlags::empty()
            )
            .0,
        DECODER_BAD_DATA
    );
}

#[test]
fn h264_only_and_default_configs_disagree_only_on_the_gate() {
    for (config, accepted) in [(Config::default(), true), (Config::h264_only(), false)] {
        let (_, status) = common::try_start_hevc(&format(), config);
        assert_eq!(status == NO_ERR, accepted, "config {config:?}: {status}");
    }
}
