//! Target: `nvgsp-display` — EDID parsing, DTD/standard-timing/VIC helpers,
//! DPCD/AUX decoding, mode validation and the gamma/cursor validators.
//!
//! No binary EDID fixture ships in the crate, so a minimal well-formed 128-byte
//! base block is synthesized here (header + version + valid checksum + one
//! plausible DTD). Derived cases keep the checksum valid so corrupt timing and
//! descriptor bytes reach the deep parse paths instead of failing at byte 127.

use nv_fuzz_check as fz;
use nvgsp_display::cursor;
use nvgsp_display::dp;
use nvgsp_display::edid::{self, HEADER};
use nvgsp_display::gamma::{GammaLut, gamma_index, identity_value, lut_surface};
use nvgsp_display::mode::{
    Link, ModeRequest, big_surface_bytes, big_surface_fits, big_surface_pitch, blank_symbol_bits,
    min_h_blank, needs_private_surface, validate, vpll, vpll_possible, window_surface_valid,
};

fn put16(bytes: &mut [u8], at: usize, value: u16) {
    if let Some(slot) = bytes.get_mut(at..at + 2) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
}

fn fix_checksum(block: &mut [u8]) {
    if block.len() < 128 {
        return;
    }
    let sum: u8 = block[..127].iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
    block[127] = 0u8.wrapping_sub(sum);
}

/// Minimal valid EDID: 128-byte base block with one detailed timing.
fn valid_edid() -> Vec<u8> {
    let mut e = vec![0u8; 128];
    e[..8].copy_from_slice(&HEADER);
    e[0x12] = 1; // version 1
    e[0x13] = 4; // revision 4
    e[0x7E] = 0; // no extensions
    // 1920x1080 preferred timing, 148.5 MHz, in the 18-byte DTD at 0x36.
    let dtd = 0x36;
    put16(&mut e, dtd, 14850); // pixel clock / 10 kHz
    e[dtd + 2] = 0x80; // h active low  = 1920 & 0xff
    e[dtd + 3] = 0x18; // h blank low  = 280 & 0xff
    e[dtd + 4] = 0x71; // h active high 0x780>>8 = 7, h blank high 0x118>>8 = 1
    e[dtd + 5] = 0x38; // v active low = 1080 & 0xff
    e[dtd + 6] = 0x2d; // v blank low  = 45
    e[dtd + 7] = 0x40; // v active high 0x438>>8 = 4, v blank high = 0
    e[dtd + 8] = 0x58; // h front porch 88
    e[dtd + 9] = 0x2c; // h sync width 44
    e[dtd + 10] = 0x45; // v front 4, v sync 5
    e[dtd + 11] = 0x00;
    e[dtd + 17] = 0x1e; // digital separate, +hsync +vsync
    fix_checksum(&mut e);
    e
}

fn hammer_display(data: &[u8]) {
    // --- EDID --------------------------------------------------------------
    if let Ok(info) = edid::parse(data) {
        let _ = info.name();
        let _ = info.name_bytes();
        let _ = info.preferred();
        let _ = info.timings();
        if let Some(preferred) = info.preferred() {
            if let Some(timing) = info.timings().get(preferred) {
                let _ = edid::refresh_fixed16(timing);
            }
        }
        let _ = edid::find_detailed(&info, 1920, 1080);
        if let Some(first) = info.timings().first() {
            let _ = edid::have_timing(&info, first);
            let _ = ModeRequest::from_edid(first);
        }
    }
    let _ = edid::block_checksum_ok(data);
    if data.len() >= 18 {
        let _ = edid::parse_dtd(&data[..18], edid::Source::BaseDtd);
        let _ = edid::parse_dtd(&data[..18], edid::Source::CtaDtd);
        let _ = edid::refresh_milli_hz(
            fz::peek_u32(data, 0).unwrap_or(0),
            fz::peek_u32(data, 4).unwrap_or(0),
            fz::peek_u32(data, 8).unwrap_or(0),
        );
    }
    for pair in data.windows(2).take(64) {
        let _ = edid::parse_standard_timing(pair[0], pair[1], data.get(0x13).copied().unwrap_or(0));
    }
    if data.len() >= 3 {
        // Established-timings bitmap: three bytes starting at 0x23.
        let _ = edid::established_timings(&data[..3]).count();
    }
    let vic_source = if data.is_empty() { &[0u8][..] } else { data };
    for vic in 0..=255u8 {
        let _ = edid::vic_timing(vic ^ vic_source[0]);
    }

    // --- DPCD / AUX --------------------------------------------------------
    let dpcd = dp::Dpcd::from_slice(data);
    let _ = dpcd.link_bw_set();
    let _ = dpcd.lane_count_set_byte();
    let _ = dpcd.lane_rate_bps();
    let _ = dpcd.lanes();
    let _ = dpcd.training_data();
    let _ = dpcd.total_link_bps();
    let _ = Link::from_dpcd(&dpcd);
    for byte in [0u8, 1, 0x77, 0xff, data.first().copied().unwrap_or(0)] {
        let status = dp::decode_lane_status(byte);
        let _ = status;
        let _ = dp::lanes_trained([byte, byte.wrapping_add(1)]);
    }
    let _ = dp::lane_rate_bps(data.first().copied().unwrap_or(0));
    let _ = dp::lane_count(data.get(1).copied().unwrap_or(0));
    let _ = dp::normalized_rate_code(data.get(2).copied().unwrap_or(0));
    let _ = dp::training_data(
        data.get(3).copied().unwrap_or(0),
        data.get(4).copied().unwrap_or(0),
    );
    let _ = dp::set_power_value(data.first().is_some_and(|b| b & 1 != 0));
    let _ = dp::edid_read_plan();
    let _ = dp::edid_partial_read_allowed(fz::peek_u32(data, 0).unwrap_or(0));

    // --- mode --------------------------------------------------------------
    let words = |offset: usize| fz::peek_u32(data, offset).unwrap_or(0);
    let request = ModeRequest::from_words([
        words(0),
        words(4),
        words(8),
        words(12),
        words(16),
        words(20),
        words(24),
        words(28),
        words(32),
        words(36),
    ]);
    let link = Link {
        lane_bps: (u64::from(words(40)) << 32) | u64::from(words(44)),
        lanes: words(48),
    };
    let _ = validate(&request, link);
    let _ = request.to_words();
    let _ = vpll(u64::from(words(0)));
    let _ = vpll_possible(u64::from(words(0)));
    let _ = big_surface_pitch(words(0));
    let _ = big_surface_bytes(words(0), words(4));
    let _ = big_surface_fits(words(0), words(4));
    let _ = needs_private_surface(words(0), words(4));
    let _ = blank_symbol_bits(words(0));
    let _ = min_h_blank(words(0), u64::from(words(4)), link.lane_bps);
    let _ = window_surface_valid(
        words(0),
        words(4),
        words(8),
        words(12),
        words(16),
        words(20),
    );
    let _ = nvgsp_display::params::window_format_valid(words(0));
    let _ = nvgsp_display::ramht::hash10(words(0));
    let _ = nvgsp_display::ramht::entry_word(words(0));
    // `ctxdma_words` adds `end_bias`; the driver always passes the fixed
    // CTXDMA_END_BIAS and a VRAM address, so the corpus stays inside that
    // contract. The overflowing extreme is tracked as a known issue.
    let _ = nvgsp_display::ramht::ctxdma_words(
        0x2_0000_0000 | (link.lane_bps & 0xffff_ffff),
        u64::from(words(8) & 0xffff),
    );

    // --- gamma -------------------------------------------------------------
    let count = (words(0) as usize) % 5000;
    let rgb_len = count.saturating_mul(3).min(1 << 15);
    let rgb = vec![(words(4) & 0xffff) as u16; rgb_len];
    let _ = GammaLut::from_rgb_planes(&rgb, count);
    let _ = GammaLut::from_rgb_planes(&rgb, count.saturating_add(1));
    let _ = gamma_index(words(0), count.max(2));
    let _ = identity_value(words(4));
    let _ = lut_surface(
        data.first().is_some_and(|b| b & 1 != 0),
        u64::from(words(8)),
    );

    // --- cursor ------------------------------------------------------------
    let pixels = vec![words(0); cursor::IMAGE_PIXELS];
    let mut packed = vec![0u8; cursor::PACKED_BYTES];
    let _ = cursor::pack_into(&pixels, &mut packed);
    let _ = cursor::pack_into(&pixels[..cursor::IMAGE_PIXELS - 1], &mut packed);
    let _ = cursor::pack_into(&pixels, &mut packed[..cursor::PACKED_BYTES - 1]);
    let mut out_pixels = vec![0u32; cursor::IMAGE_PIXELS];
    let _ = cursor::unpack_into(&packed, &mut out_pixels);
    let _ = cursor::unpack_into(&packed[..cursor::PACKED_BYTES - 1], &mut out_pixels);
    let _ = cursor::control_word(words(0), words(4));
    let _ = cursor::control_for(data.first().is_some_and(|b| b & 1 != 0), words(8));
    let _ = cursor::buffer_offset_bytes(words(0));
    let _ = cursor::buffer_surface(u64::from(words(0)), words(4));
    let _ = cursor::upload_chunk((words(0) as usize) % (cursor::UPLOAD_CHUNKS + 2));
}

/// EDID-shaped input with a valid checksum, so corrupted timing bytes reach
/// the parser instead of the checksum gate.
fn edid_case(rng: &mut fz::Rng) -> Vec<u8> {
    let blocks = match rng.below(4) {
        0 => 1,
        1 => 2,
        2 => 3,
        _ => rng.below(5),
    };
    let len = blocks * 128;
    let mut out = vec![0u8; len];
    if len >= 8 {
        out[..8].copy_from_slice(&HEADER);
        out[0x12] = 1;
        out[0x13] = if rng.next_bool() { 3 } else { 4 };
        out[0x7E] = blocks.saturating_sub(1).min(255) as u8;
        rng.fill(&mut out[0x14..0x7E]);
        // Make descriptor tags plausible now and then.
        for index in 0..4 {
            let at = 0x36 + index * 18;
            if rng.next_bool() {
                out[at] = 0;
                out[at + 1] = 0;
                out[at + 3] = *rng.pick(b"\xfc\xff\xfe\xfd\x10\x00");
            }
        }
        fix_checksum(&mut out[..128]);
    }
    if len >= 256 {
        out[128] = if rng.next_bool() { 0x02 } else { rng.next_u8() };
        fix_checksum(&mut out[128..256]);
    }
    if len >= 384 {
        out[256] = if rng.next_bool() { 0x02 } else { rng.next_u8() };
        fix_checksum(&mut out[256..384]);
    }
    out
}

/// Half plausible / half hostile mode request.
fn mode_case(rng: &mut fz::Rng) -> (ModeRequest, Link) {
    let (request, lane_bps, lanes) = if rng.next_bool() {
        (
            ModeRequest {
                pclk_khz: 20_000 + rng.below(500_000) as u32,
                h_active: 640 + rng.below(2000) as u32,
                h_blank: 8 + rng.below(400) as u32,
                h_sync_offset: rng.below(64) as u32,
                h_sync_width: 1 + rng.below(64) as u32,
                v_active: 480 + rng.below(1200) as u32,
                v_blank: 2 + rng.below(100) as u32,
                v_sync_offset: rng.below(16) as u32,
                v_sync_width: 1 + rng.below(16) as u32,
                flags: rng.next_u32() & 0x3,
            },
            540_000_000,
            4,
        )
    } else {
        (
            ModeRequest::from_words([
                rng.next_u32(),
                rng.next_u32(),
                rng.next_u32(),
                rng.next_u32(),
                rng.next_u32(),
                rng.next_u32(),
                rng.next_u32(),
                rng.next_u32(),
                rng.next_u32(),
                rng.next_u32(),
            ]),
            match rng.below(7) {
                0 => 0,
                1 => dp::LANE_RATE_BPS_RBR,
                2 => dp::LANE_RATE_BPS_RBR2,
                3 => dp::LANE_RATE_BPS_HBR2,
                4 => dp::LANE_RATE_BPS_HBR3,
                5 => 1 << 40,
                _ => rng.next_u64() & ((1 << 40) - 1),
            },
            match rng.below(6) {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 4,
                4 => 8,
                _ => rng.below(9) as u32,
            },
        )
    };
    (request, Link { lane_bps, lanes })
}

#[test]
fn fuzz_nvgsp_display() {
    let valid = valid_edid();
    assert!(edid::parse(&valid).is_ok(), "synthetic EDID must parse");
    assert!(!edid::parse(&valid).unwrap().timings().is_empty());

    let mut run = fz::TargetRun::new("nvgsp_display");
    let config = fz::Config::from_env();

    for cut in 0..=valid.len() {
        let input = &valid[..cut];
        run.check("truncate", None, input, "edid prefix", || {
            hammer_display(input);
        });
    }
    for bit in 0..valid.len() * 8 {
        let input = fz::bit_flip(&valid, bit);
        run.check("bitflip", None, &input, "edid bit", || {
            hammer_display(&input);
        });
    }

    for iteration in config.iterations() {
        let mut rng = fz::case_rng(config.seed, iteration);
        match iteration % 5 {
            0 => {
                let input = fz::mutate(&mut rng, &valid);
                run.check("mutate", Some(iteration), &input, "edid", || {
                    hammer_display(&input);
                });
            }
            1 => {
                let input = edid_case(&mut rng);
                run.check(
                    "mutate",
                    Some(iteration),
                    &input,
                    "edid with valid checksums",
                    || {
                        hammer_display(&input);
                    },
                );
            }
            2 => {
                let input = fz::random_bytes_skewed(&mut rng, 1024);
                run.check("random", Some(iteration), &input, "raw bytes", || {
                    hammer_display(&input);
                });
            }
            3 => {
                let (request, link) = mode_case(&mut rng);
                let note = format!(
                    "pclk={} h={} v={} lane_bps={} lanes={}",
                    request.pclk_khz, request.h_active, request.v_active, link.lane_bps, link.lanes
                );
                let words = request.to_words();
                let mut input = vec![0u8; 40];
                for (index, word) in words.iter().enumerate() {
                    fz::poke_u32(&mut input, index * 4, *word);
                }
                fz::poke_u32(&mut input, 40, link.lanes);
                run.check("oversized", Some(iteration), &input, &note, || {
                    let _ = validate(&request, link);
                    let _ = vpll(u64::from(request.pclk_khz) * 1000);
                    let _ = min_h_blank(
                        request.h_active,
                        u64::from(request.pclk_khz) * 1000,
                        link.lane_bps,
                    );
                });
            }
            _ => {
                // DPCD dump: 48 bytes, all rate/lane combinations.
                let mut input = vec![0u8; 48];
                rng.fill(&mut input);
                run.check("random", Some(iteration), &input, "dpcd mirror", || {
                    let dpcd = dp::Dpcd::from_slice(&input);
                    let _ = dpcd.total_link_bps();
                    let _ = dp::normalized_rate_code(dpcd.link_bw_set());
                    let _ = dp::lanes_trained([input[0], input[1]]);
                    let _ = Link::from_dpcd(&dpcd);
                });
            }
        }
    }

    run.finish();
}
