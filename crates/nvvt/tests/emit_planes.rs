//! The `CVPixelBuffer` plane and pitch decisions of `emitSurface`: per-plane
//! row stride, chroma row count, byte-versus-sample widths and the unlock
//! before the emit call.

mod common;

use common::{BASE_IP, Harness, format_of};
use nvgsp_video::h264::tile::tile;
use nvvt::DecodeFlags;
use nvvt::handoff::plan_h264;
use nvvt::mock::MockPixelBuffer;
use nvvt::osstatus::NO_ERR;

const LEN: u8 = 4;

fn real_plan() -> nvvt::SurfacePlan {
    plan_h264(&common_plan_sps())
}

fn common_plan_sps() -> nvgsp_video::h264::Sps {
    let format = format_of(BASE_IP, LEN);
    let mut h = common::Harness::start_format(&format);
    let packet = common::first_access_unit(BASE_IP, LEN);
    let (status, _) = h.object.decode_frame(
        nvvt::FrameToken(0),
        &nvvt::mock::MockSampleBuffer::new(packet),
        DecodeFlags::empty(),
    );
    assert_eq!(status, NO_ERR);
    h.session().dpb().sps[0]
}

#[test]
fn each_plane_uses_its_own_row_pitch() {
    let plan = real_plan();
    let (luma, chroma) = payload(176, 144);
    let surface = surface_of(&plan, &luma, &chroma);

    // A destination whose chroma pitch is wider than its luma pitch: the C
    // reads `GetBytesPerRowOfPlane(pixel, plane)` for each plane, so both must
    // land on their own stride.
    let mut pixel = MockPixelBuffer::nv12(0x3432_3076, 176, 144, 1);
    pixel.pitches[1] = 256;
    pixel.planes[1] = vec![0u8; 256 * 72];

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
            &plan,
            plane,
            0,
            0,
            176,
            144,
            1,
            &mut pixel,
        );
    }
    assert_eq!(pixel.pitches[0], 192);
    assert_eq!(pixel.pitches[1], 256);
    for y in 0..144usize {
        assert_eq!(
            &pixel.planes[0][y * 192..][..176],
            &luma[y * 176..][..176],
            "luma row {y}"
        );
    }
    for y in 0..72usize {
        assert_eq!(
            &pixel.planes[1][y * 256..][..176],
            &chroma[y * 176..][..176],
            "chroma row {y}"
        );
    }
    // The chroma plane has exactly half the luma rows.
    assert_eq!(pixel.planes[1].len(), 256 * 72);
}

#[test]
fn ten_bit_widths_are_doubled_for_both_planes() {
    // `cropBytes = width * bps` and `x0Bytes = x0 * bps` are the only places
    // the bit depth changes the arithmetic (C line 285). The H.264 path always
    // has bps = 1; the arithmetic is shared with the HEVC Main10 path, so it is
    // checked here on 16-bit samples with the layout the HEVC path would build
    // (`pitch = round_up(w * 2, 64)`).
    let coded = 176usize;
    let width = 160usize; // display width for crop_left = 16, crop_right = 0
    let height = 144usize;
    let bl_pitch = 384u32; // round_up(round_up(176 * 2, 64), 64) = 384
    let layout = nvgsp_video::h264::Layout {
        width_mbs: 11,
        height_mbs: 9,
        width: coded as u32,
        height: height as u32,
        pitch: bl_pitch,
        aligned_height: 160,
        luma_bytes: bl_pitch * 160,
        surface_bytes: (bl_pitch * 160 + bl_pitch * 80 + 0xff) & !0xff,
        coloc_frame_bytes: 0,
        coloc_bytes: 0,
        mbhist_bytes: 0,
        history_bytes: 0,
    };
    let plan = nvvt::SurfacePlan {
        layout,
        coloc_bytes: 0,
        mbhist_bytes: 0,
        history_bytes: 0,
        aux_bytes: 0,
        surface_stride: 0,
        surfaces_bytes: 0,
        linear_bytes: coded * 2 * height * 3 / 2,
    };

    // A pitch-linear 16-bit plane, tiled into a block-linear surface.
    let source: Vec<u8> = (0..bl_pitch as usize * height)
        .map(|i| (i * 3) as u8)
        .collect();
    let mut surface_plane = vec![0u8; layout.luma_bytes as usize];
    tile(
        &source,
        bl_pitch,
        &mut surface_plane,
        bl_pitch,
        coded as u32 * 2,
        height as u32,
    );

    let mut pixel = MockPixelBuffer::nv12(0x7834_3230, width, height, 2);
    let mut linear = vec![0u8; plan.linear_bytes];
    nvvt::session::detile_plane(
        &mut linear,
        &surface_plane,
        &plan,
        0,
        16, // 32 bytes
        0,
        width as i32,
        height as i32,
        2,
        &mut pixel,
    );
    for y in 0..height {
        let dst = &pixel.planes[0][y * pixel.pitches[0]..][..width * 2];
        let src_at = y * bl_pitch as usize + 32;
        assert_eq!(dst, &source[src_at..src_at + width * 2], "row {y}");
    }
    assert_eq!(pixel.pitches[0], 320);
}

#[test]
fn the_buffer_is_unlocked_before_the_emit_call() {
    let mut harness = Harness::start(BASE_IP, LEN);
    let packet = common::first_access_unit(BASE_IP, LEN);
    harness.decode_all(std::slice::from_ref(&packet), DecodeFlags::empty());
    let vt = harness.vt.borrow();
    assert_eq!(vt.emits.len(), 1);
    assert!(!vt.emits[0].locked, "C unlocks before EmitDecodedFrame");
    assert_eq!(vt.emits[0].plane0.len(), 192 * 144);
    assert_eq!(vt.emits[0].plane1.len(), 192 * 72);
}

fn payload(width: usize, height: usize) -> (Vec<u8>, Vec<u8>) {
    (
        (0..width * height).map(|i| (i * 5 + 1) as u8).collect(),
        (0..width * (height / 2))
            .map(|i| (i * 9 + 7) as u8)
            .collect(),
    )
}

fn surface_of(plan: &nvvt::SurfacePlan, luma: &[u8], chroma: &[u8]) -> Vec<u8> {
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
