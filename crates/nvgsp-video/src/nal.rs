//! Annex B NAL splitting and emulation-prevention removal.
//!
//! Port of `nvdec/h264_parse.c` lines 9-46 (`h264_next_nal`, `h264_unescape`)
//! and the HEVC NAL-header helpers of `nvdec/hevc_parse.h` lines 27-36.
//! `hevc_parse.c` reuses the H.264 splitter and unescaper
//! (`h264_next_nal` / `h264_unescape`), so both codecs share this module.

/// One NAL unit inside an Annex B buffer. `data` starts at the NAL header byte
/// and is still escaped (emulation prevention bytes kept), exactly like
/// `h264_nal` in the C code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Nal<'a> {
    pub data: &'a [u8],
    /// H.264: `data[0] & 0x1f`. HEVC: `(data[0] >> 1) & 0x3f`.
    pub nal_type: u8,
    /// H.264 `nal_ref_idc` (`(data[0] >> 5) & 3`). For HEVC this keeps the same
    /// expression so callers can share the type; HEVC never reads it.
    pub ref_idc: u8,
}

impl<'a> Nal<'a> {
    /// HEVC `nuh_layer_id` (C: `hevc_nal_layer`). `0` when `data` is shorter
    /// than 2 bytes; the C caller checks `size < 2` before calling.
    #[inline]
    pub fn hevc_layer(&self) -> u8 {
        let b0 = self.data.first().copied().unwrap_or(0);
        let b1 = self.data.get(1).copied().unwrap_or(0);
        ((b0 & 1) << 5) | (b1 >> 3)
    }

    /// HEVC `nuh_temporal_id_plus1 - 1` (C: `hevc_nal_tid`).
    #[inline]
    pub fn hevc_tid(&self) -> i32 {
        let b1 = self.data.get(1).copied().unwrap_or(0);
        (b1 & 7) as i32 - 1
    }
}

/// C: `h264_next_nal` — next NAL at or after `*pos`; `None` when none is left.
///
/// The search is byte-wise for `00 00 01`. Trailing zero bytes
/// (`trailing_zero_8bits`) are trimmed from the returned NAL. Empty NALs
/// (consecutive start codes) are skipped in a loop, matching the C code's
/// 0.180.12 fix for the recursive version's stack exhaustion.
pub fn next_nal<'a>(buf: &'a [u8], pos: &mut usize) -> Option<Nal<'a>> {
    let len = buf.len();
    loop {
        if *pos >= len {
            return None;
        }
        let mut i = *pos;
        while i + 3 <= len && !(buf[i] == 0 && buf[i + 1] == 0 && buf[i + 2] == 1) {
            i += 1;
        }
        if i + 3 > len {
            *pos = len;
            return None;
        }
        let start = i + 3;
        let mut end = start;
        while end + 3 <= len
            && !(buf[end] == 0 && buf[end + 1] == 0 && (buf[end + 2] == 1 || buf[end + 2] == 0))
        {
            end += 1;
        }
        if end + 3 > len {
            end = len;
        }
        let mut trimmed = end;
        while trimmed > start && buf[trimmed - 1] == 0 {
            trimmed -= 1;
        }
        *pos = end;
        if trimmed == start {
            continue;
        }
        let data = &buf[start..trimmed];
        return Some(Nal {
            data,
            nal_type: data[0] & 0x1f,
            ref_idc: (data[0] >> 5) & 3,
        });
    }
}

/// C: `h264_unescape` — remove `00 00 03` emulation prevention bytes.
///
/// Stops when `dst` is full (the C version does the same) and returns the
/// number of bytes written.
pub fn unescape_into(src: &[u8], dst: &mut [u8]) -> usize {
    let cap = dst.len();
    let mut o = 0usize;
    let mut zeros = 0u32;
    for &b in src {
        if o >= cap {
            break;
        }
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        dst[o] = b;
        o += 1;
        zeros = if b != 0 { 0 } else { zeros + 1 };
    }
    o
}

/// Length `unescape_into` would produce for `src` with unlimited capacity.
///
/// Used to detect the "NAL larger than the fixed RBSP buffer" case that the C
/// code silently truncates.
pub fn unescape_len(src: &[u8]) -> usize {
    let mut n = 0usize;
    let mut zeros = 0u32;
    for &b in src {
        if zeros >= 2 && b == 3 {
            zeros = 0;
            continue;
        }
        n += 1;
        zeros = if b != 0 { 0 } else { zeros + 1 };
    }
    n
}

// --- HEVC NAL type predicates (C: hevc_parse.h lines 30-36) -----------------

/// C: `hevc_is_irap`.
#[inline]
pub const fn hevc_is_irap(t: u8) -> bool {
    t >= 16 && t <= 23
}

/// C: `hevc_is_idr`.
#[inline]
pub const fn hevc_is_idr(t: u8) -> bool {
    t == crate::hevc::NAL_IDR_W_RADL || t == crate::hevc::NAL_IDR_N_LP
}

/// C: `hevc_is_bla`.
#[inline]
pub const fn hevc_is_bla(t: u8) -> bool {
    t >= 16 && t <= 18
}

/// C: `hevc_is_rasl`.
#[inline]
pub const fn hevc_is_rasl(t: u8) -> bool {
    t == crate::hevc::NAL_RASL_N || t == crate::hevc::NAL_RASL_R
}

/// C: `hevc_is_slice`.
#[inline]
pub const fn hevc_is_slice(t: u8) -> bool {
    t <= 9 || (t >= 16 && t <= 21)
}

/// C: `hevc_is_slnr` — sub-layer non-reference picture
/// (`TRAIL_N .. RSV_VCL_N14`, even types below 16).
#[inline]
pub const fn hevc_is_slnr(t: u8) -> bool {
    t < 16 && (t & 1) == 0
}
