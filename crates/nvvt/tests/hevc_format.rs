//! HEVC format-description policy: the `depthOf` gate for Main/Main10, the
//! dimension gate, the pixel-buffer attributes and the parameter-set limits
//! (`NVVTDecoder.cpp:199-243`, `:231-233`).

mod common;

use common::{
    HEVC_IP, hevc_format_of, hevc_parameter_sets, synthetic_hevc_format, synthetic_hevc_pps,
    synthetic_hevc_sps, synthetic_hevc_sps_cropped,
};
use nvvt::format::{HevcFormatDescription, PIXEL_FORMAT_420V, PIXEL_FORMAT_X420};
use nvvt::handoff::plan_hevc;
use nvvt::osstatus::{DECODER_BAD_DATA, DECODER_UNSUPPORTED_FORMAT, NO_ERR};
use nvvt::{Config, Dimensions, FormatDescription};

const LEN: u8 = 4;

fn format() -> HevcFormatDescription {
    hevc_format_of(HEVC_IP, LEN)
}

fn with_sets(sets: usize) -> HevcFormatDescription {
    // A valid VPS + SPS followed by `sets - 2` copies of one PPS, so the count
    // gate is the only thing that can refuse the 33-set case.
    let mut v = vec![common::synthetic_hevc_vps(), synthetic_hevc_sps(1, 8)];
    v.extend(std::iter::repeat_n(synthetic_hevc_pps(), sets - 2));
    assert_eq!(v.len(), sets);
    HevcFormatDescription::new(
        v,
        LEN as usize,
        Dimensions {
            width: 176,
            height: 144,
        },
    )
}

#[test]
fn main8_starts_with_depth_8_and_420v() {
    let h = common::Harness::start_hevc(HEVC_IP, LEN);
    let s = h.session();
    assert_eq!(s.depth, 8);
    assert_eq!(s.bps, 1);
    assert_eq!(s.codec, nvvt::Codec::Hevc);
    assert_eq!(s.length_bytes, 4);
    let a = h.vt.borrow().attributes[0];
    assert_eq!(a.pixel_format, PIXEL_FORMAT_420V);
    assert_eq!(a.pixel_format, u32::from_be_bytes(*b"420v"));
    assert_eq!((a.width, a.height), (176, 144));
    assert!(a.iosurface_properties);
}

#[test]
fn main10_starts_are_refused_until_a_ten_bit_vector_is_validated() {
    // The descriptor remains capable of Main10 (the layout/format gates below
    // still exercise it), but the session is fail-closed per GOAL rule 2: no
    // 10-bit bitstream has been decoded by this port yet.
    assert_eq!(nvvt::format::pixel_format_for_depth(10), PIXEL_FORMAT_X420);
    assert_eq!(
        common::try_start_hevc(&synthetic_hevc_format(2, 10), Config::default()).1,
        DECODER_UNSUPPORTED_FORMAT
    );
}

#[test]
fn main10_sets_the_ten_bit_output_mode_and_doubles_the_plan() {
    let (_, sps, _) = hevc_parameter_sets(HEVC_IP);
    let mut ten = nvvt::format::hevc_sps_of(&sps).expect("SPS");
    ten.bit_depth_luma = 10;
    ten.bit_depth_chroma = 10;
    ten.main10_profile = 1;
    let plan = plan_hevc(&ten);
    assert_eq!(plan.layout.bytes_per_sample, 2);
    assert_eq!(plan.layout.pitch, 384);
    assert_eq!(plan.layout.luma_bytes, 384 * 192);
    assert_eq!(plan.linear_bytes, 176 * 2 * 144 * 3 / 2);
}

#[test]
fn a_twelve_bit_sps_is_refused() {
    let (object, status) = common::try_start_hevc(&synthetic_hevc_format(2, 12), Config::default());
    assert_eq!(status, DECODER_UNSUPPORTED_FORMAT);
    assert!(!object.is_live());
}

#[test]
fn ten_bit_samples_are_refused_for_both_profiles_until_validated() {
    // `nvdec_hevc_sps_depth` needs `main10_profile` (profile 2) to describe a
    // 10-bit format, but the Rust session is fail-closed for every 10-bit SPS
    // until a real vector passes (see TEN_BIT_HEVC_DECODE_VALIDATED).
    assert_eq!(
        common::try_start_hevc(&synthetic_hevc_format(1, 10), Config::default()).1,
        DECODER_UNSUPPORTED_FORMAT
    );
    assert_eq!(
        common::try_start_hevc(&synthetic_hevc_format(2, 10), Config::default()).1,
        DECODER_UNSUPPORTED_FORMAT
    );
}

#[test]
fn the_format_dimensions_come_from_the_sps_conformance_window() {
    // 192x160 coded with an 8-sample window on every side.
    let sps = synthetic_hevc_sps_cropped(1, 8, 192, 160, (8, 8, 8, 8));
    let desc = HevcFormatDescription::from_parameter_sets(
        vec![common::synthetic_hevc_vps(), sps, synthetic_hevc_pps()],
        4,
    );
    assert_eq!(
        desc.dimensions(),
        Dimensions {
            width: 176,
            height: 144
        }
    );
    // A descriptor built by hand keeps whatever CoreMedia would report.
    let explicit = HevcFormatDescription::new(Vec::new(), 4, Dimensions::default());
    assert_eq!(explicit.dimensions(), Dimensions::default());
    assert_eq!(explicit.media_subtype(), common::HEVC_FOURCC);
    assert_eq!(explicit.hevc_parameter_set_count(), Some(0));
    assert_eq!(explicit.hevc_nal_length_size(), Some(4));
}

#[test]
fn at_most_32_parameter_sets_are_accepted() {
    // `nsets > 32` is `kVTVideoDecoderBadDataErr` (`:205`).
    let (object, status) = common::try_start_hevc(&with_sets(32), Config::default());
    assert_eq!(status, NO_ERR, "32 sets are legal");
    assert!(object.is_live());
    let (object, status) = common::try_start_hevc(&with_sets(33), Config::default());
    assert_eq!(status, DECODER_BAD_DATA);
    assert_eq!(object.stats(), None, "poisoned by the failed start");
}

#[test]
fn zero_parameter_sets_is_bad_data() {
    let zero = HevcFormatDescription::new(
        Vec::new(),
        LEN as usize,
        Dimensions {
            width: 176,
            height: 144,
        },
    );
    assert_eq!(
        common::try_start_hevc(&zero, Config::default()).1,
        DECODER_BAD_DATA
    );
}

#[test]
fn a_parameter_set_shorter_than_the_two_byte_header_is_bad_data() {
    // `if (size < 2 || nvdec_hevc_param_nal(...))` (`:212`).
    let one = HevcFormatDescription::new(
        vec![vec![0x42]],
        LEN as usize,
        Dimensions {
            width: 176,
            height: 144,
        },
    );
    assert_eq!(
        common::try_start_hevc(&one, Config::default()).1,
        DECODER_BAD_DATA
    );

    // An empty set is caught by `!size` before the codec branch.
    let empty = HevcFormatDescription::new(
        vec![Vec::new()],
        LEN as usize,
        Dimensions {
            width: 176,
            height: 144,
        },
    );
    assert_eq!(
        common::try_start_hevc(&empty, Config::default()).1,
        DECODER_BAD_DATA
    );
}

#[test]
fn a_garbage_sps_is_bad_data_not_a_panic() {
    // A type-33 header followed by zeros: the SPS parser runs off the end.
    let mut sps = vec![synthetic_hevc_sps(1, 8)[0], 0x01];
    sps.extend_from_slice(&[0u8; 4]);
    let desc = HevcFormatDescription::new(
        vec![sps],
        LEN as usize,
        Dimensions {
            width: 176,
            height: 144,
        },
    );
    assert_eq!(
        common::try_start_hevc(&desc, Config::default()).1,
        DECODER_BAD_DATA
    );
}

#[test]
fn the_nal_length_size_must_be_one_two_or_four() {
    for size in [0usize, 3, 5] {
        let format = HevcFormatDescription::new(
            vec![
                common::synthetic_hevc_vps(),
                synthetic_hevc_sps(1, 8),
                synthetic_hevc_pps(),
            ],
            size,
            Dimensions {
                width: 176,
                height: 144,
            },
        );
        assert_eq!(
            common::try_start_hevc(&format, Config::default()).1,
            DECODER_BAD_DATA,
            "length size {size}"
        );
    }
}

/// The plug-in never parses the VPS, but VideoToolbox's HEVC format
/// description always carries one, and `start` walks every set.
#[test]
fn a_parameter_set_without_a_vps_still_starts() {
    let desc = HevcFormatDescription::new(
        vec![synthetic_hevc_sps(1, 8), synthetic_hevc_pps()],
        LEN as usize,
        Dimensions {
            width: 176,
            height: 144,
        },
    );
    let (object, status) = common::try_start_hevc(&desc, Config::default());
    assert_eq!(status, NO_ERR);
    assert!(object.is_live());
}

#[test]
fn the_real_format_reports_its_parameter_sets() {
    let f = format();
    assert_eq!(f.media_subtype(), u32::from_be_bytes(*b"hvc1"));
    assert_eq!(f.parameter_set_count(), Some(3));
    assert_eq!(f.hevc_parameter_set_count(), Some(3));
    assert_eq!(f.nal_length_size(), Some(4));
    assert_eq!(f.hevc_nal_length_size(), Some(4));
    assert_eq!(
        f.dimensions(),
        Dimensions {
            width: 176,
            height: 144
        }
    );
    let (vps, _, _) = hevc_parameter_sets(HEVC_IP);
    assert_eq!(f.parameter_set(0), Some(vps.as_slice()));
    assert_eq!(f.parameter_set(3), None);
}

#[test]
fn main10_is_fail_closed_until_a_ten_bit_vector_passes() {
    // GOAL rule 2: the Main10 path has synthetic coverage only. The session
    // gate refuses depth 10 while this is false; flip it only with a hardware
    // run of a real 10-bit stream (see docs/PORT-nvvt.md).
    assert!(!std::hint::black_box(
        nvvt::format::TEN_BIT_HEVC_DECODE_VALIDATED
    ));
    let ten = std::hint::black_box(10i32);
    let eight = std::hint::black_box(8i32);
    assert_eq!(
        nvvt::format::pixel_format_for_depth(ten),
        PIXEL_FORMAT_X420,
        "the descriptor stays capable; the session gate is what refuses"
    );
    assert_eq!(
        nvvt::format::pixel_format_for_depth(eight),
        PIXEL_FORMAT_420V
    );
}
