//! End-to-end HEVC runs over the project's real vectors: Annex B → access
//! units → `decode` → `nvdec_hevc_begin`/`stream_end`/`push` → emit, with the
//! per-picture HEVC picture setup and method stream checked against the **C**
//! oracle (`tests/data/hevc_oracle.golden`, produced by
//! `nvgsp-video/tools/oracle/oracle.c` from `nvdec/nvdec_hevc.c`).

mod common;

use common::{
    HEVC_B, HEVC_IP, Harness, MAIN_B_SCALING, fnv, fnv_words, hevc_access_units, hevc_golden,
    hevc_parameter_sets, length_prefixed, retype_first_nal, synthetic_hevc_sps_cropped,
    synthetic_hevc_sps_sized,
};
use nvgsp_video::hevc::pic_setup::off::STREAM_LEN;
use nvvt::mock::MockSampleBuffer;
use nvvt::osstatus::{DECODER_BAD_DATA, DECODER_UNSUPPORTED_FORMAT, NO_ERR};
use nvvt::{BlockBuffer, DecodeFlags, FrameToken, SampleBuffer};

const LEN: u8 = 4;

/// `setup.stream_len` from the 276-byte setup block the session handed to the
/// engine.
fn stream_len_of(setup: &[u8]) -> u32 {
    u32::from_le_bytes(
        setup[STREAM_LEN..STREAM_LEN + 4]
            .try_into()
            .expect("4 bytes"),
    )
}

/// The C oracle never advances `d.pictures` (only `decodeHevc` does, and
/// `tools/oracle` drives `nvdec_hevc.c` directly), so every oracle push has
/// picture index 0 and fence 1. Zero those two words before hashing.
fn normalized_push(words: &[u32]) -> u32 {
    assert_eq!(words.len(), 74, "PUSH_WORDS for HEVC");
    let mut w = words.to_vec();
    w[7] = 0; // SET_PICTURE_INDEX
    w[71] = 1; // SEMAPHORE_A/B/C value
    fnv_words(&w)
}

fn decode_one(h: &mut Harness, frame: u64, packet: &[u8], flags: DecodeFlags) -> nvvt::Status {
    let sample = MockSampleBuffer::new(packet.to_vec());
    let (status, info) = h.object.decode_frame(FrameToken(frame), &sample, flags);
    assert_eq!(info.bits(), 0, "decode never sets info flags");
    status
}

#[test]
fn hevc_ip_decodes_every_picture_into_a_pooled_buffer() {
    let packets = hevc_access_units(HEVC_IP, LEN);
    assert_eq!(packets.len(), 24, "vector has 24 access units");

    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    assert_eq!(h.decode_all(&packets, DecodeFlags::empty()), 24);

    let stats = h.object.stats().expect("live stats");
    assert_eq!(stats.sessions, 1);
    assert_eq!(stats.submitted, 24);
    assert_eq!(stats.emitted, 24);
    assert_eq!(stats.errors, 0);

    let engine = h.engine.borrow();
    assert_eq!(engine.opens, 1);
    assert_eq!(
        engine.configure_calls, 0,
        "the H.264 buffers are never allocated"
    );
    assert_eq!(engine.hevc_configure_calls, 1, "buffers are allocated once");
    assert_eq!(engine.submits.len(), 24);
    assert_eq!(
        engine.submits[0],
        (74, 1),
        "74 dwords, fence = pictures + 1"
    );
    assert_eq!(engine.submits[23], (74, 24));
    drop(engine);

    let s = h.session();
    assert_eq!(s.codec, nvvt::Codec::Hevc);
    assert_eq!(s.pictures(), 24);
    assert_eq!(s.hevc().pictures, 24);
    assert_eq!(s.ce_frames, 0);
    assert_eq!(s.cpu_frames, 24, "the mock declines the CE detile");
    assert_eq!((s.width, s.height), (176, 144));
    assert_eq!(s.depth, 8);
    assert_eq!(s.bps, 1);
    assert_eq!(s.x0, 0);
    assert_eq!(s.y0, 0);
    assert!(s.plan.is_none(), "no H.264 plan");
    let plan = s.hevc_plan.expect("HEVC plan");
    assert_eq!(plan.surface_stride, 0x1_0000);
    assert_eq!(plan.layout.pitch, 192);
    assert_eq!(plan.layout.luma_bytes, 36864);

    let vt = h.vt.borrow();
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

/// The 276-byte `nvdec_hevc_pic_s` and the 74 dwords, picture by picture,
/// against the values the C implementation printed.
#[test]
fn hevc_ip_setup_and_push_match_the_c_oracle() {
    let golden = hevc_golden("hevc_ip");
    assert_eq!(golden.cfg.width, 176);
    assert_eq!(golden.cfg.height, 144);
    assert_eq!(golden.cfg.ctb_width, 3);
    assert_eq!(golden.cfg.ctb_height, 3);
    assert_eq!(golden.cfg.log2_max_cb, 6);
    assert_eq!(golden.cfg.log2_max_poc_lsb, 8);
    assert_eq!(golden.cfg.dpb, 3);
    assert_eq!(golden.cfg.reorder, 0);
    assert_eq!(golden.cfg.luma_bytes, 36864);
    assert_eq!(golden.cfg.surface_bytes, 55296);
    assert_eq!(golden.cfg.coloc_bytes, 39168);
    assert_eq!(golden.cfg.filter_bytes, 840960);
    assert_eq!(golden.cfg.sao_offset, 92160);
    assert_eq!(golden.cfg.bsd_offset, 829440);
    assert_eq!(golden.pics.len(), 24);
    assert_eq!(golden.total_pics, 24);
    assert_eq!(
        golden.total_pictures, 0,
        "the oracle never advances pictures"
    );
    assert_eq!(golden.out.len(), 24);
    assert_eq!(golden.out[0], (0, 0));
    assert_eq!(golden.out[1], (1, 1));

    let packets = hevc_access_units(HEVC_IP, LEN);
    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    for (i, (packet, want)) in packets.iter().zip(&golden.pics).enumerate() {
        assert_eq!(
            decode_one(&mut h, i as u64, packet, DecodeFlags::empty()),
            NO_ERR
        );
        let engine = h.engine.borrow();
        assert_eq!(engine.setup_bytes.len(), 276);
        assert_eq!(
            fnv(&engine.setup_bytes),
            want.setup_fnv,
            "picture {i}: setup bytes differ from the C oracle"
        );
        assert_eq!(stream_len_of(&engine.setup_bytes), want.stream_len);
        assert_eq!(engine.push_words.len(), want.words);
        assert_eq!(
            normalized_push(&engine.push_words),
            want.push_fnv,
            "picture {i}: method dwords differ from the C oracle"
        );
        assert_eq!(want.pictures, 0, "the oracle's own counter never advances");
        assert_eq!(
            engine.submits.last().copied(),
            Some((want.words, i as u32 + 1))
        );
        drop(engine);
        assert_eq!(h.session().pictures(), i as u32 + 1);
    }
}

/// Forty pictures with B-frames: POC, RPS marking, reference lists and the
/// bumping decisions all show up in the setup hash.
#[test]
fn hevc_b_frames_match_the_c_oracle() {
    let golden = hevc_golden("hevc_b");
    assert_eq!(golden.pics.len(), 40);
    assert_eq!(golden.cfg.width, 200);
    assert_eq!(golden.cfg.log2_max_poc_lsb, 8);
    assert_eq!(golden.cfg.dpb, 5);
    assert_eq!(golden.cfg.reorder, 2);

    let packets = hevc_access_units(HEVC_B, LEN);
    assert_eq!(packets.len(), 40);
    let mut h = Harness::start_hevc(HEVC_B, LEN);
    for (i, (packet, want)) in packets.iter().zip(&golden.pics).enumerate() {
        assert_eq!(
            decode_one(&mut h, i as u64, packet, DecodeFlags::empty()),
            NO_ERR
        );
        let engine = h.engine.borrow();
        assert_eq!(fnv(&engine.setup_bytes), want.setup_fnv, "picture {i}");
        assert_eq!(
            normalized_push(&engine.push_words),
            want.push_fnv,
            "picture {i}"
        );
        drop(engine);
    }
    assert_eq!(h.session().pictures(), 40);
    assert_eq!(h.object.stats().expect("stats").submitted, 40);
    assert_eq!(h.vt.borrow().shown().count(), 40, "every picture is shown");
}

/// A stream whose SPS enables scaling lists: the 1008-byte table
/// `nvdec_hevc_begin` writes into the input buffer is part of the setup hash.
#[test]
fn scaling_lists_match_the_c_oracle() {
    let golden = hevc_golden("main_b_scaling");
    assert_eq!(golden.pics.len(), 20);
    assert_eq!(golden.cfg.width, 208);
    assert_eq!(golden.cfg.height, 120);
    assert_eq!(golden.cfg.luma_bytes, 32768);
    assert_eq!(golden.cfg.surface_bytes, 49152);
    assert_eq!(golden.cfg.coloc_bytes, 34816);
    assert_eq!(golden.cfg.filter_bytes, 560640);

    let packets = hevc_access_units(MAIN_B_SCALING, LEN);
    assert_eq!(packets.len(), 20);
    let mut h = Harness::start_hevc(MAIN_B_SCALING, LEN);
    for (i, (packet, want)) in packets.iter().zip(&golden.pics).enumerate() {
        assert_eq!(
            decode_one(&mut h, i as u64, packet, DecodeFlags::empty()),
            NO_ERR
        );
        let engine = h.engine.borrow();
        assert_eq!(fnv(&engine.setup_bytes), want.setup_fnv, "picture {i}");
        assert_eq!(
            normalized_push(&engine.push_words),
            want.push_fnv,
            "picture {i}"
        );
        drop(engine);
    }
    let plan = h.session().hevc_plan.expect("plan");
    assert_eq!(plan.coloc_bytes, 0x1_0000, "align64k(34816)");
    assert_eq!(plan.filter_bytes, 0x9_0000, "align64k(560640)");
}

#[test]
fn the_hevc_dpb_marks_and_outputs_like_the_c_oracle() {
    let packets = hevc_access_units(HEVC_IP, LEN);
    let mut h = Harness::start_hevc(HEVC_IP, LEN);

    assert_eq!(
        decode_one(&mut h, 0, &packets[0], DecodeFlags::empty()),
        NO_ERR
    );
    {
        let d = h.session().hevc();
        // `PIC hevc_ip 0 cur 0 poc 0 mark 0 out 0` is the state at `begin`.
        // After `end` the picture is a shown short-term reference; with
        // `reorder = 0` the bump loop has already emitted it (`output = 0`).
        assert_eq!(d.fs[0].used, 1);
        assert_eq!(d.fs[0].poc, 0);
        assert_eq!(d.fs[0].mark, 1);
        assert_eq!(d.fs[0].output, 0, "emitted by the bump loop");
        assert_eq!(d.fs[0].latency, 0);
        assert_eq!(d.cur, -1, "end() clears the current picture");
        assert_eq!(d.pictures, 1);
    }

    assert_eq!(
        decode_one(&mut h, 1, &packets[1], DecodeFlags::empty()),
        NO_ERR
    );
    {
        let d = h.session().hevc();
        // `PIC hevc_ip 0 cur 1 poc 1 mark 0 out 0 skip 15 refs 1 0 0`
        assert_eq!(d.fs[1].poc, 1);
        assert_eq!(d.fs[1].mark, 1);
        assert_eq!(d.fs[1].output, 0, "emitted immediately");
        assert_eq!(d.fs[0].poc, 0, "the IDR keeps its slot");
    }
}

#[test]
fn hevc_picture_index_and_fence_advance_per_picture() {
    // C increments `d->hdec.pictures` in `decodeHevc` *after* the submit and
    // before `nvdec_hevc_end` (`:364`), so indices are 0, 1, 2, … and fences
    // 1, 2, 3, …
    let packets = hevc_access_units(HEVC_IP, LEN);
    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    for (i, packet) in packets.iter().take(3).enumerate() {
        assert_eq!(
            decode_one(&mut h, i as u64, packet, DecodeFlags::empty()),
            NO_ERR
        );
        let engine = h.engine.borrow();
        assert_eq!(engine.push_words[7], i as u32, "SET_PICTURE_INDEX");
        assert_eq!(engine.push_words[71], i as u32 + 1, "SEMAPHORE value");
        assert_eq!(engine.submits.last().copied(), Some((74, i as u32 + 1)));
        drop(engine);
        assert_eq!(h.session().pictures(), i as u32 + 1);
    }
}

#[test]
fn hevc_do_not_output_frame_emits_a_dropped_frame() {
    let packet = hevc_access_units(HEVC_IP, LEN).remove(0);
    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    let status = decode_one(&mut h, 0, &packet, DecodeFlags::DO_NOT_OUTPUT_FRAME);
    assert_eq!(status, NO_ERR);

    let vt = h.vt.borrow();
    assert_eq!(vt.emits.len(), 1);
    assert_eq!(vt.emits[0].status, NO_ERR);
    assert!(vt.emits[0].info.contains(nvvt::InfoFlags::FRAME_DROPPED));
    assert!(vt.emits[0].image.is_none());
    drop(vt);

    let stats = h.object.stats().expect("stats");
    assert_eq!(stats.submitted, 1, "the picture was still decoded");
    assert_eq!(stats.emitted, 0, "a dropped frame is not counted");
    assert_eq!(h.session().pictures(), 1);
}

/// `NVDEC_HEVC_SKIP`: a RASL picture of a CRA/BLA that starts decoding is
/// neither decoded nor output, but it is **not** an error (`:337-338`).
#[test]
fn a_rasl_picture_is_a_dropped_frame_not_a_failure() {
    let mut packets = hevc_access_units(HEVC_IP, LEN);
    // The IDR sets `irap_no_rasl`; retyping the next TRAIL_R picture as
    // RASL_R (same slice syntax) makes it the skipped case.
    packets[1] = retype_first_nal(&packets[1], 1, 9, LEN);

    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    assert_eq!(
        decode_one(&mut h, 0, &packets[0], DecodeFlags::empty()),
        NO_ERR
    );
    assert_eq!(
        decode_one(&mut h, 1, &packets[1], DecodeFlags::empty()),
        NO_ERR
    );

    let vt = h.vt.borrow();
    assert_eq!(vt.emits.len(), 2);
    assert!(vt.emits[1].info.contains(nvvt::InfoFlags::FRAME_DROPPED));
    assert!(vt.emits[1].image.is_none());
    drop(vt);

    let engine = h.engine.borrow();
    assert_eq!(engine.submits.len(), 1, "the RASL was never submitted");
    drop(engine);
    let stats = h.object.stats().expect("stats");
    assert_eq!(stats.errors, 0, "a skip is not a failure");
    assert_eq!(stats.emitted, 1);
    assert_eq!(
        h.session().pictures(),
        1,
        "the RASL did not advance pictures"
    );

    // The next real picture still decodes: the session was not poisoned.
    assert_eq!(
        decode_one(&mut h, 2, &packets[2], DecodeFlags::empty()),
        NO_ERR
    );
    assert_eq!(h.session().pictures(), 2);
}

/// In-band VPS/SPS/PPS/EOS NALs are parsed, not refused (`:326-329`); an
/// unchanged parameter set is a no-op.
#[test]
fn in_band_parameter_sets_are_accepted() {
    let (vps, sps, pps) = hevc_parameter_sets(HEVC_IP);
    let packet = hevc_access_units(HEVC_IP, LEN).remove(0);
    let mut sample = length_prefixed(&[vps.as_slice(), sps.as_slice(), pps.as_slice()], LEN);
    sample.extend_from_slice(&packet);

    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    assert_eq!(decode_one(&mut h, 0, &sample, DecodeFlags::empty()), NO_ERR);
    assert_eq!(h.session().pictures(), 1);
    assert_eq!(h.session().hevc().sps[0].width, 176);
}

/// A changed SPS inside a sample makes the coded size disagree with the
/// session: `kVTVideoDecoderUnsupportedDataFormatErr` (`:342-344`).
#[test]
fn an_in_band_sps_with_a_new_size_is_refused() {
    let bigger = synthetic_hevc_sps_sized(1, 8, 192, 160);
    let packet = hevc_access_units(HEVC_IP, LEN).remove(0);
    let mut sample = length_prefixed(&[bigger.as_slice()], LEN);
    sample.extend_from_slice(&packet);

    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    assert_eq!(
        decode_one(&mut h, 0, &sample, DecodeFlags::empty()),
        DECODER_UNSUPPORTED_FORMAT
    );
    assert_eq!(h.session().pictures(), 0, "nothing was submitted");
}

/// A changed conformance window keeps the coded size but moves the crop
/// origin: once the first picture has pinned `x0`/`y0`, the layout comparison
/// refuses it (`:349-351`).
#[test]
fn an_in_band_sps_with_a_new_conformance_window_is_refused() {
    // 192x160 with an 8-sample window on every side displays as 176x144, the
    // session's size, and 192/160 round to the same 64-aligned layout — only
    // the crop origin changes.
    let cropped = synthetic_hevc_sps_cropped(1, 8, 192, 160, (8, 8, 8, 8));
    let packets = hevc_access_units(HEVC_IP, LEN);
    let mut sample = length_prefixed(&[cropped.as_slice()], LEN);
    sample.extend_from_slice(&packets[1]);

    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    // The first picture is accepted: C pins `x0`/`y0` from whatever SPS the
    // first picture carries.
    assert_eq!(
        decode_one(&mut h, 0, &packets[0], DecodeFlags::empty()),
        NO_ERR
    );
    assert_eq!(h.session().x0, 0);
    // The second picture's SPS moves that origin, so the plan is stale.
    assert_eq!(
        decode_one(&mut h, 1, &sample, DecodeFlags::empty()),
        DECODER_UNSUPPORTED_FORMAT
    );
    assert_eq!(h.session().pictures(), 1, "nothing further was submitted");
}

/// Every truncation is either a complete picture or `kVTVideoDecoderBadDataErr`
/// — never a panic, never another status.
#[test]
fn truncated_access_units_never_panic() {
    let packet = hevc_access_units(HEVC_IP, LEN).remove(0);
    let mut cuts: Vec<usize> = (0..packet.len()).step_by(3).collect();
    cuts.push(packet.len() - 1);
    for cut in cuts {
        let mut h = Harness::start_hevc(HEVC_IP, LEN);
        let sample = MockSampleBuffer::new(packet[..cut].to_vec());
        let (status, _) = h
            .object
            .decode_frame(FrameToken(0), &sample, DecodeFlags::empty());
        assert!(
            status == NO_ERR || status == DECODER_BAD_DATA,
            "cut {cut}: unexpected {status}"
        );
        let submitted = h.object.stats().expect("stats").submitted;
        assert_eq!(submitted, (status == NO_ERR) as u64, "cut {cut}");
    }
}

#[test]
fn malformed_length_prefixes_are_bad_data() {
    let packet = hevc_access_units(HEVC_IP, LEN).remove(0);
    let mut cases: Vec<(&str, Vec<u8>)> = vec![
        ("empty", Vec::new()),
        ("zero length", vec![0, 0, 0, 0, 0x26, 0x01]),
        ("length one", vec![0, 0, 0, 1, 0x26, 0x01]),
        ("length past the end", vec![0, 0, 0xff, 0xff, 0x26, 0x01]),
        ("trailing partial prefix", {
            let mut v = packet.clone();
            v.extend_from_slice(&[0, 0]);
            v
        }),
        ("length prefix only", vec![0, 0, 0, 40]),
    ];
    // A NAL that is exactly the 2-byte header is legal to walk but cannot be a
    // slice: the slice parse fails.
    cases.push(("header only", vec![0, 0, 0, 2, 0x26, 0x01]));

    for (what, bytes) in cases {
        let mut h = Harness::start_hevc(HEVC_IP, LEN);
        let sample = MockSampleBuffer::new(bytes);
        let (status, _) = h
            .object
            .decode_frame(FrameToken(0), &sample, DecodeFlags::empty());
        assert_eq!(status, DECODER_BAD_DATA, "{what}");
        assert_eq!(h.object.stats().expect("stats").errors, 1, "{what}");
    }
}

#[test]
fn hevc_samples_larger_than_the_input_buffer_are_refused_before_copying() {
    const MAX: usize = nvvt::handoff::MAX_SAMPLE_BYTES;
    struct LengthOnly(usize);
    impl BlockBuffer for LengthOnly {
        fn data_length(&self) -> usize {
            self.0
        }
        fn copy_data(&self, _dst: &mut [u8]) -> bool {
            panic!("the size gate must reject before the copy")
        }
    }
    struct FakeSample(LengthOnly, usize);
    impl SampleBuffer for FakeSample {
        fn num_samples(&self) -> usize {
            self.1
        }
        fn data_buffer(&self) -> Option<&dyn BlockBuffer> {
            Some(&self.0)
        }
    }

    for (len, samples, what) in [
        (MAX + 1, 1usize, "one past the gate"),
        (MAX + 4096, 1, "far past the gate"),
        (MAX, 2, "two samples"),
        (0, 1, "empty"),
    ] {
        // A failed decode is sticky, so each case gets its own object.
        let mut h = Harness::start_hevc(HEVC_IP, LEN);
        let sample = FakeSample(LengthOnly(len), samples);
        let (status, _) = h
            .object
            .decode_frame(FrameToken(0), &sample, DecodeFlags::empty());
        assert_eq!(status, DECODER_BAD_DATA, "{what}");
    }
}

#[test]
fn a_hevc_sample_without_a_data_buffer_is_bad_data() {
    let mut h = Harness::start_hevc(HEVC_IP, LEN);
    let (status, _) = h.object.decode_frame(
        FrameToken(0),
        &nvvt::mock::MockSampleBuffer::without_data(),
        DecodeFlags::empty(),
    );
    assert_eq!(status, DECODER_BAD_DATA);
}
