//! End-to-end runs of the pure session logic over the project's real H.264
//! vectors: Annex B â†’ access units â†’ `decode` â†’ DPB â†’ NVDEC hand-off â†’ emit.

mod common;

use common::{BASE_IP, Harness, MAIN_B, MBAFF_TFF, access_units, first_access_unit};
use nvvt::osstatus::{DECODER_BAD_DATA, NO_ERR};
use nvvt::{DecodeFlags, FrameToken};

const LEN: u8 = 4;

#[test]
fn base_ip_pictures_reach_nvdec_one_submit_each() {
    let packets = access_units(BASE_IP, LEN);
    assert_eq!(packets.len(), 24, "vector has 24 access units");

    let mut harness = Harness::start(BASE_IP, LEN);
    let decoded = harness.decode_all(&packets, DecodeFlags::empty());
    assert_eq!(decoded, 24);

    let stats = harness.object.stats().expect("live stats");
    assert_eq!(stats.sessions, 1);
    assert_eq!(stats.submitted, 24);
    assert_eq!(stats.emitted, 24);
    assert_eq!(stats.errors, 0);
    // The mock fence is already satisfied when `execute` polls, so no time
    // passes; the timeout path is covered by the state-machine tests.
    assert_eq!(stats.gpu_ns, 0);

    let engine = harness.engine.borrow();
    assert_eq!(engine.configure_calls, 1, "buffers are allocated once");
    assert_eq!(engine.opens, 1);
    assert_eq!(engine.submits.len(), 24);
    assert_eq!(
        engine.submits[0],
        (66, 1),
        "66 dwords, fence = pictures + 1"
    );
    assert_eq!(
        engine.submits[23],
        (66, 24),
        "fence = pictures + 1, before end() advances it"
    );

    let session = harness.session();
    assert_eq!(session.pictures(), 24);
    assert_eq!(session.ce_frames, 0);
    assert_eq!(session.cpu_frames, 24, "the mock declines the CE detile");
    assert_eq!(session.width, 176);
    assert_eq!(session.height, 144);
    assert_eq!(session.depth, 8);
    assert_eq!(session.bps, 1);

    let vt = harness.vt.borrow();
    assert_eq!(vt.attributes.len(), 1);
    assert_eq!(vt.attributes[0].pixel_format, u32::from_be_bytes(*b"420v"));
    assert_eq!(
        (vt.attributes[0].width, vt.attributes[0].height),
        (176, 144)
    );
    assert_eq!(vt.created, 24);
    assert_eq!(vt.emits.len(), 24);
    assert_eq!(vt.shown().count(), 24);
    assert_eq!(vt.dropped().count(), 0);
    for e in vt.shown() {
        assert_eq!(e.image, Some((u32::from_be_bytes(*b"420v"), 176, 144)));
        assert_eq!(e.status, NO_ERR);
        assert_eq!(e.plane0.len(), 192 * 144, "64-byte-aligned luma pitch");
        assert_eq!(e.plane1.len(), 192 * 72, "chroma rows are half the height");
    }
}

#[test]
fn picture_index_and_fence_come_from_the_pre_end_counter() {
    // `decode` builds the push with `d->h264.pictures` and `+ 1` *before*
    // `nvdec_h264_end` advances the counter (`NVVTDecoder.cpp:447-452`,
    // `nvdec_h264.c:588`), so indices are 0, 1, 2, â€¦ and fences 1, 2, 3, â€¦
    let packets: Vec<Vec<u8>> = access_units(BASE_IP, LEN).into_iter().take(3).collect();
    let mut harness = Harness::start(BASE_IP, LEN);

    for (i, packet) in packets.iter().enumerate() {
        let sample = nvvt::mock::MockSampleBuffer::new(packet.clone());
        let (status, _) =
            harness
                .object
                .decode_frame(FrameToken(i as u64), &sample, DecodeFlags::empty());
        assert_eq!(status, NO_ERR, "frame {i}");
        let push = &harness.engine.borrow().submits;
        assert_eq!(push.last().copied(), Some((66, i as u32 + 1)));
        assert_eq!(harness.session().pictures(), i as u32 + 1);
    }
    assert_eq!(harness.engine.borrow().submits.len(), 3);
}

#[test]
fn b_frames_are_emitted_in_decode_order() {
    // The plug-in never reorders: `d->h264.n_out = 0` and every picture is
    // emitted from `decode`, so VideoToolbox gets display order from the PTS it
    // already owns (vt_decode_test maps PTS back to a display index).
    let packets = access_units(MAIN_B, LEN);
    assert_eq!(packets.len(), 40);

    let mut harness = Harness::start(MAIN_B, LEN);
    harness.decode_all(&packets, DecodeFlags::empty());
    assert_eq!(harness.session().pictures(), 40);
    assert_eq!(harness.object.stats().expect("stats").emitted, 40);

    let vt = harness.vt.borrow();
    let frames: Vec<u64> = vt.emits.iter().map(|e| e.frame.0).collect();
    assert_eq!(
        frames,
        (0..40u64).collect::<Vec<_>>(),
        "one emit per decode"
    );
}

#[test]
fn mbaff_frames_are_frame_coded_and_accepted() {
    // `frame_mbs_only_flag == 0`, `field_pic_flag == 0`: the SPS gate allows it.
    let packets = access_units(MBAFF_TFF, LEN);
    assert_eq!(packets.len(), 30);

    let mut harness = Harness::start(MBAFF_TFF, LEN);
    harness.decode_all(&packets, DecodeFlags::empty());
    assert_eq!(harness.object.stats().expect("stats").submitted, 30);
    assert_eq!(harness.session().dpb().sps[0].frame_mbs_only_flag, 0);
}

#[test]
fn do_not_output_frame_emits_a_dropped_frame() {
    let packet = first_access_unit(BASE_IP, LEN);
    let mut harness = Harness::start(BASE_IP, LEN);
    let sample = nvvt::mock::MockSampleBuffer::new(packet);
    let (status, info) =
        harness
            .object
            .decode_frame(FrameToken(0), &sample, DecodeFlags::DO_NOT_OUTPUT_FRAME);
    assert_eq!(status, NO_ERR);
    assert_eq!(info.bits(), 0, "info stays 0 even for a dropped frame");

    let vt = harness.vt.borrow();
    assert_eq!(vt.emits.len(), 1);
    assert_eq!(vt.emits[0].status, NO_ERR);
    assert!(vt.emits[0].info.contains(nvvt::InfoFlags::FRAME_DROPPED));
    assert!(vt.emits[0].image.is_none());

    let stats = harness.object.stats().expect("stats");
    assert_eq!(stats.submitted, 1, "the picture was still decoded");
    assert_eq!(
        stats.emitted, 0,
        "a dropped frame is not counted as emitted"
    );
    assert_eq!(harness.session().pictures(), 1);
}

#[test]
fn temporal_processing_flag_does_not_change_the_output() {
    let packets = access_units(BASE_IP, LEN);
    let mut harness = Harness::start(BASE_IP, LEN);
    let params = nvvt::DecodeParams::with_flags(DecodeFlags::ENABLE_TEMPORAL_PROCESSING);
    for (i, packet) in packets.iter().enumerate() {
        let sample = nvvt::mock::MockSampleBuffer::new(packet.clone());
        let (status, _) =
            harness
                .object
                .decode_frame_with_params(FrameToken(i as u64), &sample, params);
        assert_eq!(status, NO_ERR, "frame {i}");
    }
    assert_eq!(harness.vt.borrow().emits.len(), 24);
}

#[test]
fn two_and_four_byte_length_prefixes_produce_the_same_pictures() {
    for length_size in [2u8, 4] {
        let packets = access_units(BASE_IP, length_size);
        let mut harness = Harness::start(BASE_IP, length_size);
        harness.decode_all(&packets, DecodeFlags::empty());
        let session = harness.session();
        assert_eq!(session.length_bytes, length_size as usize);
        assert_eq!(session.pictures(), 24, "length size {length_size}");
    }
}

#[test]
fn one_byte_length_prefixes_truncate_the_slices_and_fail() {
    // A 1-byte length prefix cannot hold a 2.7 KiB slice, so the walk sees a
    // length that does not fit and `decode` answers `kVTVideoDecoderBadDataErr`.
    let packets = access_units(BASE_IP, 1);
    let mut harness = Harness::start(BASE_IP, 1);
    assert_eq!(harness.session().length_bytes, 1);
    let sample = nvvt::mock::MockSampleBuffer::new(packets[0].clone());
    let (status, _) = harness
        .object
        .decode_frame(FrameToken(0), &sample, DecodeFlags::empty());
    assert_eq!(status, DECODER_BAD_DATA);
}
