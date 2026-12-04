//! DPB count decisions, the surface plan arithmetic and the block-linear →
//! NV12 detile, including the crop and fallback paths.

mod common;

use common::{BASE_IP, Harness, TickingClock, format_of, start_custom};
use nvgsp_video::h264::tile::tile;
use nvgsp_video::h264::{Layout, Sps, layout_for};
use nvvt::format::dpb_picture_count;
use nvvt::handoff::{SurfacePlan, h264_addrs, plan_h264};
use nvvt::mock::{MockEngine, MockPixelBuffer, MockVtSession, PixelTemplate};
use nvvt::osstatus::NO_ERR;
use nvvt::{DecodeFlags, FrameToken};

const LEN: u8 = 4;

fn sps(width_mbs: i32, height_mbs: i32) -> Sps {
    let mut s = Sps {
        valid: true,
        profile_idc: 66,
        level_idc: 30,
        chroma_format_idc: 1,
        bit_depth_luma: 8,
        bit_depth_chroma: 8,
        pic_width_in_mbs: width_mbs,
        frame_height_in_mbs: height_mbs,
        pic_height_in_map_units: height_mbs,
        frame_mbs_only_flag: 1,
        direct_8x8_inference_flag: 1,
        log2_max_frame_num: 4,
        log2_max_poc_lsb: 4,
        width: width_mbs * 16,
        height: height_mbs * 16,
        ..Sps::default()
    };
    s.max_num_ref_frames = 0;
    s
}

// --- DPB count --------------------------------------------------------------

#[test]
fn dpb_count_follows_the_level_table() {
    // Level 3.0 is 8100 macroblocks: 1280x720 is 80x45 = 3600, so 2 frames.
    let mut s = sps(80, 45);
    assert_eq!(dpb_picture_count(&s), 2);
    // Level 5.1 is 184320: 1920x1088 is 120x68 = 8160, so 22 -> capped at 16.
    s.level_idc = 51;
    s.pic_width_in_mbs = 120;
    s.frame_height_in_mbs = 68;
    assert_eq!(dpb_picture_count(&s), 16);
    // Level 1.1 with the baseline constraint flag is 396: 176x144 is 11x9 =
    // 99, so 4 — and 9 without the constraint (900).
    let mut s = sps(11, 9);
    s.level_idc = 11;
    s.constraint_flags = 0x10;
    s.profile_idc = 66;
    assert_eq!(dpb_picture_count(&s), 4);
    s.constraint_flags = 0;
    assert_eq!(dpb_picture_count(&s), 9);
}

#[test]
fn dpb_count_prefers_the_vui_and_respects_the_reference_count() {
    let mut s = sps(120, 68);
    s.level_idc = 51;
    s.bitstream_restriction_flag = 1;
    s.max_dec_frame_buffering = 3;
    assert_eq!(dpb_picture_count(&s), 3);
    s.max_dec_frame_buffering = 0;
    assert_eq!(dpb_picture_count(&s), 1, "never below one");
    // `max_num_ref_frames` raises the count but never above 16.
    let mut s = sps(80, 45); // level 3.0 -> 2
    s.max_num_ref_frames = 5;
    assert_eq!(dpb_picture_count(&s), 5);
    s.max_num_ref_frames = 16;
    assert_eq!(dpb_picture_count(&s), 16);
    // Degenerate SPS: one frame.
    let mut s = sps(80, 45);
    s.pic_width_in_mbs = 0;
    assert_eq!(dpb_picture_count(&s), 1);
}

#[test]
fn the_real_vector_reports_the_oracle_dpb_count() {
    // `tests/data/oracle.golden` line "CFG base_ip … dpb 2" (nvgsp-video).
    let format = format_of(BASE_IP, LEN);
    let harness = Harness::start_format(&format);
    let sps = &harness.session().dpb().sps[0];
    assert_eq!(dpb_picture_count(sps), 2);
    assert_eq!(sps.width, 176);
    assert_eq!(sps.height, 144);
}

// --- surface plan -----------------------------------------------------------

#[test]
fn plan_for_the_real_vector_matches_the_layout() {
    let format = format_of(BASE_IP, LEN);
    let mut harness = Harness::start_format(&format);
    // Decode one picture so `configure` runs.
    let packet = common::first_access_unit(BASE_IP, LEN);
    let (status, _) = harness.object.decode_frame(
        FrameToken(0),
        &nvvt::mock::MockSampleBuffer::new(packet),
        DecodeFlags::empty(),
    );
    assert_eq!(status, NO_ERR);

    let plan = harness.engine.borrow().plan.expect("configured");
    // Values from the C oracle's CFG line: luma 30720, surf 46080,
    // coloc 121856, mbhist 1280, hist 10240.
    assert_eq!(plan.layout.pitch, 192);
    assert_eq!(plan.layout.luma_bytes, 30720);
    assert_eq!(plan.layout.surface_bytes, 46080);
    assert_eq!(plan.layout.coloc_bytes, 121856);
    assert_eq!(plan.layout.mbhist_bytes, 1280);
    assert_eq!(plan.layout.history_bytes, 10240);
    // Then the plug-in's 64 KiB rounding.
    assert_eq!(plan.coloc_bytes, 131072);
    assert_eq!(plan.mbhist_bytes, 65536);
    assert_eq!(plan.history_bytes, 65536);
    assert_eq!(plan.aux_bytes, 262144);
    assert_eq!(plan.surface_stride, 65536);
    assert_eq!(plan.surfaces_bytes, 65536 * 17);
    assert_eq!(plan.linear_bytes, 176 * 144 * 3 / 2);
}

#[test]
fn plan_for_1080p_is_64k_aligned_everywhere() {
    let plan = plan_h264(&sps(120, 68));
    assert_eq!(plan.layout.width, 1920);
    assert_eq!(plan.layout.height, 1088);
    assert_eq!(plan.layout.pitch, 1920);
    assert_eq!(plan.layout.luma_bytes, 2088960);
    assert_eq!(plan.layout.surface_bytes, 3133440);
    assert_eq!(plan.surface_stride, 3_145_728);
    assert_eq!(plan.coloc_bytes, 8_912_896);
    assert_eq!(plan.mbhist_bytes, 65_536);
    assert_eq!(plan.history_bytes, 131_072);
    assert_eq!(plan.aux_bytes, 9_109_504);
    assert_eq!(plan.surfaces_bytes, 53_477_376);
    assert_eq!(plan.linear_bytes, 3_133_440);
    for v in [
        plan.coloc_bytes,
        plan.mbhist_bytes,
        plan.history_bytes,
        plan.surface_stride,
    ] {
        assert_eq!(v % 0x1_0000, 0, "{v} is not 64 KiB aligned");
    }
    // Never smaller than the unrounded request.
    let raw = layout_for(&sps(120, 68));
    assert!(plan.surface_stride >= raw.surface_bytes as u64);
    assert!(plan.aux_bytes >= (raw.coloc_bytes + raw.mbhist_bytes + raw.history_bytes) as u64);
}

#[test]
fn addrs_place_the_scratch_and_walk_the_surfaces() {
    let plan = plan_h264(&sps(80, 45));
    let addrs = h264_addrs(&plan, 0x1000_0000, 0x2000_0000, 0x2c00_0000);
    assert_eq!(addrs.in_va, 0x1000_0000);
    assert_eq!(addrs.coloc_va, 0x2000_0000);
    assert_eq!(addrs.mbhist_va, 0x2000_0000 + plan.coloc_bytes);
    assert_eq!(
        addrs.history_va,
        0x2000_0000 + plan.coloc_bytes + plan.mbhist_bytes
    );
    assert_eq!(addrs.subch, 4);
    assert_eq!(addrs.obj_class, 0xc9b0);
    for i in 0..17usize {
        assert_eq!(
            addrs.surface_va[i],
            0x2c00_0000 + plan.surface_stride * i as u64
        );
    }
}

// --- detile -----------------------------------------------------------------

/// A deterministic NV12 picture: luma rows `y`, chroma rows `y / 2`.
fn linear_nv12(width: usize, height: usize) -> (Vec<u8>, Vec<u8>) {
    let luma: Vec<u8> = (0..width * height).map(|i| (i * 7 + 3) as u8).collect();
    let chroma: Vec<u8> = (0..width * (height / 2))
        .map(|i| (i * 11 + 5) as u8)
        .collect();
    (luma, chroma)
}

/// Tile both planes into one NVDEC surface buffer (luma first, chroma at
/// `layout.luma_bytes`).
fn surface_of(plan: &SurfacePlan, luma: &[u8], chroma: &[u8]) -> Vec<u8> {
    let mut surface = vec![0u8; plan.surface_stride as usize];
    tile(
        luma,
        plan.layout.width,
        &mut surface[..plan.layout.luma_bytes as usize],
        plan.layout.pitch,
        plan.layout.width,
        plan.layout.height,
    );
    tile(
        chroma,
        plan.layout.width,
        &mut surface[plan.layout.luma_bytes as usize..],
        plan.layout.pitch,
        plan.layout.width,
        plan.layout.height / 2,
    );
    surface
}

fn run_detile(
    plan: &SurfacePlan,
    surface: &[u8],
    x0: i32,
    y0: i32,
    w: i32,
    h: i32,
) -> MockPixelBuffer {
    let mut pixel = MockPixelBuffer::nv12(0x3432_3076, w as usize, h as usize, 1);
    let mut linear = vec![0u8; plan.linear_bytes];
    for plane in 0..2usize {
        let offset = if plane == 1 {
            plan.layout.luma_bytes as usize
        } else {
            0
        };
        nvvt::session::detile_plane(
            &mut linear,
            &surface[offset..],
            plan,
            plane,
            x0,
            y0,
            w,
            h,
            1,
            &mut pixel,
        );
    }
    pixel
}

#[test]
fn detile_round_trips_the_cropped_window() {
    let s = sps(11, 9); // 176x144
    let plan = plan_h264(&s);
    let (luma, chroma) = linear_nv12(176, 144);
    let surface = surface_of(&plan, &luma, &chroma);

    // No crop: every byte comes back.
    let pixel = run_detile(&plan, &surface, 0, 0, 176, 144);
    for y in 0..144usize {
        let row = &pixel.planes[0][y * pixel.pitches[0]..][..176];
        assert_eq!(row, &luma[y * 176..][..176], "luma row {y}");
    }
    for y in 0..72usize {
        let row = &pixel.planes[1][y * pixel.pitches[1]..][..176];
        assert_eq!(row, &chroma[y * 176..][..176], "chroma row {y}");
    }

    // A 16-pixel crop: the direct `detile_crop` path.
    let pixel = run_detile(&plan, &surface, 16, 8, 160, 128);
    for y in 0..128usize {
        let row = &pixel.planes[0][y * pixel.pitches[0]..][..160];
        assert_eq!(row, &luma[(y + 8) * 176 + 16..][..160], "luma row {y}");
    }

    // An odd crop x0 = 8 is not a multiple of 16, so `detile_crop` refuses and
    // the full-detile-plus-row-copy fallback runs.
    let pixel = run_detile(&plan, &surface, 8, 4, 160, 128);
    for y in 0..128usize {
        let row = &pixel.planes[0][y * pixel.pitches[0]..][..160];
        assert_eq!(row, &luma[(y + 4) * 176 + 8..][..160], "fallback row {y}");
    }
}

#[test]
fn layout_used_by_the_detile_is_the_one_nvdec_writes() {
    // The tile helper and the layout must agree, otherwise the round trip above
    // would pass by accident.
    let plan = plan_h264(&sps(11, 9));
    let raw: Layout = plan.layout;
    let (luma, _) = linear_nv12(176, 144);
    let mut one = vec![0u8; raw.luma_bytes as usize];
    tile(&luma, 176, &mut one, raw.pitch, 176, 144);
    let mut back = vec![0u8; 176 * 144];
    nvgsp_video::h264::tile::detile(&one, raw.pitch, &mut back, 176, 176, 144);
    assert_eq!(back, luma);
}

// --- CE detile request ------------------------------------------------------

#[test]
fn the_ce_request_carries_the_c_argument_order() {
    let format = format_of(BASE_IP, LEN);
    let mut engine = MockEngine::new();
    engine.ce_ok = true;
    let (mut object, status) = start_custom(
        &format,
        engine,
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, NO_ERR);
    let packet = common::first_access_unit(BASE_IP, LEN);
    assert_eq!(
        object
            .decode_frame(
                FrameToken(0),
                &nvvt::mock::MockSampleBuffer::new(packet),
                DecodeFlags::empty()
            )
            .0,
        NO_ERR
    );
    let session = object.session().expect("session");
    assert_eq!((session.ce_frames, session.cpu_frames), (1, 0));

    // The request is logged by the engine the session was started with; read it
    // back through the object's own log is not exposed, so re-run with a shared
    // log.
    let log = std::rc::Rc::new(std::cell::RefCell::new(nvvt::mock::EngineLog::default()));
    let mut engine = MockEngine::with_log(log.clone());
    engine.ce_ok = true;
    let (mut object, status) = start_custom(
        &format,
        engine,
        MockVtSession::new(),
        Box::new(TickingClock::new(1_000_000)),
    );
    assert_eq!(status, NO_ERR);
    let packet = common::first_access_unit(BASE_IP, LEN);
    let _ = object.decode_frame(
        FrameToken(0),
        &nvvt::mock::MockSampleBuffer::new(packet),
        DecodeFlags::empty(),
    );
    let log = log.borrow();
    assert_eq!(log.ce_calls.len(), 1);
    assert_eq!(
        log.ce_calls[0].args(),
        [
            6,
            0x2c00_0000, // surface 0
            65536,       // stride
            30720,       // luma_bytes
            192,         // block-linear pitch
            0,           // x0 * bps
            0,           // y0
            176,         // width * bps
            144,         // height
            0x7f00_0000, // plane 0 address
            192,         // plane 0 pitch
            0x7f01_0000, // plane 1 address
            192,         // plane 1 pitch
            7,           // IOSurface ID
        ]
    );
}

#[test]
fn a_buffer_without_an_iosurface_skips_the_copy_engine() {
    let format = format_of(BASE_IP, LEN);
    let log = std::rc::Rc::new(std::cell::RefCell::new(nvvt::mock::EngineLog::default()));
    let mut engine = MockEngine::with_log(log.clone());
    engine.ce_ok = true;
    let mut vt = MockVtSession::new();
    vt.template = Some(PixelTemplate {
        format: u32::from_be_bytes(*b"420v"),
        width: 176,
        height: 144,
        plane_count: 2,
        iosurface: None,
        lock_fails: false,
    });
    let (mut object, status) =
        start_custom(&format, engine, vt, Box::new(TickingClock::new(1_000_000)));
    assert_eq!(status, NO_ERR);
    let packet = common::first_access_unit(BASE_IP, LEN);
    assert_eq!(
        object
            .decode_frame(
                FrameToken(0),
                &nvvt::mock::MockSampleBuffer::new(packet),
                DecodeFlags::empty()
            )
            .0,
        NO_ERR
    );
    assert!(log.borrow().ce_calls.is_empty(), "no IOSurface, no CE op");
    let session = object.session().expect("session");
    assert_eq!((session.ce_frames, session.cpu_frames), (0, 1));
}
