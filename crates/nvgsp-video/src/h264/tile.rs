//! Block-linear (GOB) tiling, the inverse used for surface read-back.
//!
//! Port of `nvdec/nvdec_h264.c` lines 682-731 (`bl_offset`, `nvdec_detile`,
//! `nvdec_tile`, `nvdec_detile_crop`). The GOB layout is the one measured on
//! AD103 for KBL/GOB_2 surfaces (comment at `bl_offset`).
//!
//! `nvdec_surface_nv12_md5` / `nvdec_h264_surface_md5` are **not** ported: they
//! hash the detiled picture with `nvdec_md5.h`, which is a test utility, not
//! driver logic. `detile_crop` produces the same bytes without hashing, so the
//! MD5 is left to the test harness (see `docs/PORT-nvgsp-video.md`).

/// C: `bl_offset` — byte offset of pixel `(x, y)` in a block-linear plane of
/// `pitch` bytes per row.
#[inline]
pub fn bl_offset(x: u32, y: u32, pitch: u32) -> u32 {
    let block = (y >> 4) * (pitch >> 6) + (x >> 6);
    // GOB (64 B x 8 rows, 512 B) as NVDEC writes it with KBL: two 256 B halves
    // by x bit 5, each two 128 B row quads, each two 64 B columns of four
    // 16 B rows.
    block * 1024
        + ((y >> 3) & 1) * 512
        + ((x & 63) >> 5) * 256
        + ((y & 7) >> 2) * 128
        + ((x & 31) >> 4) * 64
        + (y & 3) * 16
        + (x & 15)
}

/// C: `nvdec_detile` — block-linear to pitch-linear for one plane.
pub fn detile(
    bl: &[u8],
    bl_pitch: u32,
    dst: &mut [u8],
    dst_pitch: u32,
    bytes_per_row: u32,
    rows: u32,
) {
    for y in 0..rows {
        let mut x = 0u32;
        while x < bytes_per_row {
            let n = (bytes_per_row - x).min(16) as usize;
            let src_at = bl_offset(x, y, bl_pitch) as usize;
            let dst_at = (y as usize).saturating_mul(dst_pitch as usize) + x as usize;
            if let (Some(s), Some(d)) =
                (bl.get(src_at..src_at + n), dst.get_mut(dst_at..dst_at + n))
            {
                d.copy_from_slice(s);
            }
            x += 16;
        }
    }
}

/// C: `nvdec_tile` — pitch-linear to block-linear for one plane.
pub fn tile(
    src: &[u8],
    src_pitch: u32,
    bl: &mut [u8],
    bl_pitch: u32,
    bytes_per_row: u32,
    rows: u32,
) {
    for y in 0..rows {
        let mut x = 0u32;
        while x < bytes_per_row {
            let n = (bytes_per_row - x).min(16) as usize;
            let src_at = (y as usize).saturating_mul(src_pitch as usize) + x as usize;
            let dst_at = bl_offset(x, y, bl_pitch) as usize;
            if let (Some(s), Some(d)) =
                (src.get(src_at..src_at + n), bl.get_mut(dst_at..dst_at + n))
            {
                d.copy_from_slice(s);
            }
            x += 16;
        }
    }
}

/// C: `nvdec_detile_crop` — detile one plane straight into a cropped
/// destination. `x0` must be a multiple of 16, `bl_pitch` a multiple of 64 and
/// `dst_pitch` at least `w` rounded up to 16.
///
/// Returns `Err(Error::Param)` where the C code returns -1.
pub fn detile_crop(
    bl: &[u8],
    bl_pitch: u32,
    dst: &mut [u8],
    dst_pitch: u32,
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
) -> crate::error::Result<()> {
    use crate::error::Error;
    let w16 = (w + 15) & !15u32;
    if (x0 & 15) != 0 || (bl_pitch & 63) != 0 || dst_pitch < w16 || x0 + w16 > bl_pitch {
        return Err(Error::Param);
    }
    const PIECE: [u32; 4] = [0, 64, 256, 320];
    let blocks = (bl_pitch >> 6) as usize;
    for y in 0..h {
        let sy = y + y0;
        let row = (sy >> 4) as usize * blocks * 1024
            + ((sy >> 3) & 1) as usize * 512
            + ((sy & 7) >> 2) as usize * 128
            + (sy & 3) as usize * 16;
        let out_at = y as usize * dst_pitch as usize;
        let mut x = 0u32;
        while x < w16 {
            let sx = x + x0;
            let src_at = row + (sx >> 6) as usize * 1024 + PIECE[((sx >> 4) & 3) as usize] as usize;
            if let (Some(s), Some(d)) = (
                bl.get(src_at..src_at + 16),
                dst.get_mut(out_at + x as usize..out_at + x as usize + 16),
            ) {
                d.copy_from_slice(s);
            }
            x += 16;
        }
    }
    Ok(())
}
