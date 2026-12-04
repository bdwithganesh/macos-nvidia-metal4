//! NVDEC H.264 method stream (pushbuffer).
//!
//! Port of `nvdec/nvdec_h264.c` lines 636-680 (`hdr`, `addr_ok`,
//! `nvdec_h264_push`). Method numbers are the NVC9B0 falcon/decoder methods the
//! C driver uses; the port keeps the same order, the same addresses (`VA >> 8`)
//! and the same trailing engine semaphore release.

use crate::error::{Error, Result};
use crate::h264::dpb::NVDEC_H264_SURFACES;
use crate::h264::pic_setup::Layout;
use crate::h264::stream::{
    NVDEC_IN_BITSTREAM, NVDEC_IN_SEM, NVDEC_IN_SETUP, NVDEC_IN_SLICES, NVDEC_IN_STATUS,
};

/// Number of dwords `push` writes (`2 + 2*10 + 2*18 + 8` in the C `need`).
pub const PUSH_WORDS: usize = 2 + 2 * 10 + 2 * 18 + 8;

/// C: `nvdec_h264_addrs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Addrs {
    pub in_va: u64,
    pub coloc_va: u64,
    pub mbhist_va: u64,
    pub history_va: u64,
    /// Luma plane; chroma = `+ layout.luma_bytes`.
    pub surface_va: [u64; NVDEC_H264_SURFACES],
    pub subch: u32,
    pub obj_class: u32,
}

impl Default for Addrs {
    fn default() -> Self {
        Self {
            in_va: 0,
            coloc_va: 0,
            mbhist_va: 0,
            history_va: 0,
            surface_va: [0; NVDEC_H264_SURFACES],
            subch: 0,
            obj_class: 0,
        }
    }
}

/// C: `hdr` — incrementing method header (`SEC_OP INC_METHOD 1 << 29`).
#[inline]
pub const fn hdr(subch: u32, mthd: u32, count: u32) -> u32 {
    (1u32 << 29) | (count << 16) | (subch << 13) | (mthd >> 2)
}

/// C: `addr_ok` — 256-byte aligned and below 40 bits.
#[inline]
pub const fn addr_ok(va: u64) -> bool {
    (va & 0xff) == 0 && va < (1u64 << 40)
}

/// C: `nvdec_h264_push`.
///
/// Writes `PUSH_WORDS` dwords: SET_OBJECT, application/codec, picture index,
/// the buffer addresses, the 17 luma and 17 chroma surface offsets, EXECUTE and
/// the engine semaphore release of `fence` at `in_va + NVDEC_IN_SEM`.
pub fn push(
    a: &Addrs,
    l: &Layout,
    picture_index: u32,
    fence: u32,
    out: &mut [u32],
) -> Result<usize> {
    if out.len() < PUSH_WORDS {
        return Err(Error::NoSpace);
    }
    if a.subch > 7
        || !addr_ok(a.in_va)
        || !addr_ok(a.coloc_va)
        || !addr_ok(a.mbhist_va)
        || !addr_ok(a.history_va)
        || (l.luma_bytes & 0xff) != 0
    {
        return Err(Error::Param);
    }
    for &surf in a.surface_va.iter() {
        if !addr_ok(surf) || !addr_ok(surf.wrapping_add(l.luma_bytes as u64)) {
            return Err(Error::Param);
        }
    }

    let mut w = [0u32; PUSH_WORDS];
    let mut n = 0usize;
    let sc = a.subch;
    // `M(mthd, v)` = hdr(sc, mthd, 1), v
    macro_rules! m {
        ($mthd:expr, $v:expr) => {{
            w[n] = hdr(sc, $mthd, 1);
            w[n + 1] = $v;
            n += 2;
        }};
    }

    m!(0x000, a.obj_class); // SET_OBJECT
    m!(0x200, 3); // SET_APPLICATION_ID H264
    m!(0x400, 3 | (1u32 << 4) | (1u32 << 6)); // CONTROL: H264, GPTIMER, ERR_CONCEAL
    m!(0x40c, picture_index); // SET_PICTURE_INDEX
    m!(0x404, ((a.in_va + NVDEC_IN_SETUP as u64) >> 8) as u32); // DRV_PIC_SETUP
    m!(0x408, ((a.in_va + NVDEC_IN_BITSTREAM as u64) >> 8) as u32);
    m!(0x410, ((a.in_va + NVDEC_IN_SLICES as u64) >> 8) as u32);
    m!(0x424, ((a.in_va + NVDEC_IN_STATUS as u64) >> 8) as u32);
    m!(0x414, (a.coloc_va >> 8) as u32); // COLOC_DATA
    m!(0x500, (a.mbhist_va >> 8) as u32); // H264 MBHIST
    m!(0x418, (a.history_va >> 8) as u32); // HISTORY

    w[n] = hdr(sc, 0x430, NVDEC_H264_SURFACES as u32); // PICTURE_LUMA_OFFSET0..16
    n += 1;
    for i in 0..NVDEC_H264_SURFACES {
        w[n] = (a.surface_va[i] >> 8) as u32;
        n += 1;
    }
    w[n] = hdr(sc, 0x474, NVDEC_H264_SURFACES as u32); // PICTURE_CHROMA_OFFSET0..16
    n += 1;
    for i in 0..NVDEC_H264_SURFACES {
        w[n] = ((a.surface_va[i] + l.luma_bytes as u64) >> 8) as u32;
        n += 1;
    }
    m!(0x300, 1u32 << 8); // EXECUTE, AWAKEN
    let sem = a.in_va + NVDEC_IN_SEM as u64;
    w[n] = hdr(sc, 0x240, 3); // SEMAPHORE_A/B/C
    w[n + 1] = (sem >> 32) as u32 & 0xff;
    w[n + 2] = sem as u32;
    w[n + 3] = fence;
    n += 4;
    m!(0x304, 0); // SEMAPHORE_D release

    debug_assert_eq!(n, PUSH_WORDS);
    out[..n].copy_from_slice(&w[..n]);
    Ok(n)
}
