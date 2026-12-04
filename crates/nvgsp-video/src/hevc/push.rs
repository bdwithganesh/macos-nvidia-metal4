//! NVDEC HEVC method stream (pushbuffer).
//!
//! Port of `nvdec/nvdec_hevc.c` lines 350-398 (`hdr`, `addr_ok`,
//! `nvdec_hevc_push`).

use crate::error::{Error, Result};
use crate::h264::push::hdr;
use crate::h264::stream::{NVDEC_IN_BITSTREAM, NVDEC_IN_SEM, NVDEC_IN_SETUP, NVDEC_IN_STATUS};
use crate::hevc::dpb::{NVDEC_HEVC_IN_SCALING, NVDEC_HEVC_IN_TILES, NVDEC_HEVC_SURFACES};
use crate::hevc::pic_setup::Layout;

/// Upper bound the C code reserves (`2 * 18 + 2 * (1 + 16) + 6`).
pub const PUSH_NEED: usize = 2 * 18 + 2 * (1 + NVDEC_HEVC_SURFACES) + 6;
/// Dwords actually written (16 method/value pairs, two surface runs, EXECUTE,
/// the semaphore pair and the SEMAPHORE_D release).
pub const PUSH_WORDS: usize = 2 * 16 + 2 * (1 + NVDEC_HEVC_SURFACES) + 2 + 4 + 2;

/// C: `nvdec_hevc_addrs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Addrs {
    pub in_va: u64,
    pub coloc_va: u64,
    pub filter_va: u64,
    /// `NVDEC_HEVC_MISC_BYTES` zeroed: history, intra top, SAO, slice info,
    /// scratch.
    pub misc_va: u64,
    pub surface_va: [u64; NVDEC_HEVC_SURFACES],
    pub subch: u32,
    pub obj_class: u32,
}

impl Default for Addrs {
    fn default() -> Self {
        Self {
            in_va: 0,
            coloc_va: 0,
            filter_va: 0,
            misc_va: 0,
            surface_va: [0; NVDEC_HEVC_SURFACES],
            subch: 0,
            obj_class: 0,
        }
    }
}

/// C: `nvdec_hevc_push`.
pub fn push(
    a: &Addrs,
    l: &Layout,
    picture_index: u32,
    fence: u32,
    out: &mut [u32],
) -> Result<usize> {
    use crate::h264::push::addr_ok;
    if out.len() < PUSH_NEED {
        return Err(Error::NoSpace);
    }
    if a.subch > 7
        || !addr_ok(a.in_va)
        || !addr_ok(a.coloc_va)
        || !addr_ok(a.filter_va)
        || !addr_ok(a.misc_va)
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
    macro_rules! m {
        ($mthd:expr, $v:expr) => {{
            w[n] = hdr(sc, $mthd, 1);
            w[n + 1] = $v;
            n += 2;
        }};
    }

    m!(0x000, a.obj_class); // SET_OBJECT
    m!(0x200, 7); // SET_APPLICATION_ID HEVC
    m!(0x400, 7 | (1u32 << 4) | (1u32 << 6)); // CONTROL: HEVC, GPTIMER, ERR_CONCEAL
    m!(0x40c, picture_index); // SET_PICTURE_INDEX
    m!(0x404, ((a.in_va + NVDEC_IN_SETUP as u64) >> 8) as u32); // DRV_PIC_SETUP
    m!(0x408, ((a.in_va + NVDEC_IN_BITSTREAM as u64) >> 8) as u32); // IN_BUF_BASE
    m!(0x424, ((a.in_va + NVDEC_IN_STATUS as u64) >> 8) as u32); // NVDEC_STATUS
    m!(
        0x580,
        ((a.in_va + NVDEC_HEVC_IN_SCALING as u64) >> 8) as u32
    ); // HEVC_SET_SCALING_LIST
    m!(0x584, ((a.in_va + NVDEC_HEVC_IN_TILES as u64) >> 8) as u32); // HEVC_SET_TILE_SIZES
    m!(0x588, (a.filter_va >> 8) as u32); // HEVC_SET_FILTER_BUFFER
    m!(0x414, (a.coloc_va >> 8) as u32); // COLOC_DATA
    // The next five each get their own zeroed 1 MiB inside the misc buffer.
    // Which of them the HEVC firmware reads is not known yet (live 0.180.191:
    // without them an IDR picture faulted NVDEC0 at VA 0).
    m!(0x418, (a.misc_va >> 8) as u32); // HISTORY
    m!(0x4c8, ((a.misc_va + (1u64 << 20)) >> 8) as u32); // INTRA_TOP_BUF
    m!(0x58c, ((a.misc_va + (2u64 << 20)) >> 8) as u32); // HEVC_SET_SAO_BUFFER
    m!(0x590, ((a.misc_va + (3u64 << 20)) >> 8) as u32); // HEVC_SET_SLICE_INFO_BUFFER
    m!(0x4b8, ((a.misc_va + (4u64 << 20)) >> 8) as u32); // PIC_SCRATCH_BUF

    w[n] = hdr(sc, 0x430, NVDEC_HEVC_SURFACES as u32); // PICTURE_LUMA_OFFSET0..15
    n += 1;
    for i in 0..NVDEC_HEVC_SURFACES {
        w[n] = (a.surface_va[i] >> 8) as u32;
        n += 1;
    }
    w[n] = hdr(sc, 0x474, NVDEC_HEVC_SURFACES as u32); // PICTURE_CHROMA_OFFSET0..15
    n += 1;
    for i in 0..NVDEC_HEVC_SURFACES {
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
