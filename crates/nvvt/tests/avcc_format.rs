//! `avcC` → format description → `start`: the parameter-set count, the NAL
//! length size and the truncation behaviour, on the real vector's SPS/PPS.

mod common;

use common::{BASE_IP, TickingClock, avcc, format_of, parameter_sets, start_custom};
use nvvt::avcc::{self, AvccError};
use nvvt::format::{H264FormatDescription, MAX_PARAMETER_SETS};
use nvvt::mock::{MockEngine, MockSampleBuffer, MockVtSession};
use nvvt::osstatus::{DECODER_BAD_DATA, DECODER_UNSUPPORTED_FORMAT, NO_ERR};
use nvvt::{DecodeFlags, Dimensions, FrameToken};

const LEN: u8 = 4;

#[test]
fn one_sps_one_pps_from_the_real_vector() {
    let (sps, pps) = parameter_sets(BASE_IP);
    let record = avcc(&sps, &pps, LEN, &[]);
    let config = avcc::parse(&record).expect("parse");
    assert_eq!(config.length_size, 4);
    assert_eq!(config.sps, sps);
    assert_eq!(config.pps, pps);
    assert_eq!(config.parameter_set_count(), 2);
    assert!(config.trailing.is_empty());

    let format = H264FormatDescription::from_avcc(&config).expect("format");
    assert_eq!(format.parameter_sets.len(), 2);
    assert_eq!(format.length_bytes, 4);
    assert_eq!(
        format.dimensions,
        Dimensions {
            width: 176,
            height: 144
        }
    );
    // VideoToolbox order: SPS first, then PPS.
    assert_eq!(format.parameter_sets[0], sps[0]);
    assert_eq!(format.parameter_sets[1], pps[0]);
}

#[test]
fn two_sps_and_three_pps_keep_their_order() {
    let (sps, pps) = parameter_sets(BASE_IP);
    let sets = vec![sps[0].clone(), sps[0].clone()];
    let psets = vec![pps[0].clone(), pps[0].clone(), pps[0].clone()];
    let record = avcc(&sets, &psets, LEN, &[]);
    let config = avcc::parse(&record).expect("parse");
    assert_eq!(config.parameter_set_count(), 5);
    let format = H264FormatDescription::from_avcc(&config).expect("format");
    assert_eq!(format.parameter_sets.len(), 5);
    assert_eq!(format.parameter_sets[0], sps[0]);
    assert_eq!(format.parameter_sets[4], pps[0]);

    // Five sets are inside the 32-set limit, so the session starts.
    let (object, status) = start_custom(
        &format,
        MockEngine::new(),
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, NO_ERR);
    assert!(object.is_live());
}

#[test]
fn three_sps_and_three_pps_start_and_decode() {
    let (sps, pps) = parameter_sets(BASE_IP);
    let record = avcc(
        &[sps[0].clone(), sps[0].clone(), sps[0].clone()],
        &[pps[0].clone(), pps[0].clone(), pps[0].clone()],
        LEN,
        &[],
    );
    let config = avcc::parse(&record).expect("parse");
    let format = H264FormatDescription::from_avcc(&config).expect("format");
    assert_eq!(format.parameter_sets.len(), 6);
    let mut harness = common::Harness::start_format(&format);
    let packets = common::access_units(BASE_IP, LEN);
    harness.decode_all(&packets, DecodeFlags::empty());
    assert_eq!(harness.object.stats().expect("stats").emitted, 24);
}

#[test]
fn every_prefix_of_the_real_record_is_truncated() {
    let (sps, pps) = parameter_sets(BASE_IP);
    let record = avcc(&sps, &pps, LEN, &[]);
    for n in 0..record.len() {
        match avcc::parse(&record[..n]) {
            Err(AvccError::Truncated { .. })
            | Err(AvccError::Overrun { .. })
            | Err(AvccError::ZeroLength { .. })
            | Err(AvccError::NoSequenceParameterSets)
            | Err(AvccError::BadLengthSize(_))
            | Err(AvccError::BadVersion(_))
            | Err(AvccError::TooManyParameterSets(_)) => {}
            Ok(_) => panic!("prefix {n} of {} parsed", record.len()),
        }
    }
    assert!(avcc::parse(&record).is_ok());
}

#[test]
fn a_high_profile_extension_is_kept_as_trailing_bytes() {
    let (sps, pps) = parameter_sets(BASE_IP);
    let extension = [0xfd, 0xf8, 0xf8, 0x00];
    let record = avcc(&sps, &pps, LEN, &extension);
    let config = avcc::parse(&record).expect("parse");
    assert_eq!(config.trailing, extension);
    // The format description ignores the extension: the SPS carries the depth.
    let format = H264FormatDescription::from_avcc(&config).expect("format");
    assert_eq!(format.parameter_sets.len(), 2);
}

#[test]
fn thirty_three_sets_are_refused_by_the_format_and_by_start() {
    let (sps, pps) = parameter_sets(BASE_IP);
    // 31 SPS + 2 PPS fit the avcC's 5-bit SPS count.
    let many_sps: Vec<Vec<u8>> = (0..31).map(|_| sps[0].clone()).collect();
    let record = avcc(&many_sps, &[pps[0].clone(), pps[0].clone()], LEN, &[]);
    let config = avcc::parse(&record).expect("parse");
    assert_eq!(config.parameter_set_count(), 33);
    assert_eq!(
        H264FormatDescription::from_avcc(&config).err(),
        Some(AvccError::TooManyParameterSets(33))
    );

    // A hand-built description with 33 sets is refused by `start` too.
    let mut sets = many_sps;
    sets.push(pps[0].clone());
    sets.push(pps[0].clone());
    let format = H264FormatDescription::new(
        sets,
        LEN as usize,
        Dimensions {
            width: 176,
            height: 144,
        },
    );
    let (_, status) = start_custom(
        &format,
        MockEngine::new(),
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, DECODER_BAD_DATA);
    assert_eq!(MAX_PARAMETER_SETS, 32);
}

#[test]
fn start_refuses_no_sets_and_a_three_byte_length_size() {
    let (sps, pps) = parameter_sets(BASE_IP);
    let empty = H264FormatDescription::new(
        Vec::new(),
        LEN as usize,
        Dimensions {
            width: 176,
            height: 144,
        },
    );
    let (_, status) = start_custom(
        &empty,
        MockEngine::new(),
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, DECODER_BAD_DATA);

    let three = H264FormatDescription::new(
        vec![sps[0].clone(), pps[0].clone()],
        3,
        Dimensions {
            width: 176,
            height: 144,
        },
    );
    let (_, status) = start_custom(
        &three,
        MockEngine::new(),
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, DECODER_BAD_DATA);
}

#[test]
fn an_sps_only_record_starts_but_cannot_decode() {
    // `start` only needs one valid SPS for the depth check; the first slice then
    // has no PPS to reference and `parse_slice` refuses it (C line 405).
    let (sps, _pps) = parameter_sets(BASE_IP);
    let record = avcc(&sps, &[], LEN, &[]);
    let config = avcc::parse(&record).expect("parse");
    assert_eq!(config.parameter_set_count(), 1);
    let format = H264FormatDescription::from_avcc(&config).expect("format");
    let mut harness = common::Harness::start_format(&format);
    let packet = common::first_access_unit(BASE_IP, LEN);
    let (status, _) = harness.object.decode_frame(
        FrameToken(0),
        &MockSampleBuffer::new(packet),
        DecodeFlags::empty(),
    );
    assert_eq!(status, DECODER_UNSUPPORTED_FORMAT);
}

#[test]
fn the_avcc_length_size_drives_the_sample_framing() {
    for length_size in [2u8, 4] {
        let (sps, pps) = parameter_sets(BASE_IP);
        let record = avcc(&sps, &pps, length_size, &[]);
        let config = avcc::parse(&record).expect("parse");
        assert_eq!(config.length_size, length_size);
        let format = H264FormatDescription::from_avcc(&config).expect("format");
        assert_eq!(format.length_bytes, length_size as usize);

        let mut harness = common::Harness::start_format(&format);
        let packets = common::access_units(BASE_IP, length_size);
        harness.decode_all(&packets, DecodeFlags::empty());
        assert_eq!(
            harness.session().length_bytes,
            length_size as usize,
            "format length size {length_size}"
        );
        assert_eq!(harness.object.stats().expect("stats").emitted, 24);
    }
}

#[test]
fn a_one_byte_format_parses_but_cannot_carry_the_slices() {
    let (sps, pps) = parameter_sets(BASE_IP);
    let record = avcc(&sps, &pps, 1, &[]);
    let config = avcc::parse(&record).expect("parse");
    let format = H264FormatDescription::from_avcc(&config).expect("format");
    assert_eq!(format.length_bytes, 1);
    let mut harness = common::Harness::start_format(&format);
    let packets = common::access_units(BASE_IP, 1);
    let sample = MockSampleBuffer::new(packets[0].clone());
    let (status, _) = harness
        .object
        .decode_frame(FrameToken(0), &sample, DecodeFlags::empty());
    assert_eq!(status, DECODER_BAD_DATA);
    let _ = format_of(BASE_IP, LEN); // keep the helper exercised here too
}
