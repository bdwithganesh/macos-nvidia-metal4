//! Golden mapping of every `decode` rejection to its `OSStatus`, plus the
//! sample-size boundary.

mod common;

use common::{BASE_IP, TickingClock, format_of, length_prefixed, start_custom};
use nvvt::format::H264FormatDescription;
use nvvt::handoff::MAX_SAMPLE_BYTES;
use nvvt::mock::{MockEngine, MockSampleBuffer, MockVtSession, PixelTemplate};
use nvvt::osstatus::{DECODER_BAD_DATA, DECODER_MALFUNCTION, DECODER_UNSUPPORTED_FORMAT, NO_ERR};
use nvvt::{DecodeFlags, Dimensions, FrameToken, Object};

const LEN: u8 = 4;

fn format() -> H264FormatDescription {
    format_of(BASE_IP, LEN)
}

fn object_for(format: &H264FormatDescription) -> Object {
    let (object, status) = start_custom(
        format,
        MockEngine::new(),
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, NO_ERR, "start");
    object
}

/// Decode one sample into a fresh object and return the status.
fn decode_one(sample: &MockSampleBuffer) -> nvvt::Status {
    let mut object = object_for(&format());
    let (status, info) = object.decode_frame(FrameToken(0), sample, DecodeFlags::empty());
    assert_eq!(info.bits(), 0);
    let stats = object.stats().expect("stats");
    assert_eq!(stats.errors, u64::from(!status.is_ok()), "failure counter");
    status
}

#[test]
fn sample_level_gate() {
    // `CMSampleBufferGetDataBuffer` NULL.
    assert_eq!(
        decode_one(&MockSampleBuffer::without_data()),
        DECODER_BAD_DATA
    );
    // `CMSampleBufferGetNumSamples != 1`.
    let mut two = MockSampleBuffer::new(vec![0u8; 8]);
    two.num_samples = 2;
    assert_eq!(decode_one(&two), DECODER_BAD_DATA);
    // Empty block buffer.
    assert_eq!(
        decode_one(&MockSampleBuffer::new(Vec::new())),
        DECODER_BAD_DATA
    );
    // `CMBlockBufferCopyDataBytes` non-zero.
    let mut copy = MockSampleBuffer::new(vec![0u8; 8]);
    copy.block.as_mut().expect("block").fail_copy = true;
    assert_eq!(decode_one(&copy), DECODER_BAD_DATA);
}

#[test]
fn sample_size_boundary_matches_the_c_expression() {
    assert_eq!(MAX_SAMPLE_BYTES, 4_161_504);
    // Exactly the limit passes the size check and fails later in the walk.
    let at_limit = MockSampleBuffer::new(vec![0u8; MAX_SAMPLE_BYTES]);
    assert_eq!(decode_one(&at_limit), DECODER_BAD_DATA);
    // One byte over is refused before anything is copied.
    let over = MockSampleBuffer::new(vec![0u8; MAX_SAMPLE_BYTES + 1]);
    assert_eq!(decode_one(&over), DECODER_BAD_DATA);
}

#[test]
fn length_prefix_walk_goldens() {
    // A single zero length.
    assert_eq!(
        decode_one(&MockSampleBuffer::new(vec![0, 0, 0, 0])),
        DECODER_BAD_DATA
    );
    // Length 16 with 4 bytes left.
    assert_eq!(
        decode_one(&MockSampleBuffer::new(vec![0, 0, 0, 16, 0x65, 0x88])),
        DECODER_BAD_DATA
    );
    // Fewer bytes left than the prefix is wide.
    assert_eq!(
        decode_one(&MockSampleBuffer::new(vec![0, 0])),
        DECODER_BAD_DATA
    );
    // The walk stops exactly on the last NAL: a header-only slice parses
    // nowhere and is reported as an unsupported *format* (C line 405).
    assert_eq!(
        decode_one(&MockSampleBuffer::new(vec![0, 0, 0, 1, 0x61])),
        DECODER_UNSUPPORTED_FORMAT
    );
}

#[test]
fn in_band_parameter_sets_are_refused() {
    let (sps, pps) = common::parameter_sets(BASE_IP);
    for set in [sps[0].as_slice(), pps[0].as_slice()] {
        let sample = MockSampleBuffer::new(length_prefixed(&[set], LEN));
        assert_eq!(decode_one(&sample), DECODER_UNSUPPORTED_FORMAT);
    }
}

#[test]
fn a_field_picture_is_unsupported() {
    // `field_pic_flag = 1` in a valid field-coded slice: the plug-in answers
    // `kVTVideoDecoderUnsupportedDataFormatErr` (C line 406) so VideoToolbox
    // can use the software decoder.
    let sps = common::synthetic_field_sps();
    let pps = common::synthetic_pps();
    let slice = common::synthetic_field_slice();
    let format = H264FormatDescription::new(
        vec![sps, pps],
        LEN as usize,
        Dimensions {
            width: 176,
            height: 128,
        },
    );
    let mut object = object_for(&format);
    let sample = MockSampleBuffer::new(length_prefixed(&[slice.as_slice()], LEN));
    let (status, _) = object.decode_frame(FrameToken(0), &sample, DecodeFlags::empty());
    assert_eq!(status, DECODER_UNSUPPORTED_FORMAT);
}

#[test]
fn a_display_size_that_differs_from_the_sps_is_unsupported() {
    let (sps, pps) = common::parameter_sets(BASE_IP);
    let format = H264FormatDescription::new(
        vec![sps[0].clone(), pps[0].clone()],
        LEN as usize,
        // Start accepts this; the SPS says 176x144.
        Dimensions {
            width: 1920,
            height: 1080,
        },
    );
    let mut object = object_for(&format);
    let packets = common::access_units(BASE_IP, LEN);
    let (status, _) = object.decode_frame(
        FrameToken(0),
        &MockSampleBuffer::new(packets[0].clone()),
        DecodeFlags::empty(),
    );
    assert_eq!(status, DECODER_UNSUPPORTED_FORMAT);
}

#[test]
fn a_pooled_buffer_of_the_wrong_shape_is_a_malfunction() {
    let packet = common::first_access_unit(BASE_IP, LEN);
    for template in [
        // Wrong pixel format.
        PixelTemplate {
            format: u32::from_be_bytes(*b"x420"),
            width: 176,
            height: 144,
            plane_count: 2,
            iosurface: Some(1),
            lock_fails: false,
        },
        // Wrong width.
        PixelTemplate {
            format: u32::from_be_bytes(*b"420v"),
            width: 1920,
            height: 144,
            plane_count: 2,
            iosurface: Some(1),
            lock_fails: false,
        },
        // Single plane.
        PixelTemplate {
            format: u32::from_be_bytes(*b"420v"),
            width: 176,
            height: 144,
            plane_count: 1,
            iosurface: Some(1),
            lock_fails: false,
        },
        // Lock refused.
        PixelTemplate {
            format: u32::from_be_bytes(*b"420v"),
            width: 176,
            height: 144,
            plane_count: 2,
            iosurface: Some(1),
            lock_fails: true,
        },
    ] {
        let mut vt = MockVtSession::new();
        vt.template = Some(template);
        let (mut object, status) = start_custom(
            &format(),
            MockEngine::new(),
            vt,
            Box::new(TickingClock::new(1_000_000)),
        );
        assert_eq!(status, NO_ERR);
        let (status, _) = object.decode_frame(
            FrameToken(0),
            &MockSampleBuffer::new(packet.clone()),
            DecodeFlags::empty(),
        );
        assert_eq!(status, DECODER_MALFUNCTION, "template {template:?}");
    }
}
