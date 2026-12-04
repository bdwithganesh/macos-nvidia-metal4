//! Target: `nvgsp-video` — Annex B NAL splitting, RBSP unescape and the
//! H.264 / HEVC SPS, PPS and slice parse entry points.
//!
//! Fixtures are the project-owned elementary streams from the crate's
//! `tests/data/`. For H.264 the corpus is the first four NAL units
//! (SPS, PPS, SEI, IDR), extracted at run time with the crate's own
//! `next_nal`; HEVC uses the complete `main_b_scaling.h265`, which is small
//! (6 KiB) and exercises B-slices plus scaling lists.

use nv_fuzz_check as fz;
use nvgsp_video::h264::{
    H264_MAX_PPS, H264_MAX_SPS, Pps, Slice, Sps, dpb_frames, parse_pps, parse_slice, parse_sps,
};
use nvgsp_video::hevc;
use nvgsp_video::nal::{next_nal, unescape_into, unescape_len};

fn h264_fixture() -> Vec<u8> {
    let all = fz::fixture("nvgsp-video/tests/data/base_ip.h264");
    let mut pos = 0usize;
    let mut seen = 0;
    while next_nal(&all, &mut pos).is_some() {
        seen += 1;
        if seen == 4 {
            break;
        }
    }
    assert!(
        seen == 4,
        "base_ip.h264 must contain at least four NAL units"
    );
    all[..pos].to_vec()
}

fn hevc_fixture() -> Vec<u8> {
    fz::fixture("nvgsp-video/tests/data/main_b_scaling.h265")
}

fn hammer_h264(data: &[u8]) {
    let mut sps = [Sps::default(); H264_MAX_SPS];
    let mut pps = [Pps::default(); H264_MAX_PPS];
    let mut pos = 0usize;
    let mut nals = 0usize;
    while let Some(nal) = next_nal(data, &mut pos) {
        let mut s = Sps::default();
        if parse_sps(nal.data, &mut s).is_ok() {
            let id = s.id;
            if (0..H264_MAX_SPS as i32).contains(&id) {
                sps[id as usize] = s;
            }
        }
        let mut p = Pps::default();
        if parse_pps(nal.data, &sps, &mut p).is_ok() {
            let id = p.id;
            if (0..H264_MAX_PPS as i32).contains(&id) {
                pps[id as usize] = p;
            }
        }
        let mut slice = Slice::default();
        let _ = parse_slice(nal.data, &sps, &pps, &mut slice);
        let _ = nal.hevc_layer();
        let _ = nal.hevc_tid();
        nals += 1;
        if nals > 256 {
            break;
        }
    }

    // Whole-buffer entry, without NAL splitting.
    let mut s = Sps::default();
    let _ = parse_sps(data, &mut s);
    let mut p = Pps::default();
    let _ = parse_pps(data, &sps, &mut p);
    let mut slice = Slice::default();
    let _ = parse_slice(data, &sps, &pps, &mut slice);
    let _ = dpb_frames(&s);
    let _ = unescape_len(data);
    let mut dst = vec![0u8; data.len().min(512)];
    let _ = unescape_into(data, &mut dst);
}

fn hammer_hevc(data: &[u8]) {
    let mut sps = [hevc::Sps::default(); hevc::HEVC_MAX_SPS];
    let mut pps = [hevc::Pps::default(); hevc::HEVC_MAX_PPS];
    let mut pos = 0usize;
    let mut nals = 0usize;
    while let Some(nal) = next_nal(data, &mut pos) {
        let mut s = hevc::Sps::default();
        if hevc::parse_sps(nal.data, &mut s).is_ok() {
            let id = s.id;
            if (0..hevc::HEVC_MAX_SPS as i32).contains(&id) {
                sps[id as usize] = s;
            }
        }
        let mut p = hevc::Pps::default();
        if hevc::parse_pps(nal.data, &sps, &mut p).is_ok() {
            let id = p.id;
            if (0..hevc::HEVC_MAX_PPS as i32).contains(&id) {
                pps[id as usize] = p;
            }
        }
        let mut slice = hevc::Slice::default();
        let _ = hevc::parse_slice(nal.data, &sps, &pps, &mut slice);
        nals += 1;
        if nals > 256 {
            break;
        }
    }

    let mut s = hevc::Sps::default();
    let _ = hevc::parse_sps(data, &mut s);
    let mut p = hevc::Pps::default();
    let _ = hevc::parse_pps(data, &sps, &mut p);
    let mut slice = hevc::Slice::default();
    let _ = hevc::parse_slice(data, &sps, &pps, &mut slice);
    hevc::pps_tiles(&mut p, &s);
    let mut scaling = hevc::Scaling::default();
    hevc::scaling_default(&mut scaling);
    let mut scan = [0u8; 64];
    hevc::diag_scan(8, &mut scan);
    let mut scaling_bytes = [0u8; nvgsp_video::hevc::SCALING_BYTES];
    hevc::write_scaling(&scaling, &mut scaling_bytes);
    let mut tile_bytes = [0u8; nvgsp_video::hevc::TILES_BYTES];
    hevc::write_tiles(&p, &s, &mut tile_bytes);
    let _ = unescape_len(data);
    let mut dst = vec![0u8; data.len().min(512)];
    let _ = unescape_into(data, &mut dst);
}

#[test]
fn fuzz_nvgsp_video() {
    let h264 = h264_fixture();
    let hevc = hevc_fixture();
    // Fixture sanity: the exact byte ranges must parse before we mutate them.
    {
        let mut sps = [Sps::default(); H264_MAX_SPS];
        let mut pos = 0usize;
        let mut sps_ok = 0;
        let mut pps_ok = 0;
        while let Some(nal) = next_nal(&h264, &mut pos) {
            let mut s = Sps::default();
            if parse_sps(nal.data, &mut s).is_ok() {
                sps[s.id as usize] = s;
                sps_ok += 1;
            }
            let mut p = Pps::default();
            if parse_pps(nal.data, &sps, &mut p).is_ok() {
                pps_ok += 1;
            }
        }
        assert!(sps_ok >= 1 && pps_ok >= 1, "h264 fixture header parse");
    }
    {
        let mut sps = [hevc::Sps::default(); hevc::HEVC_MAX_SPS];
        let mut pos = 0usize;
        let mut sps_ok = 0;
        let mut pps_ok = 0;
        while let Some(nal) = next_nal(&hevc, &mut pos) {
            let mut s = hevc::Sps::default();
            if hevc::parse_sps(nal.data, &mut s).is_ok() {
                sps[s.id as usize] = s;
                sps_ok += 1;
            }
            let mut p = hevc::Pps::default();
            if hevc::parse_pps(nal.data, &sps, &mut p).is_ok() {
                pps_ok += 1;
            }
        }
        assert!(sps_ok >= 1 && pps_ok >= 1, "hevc fixture header parse");
    }

    let mut run = fz::TargetRun::new("nvgsp_video");
    let config = fz::Config::from_env();

    for cut in 0..=h264.len() {
        let input = &h264[..cut];
        run.check("truncate", None, input, "h264 prefix", || {
            hammer_h264(input);
        });
    }
    for cut in 0..=hevc.len() {
        let input = &hevc[..cut];
        run.check("truncate", None, input, "hevc prefix", || {
            hammer_hevc(input);
        });
    }
    for bit in 0..h264.len() * 8 {
        let input = fz::bit_flip(&h264, bit);
        run.check("bitflip", None, &input, "h264 bit", || {
            hammer_h264(&input);
        });
    }
    for bit in 0..hevc.len() * 8 {
        let input = fz::bit_flip(&hevc, bit);
        run.check("bitflip", None, &input, "hevc bit", || {
            hammer_hevc(&input);
        });
    }

    for iteration in config.iterations() {
        let mut rng = fz::case_rng(config.seed, iteration);
        match iteration % 6 {
            0 => {
                let input = fz::mutate(&mut rng, &h264);
                run.check("mutate", Some(iteration), &input, "h264", || {
                    hammer_h264(&input);
                });
            }
            1 => {
                let input = fz::mutate(&mut rng, &hevc);
                run.check("mutate", Some(iteration), &input, "hevc", || {
                    hammer_hevc(&input);
                });
            }
            2 => {
                let input = fz::random_bytes_skewed(&mut rng, 1024);
                run.check("random", Some(iteration), &input, "raw NAL bytes", || {
                    hammer_h264(&input);
                    hammer_hevc(&input);
                });
            }
            3 => {
                // RBSP capacity boundary: > 4096 (H.264) / > 8192 (HEVC).
                let len = match rng.below(4) {
                    0 => 4095,
                    1 => 4096,
                    2 => 4097,
                    _ => 8193 + rng.below(512),
                };
                let mut input = vec![0u8; len];
                rng.fill(&mut input);
                run.check("oversized", Some(iteration), &input, "RBSP cap", || {
                    let mut s = Sps::default();
                    let _ = parse_sps(&input, &mut s);
                    let mut h = hevc::Sps::default();
                    let _ = hevc::parse_sps(&input, &mut h);
                });
            }
            4 => {
                // Start-code shaped input: many empty/tiny NALs.
                let nals = rng.below(64);
                let mut input = Vec::new();
                for _ in 0..nals {
                    input.extend_from_slice(&[0, 0, 1]);
                    let len = rng.below(6);
                    for _ in 0..len {
                        input.push(rng.next_u8());
                    }
                }
                run.check(
                    "oversized",
                    Some(iteration),
                    &input,
                    "start-code chain",
                    || {
                        hammer_h264(&input);
                        hammer_hevc(&input);
                    },
                );
            }
            _ => {
                // Corrupt SPS/PPS raw bytes at the exact RBSP parser boundary.
                let mut input = [0u8; 64];
                for slot in &mut input {
                    *slot = *rng.pick(b"\x00\x03\xff\x67\x68\x40\x01\x2a");
                }
                run.check("random", Some(iteration), &input, "RBSP alphabet", || {
                    hammer_h264(&input);
                    hammer_hevc(&input);
                });
            }
        }
    }

    run.finish();
}
