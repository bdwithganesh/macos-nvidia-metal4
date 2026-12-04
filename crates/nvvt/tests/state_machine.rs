//! The session state machine: `create`, `start`, `decode`, `flush`,
//! `invalidate`, including invalid orders and the sticky-failure rules.

mod common;

use std::rc::Rc;

use common::{
    BASE_IP, Harness, SharedClock, TickingClock, first_access_unit, format_of, length_prefixed,
    start_custom,
};
use nvvt::format::H264FormatDescription;
use nvvt::mock::{MockClock, MockEngine, MockSampleBuffer, MockVtSession, VtLog};
use nvvt::osstatus::{
    ALLOCATION_FAILED, DECODER_BAD_DATA, DECODER_MALFUNCTION, DECODER_NOT_AVAILABLE_NOW,
    DECODER_UNSUPPORTED_FORMAT, NO_ERR, PARAM_ERR, Status,
};
use nvvt::{DecodeFlags, Dimensions, FormatDescription, FrameToken, Object};

const LEN: u8 = 4;

fn h264_format() -> H264FormatDescription {
    format_of(BASE_IP, LEN)
}

fn good_sample() -> MockSampleBuffer {
    MockSampleBuffer::new(first_access_unit(BASE_IP, LEN))
}

fn live(format: &H264FormatDescription) -> (Object, Rc<std::cell::RefCell<VtLog>>) {
    let log = Rc::new(std::cell::RefCell::new(VtLog::default()));
    let (object, status) = start_custom(
        format,
        MockEngine::new(),
        MockVtSession::with_log(log.clone()),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, NO_ERR);
    (object, log)
}

// --- create -----------------------------------------------------------------

#[test]
fn create_rejects_unknown_codec_types() {
    let clock = Rc::new(MockClock::new());
    for fourcc in [
        0u32,
        0x6d75_7861, /* muxa */
        0x6176_6332, /* avc2 */
    ] {
        let result = Object::new(
            fourcc,
            Box::new(MockEngine::new()),
            Box::new(SharedClock(clock.clone())),
        );
        assert_eq!(result.err(), Some(PARAM_ERR), "fourcc {fourcc:#x}");
    }
}

#[test]
fn create_accepts_both_codec_ids_the_c_factory_accepts() {
    let clock = Rc::new(MockClock::new());
    for fourcc in [common::H264_FOURCC, common::HEVC_FOURCC] {
        let object = Object::new(
            fourcc,
            Box::new(MockEngine::new()),
            Box::new(SharedClock(clock.clone())),
        );
        let object = object.expect("object");
        assert!(!object.is_live());
    }
}

// --- invalid orders ---------------------------------------------------------

#[test]
fn decode_before_start_is_a_malfunction() {
    let clock = Rc::new(MockClock::new());
    let mut object = Object::new(
        common::H264_FOURCC,
        Box::new(MockEngine::new()),
        Box::new(SharedClock(clock)),
    )
    .expect("create");
    let (status, info) = object.decode_frame(FrameToken(0), &good_sample(), DecodeFlags::empty());
    assert_eq!(status, DECODER_MALFUNCTION);
    assert_eq!(info.bits(), 0);
    assert_eq!(object.finish_delayed_frames(), DECODER_MALFUNCTION);
    assert_eq!(object.wait_for_asynchronous_frames(), DECODER_MALFUNCTION);
    assert_eq!(object.stats(), None);
}

#[test]
fn start_twice_is_unsupported_data_format() {
    let format = h264_format();
    let mut harness = Harness::start_format(&format);
    let status = harness
        .object
        .start(Box::new(MockVtSession::new()), &format);
    assert_eq!(status, DECODER_UNSUPPORTED_FORMAT);
    // The live session is untouched.
    assert!(harness.object.is_live());
    assert_eq!(harness.object.session().expect("session").width, 176);
}

#[test]
fn a_codec_outside_the_configured_set_is_refused_and_leaves_the_object_empty() {
    struct FakeFormat {
        subtype: u32,
        sets: Vec<Vec<u8>>,
    }
    impl FormatDescription for FakeFormat {
        fn media_subtype(&self) -> u32 {
            self.subtype
        }
        fn dimensions(&self) -> Dimensions {
            Dimensions {
                width: 176,
                height: 144,
            }
        }
        fn parameter_set_count(&self) -> Option<usize> {
            Some(self.sets.len())
        }
        fn nal_length_size(&self) -> Option<usize> {
            Some(4)
        }
        fn parameter_set(&self, index: usize) -> Option<&[u8]> {
            self.sets.get(index).map(|v| v.as_slice())
        }
    }

    let clock = Rc::new(MockClock::new());
    // The interim H.264-only registration: `hvc1` is not advertised, so
    // VideoToolbox would never call this decoder for it and `start` says so.
    let mut object = Object::new(
        common::H264_FOURCC,
        Box::new(MockEngine::new()),
        Box::new(SharedClock(clock)),
    )
    .expect("create")
    .with_config(nvvt::Config::h264_only());

    let hevc = FakeFormat {
        subtype: common::HEVC_FOURCC,
        sets: vec![vec![0x40, 0x01], vec![0x42, 0x01], vec![0x44, 0x01]],
    };
    assert_eq!(
        object.start(Box::new(MockVtSession::new()), &hevc),
        DECODER_UNSUPPORTED_FORMAT,
        "HEVC is not in the H.264-only set"
    );

    // Refused before the decoder slot is claimed, so H.264 can still start.
    assert_eq!(
        object.start(Box::new(MockVtSession::new()), &h264_format()),
        NO_ERR
    );
    assert!(object.is_live());
}

#[test]
fn the_default_set_lets_a_hevc_format_claim_the_slot() {
    struct FakeFormat(Vec<Vec<u8>>);
    impl FormatDescription for FakeFormat {
        fn media_subtype(&self) -> u32 {
            common::HEVC_FOURCC
        }
        fn dimensions(&self) -> Dimensions {
            Dimensions {
                width: 176,
                height: 144,
            }
        }
        fn parameter_set_count(&self) -> Option<usize> {
            Some(self.0.len())
        }
        fn nal_length_size(&self) -> Option<usize> {
            Some(4)
        }
        fn parameter_set(&self, index: usize) -> Option<&[u8]> {
            self.0.get(index).map(|v| v.as_slice())
        }
    }

    let clock = Rc::new(MockClock::new());
    // Default registration (both codecs): the hvc1 format is accepted as a
    // codec, and its truncated SPS is what fails, after `st->decoder = d`.
    let mut object = Object::new(
        common::H264_FOURCC,
        Box::new(MockEngine::new()),
        Box::new(SharedClock(clock)),
    )
    .expect("create");
    let hevc = FakeFormat(vec![vec![0x40, 0x01], vec![0x42, 0x01], vec![0x44, 0x01]]);
    assert_eq!(
        object.start(Box::new(MockVtSession::new()), &hevc),
        DECODER_BAD_DATA
    );
    assert_eq!(
        object.start(Box::new(MockVtSession::new()), &h264_format()),
        DECODER_UNSUPPORTED_FORMAT,
        "the slot is claimed"
    );
}

#[test]
fn a_failed_start_poisons_the_slot() {
    let format = H264FormatDescription::new(
        Vec::new(),
        4,
        Dimensions {
            width: 176,
            height: 144,
        },
    );
    let (mut object, status) = start_custom(
        &format,
        MockEngine::new(),
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, DECODER_BAD_DATA);
    assert_eq!(
        object
            .decode_frame(FrameToken(0), &good_sample(), DecodeFlags::empty())
            .0,
        DECODER_MALFUNCTION
    );
    // C's `st->decoder` is non-NULL by then.
    assert_eq!(
        object.start(Box::new(MockVtSession::new()), &h264_format()),
        DECODER_UNSUPPORTED_FORMAT
    );
    assert_eq!(object.stats(), None);
}

#[test]
fn a_depth_or_size_refusal_also_claims_the_slot() {
    // `st->decoder = d` happens before the depth (`:234`) and size (`:240`)
    // checks, so those refusals leave a decoder installed as well.
    let (sps, pps) = common::parameter_sets(BASE_IP);
    let too_large = H264FormatDescription::new(
        vec![sps[0].clone(), pps[0].clone()],
        LEN as usize,
        Dimensions {
            width: 5000,
            height: 144,
        },
    );
    let (mut object, status) = start_custom(
        &too_large,
        MockEngine::new(),
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, DECODER_UNSUPPORTED_FORMAT);
    assert_eq!(
        object.start(Box::new(MockVtSession::new()), &h264_format()),
        DECODER_UNSUPPORTED_FORMAT,
        "the slot is claimed"
    );
    assert_eq!(
        object
            .decode_frame(FrameToken(0), &good_sample(), DecodeFlags::empty())
            .0,
        DECODER_MALFUNCTION
    );

    // A 10-bit SPS: the depth check refuses it after the slot is claimed.
    let ten_bit = H264FormatDescription::new(
        vec![common::synthetic_10bit_sps()],
        LEN as usize,
        Dimensions {
            width: 176,
            height: 144,
        },
    );
    let (mut object, status) = start_custom(
        &ten_bit,
        MockEngine::new(),
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, DECODER_UNSUPPORTED_FORMAT);
    assert_eq!(
        object.start(Box::new(MockVtSession::new()), &h264_format()),
        DECODER_UNSUPPORTED_FORMAT
    );
}

// --- start failures ---------------------------------------------------------

#[test]
fn attribute_failure_is_returned_verbatim() {
    let mut vt = MockVtSession::new();
    vt.attribute_status = Status::new(-12345);
    let (_, status) = start_custom(
        &h264_format(),
        MockEngine::new(),
        vt,
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, Status::new(-12345));
}

#[test]
fn open_failure_maps_to_not_available_now() {
    let mut engine = MockEngine::new();
    engine.open_ok = false;
    let (_, status) = start_custom(
        &h264_format(),
        engine,
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, DECODER_NOT_AVAILABLE_NOW);
}

// --- sticky failure ---------------------------------------------------------

#[test]
fn decode_failure_is_sticky_until_the_object_dies() {
    let (mut object, _log) = live(&h264_format());
    let empty = MockSampleBuffer::without_data();
    assert_eq!(
        object
            .decode_frame(FrameToken(0), &empty, DecodeFlags::empty())
            .0,
        DECODER_BAD_DATA
    );
    // The same, good sample is now refused without touching NVDEC.
    assert_eq!(
        object
            .decode_frame(FrameToken(1), &good_sample(), DecodeFlags::empty())
            .0,
        DECODER_MALFUNCTION
    );
    let stats = object.stats().expect("stats");
    assert_eq!(stats.errors, 1, "one failure, counted once");
    assert_eq!(stats.submitted, 0);
    assert_eq!(object.finish_delayed_frames(), DECODER_MALFUNCTION);
}

#[test]
fn emit_error_on_a_dropped_frame_is_not_sticky() {
    // C returns the emit status from the `kVTDecodeFrame_DoNotOutputFrame`
    // branch without calling `fail` (`NVVTDecoder.cpp:453-454`), so a failing
    // emit on a dropped frame never poisons the session.
    let mut vt = MockVtSession::new();
    vt.emit_status = Status::new(-77);
    let (mut object, status) = start_custom(
        &h264_format(),
        MockEngine::new(),
        vt,
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, NO_ERR);
    for frame in 0..2u64 {
        let (status, _) = object.decode_frame(
            FrameToken(frame),
            &good_sample(),
            DecodeFlags::DO_NOT_OUTPUT_FRAME,
        );
        assert_eq!(status, Status::new(-77), "the emit error is returned");
    }
    let stats = object.stats().expect("stats");
    assert_eq!(stats.submitted, 2, "both pictures reached NVDEC");
    assert_eq!(stats.errors, 0, "no decode failure was recorded");
    assert_eq!(stats.emitted, 0);
}

#[test]
fn emit_error_on_a_shown_frame_is_sticky() {
    let mut vt = MockVtSession::new();
    vt.emit_status = DECODER_MALFUNCTION;
    let (mut object, status) = start_custom(
        &h264_format(),
        MockEngine::new(),
        vt,
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, NO_ERR);
    assert_eq!(
        object
            .decode_frame(FrameToken(0), &good_sample(), DecodeFlags::empty())
            .0,
        DECODER_MALFUNCTION
    );
    assert_eq!(
        object
            .decode_frame(FrameToken(1), &good_sample(), DecodeFlags::empty())
            .0,
        DECODER_MALFUNCTION
    );
    assert_eq!(object.stats().expect("stats").errors, 1);
}

// --- flush / complete -------------------------------------------------------

#[test]
fn flush_is_a_no_op_while_live() {
    let (mut object, log) = live(&h264_format());
    object.decode_frame(FrameToken(0), &good_sample(), DecodeFlags::empty());
    let emitted = log.borrow().emits.len();
    assert_eq!(object.finish_delayed_frames(), NO_ERR);
    assert_eq!(object.wait_for_asynchronous_frames(), NO_ERR);
    assert_eq!(log.borrow().emits.len(), emitted, "flush emits nothing");
}

#[test]
fn invalidate_is_idempotent_and_final() {
    let (mut object, log) = live(&h264_format());
    object.decode_frame(FrameToken(0), &good_sample(), DecodeFlags::empty());
    assert_eq!(object.detile_counts(), Some((0, 1)));
    assert_eq!(object.invalidate(), NO_ERR);
    assert_eq!(object.invalidate(), NO_ERR, "invalidate twice is safe");
    assert!(!object.is_live());
    assert_eq!(object.stats(), None);
    assert_eq!(
        object.detile_counts(),
        Some((0, 1)),
        "the counts survive for the log"
    );
    assert_eq!(
        object
            .decode_frame(FrameToken(1), &good_sample(), DecodeFlags::empty())
            .0,
        DECODER_MALFUNCTION
    );
    assert_eq!(
        object.start(Box::new(MockVtSession::new()), &h264_format()),
        DECODER_UNSUPPORTED_FORMAT
    );
    assert_eq!(log.borrow().emits.len(), 1);
}

// --- NVDEC failures ---------------------------------------------------------

#[test]
fn configure_failure_is_allocation_failed() {
    let mut engine = MockEngine::new();
    engine.configure_ok = false;
    let (mut object, status) = start_custom(
        &h264_format(),
        engine,
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, NO_ERR);
    assert_eq!(
        object
            .decode_frame(FrameToken(0), &good_sample(), DecodeFlags::empty())
            .0,
        ALLOCATION_FAILED
    );
}

#[test]
fn submit_failure_is_a_malfunction_and_is_not_counted() {
    let mut engine = MockEngine::new();
    engine.submit_ok = false;
    let (mut object, status) = start_custom(
        &h264_format(),
        engine,
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, NO_ERR);
    assert_eq!(
        object
            .decode_frame(FrameToken(0), &good_sample(), DecodeFlags::empty())
            .0,
        DECODER_MALFUNCTION
    );
    assert_eq!(object.stats().expect("stats").submitted, 0);
}

#[test]
fn fence_timeout_is_a_malfunction_after_two_seconds() {
    let mut engine = MockEngine::new();
    engine.fence_after_submit = false; // the fence never reaches `want`
    let clock = Box::new(TickingClock::new(10_000_000)); // 10 ms per read
    let (mut object, status) = start_custom(&h264_format(), engine, MockVtSession::new(), clock);
    assert_eq!(status, NO_ERR);
    assert_eq!(
        object
            .decode_frame(FrameToken(0), &good_sample(), DecodeFlags::empty())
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
fn a_missing_pixel_buffer_pool_is_allocation_failed() {
    let mut vt = MockVtSession::new();
    vt.fail_pool = true;
    let (mut object, status) = start_custom(
        &h264_format(),
        MockEngine::new(),
        vt,
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, NO_ERR);
    assert_eq!(
        object
            .decode_frame(FrameToken(0), &good_sample(), DecodeFlags::empty())
            .0,
        ALLOCATION_FAILED
    );
}

// --- sample framing ---------------------------------------------------------

#[test]
fn a_second_picture_inside_one_sample_is_bad_data() {
    let packets = common::access_units(BASE_IP, LEN);
    let mut merged = packets[0].clone();
    merged.extend_from_slice(&packets[1]);
    let (mut object, _log) = live(&h264_format());
    let (status, _) = object.decode_frame(
        FrameToken(0),
        &MockSampleBuffer::new(merged),
        DecodeFlags::empty(),
    );
    assert_eq!(status, DECODER_BAD_DATA);
}

#[test]
fn a_parameter_set_inside_a_sample_is_refused() {
    let (sps, _pps) = common::parameter_sets(BASE_IP);
    let sample = MockSampleBuffer::new(length_prefixed(&[sps[0].as_slice()], LEN));
    let (mut object, _log) = live(&h264_format());
    assert_eq!(
        object
            .decode_frame(FrameToken(0), &sample, DecodeFlags::empty())
            .0,
        DECODER_UNSUPPORTED_FORMAT
    );
}
