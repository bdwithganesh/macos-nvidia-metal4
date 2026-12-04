//! Deterministic truncation / corruption fuzzing.
//!
//! Every parser must be total: no panic, no index-out-of-bounds, only typed
//! errors. The generator is a fixed-seed xorshift so failures are reproducible.
#![allow(
    clippy::field_reassign_with_default,
    clippy::drop_non_drop,
    clippy::unnecessary_map_or
)]

use nvgsp_video::Error;
use nvgsp_video::h264::{Pps, Slice, Sps, parse_pps, parse_slice, parse_sps};
use nvgsp_video::hevc;
use nvgsp_video::nal::{Nal, next_nal};

struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

fn data(name: &str) -> Vec<u8> {
    let p = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

/// Parse every NAL of `buf` as if it were a parameter set and a slice; the
/// result is irrelevant, the requirement is that nothing panics.
fn hammer_h264(buf: &[u8]) {
    let mut sps = [Sps::default(); nvgsp_video::h264::H264_MAX_SPS];
    let mut pps = [Pps::default(); nvgsp_video::h264::H264_MAX_PPS];
    let mut pos = 0usize;
    while let Some(nal) = next_nal(buf, &mut pos) {
        let mut s = Sps::default();
        if parse_sps(nal.data, &mut s).is_ok() {
            sps[s.id as usize] = s;
        }
        let mut p = Pps::default();
        if parse_pps(nal.data, &sps, &mut p).is_ok() {
            pps[p.id as usize] = p;
        }
        let mut sl = Slice::default();
        let _ = parse_slice(nal.data, &sps, &pps, &mut sl);
    }
}

fn hammer_hevc(buf: &[u8]) {
    let mut sps = [hevc::Sps::default(); hevc::HEVC_MAX_SPS];
    let mut pps = [hevc::Pps::default(); hevc::HEVC_MAX_PPS];
    let mut pos = 0usize;
    while let Some(nal) = next_nal(buf, &mut pos) {
        let mut s = hevc::Sps::default();
        if hevc::parse_sps(nal.data, &mut s).is_ok() {
            sps[s.id as usize] = s;
        }
        let mut p = hevc::Pps::default();
        if hevc::parse_pps(nal.data, &sps, &mut p).is_ok() {
            pps[p.id as usize] = p;
        }
        let mut sl = hevc::Slice::default();
        let _ = hevc::parse_slice(nal.data, &sps, &pps, &mut sl);
    }
}

#[test]
fn h264_truncation_never_panics() {
    let bs = data("base_ip.h264");
    let mut rng = XorShift(0x1234_5678_9abc_def1);
    for _ in 0..400 {
        let cut = rng.below(bs.len());
        hammer_h264(&bs[..cut]);
    }
    // and every single-byte prefix for the first 4 KiB (header region)
    for cut in 0..4096.min(bs.len()) {
        hammer_h264(&bs[..cut]);
    }
}

#[test]
fn hevc_truncation_never_panics() {
    let mut rng = XorShift(0x0fed_cba9_8765_4321);
    for name in ["hevc_ip.h265", "main_b_scaling.h265"] {
        let bs = data(name);
        for _ in 0..400 {
            let cut = rng.below(bs.len());
            hammer_hevc(&bs[..cut]);
        }
        for cut in 0..4096.min(bs.len()) {
            hammer_hevc(&bs[..cut]);
        }
    }
}

#[test]
fn h264_bitflip_never_panics() {
    let bs = data("main_b.h264");
    let mut rng = XorShift(0xdead_beef_cafe_1234);
    for _ in 0..300 {
        let mut copy = bs[..rng.below(bs.len()).max(1)].to_vec();
        let flips = 1 + rng.below(8);
        for _ in 0..flips {
            if copy.is_empty() {
                break;
            }
            let at = rng.below(copy.len());
            copy[at] ^= 1 << (rng.below(8) as u32);
        }
        hammer_h264(&copy);
    }
}

#[test]
fn hevc_bitflip_never_panics() {
    let bs = data("hevc_b.h265");
    let mut rng = XorShift(0x1122_3344_5566_7788);
    for _ in 0..300 {
        let mut copy = bs[..rng.below(bs.len()).max(1)].to_vec();
        let flips = 1 + rng.below(8);
        for _ in 0..flips {
            if copy.is_empty() {
                break;
            }
            let at = rng.below(copy.len());
            copy[at] ^= 1 << (rng.below(8) as u32);
        }
        hammer_hevc(&copy);
    }
}

#[test]
fn oversized_nal_is_rejected_not_truncated() {
    // A NAL header followed by more than RBSP_CAP bytes of 0x55 (no EPB).
    let mut v = vec![0x67u8];
    v.extend(std::iter::repeat_n(0x55, 5000));
    let mut s = Sps::default();
    assert_eq!(parse_sps(&v, &mut s), Err(Error::TooLarge));

    let mut h = vec![0x42u8, 0x01];
    h.extend(std::iter::repeat_n(0x55, 9000));
    let mut s = hevc::Sps::default();
    assert_eq!(hevc::parse_sps(&h, &mut s), Err(Error::TooLarge));
}

#[test]
fn empty_and_tiny_inputs_are_typed_errors() {
    let mut s = Sps::default();
    assert_eq!(parse_sps(&[], &mut s), Err(Error::Truncated));
    assert_eq!(parse_sps(&[0x67], &mut s), Err(Error::Truncated));
    let mut p = Pps::default();
    let sps = [Sps::default(); nvgsp_video::h264::H264_MAX_SPS];
    assert_eq!(parse_pps(&[0x68], &sps, &mut p), Err(Error::Param));
    let mut sl = Slice::default();
    let pps = [Pps::default(); nvgsp_video::h264::H264_MAX_PPS];
    assert_eq!(parse_slice(&[], &sps, &pps, &mut sl), Err(Error::Param));

    let mut hs = hevc::Sps::default();
    assert_eq!(hevc::parse_sps(&[0x42], &mut hs), Err(Error::Truncated));
    let mut hp = hevc::Pps::default();
    let hsps = [hevc::Sps::default(); hevc::HEVC_MAX_SPS];
    assert_eq!(
        hevc::parse_pps(&[0x44, 0x01], &hsps, &mut hp),
        Err(Error::Param)
    );
    let mut hsl = hevc::Slice::default();
    let hpps = [hevc::Pps::default(); hevc::HEVC_MAX_PPS];
    assert_eq!(
        hevc::parse_slice(&[0x26, 0x01], &hsps, &hpps, &mut hsl),
        Err(Error::Param)
    );
}

#[test]
fn nal_splitter_is_total() {
    // every prefix of a real stream, plus adversarial start-code runs
    let bs = data("base_ip.h264");
    let mut rng = XorShift(0x9999_8888_7777_6666);
    for _ in 0..200 {
        let cut = rng.below(bs.len());
        let mut pos = 0usize;
        let mut n = 0;
        while let Some(_nal) = next_nal(&bs[..cut], &mut pos) {
            n += 1;
            assert!(n < 1_000_000);
        }
    }
    let hostile = vec![0u8; 100_000];
    let mut pos = 0;
    assert!(next_nal(&hostile, &mut pos).is_none());
    let mut triples = Vec::new();
    for _ in 0..10_000 {
        triples.extend_from_slice(&[0, 0, 1]);
    }
    let mut pos = 0;
    assert!(next_nal(&triples, &mut pos).is_none());
}

fn has_start_code(nals: &[Nal<'_>]) -> bool {
    nals.iter().all(|n| !n.data.is_empty())
}

#[test]
fn unescape_and_split_roundtrip() {
    // build 00 00 03 sequences on purpose and check the splitter keeps them
    let mut buf = Vec::new();
    buf.extend_from_slice(&[0, 0, 1, 0x67, 0x00, 0x00, 0x03, 0x01, 0xff]);
    buf.extend_from_slice(&[0, 0, 0, 1, 0x68, 0x11, 0x22, 0x00, 0x00]);
    let mut pos = 0;
    let mut nals = Vec::new();
    while let Some(n) = next_nal(&buf, &mut pos) {
        nals.push(n);
    }
    assert_eq!(nals.len(), 2);
    assert!(has_start_code(&nals));
    assert_eq!(nals[0].nal_type, 7);
    assert_eq!(nals[1].nal_type, 8);
    // trailing_zero_8bits trimmed
    assert_eq!(nals[1].data.len(), 3);
    let mut out = [0u8; 16];
    let n = nvgsp_video::nal::unescape_into(nals[0].data, &mut out);
    assert_eq!(&out[..n], &[0x67, 0x00, 0x00, 0x01, 0xff]);
}
