//! Calls every `nv_gsp_display_*` export through the C ABI with the captured
//! BenQ EDID, a real 4K60 DP mode and the crate's own gamma/cursor fixtures,
//! and compares the result with the safe Rust path.

mod support;

use core::mem::size_of;

use nvgsp_display::cursor;
use nvgsp_display::dp;
use nvgsp_display::edid::{self, Source, Timing};
use nvgsp_display::gamma::{self, GammaLut};
use nvgsp_display::mode as gmode;
use nvgsp_display::params;
use nvgsp_display::ramht;

use nv_ffi_media::common::{
    NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_CHECKSUM, NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND,
    NV_ERR_RANGE, NV_ERR_TRUNCATED, NV_ERR_UNSUPPORTED, NV_OK, NvAbi,
};
use nv_ffi_media::display::{
    NvGspDisplayAuxParams, NvGspDisplayEdid, NvGspDisplayEdidStep, NvGspDisplayHeadMode,
    NvGspDisplayLink, NvGspDisplayTiming, NvGspDisplayVpll,
};

use support::ffi;

fn fresh_abi<T>(value: &mut T) {
    // SAFETY: every output struct begins with `nv_abi`.
    unsafe {
        let abi = value as *mut T as *mut NvAbi;
        (*abi).size = size_of::<T>() as u32;
        (*abi).abi_version = 0;
        (*abi).flags = 0;
        (*abi).crate_id = 0;
        (*abi).crate_version = 0;
    }
}

fn c_timing(t: &Timing) -> NvGspDisplayTiming {
    NvGspDisplayTiming {
        pixel_clock_khz: t.pixel_clock_khz,
        h_active: t.h_active,
        h_blank: t.h_blank,
        h_sync_offset: t.h_sync_offset,
        h_sync_width: t.h_sync_width,
        v_active: t.v_active,
        v_blank: t.v_blank,
        v_sync_offset: t.v_sync_offset,
        v_sync_width: t.v_sync_width,
        h_image_mm: t.h_image_mm,
        v_image_mm: t.v_image_mm,
        refresh_milli_hz: t.refresh_milli_hz,
        source: t.source as u8,
        flags: t.flags,
        reserved0: [0; 2],
    }
}

fn assert_timing(c: &NvGspDisplayTiming, t: &Timing) {
    assert_eq!(c.pixel_clock_khz, t.pixel_clock_khz);
    assert_eq!(c.h_active, t.h_active);
    assert_eq!(c.h_blank, t.h_blank);
    assert_eq!(c.h_sync_offset, t.h_sync_offset);
    assert_eq!(c.h_sync_width, t.h_sync_width);
    assert_eq!(c.v_active, t.v_active);
    assert_eq!(c.v_blank, t.v_blank);
    assert_eq!(c.v_sync_offset, t.v_sync_offset);
    assert_eq!(c.v_sync_width, t.v_sync_width);
    assert_eq!(c.h_image_mm, t.h_image_mm);
    assert_eq!(c.v_image_mm, t.v_image_mm);
    assert_eq!(c.refresh_milli_hz, t.refresh_milli_hz);
    assert_eq!(c.source, t.source as u8);
    assert_eq!(c.flags, t.flags);
}

fn parsed_benq() -> edid::Info {
    edid::parse(&support::BENQ_PD2705U).expect("captured BenQ EDID parses")
}

fn c_edid() -> NvGspDisplayEdid {
    let mut info = NvGspDisplayEdid::default();
    fresh_abi(&mut info);
    let status =
        unsafe { ffi::nv_gsp_display_edid_parse(support::cbuf(&support::BENQ_PD2705U), &mut info) };
    assert_eq!(status, NV_OK);
    info
}

fn head_from_c(mode: &NvGspDisplayHeadMode) -> gmode::HeadMode {
    gmode::HeadMode {
        valid: mode.valid != 0,
        pclk_hz: mode.pclk_hz,
        h_active: mode.h_active,
        v_active: mode.v_active,
        raster_size: mode.raster_size,
        sync_end: mode.sync_end,
        blank_end: mode.blank_end,
        blank_start: mode.blank_start,
        min_frame_idle: mode.min_frame_idle,
        polarity: mode.polarity,
        h_blank_sym: mode.h_blank_sym,
        v_blank_sym: mode.v_blank_sym,
        cursor64: mode.cursor64 != 0,
        olut: mode.olut != 0,
        composite: mode.composite != 0,
    }
}

fn mode_4k60_words() -> [u32; 10] {
    [533_250, 3840, 160, 48, 32, 2160, 62, 3, 5, 1]
}

fn hbr2_x4() -> NvGspDisplayLink {
    NvGspDisplayLink {
        rate_code: dp::LINK_RATE_HBR2,
        lane_count: 4,
        reserved0: [0; 2],
    }
}

#[test]
fn abi_and_function_counts() {
    let mut abi = NvAbi {
        size: size_of::<NvAbi>() as u32,
        ..NvAbi::default()
    };
    // SAFETY: `abi` is a writable nv_abi.
    assert_eq!(unsafe { ffi::nv_gsp_display_abi_info(&mut abi) }, NV_OK);
    assert_eq!(abi.abi_version, 1);
    assert_eq!(abi.crate_id, 6);
    assert_eq!(abi.size, 16);

    let mut too_small = NvAbi {
        size: 15,
        ..NvAbi::default()
    };
    // SAFETY: pointer is valid; the callee only reads `size`.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_abi_info(&mut too_small) },
        NV_ERR_ABI
    );
    // SAFETY: null is the documented invalid argument.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_abi_info(core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );

    // SAFETY: no pointer arguments.
    assert_eq!(unsafe { ffi::nv_gsp_display_function_count() }, 32);
}

#[test]
fn edid_parse_accessors_and_refresh() {
    let info = parsed_benq();
    let c = c_edid();

    assert_eq!(c.hdr.crate_id, 6);
    assert_eq!(c.valid, info.valid as u32);
    assert_eq!(c.version, info.version);
    assert_eq!(c.revision, info.revision);
    assert_eq!(c.extension_count, info.extension_count);
    assert_eq!(c.extensions_parsed, info.extensions_parsed);
    assert_eq!(c.bad_checksums, info.bad_checksums);
    assert_eq!(c.has_range, info.has_range as u8);
    assert_eq!(c.min_v_hz, info.min_v_hz);
    assert_eq!(c.max_v_hz, info.max_v_hz);
    assert_eq!(c.min_h_khz, info.min_h_khz);
    assert_eq!(c.max_h_khz, info.max_h_khz);
    assert_eq!(c.max_pixel_clock_mhz, info.max_pixel_clock_mhz);
    assert_eq!(&c.name, info.name_bytes());
    assert_eq!(
        c.preferred,
        info.preferred().map_or(-1, |index| index as i32)
    );
    assert_eq!(c.count as usize, info.timings().len());
    assert!(c.count > 0, "the captured EDID has timings");

    // Every timing reports exactly what `Info::timings()` holds.
    for (index, timing) in info.timings().iter().enumerate() {
        let mut out = NvGspDisplayTiming::default();
        // SAFETY: `c` and `out` are live, writable values.
        assert_eq!(
            unsafe { ffi::nv_gsp_display_edid_timing(&c, index as u32, &mut out) },
            NV_OK
        );
        assert_timing(&out, timing);
    }
    let mut out = NvGspDisplayTiming::default();
    // SAFETY: pointer is valid; the index is out of range.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_timing(&c, c.count, &mut out) },
        NV_ERR_NOT_FOUND
    );
    // SAFETY: null output is refused.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_timing(&c, 0, core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );

    // Refresh forms, including timings that are not detailed.
    for timing in info.timings() {
        let c_timing = c_timing(timing);
        let mut fixed = 0u32;
        let mut milli = 0u32;
        // SAFETY: all pointers are valid for the call.
        assert_eq!(
            unsafe { ffi::nv_gsp_display_edid_refresh(&c_timing, &mut fixed, &mut milli) },
            NV_OK
        );
        assert_eq!(fixed, edid::refresh_fixed16(timing));
        assert_eq!(
            milli,
            edid::refresh_milli_hz(timing.pixel_clock_khz, timing.h_total(), timing.v_total())
        );
    }

    // have_timing agrees with the crate for every real timing ...
    let mut any_present = false;
    for timing in info.timings() {
        let c_timing = c_timing(timing);
        let mut present = 0u32;
        // SAFETY: all pointers are valid for the call.
        assert_eq!(
            unsafe { ffi::nv_gsp_display_edid_have(&c, &c_timing, &mut present) },
            NV_OK
        );
        assert_eq!(present != 0, edid::have_timing(&info, timing));
        any_present |= present != 0;
    }
    assert!(any_present, "the preferred timing must be found");
    // ... and for a timing that is not present.
    let mut absent = c_timing(&info.timings()[0]);
    absent.h_active = 1;
    absent.v_active = 1;
    absent.refresh_milli_hz = 0;
    let mut present = 1u32;
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_have(&c, &absent, &mut present) },
        NV_OK
    );
    assert_eq!(present, 0);

    // DTD: the first descriptor of the captured EDID.
    let dtd_bytes = &support::BENQ_PD2705U[54..72];
    let expected = edid::parse_dtd(dtd_bytes, Source::BaseDtd).expect("first DTD parses");
    let mut dtd = NvGspDisplayTiming::default();
    // SAFETY: the descriptor slice is live; `dtd` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_dtd(support::cbuf(dtd_bytes), 0, &mut dtd) },
        NV_OK
    );
    assert_timing(&dtd, &expected);
    // A 17-byte descriptor cannot hold a DTD.
    let mut dtd = NvGspDisplayTiming::default();
    // SAFETY: the 17-byte slice is live; `dtd` is writable.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_edid_dtd(support::cbuf(&support::BENQ_PD2705U[54..71]), 0, &mut dtd)
        },
        NV_ERR_NOT_FOUND
    );
    // Unknown source numbering is refused.
    // SAFETY: the slice is live; `dtd` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_dtd(support::cbuf(dtd_bytes), 9, &mut dtd) },
        NV_ERR_BAD_ARGUMENT
    );

    // VIC 16 (1920x1080p60) from the CEA table.
    let expected = edid::vic_timing(16).expect("VIC 16 exists");
    let mut vic = NvGspDisplayTiming::default();
    // SAFETY: `vic` is writable.
    assert_eq!(unsafe { ffi::nv_gsp_display_edid_vic(16, &mut vic) }, NV_OK);
    assert_timing(&vic, &expected);
    // SAFETY: `vic` is writable; VIC 0 is not in the table.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_vic(0, &mut vic) },
        NV_ERR_NOT_FOUND
    );
    // SAFETY: null output is refused.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_vic(16, core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn edid_parse_rejects_bad_input() {
    let mut out = NvGspDisplayEdid::default();
    fresh_abi(&mut out);
    // SAFETY: empty input is the documented empty cbuf.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_parse(support::empty_cbuf(), &mut out) },
        NV_ERR_TRUNCATED
    );

    let mut bad = support::BENQ_PD2705U;
    bad[0] = 0x12;
    // SAFETY: the slice is live; `out` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_parse(support::cbuf(&bad), &mut out) },
        NV_ERR_CHECKSUM
    );

    let mut bad = support::BENQ_PD2705U;
    bad[127] ^= 0x01;
    // SAFETY: the slice is live; `out` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_parse(support::cbuf(&bad), &mut out) },
        NV_ERR_CHECKSUM
    );

    // A header size smaller than the struct is an ABI error.
    out.hdr.size = 8;
    // SAFETY: the slice is live; `out` starts with an nv_abi.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_parse(support::cbuf(&support::BENQ_PD2705U), &mut out) },
        NV_ERR_ABI
    );

    // The header window is 128..=384 bytes.
    let mut oversized = support::BENQ_PD2705U.to_vec();
    oversized.extend_from_slice(&[0u8; 129]);
    let mut out = NvGspDisplayEdid::default();
    fresh_abi(&mut out);
    // SAFETY: the slice is live; `out` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_edid_parse(support::cbuf(&oversized), &mut out) },
        NV_ERR_RANGE
    );
    // SAFETY: null output is refused.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_edid_parse(
                support::cbuf(&support::BENQ_PD2705U),
                core::ptr::null_mut(),
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn mode_validation_and_vpll() {
    let words = mode_4k60_words();
    let link = hbr2_x4();
    let mut out = NvGspDisplayHeadMode::default();
    fresh_abi(&mut out);
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_validate(words.as_ptr(), &link, &mut out) },
        NV_OK
    );

    let expected = gmode::validate(
        &gmode::ModeRequest::from_words(words),
        gmode::Link {
            lane_bps: dp::lane_rate_bps(link.rate_code),
            lanes: 4,
        },
    )
    .expect("4K60 on HBR2 x4 validates");
    assert_eq!(out.valid, 1);
    assert_eq!(out.pclk_hz, expected.pclk_hz);
    assert_eq!(out.h_active, expected.h_active);
    assert_eq!(out.v_active, expected.v_active);
    assert_eq!(out.raster_size, expected.raster_size);
    assert_eq!(out.sync_end, expected.sync_end);
    assert_eq!(out.blank_end, expected.blank_end);
    assert_eq!(out.blank_start, expected.blank_start);
    assert_eq!(out.min_frame_idle, expected.min_frame_idle);
    assert_eq!(out.polarity, expected.polarity);
    assert_eq!(out.h_blank_sym, expected.h_blank_sym);
    assert_eq!(out.v_blank_sym, expected.v_blank_sym);
    assert_eq!(head_from_c(&out), expected);

    // Zero pixel clock is a bad argument.
    let mut zero = words;
    zero[0] = 0;
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_validate(zero.as_ptr(), &link, &mut out) },
        NV_ERR_BAD_ARGUMENT
    );
    // Width past the scan-out limit is a range error.
    let mut wide = words;
    wide[1] = 9000;
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_validate(wide.as_ptr(), &link, &mut out) },
        NV_ERR_RANGE
    );
    // Two lanes cannot carry 4K60 at 30 bpp.
    let mut narrow = link;
    narrow.lane_count = 2;
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_validate(words.as_ptr(), &narrow, &mut out) },
        NV_ERR_UNSUPPORTED
    );
    // Lane count 0 is not a DP lane count.
    let mut bad_link = link;
    bad_link.lane_count = 0;
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_validate(words.as_ptr(), &bad_link, &mut out) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null words/out are refused.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_validate(core::ptr::null(), &link, &mut out) },
        NV_ERR_BAD_ARGUMENT
    );

    // from_edid: the captured preferred timing.
    let info = parsed_benq();
    let preferred = info.preferred().expect("preferred timing");
    let timing = info.timings()[preferred];
    let c_timing = c_timing(&timing);
    let mut out = NvGspDisplayHeadMode::default();
    fresh_abi(&mut out);
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_from_edid(&c_timing, &link, &mut out) },
        NV_OK
    );
    let expected = gmode::validate(
        &gmode::ModeRequest::from_edid(&timing),
        gmode::Link {
            lane_bps: dp::lane_rate_bps(link.rate_code),
            lanes: 4,
        },
    )
    .expect("the captured 4K60 DTD validates on HBR2 x4");
    assert_eq!(head_from_c(&out), expected);

    // VPLL.
    let mut vpll = NvGspDisplayVpll::default();
    fresh_abi(&mut vpll);
    // SAFETY: `vpll` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_vpll(533_250_000, &mut vpll) },
        NV_OK
    );
    let expected = gmode::vpll(533_250_000);
    assert_eq!(vpll.p_divider, expected.p_divider);
    assert_eq!(vpll.n, expected.n);
    assert_eq!(vpll.f_n, expected.f_n);
    assert_eq!(vpll.programmable, expected.programmable as u32);
    assert_eq!(vpll.ef04, expected.ef04);
    assert_eq!(vpll.vco_hz, expected.vco_hz);
    assert_eq!(vpll.reserved, 0);
    // SAFETY: null output is refused.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_vpll(1, core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn surface_validation_and_gamma() {
    // window_surface_valid.
    for (pitch, width, height, format, max_w, max_h) in [
        (15360u32, 3840u32, 2160u32, 0xCFu32, 8192u32, 4320u32),
        (15360, 3840, 2160, 0x00, 8192, 4320),
        (100, 16, 16, 0xCF, 8192, 4320),
        (16384, 4097, 2160, 0xCF, 4096, 4320),
        (64, 17, 16, 0xCF, 8192, 4320),
        (0, 0, 0, 0xCF, 0, 0),
    ] {
        let mut valid = 7u32;
        // SAFETY: `valid` is writable.
        assert_eq!(
            unsafe {
                ffi::nv_gsp_display_surface_valid(
                    pitch, width, height, format, max_w, max_h, &mut valid,
                )
            },
            NV_OK
        );
        assert_eq!(
            valid,
            gmode::window_surface_valid(pitch, width, height, format, max_w, max_h) as u32
        );
    }
    // SAFETY: null output is refused.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_surface_valid(64, 16, 16, 0xCF, 8192, 4320, core::ptr::null_mut())
        },
        NV_ERR_BAD_ARGUMENT
    );

    for (h, v) in [(3840u32, 2160u32), (0, 100), (5120, 2880), (8192, 4320)] {
        let mut fits = 7u32;
        let mut private = 7u32;
        // SAFETY: both outputs are writable.
        assert_eq!(
            unsafe { ffi::nv_gsp_display_surface_fits(h, v, &mut fits, &mut private) },
            NV_OK
        );
        assert_eq!(fits, gmode::big_surface_fits(h, v) as u32);
        assert_eq!(private, gmode::needs_private_surface(h, v) as u32);
    }

    // gamma_identity: bytes and count, compared with the crate.
    let crate_lut = GammaLut::identity();
    let mut bytes = [0u8; gamma::OLUT_WORDS * 4];
    let mut words = 0u32;
    // SAFETY: `bytes` and `words` are writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_gamma_identity(support::buf(&mut bytes), &mut words) },
        NV_OK
    );
    assert_eq!(words as usize, gamma::OLUT_WORDS);
    let mut crate_bytes = [0u8; gamma::OLUT_WORDS * 4];
    assert!(crate_lut.write_bytes_le(&mut crate_bytes));
    assert_eq!(bytes, crate_bytes);
    assert_eq!(support::get32(&bytes, 0), crate_lut.words()[0]);

    // A short output buffer is refused before `out_words` changes.
    let mut short = [0u8; gamma::OLUT_WORDS * 4 - 1];
    let mut words = 77u32;
    // SAFETY: `short` and `words` are writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_gamma_identity(support::buf(&mut short), &mut words) },
        NV_ERR_NO_SPACE
    );
    assert_eq!(words, 77);

    // gamma_from_planes: 1025-entry 3-plane table.
    let count = gamma::OLUT_ENTRIES;
    let mut planes = vec![0u16; count * 3];
    for index in 0..count {
        planes[index] = index as u16;
        planes[count + index] = (count - 1 - index) as u16;
        planes[count * 2 + index] = (index / 2) as u16;
    }
    let mut bytes = [0u8; gamma::OLUT_WORDS * 4];
    let mut words = 0u32;
    // SAFETY: `planes` is live; `bytes` and `words` are writable.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_gamma_from_planes(
                planes.as_ptr(),
                count as u32,
                support::buf(&mut bytes),
                &mut words,
            )
        },
        NV_OK
    );
    assert_eq!(words as usize, gamma::OLUT_WORDS);
    let expected = GammaLut::from_rgb_planes(&planes, count).expect("valid plane table");
    let mut expected_bytes = [0u8; gamma::OLUT_WORDS * 4];
    assert!(expected.write_bytes_le(&mut expected_bytes));
    assert_eq!(bytes, expected_bytes);

    // Count bounds.
    let mut bytes = [0u8; gamma::OLUT_WORDS * 4];
    // SAFETY: `planes` is live; the count is out of range but is validated
    // before any read.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_gamma_from_planes(
                planes.as_ptr(),
                1,
                support::buf(&mut bytes),
                &mut words,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: same, with an oversized count.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_gamma_from_planes(
                planes.as_ptr(),
                (gamma::GAMMA_COUNT_MAX + 1) as u32,
                support::buf(&mut bytes),
                &mut words,
            )
        },
        NV_ERR_RANGE
    );

    // gamma_bytes: identical serialisation of the identity words.
    let identity_words = crate_lut.words();
    let mut bytes = [0u8; gamma::OLUT_WORDS * 4];
    // SAFETY: `identity_words` is live; `bytes` is writable.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_gamma_bytes(
                identity_words.as_ptr(),
                gamma::OLUT_WORDS as u32,
                support::buf(&mut bytes),
            )
        },
        NV_OK
    );
    assert_eq!(bytes, expected_bytes_identity());

    let mut short = [0u8; gamma::OLUT_WORDS * 4 - 1];
    // SAFETY: source is live; the output is one byte short.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_gamma_bytes(
                identity_words.as_ptr(),
                gamma::OLUT_WORDS as u32,
                support::buf(&mut short),
            )
        },
        NV_ERR_NO_SPACE
    );

    // gamma_surface.
    for (native, scratch) in [(1i32, 0u64), (0, 0x0FF9_0000), (0, 0)] {
        let mut surface = 0u64;
        // SAFETY: `surface` is writable.
        let status = unsafe { ffi::nv_gsp_display_gamma_surface(native, scratch, &mut surface) };
        match gamma::lut_surface(native != 0, scratch) {
            Some(expected) => {
                assert_eq!(status, NV_OK);
                assert_eq!(surface, expected);
            }
            None => assert_eq!(status, NV_ERR_RANGE),
        }
    }
}

fn expected_bytes_identity() -> [u8; gamma::OLUT_WORDS * 4] {
    let mut bytes = [0u8; gamma::OLUT_WORDS * 4];
    assert!(GammaLut::identity().write_bytes_le(&mut bytes));
    bytes
}

#[test]
fn cursor_words_and_packing() {
    let image = cursor::border_test_image();
    let mut packed = [0u8; cursor::PACKED_BYTES];
    // SAFETY: `image` is live; `packed` is writable.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_cursor_pack(
                image.as_ptr(),
                cursor::IMAGE_PIXELS as u32,
                support::buf(&mut packed),
            )
        },
        NV_OK
    );
    let expected = cursor::pack(&image).expect("border image packs");
    assert_eq!(packed, expected);

    // One pixel short is refused.
    let mut packed = [0u8; cursor::PACKED_BYTES];
    // SAFETY: `image` is live; `packed` is writable; the pixel count is short.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_cursor_pack(
                image.as_ptr(),
                cursor::IMAGE_PIXELS as u32 - 1,
                support::buf(&mut packed),
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    let mut short = [0u8; cursor::PACKED_BYTES - 1];
    // SAFETY: `image` is live; `short` is one byte short.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_cursor_pack(
                image.as_ptr(),
                cursor::IMAGE_PIXELS as u32,
                support::buf(&mut short),
            )
        },
        NV_ERR_NO_SPACE
    );

    let mut control = 0u32;
    // SAFETY: `control` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_cursor_control(0x12, 0x34, &mut control) },
        NV_OK
    );
    assert_eq!(control, cursor::control_word(0x12, 0x34));

    for (x, y) in [(0i32, 0i32), (-1, -2), (4095, 2160), (-4096, 9999)] {
        let mut word = 0u32;
        // SAFETY: `word` is writable.
        assert_eq!(
            unsafe { ffi::nv_gsp_display_cursor_move(x, y, &mut word) },
            NV_OK
        );
        assert_eq!(word, cursor::move_word(x, y));
    }
}

#[test]
fn lane_status_and_edid_read_plan() {
    for status in [[0x77u8, 0x77u8], [0x77, 0x00], [0x0f, 0x0f], [0x00, 0x77]] {
        let mut trained = 7u32;
        let mut lane0 = 0u8;
        let mut lane1 = 0u8;
        // SAFETY: all pointers are valid for the call.
        assert_eq!(
            unsafe {
                ffi::nv_gsp_display_dp_lanes(status.as_ptr(), &mut trained, &mut lane0, &mut lane1)
            },
            NV_OK
        );
        assert_eq!(trained, dp::lanes_trained(status) as u32);
        let lanes = dp::decode_lane_status(status[0]);
        let packed = |lane: &dp::LaneStatus| {
            (lane.clock_recovery_done as u8)
                | ((lane.channel_eq_done as u8) << 1)
                | ((lane.symbol_locked as u8) << 2)
        };
        assert_eq!(lane0, packed(&lanes[0]));
        assert_eq!(lane1, packed(&lanes[1]));
    }
    // SAFETY: null status is refused.
    let mut trained = 0u32;
    let mut lane = 0u8;
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_dp_lanes(core::ptr::null(), &mut trained, &mut lane, &mut lane)
        },
        NV_ERR_BAD_ARGUMENT
    );

    // The 17-step plan covers 256 bytes with 16-byte reads and one offset
    // write; the stop step still copies its chunk, as the crate documents.
    let crate_plan = dp::edid_read_plan();
    let mut steps = [NvGspDisplayEdidStep::default(); 17];
    let mut count = 0u32;
    // SAFETY: `steps` and `count` are writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_dp_edid_plan(steps.as_mut_ptr(), 17, &mut count) },
        NV_OK
    );
    assert_eq!(count as usize, crate_plan.len());
    let mut total = 0u32;
    for (step, expected) in steps.iter().zip(crate_plan.iter()) {
        assert_eq!(step.offset, expected.destination.unwrap_or(0) as u32);
        assert_eq!(
            step.bytes,
            if expected.destination.is_some() {
                dp::EDID_CHUNK_BYTES as u32
            } else {
                0
            }
        );
        total += step.bytes;
    }
    assert_eq!(total, 256);

    let mut steps = [NvGspDisplayEdidStep::default(); 17];
    let mut count = 0u32;
    // SAFETY: the output is one step short; `count` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_dp_edid_plan(steps.as_mut_ptr(), 16, &mut count) },
        NV_ERR_NO_SPACE
    );
    assert_eq!(count as usize, crate_plan.len());
}

#[test]
fn aux_parameter_blocks() {
    // dpcd read.
    let mut params = NvGspDisplayAuxParams::default();
    fresh_abi(&mut params);
    // SAFETY: `params` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_aux_dpcd_read(0x2000, 0x202, 4, &mut params) },
        NV_OK
    );
    let expected = nvgsp_display::params::AuxParams::dpcd_read(0x2000, 0x202, 4).expect("valid");
    assert_eq!(params.hdr.crate_id, 6);
    assert_eq!(params.display_id, expected.display_id());
    assert_eq!(params.command, expected.command());
    assert_eq!(params.address, expected.address());
    assert_eq!(params.size, expected.size());
    for (index, byte) in params.data.iter().enumerate() {
        assert_eq!(*byte, expected.data(index).unwrap());
    }
    // Sizes outside 1..=16 are refused.
    // SAFETY: `params` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_aux_dpcd_read(1, 0, 0, &mut params) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: `params` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_aux_dpcd_read(1, 0, 17, &mut params) },
        NV_ERR_BAD_ARGUMENT
    );

    // dpcd write.
    // SAFETY: `params` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_aux_dpcd_write(0x2000, 0x600, 1, &mut params) },
        NV_OK
    );
    let expected = nvgsp_display::params::AuxParams::dpcd_write_u8(0x2000, 0x600, 1);
    assert_eq!(params.command, expected.command());
    assert_eq!(params.address, expected.address());
    assert_eq!(params.size, expected.size());
    assert_eq!(params.data[0], 1);

    // EDID offset write.
    // SAFETY: `params` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_aux_edid_offset(0x2000, &mut params) },
        NV_OK
    );
    let expected = nvgsp_display::params::AuxParams::edid_offset_write(0x2000);
    assert_eq!(params.command, expected.command());
    assert_eq!(params.address, expected.address());
    assert_eq!(params.size, expected.size());

    // EDID read and stop.
    for stop in [0i32, 1] {
        // SAFETY: `params` is writable.
        assert_eq!(
            unsafe { ffi::nv_gsp_display_aux_edid_read(0x2000, stop, &mut params) },
            NV_OK
        );
        let expected = if stop != 0 {
            nvgsp_display::params::AuxParams::edid_stop(0x2000)
        } else {
            nvgsp_display::params::AuxParams::edid_read(0x2000)
        };
        assert_eq!(params.command, expected.command());
        assert_eq!(params.address, expected.address());
        assert_eq!(params.size, expected.size());
    }

    // set_data: inline area only, 16-byte bound.
    let payload = [0xa5u8; 16];
    // SAFETY: `payload` is live; `params` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_aux_set_data(&mut params, support::cbuf(&payload)) },
        NV_OK
    );
    assert_eq!(params.data, payload);
    // SAFETY: the payload is 17 bytes, which `set_data` refuses.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_aux_set_data(&mut params, support::cbuf(&[0u8; 17])) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null params is refused.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_aux_set_data(core::ptr::null_mut(), support::cbuf(&payload)) },
        NV_ERR_BAD_ARGUMENT
    );

    // A header smaller than the version-1 prefix is an ABI error, for both the
    // output builders and the in/out set_data.
    params.hdr.size = 8;
    // SAFETY: `params` and `payload` are live; the header declares the wrong size.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_aux_set_data(&mut params, support::cbuf(&payload)) },
        NV_ERR_ABI
    );
    // SAFETY: same header, output builder.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_aux_dpcd_write(1, 0, 0, &mut params) },
        NV_ERR_ABI
    );
}

#[test]
fn method_values_stream_and_imp() {
    let words = mode_4k60_words();
    let link = hbr2_x4();
    let mut mode = NvGspDisplayHeadMode::default();
    fresh_abi(&mut mode);
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_validate(words.as_ptr(), &link, &mut mode) },
        NV_OK
    );
    let head = head_from_c(&mode);

    for offset in [
        0x2004u32, 0x200c, 0x2028, 0x204c, 0x2058, 0x2064, 0x2068, 0x206c, 0x2070, 0x2218, 0x2280,
        0x2284, 0x2288, 0x228c, 0x2240, 0x2244, 0x2258, 0x226c, 0x999,
    ] {
        let mut value = 0xdead_beefu32;
        // SAFETY: all pointers are valid for the call.
        let status = unsafe {
            ffi::nv_gsp_display_mode_method(offset, 0xffff_ff00, &mode, 1, 1, &mut value)
        };
        match params::mode_method(offset, 0xffff_ff00, &head, true, true) {
            Some(expected) => {
                assert_eq!(status, NV_OK, "offset {offset:#x}");
                assert_eq!(value, expected, "offset {offset:#x}");
            }
            None => {
                assert_eq!(status, NV_ERR_NOT_FOUND, "offset {offset:#x}");
                assert_eq!(value, 0xdead_beef, "offset {offset:#x}");
            }
        }
    }
    // A null mode is refused.
    let mut value = 0u32;
    // SAFETY: null mode is invalid.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_mode_method(0x2064, 0, core::ptr::null(), 0, 0, &mut value) },
        NV_ERR_BAD_ARGUMENT
    );

    // stream: with and without a mode.
    let mut stream = [0u8; 0x54];
    let mut written = 0u64;
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_stream(&mode, support::buf(&mut stream), &mut written) },
        NV_OK
    );
    assert_eq!(written, 0x54);
    assert_eq!(
        &stream,
        nvgsp_display::params::StreamParams::new(Some(&head)).bytes()
    );

    let mut default_stream = [0u8; 0x54];
    // SAFETY: a null mode means "defaults", `default_stream` is writable.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_stream(
                core::ptr::null(),
                support::buf(&mut default_stream),
                &mut written,
            )
        },
        NV_OK
    );
    assert_eq!(
        &default_stream,
        nvgsp_display::params::StreamParams::new(None).bytes()
    );

    let mut short = [0u8; 0x53];
    // SAFETY: `short` is one byte short.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_stream(&mode, support::buf(&mut short), &mut written) },
        NV_ERR_NO_SPACE
    );

    // imp: with and without a mode.
    let mut imp = [0u8; 2048];
    // SAFETY: `imp` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_imp(&mode, support::buf(&mut imp), &mut written) },
        NV_OK
    );
    assert_eq!(written, 2048);
    assert_eq!(
        &imp,
        nvgsp_display::params::ImpParams::new(Some(&head)).bytes()
    );

    let mut default_imp = [0u8; 2048];
    // SAFETY: a null mode means "defaults", `default_imp` is writable.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_display_imp(
                core::ptr::null(),
                support::buf(&mut default_imp),
                &mut written,
            )
        },
        NV_OK
    );
    assert_eq!(
        &default_imp,
        nvgsp_display::params::ImpParams::new(None).bytes()
    );

    // ramht.
    let mut hash = 0u32;
    let mut slot = 0u32;
    // SAFETY: both outputs are writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_ramht_hash(0xc0d0d006, &mut hash, &mut slot) },
        NV_OK
    );
    assert_eq!(hash, ramht::hash10(0xc0d0d006));
    assert_eq!(slot, ramht::slot(hash));
    assert_eq!(hash, 60);

    let mut words = [0u32; 4];
    // SAFETY: `words` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_display_ramht_ctxdma(0x2b00_0000, 0x2fff, words.as_mut_ptr()) },
        NV_OK
    );
    assert_eq!(words, ramht::ctxdma_words(0x2b00_0000, 0x2fff));
}
