//! Method-stream encoding for the copy engine and GR compute, plus QMD
//! construction.
//!
//! Source: `NVMTLDriver/NVMTLGsp.m`
//!
//! * method header — G:25, 40-42
//! * CE constants — G:44-49
//! * `nvCeCopy` — G:1589-1619
//! * `nvCeCopy2DBL` — G:1621-1650
//! * `nvCeCopyBLRegion` — G:1652-1679
//! * `nvCeCopySurf` — G:1681-1735
//! * `nvCeFill` — G:2420-2466
//! * `buildQmd` — G:1809-1823
//! * `qmdShared` — G:1826-1849
//! * `nvGrLaunch` method stream — G:1925-1953
//! * register-file launch guard — G:2321-2330
//! * batch fit rules — G:2338-2350
//!
//! Only the encoding is here. `ceSubmit`, `execSegments`, fences, the staging
//! object and every `MTLBuffer`/IOSurface lookup stay on the shim side; the
//! functions return the exact words the C would have written to the push
//! area.

use core::fmt;

/// CE subchannel used for copy methods (`NVGSP_CE_SUBCH`, G:34). Never 0:
/// the kext's fence tail owns subchannel 0.
pub const CE_SUBCH: u32 = 4;
/// GR compute subchannel (`mthd(1, ...)` at G:1927-1953).
pub const GR_SUBCH: u32 = 1;
/// 3D subchannel (`M3` at G:2629).
pub const GR3D_SUBCH: u32 = 0;

/// `B5_OFF_IN_UP` (G:45).
pub const B5_OFF_IN_UP: u32 = 0x400;
/// `B5_LINE_LEN` (G:46).
pub const B5_LINE_LEN: u32 = 0x418;
/// `B5_LAUNCH` (G:47).
pub const B5_LAUNCH: u32 = 0x300;
/// `B5_PITCH_IN` (G:2420).
pub const B5_PITCH_IN: u32 = 0x410;
/// `B5_REMAP_CONST_A` (G:2421).
pub const B5_REMAP_CONST_A: u32 = 0x700;
/// `B5_REMAP_COMPONENTS` (G:2422).
pub const B5_REMAP_COMPONENTS: u32 = 0x708;
/// `B5_REMAP_ALL_CONST_A_4B` (G:2423): `0x4444 | (3 << 16)`.
pub const B5_REMAP_ALL_CONST_A_4B: u32 = 0x4444 | (3 << 16);
/// `B5_LAUNCH_PITCH_COPY` (G:48):
/// `PIPELINED|MULTI|FLUSH|PITCH|PITCH` = `0x385`.
pub const B5_LAUNCH_PITCH_COPY: u32 = 0x001 | 0x200 | 0x004 | 0x080 | 0x100;
/// `CE_CHUNK` = 128 KiB (G:49).
pub const CE_CHUNK: u64 = 1 << 17;
/// Fill's `maxDim` (G:2436).
pub const CE_MAX_DIM: u64 = 1 << 15;
/// `NVGSP_STAGE_PUSH_MAX / 4` = 32768 words (G:19-20, G:1604).
pub const CE_PUSH_WORDS: u32 = (128 << 10) / 4;
/// Fill launch flags without the multi-line bit (G:2456).
pub const CE_FILL_FLAGS: u32 = 0x001 | 0x004 | 0x080 | 0x100 | 0x400;
/// Multi-line bit in a CE launch word (G:2456).
pub const CE_LAUNCH_MULTI_LINE: u32 = 0x200;
/// Source-pitch bit in a CE launch word (G:1646, 1733).
pub const CE_LAUNCH_SRC_PITCH: u32 = 0x080;
/// Destination-pitch bit in a CE launch word (G:1646, 1733).
pub const CE_LAUNCH_DST_PITCH: u32 = 0x100;
/// `SET_OBJECT` class for `AMPERE_DMA_COPY_B` (G:1568).
pub const CE_SET_OBJECT_CLASS: u32 = 0xC7B5;
/// `SET_OBJECT` class for compute `ADA_COMPUTE_A` (G:1927).
pub const GR_SET_OBJECT_CLASS: u32 = 0xC9C0;
/// `SET_OBJECT` class for 3D `ADA_A` (G:2645).
pub const GR3D_SET_OBJECT_CLASS: u32 = 0xC997;

/// `QMD` dword count: 256 bytes.
pub const QMD_WORDS: usize = 64;
/// `NVB_BYTES` default 4 MiB (G:2004).
pub const NVB_BYTES: u64 = 4 << 20;
/// `NVB_PUSH_MAX` default 512 KiB (G:2004).
pub const NVB_PUSH_MAX: u64 = 512 << 10;
/// Code slot size in the staging object (G:21, 1905).
pub const GR_CODE_SLOT_BYTES: u64 = 0x10000;
/// Zero pad the launch path puts after the SASS (G:1909).
pub const GR_CODE_PAD_BYTES: u64 = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MethodError {
    /// A zero-byte or zero-dimension request; the C returns false before
    /// writing anything (`!bytes`, `!widthBytes || !height`).
    Empty,
    /// A CE stream cannot fit even one chunk at the supplied capacity.
    CapacityTooSmall { needed: u32, cap: u32 },
    /// More push constants than the 1 KiB block (`npush > 256`, G:1914,
    /// 2342).
    PushTooLarge { words: u32 },
    /// A launch the C refuses before submitting. The string is the exact
    /// `nvGrWhy` value.
    Refused(&'static str),
}

impl fmt::Display for MethodError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MethodError::Empty => write!(f, "empty copy or fill request"),
            MethodError::CapacityTooSmall { needed, cap } => {
                write!(
                    f,
                    "push capacity {cap} words is below the {needed}-word chunk"
                )
            }
            MethodError::PushTooLarge { words } => {
                write!(f, "push block of {words} words over 1 KiB")
            }
            MethodError::Refused(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for MethodError {}

/// Generic method header: `(opcode << 29) | (count << 16) | (sub << 13) |
/// (method >> 2)`.
///
/// `mthd` is opcode 1 (G:40-42); `IMMD` in a compute stream is opcode 4,
/// subchannel 1 (G:1946-1953); `M3` in a 3D stream is opcode 2, subchannel 0
/// (G:2629).
#[inline]
pub const fn method_header(opcode: u32, sub: u32, method: u32, count: u32) -> u32 {
    ((opcode & 7) << 29) | ((count & 0x1fff) << 16) | ((sub & 7) << 13) | ((method >> 2) & 0xfff)
}

/// `mthd(sub, m, count)` (G:40-42).
#[inline]
pub const fn mthd(sub: u32, method: u32, count: u32) -> u32 {
    method_header(1, sub, method, count)
}

/// Compute-stream immediate, opcode 4 / subchannel 1 (`IMMD`, G:1946-1953).
#[inline]
pub const fn immd_gr(method: u32, count: u32) -> u32 {
    method_header(4, 1, method, count)
}

/// 3D-stream immediate, `mthd(0, ...)` (`M3`, G:2629): opcode 1, subchannel 0.
#[inline]
pub const fn immd_3d(method: u32, count: u32) -> u32 {
    method_header(1, 0, method, count)
}

/// `mthd(CE_SUBCH, 0, 1)` + `CE_SET_OBJECT_CLASS`, the two words a native615
/// CE stream gets prepended (`NVMTLGsp.m:1568`).
pub fn ce_set_object() -> [u32; 2] {
    [mthd(CE_SUBCH, 0, 1), CE_SET_OBJECT_CLASS]
}

/// One CE copy chunk request. `bytes` is chunked at [`CE_CHUNK`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CeCopy {
    pub src: u64,
    pub dst: u64,
    pub bytes: u64,
}

/// `nvCeCopy` (G:1591-1619): 10 words per 128 KiB chunk.
///
/// Returns one word vector per `ceSubmit` — the C submits and restarts when
/// the push area would overflow. With the default capacity and a copy up to
/// ~426 MiB there is exactly one submission.
pub fn ce_copy(req: CeCopy, cap_words: u32) -> Result<Vec<Vec<u32>>, MethodError> {
    if req.bytes == 0 {
        return Err(MethodError::Empty);
    }
    if cap_words < 12 {
        return Err(MethodError::CapacityTooSmall {
            needed: 12,
            cap: cap_words,
        });
    }
    let mut out = Vec::new();
    let mut stream = Vec::new();
    let mut s = req.src;
    let mut d = req.dst;
    let mut left = req.bytes;
    while left != 0 {
        if stream.len() as u32 + 12 > cap_words {
            out.push(std::mem::take(&mut stream));
        }
        let n = left.min(CE_CHUNK) as u32;
        stream.push(mthd(CE_SUBCH, B5_OFF_IN_UP, 4));
        stream.push((s >> 32) as u32);
        stream.push(s as u32);
        stream.push((d >> 32) as u32);
        stream.push(d as u32);
        stream.push(mthd(CE_SUBCH, B5_LINE_LEN, 2));
        stream.push(n);
        stream.push(1);
        stream.push(mthd(CE_SUBCH, B5_LAUNCH, 1));
        stream.push(B5_LAUNCH_PITCH_COPY);
        s += u64::from(n);
        d += u64::from(n);
        left -= u64::from(n);
    }
    out.push(stream);
    Ok(out)
}

/// Tail bytes of a fill that are not a whole dword. The C fills the pattern
/// word (`gCpu + NVGSP_STAGE_PATTERN`) and copies 1..3 bytes with
/// `nvCeCopy` (G:2460-2464).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CeFillTail {
    /// Offset from the fill destination.
    pub offset: u64,
    pub bytes: u64,
}

/// `nvCeFill` (G:2424-2466).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CeFillPlan {
    /// One vector per submission; each starts with the remap preamble.
    pub streams: Vec<Vec<u32>>,
    /// Non-dword tail, handled by a pattern-word copy.
    pub tail: Option<CeFillTail>,
}

/// Build the CE fill method stream. `bytes` are filled with the little-endian
/// byte pattern of `value` (G:2432, 2457).
pub fn ce_fill(
    dst: u64,
    bytes: u64,
    value: u32,
    cap_words: u32,
) -> Result<CeFillPlan, MethodError> {
    if bytes == 0 {
        return Err(MethodError::Empty);
    }
    if cap_words < 16 {
        return Err(MethodError::CapacityTooSmall {
            needed: 16,
            cap: cap_words,
        });
    }
    let mut streams: Vec<Vec<u32>> = Vec::new();
    let mut stream: Vec<u32> = Vec::new();
    let mut d = dst;
    let mut left = bytes & !3u64;
    let pitch = (CE_MAX_DIM * 4) as u32;
    while left != 0 {
        if !stream.is_empty() && stream.len() as u32 + 16 > cap_words {
            streams.push(std::mem::take(&mut stream));
        }
        if stream.is_empty() {
            stream.push(mthd(CE_SUBCH, B5_REMAP_CONST_A, 1));
            stream.push(value);
            stream.push(mthd(CE_SUBCH, B5_REMAP_COMPONENTS, 1));
            stream.push(B5_REMAP_ALL_CONST_A_4B);
            stream.push(mthd(CE_SUBCH, B5_PITCH_IN, 2));
            stream.push(pitch);
            stream.push(pitch);
        }
        let (width, height) = if left >= CE_MAX_DIM * CE_MAX_DIM * 4 {
            (CE_MAX_DIM, CE_MAX_DIM)
        } else if left >= CE_MAX_DIM * 4 {
            (CE_MAX_DIM, left / (CE_MAX_DIM * 4))
        } else {
            (left / 4, 1)
        };
        stream.push(mthd(CE_SUBCH, 0x408, 2));
        stream.push((d >> 32) as u32);
        stream.push(d as u32);
        stream.push(mthd(CE_SUBCH, B5_LINE_LEN, 2));
        stream.push(width as u32);
        stream.push(height as u32);
        stream.push(mthd(CE_SUBCH, B5_LAUNCH, 1));
        stream.push(CE_FILL_FLAGS | if height > 1 { CE_LAUNCH_MULTI_LINE } else { 0 });
        let done = width * height * 4;
        d += done;
        left -= done;
    }
    if !stream.is_empty() {
        streams.push(stream);
    }
    Ok(CeFillPlan {
        streams,
        tail: if bytes & 3 != 0 {
            Some(CeFillTail {
                offset: bytes & !3,
                bytes: bytes & 3,
            })
        } else {
            None
        },
    })
}

/// `nvCeCopy2DBL` (G:1621-1650): linear pitch surface <-> one block-linear
/// surface with `bh` block-height log2 (1 GOB wide, 8-row GOBs).
#[allow(clippy::too_many_arguments)]
pub fn ce_copy_2d_bl(
    to_bl: bool,
    pitch_va: u64,
    pitch: u32,
    bl_va: u64,
    bl_width_bytes: u32,
    block_height_log2: u32,
    width_bytes: u32,
    height: u32,
) -> Result<Vec<u32>, MethodError> {
    if width_bytes == 0 || height == 0 {
        return Err(MethodError::Empty);
    }
    let blk = ((block_height_log2 & 15) << 4) | (1 << 12);
    let s = if to_bl { pitch_va } else { bl_va };
    let d = if to_bl { bl_va } else { pitch_va };
    let mut w = Vec::with_capacity(20);
    w.push(mthd(CE_SUBCH, if to_bl { 0x70c } else { 0x728 }, 6));
    w.extend([blk, bl_width_bytes, height, 1, 0, 0]);
    w.push(mthd(CE_SUBCH, B5_OFF_IN_UP, 4));
    w.extend([(s >> 32) as u32, s as u32, (d >> 32) as u32, d as u32]);
    w.push(mthd(CE_SUBCH, B5_PITCH_IN, 4));
    w.extend([
        if to_bl { pitch } else { 0 },
        if to_bl { 0 } else { pitch },
        width_bytes,
        height,
    ]);
    w.push(mthd(CE_SUBCH, B5_LAUNCH, 1));
    w.push(
        0x2 | 0x4
            | 0x200
            | if to_bl {
                CE_LAUNCH_SRC_PITCH
            } else {
                CE_LAUNCH_DST_PITCH
            },
    );
    Ok(w)
}

/// `NVCeSurf` (G:228-234): one side of a copy-engine copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CeSurf {
    pub va: u64,
    pub bl: bool,
    pub pitch: u32,
    pub row_bytes: u32,
    pub rows: u32,
    pub depth: u32,
    pub ylog: u32,
    pub zlog: u32,
    pub x_bytes: u32,
    pub y: u32,
    pub z: u32,
}

/// `nvCeCopyBLRegion` (G:1652-1679): a region of a block-linear level /
/// slice, with an explicit origin.
#[allow(clippy::too_many_arguments)]
pub fn ce_copy_bl_region(
    to_bl: bool,
    lin_va: u64,
    lin_pitch: u32,
    bl_base: u64,
    bl_row_bytes: u32,
    bl_rows: u32,
    bl_depth: u32,
    ylog: u32,
    zlog: u32,
    x_bytes: u32,
    y: u32,
    z: u32,
    width_bytes: u32,
    height: u32,
) -> Result<Vec<u32>, MethodError> {
    if width_bytes == 0 || height == 0 {
        return Err(MethodError::Empty);
    }
    let s = if to_bl { lin_va } else { bl_base };
    let d = if to_bl { bl_base } else { lin_va };
    let blk = ((ylog & 15) << 4) | ((zlog & 15) << 8) | (1 << 12);
    let mut w = Vec::with_capacity(21);
    w.push(mthd(CE_SUBCH, if to_bl { 0x70c } else { 0x728 }, 6));
    w.extend([
        blk,
        bl_row_bytes,
        bl_rows,
        bl_depth,
        z,
        (x_bytes & 0xffff) | (y << 16),
    ]);
    w.push(mthd(CE_SUBCH, B5_OFF_IN_UP, 4));
    w.extend([(s >> 32) as u32, s as u32, (d >> 32) as u32, d as u32]);
    w.push(mthd(CE_SUBCH, B5_PITCH_IN, 4));
    w.extend([
        if to_bl { lin_pitch } else { 0 },
        if to_bl { 0 } else { lin_pitch },
        width_bytes,
        height,
    ]);
    w.push(mthd(CE_SUBCH, B5_LAUNCH, 1));
    w.push(
        0x2 | 0x4
            | 0x200
            | if to_bl {
                CE_LAUNCH_SRC_PITCH
            } else {
                CE_LAUNCH_DST_PITCH
            },
    );
    Ok(w)
}

/// `nvCeCopySurf` (G:1681-1735), engine path only: destination's block-linear
/// descriptor first (`0x70c`), then the source's (`0x728`), each only when
/// that side is block-linear.
pub fn ce_copy_surf(
    src: &CeSurf,
    dst: &CeSurf,
    width_bytes: u32,
    height: u32,
) -> Result<Vec<u32>, MethodError> {
    if width_bytes == 0 || height == 0 {
        return Err(MethodError::Empty);
    }
    let mut w = Vec::with_capacity(24);
    for (k, f) in [dst, src].into_iter().enumerate() {
        if !f.bl {
            continue;
        }
        w.push(mthd(CE_SUBCH, if k == 0 { 0x70c } else { 0x728 }, 6));
        w.extend([
            ((f.ylog & 15) << 4) | ((f.zlog & 15) << 8) | (1 << 12),
            f.row_bytes,
            f.rows,
            f.depth,
            f.z,
            (f.x_bytes & 0xffff) | (f.y << 16),
        ]);
    }
    w.push(mthd(CE_SUBCH, B5_OFF_IN_UP, 4));
    w.extend([
        (src.va >> 32) as u32,
        src.va as u32,
        (dst.va >> 32) as u32,
        dst.va as u32,
    ]);
    w.push(mthd(CE_SUBCH, B5_PITCH_IN, 4));
    w.extend([
        if src.bl { 0 } else { src.pitch },
        if dst.bl { 0 } else { dst.pitch },
        width_bytes,
        height,
    ]);
    w.push(mthd(CE_SUBCH, B5_LAUNCH, 1));
    w.push(
        0x2 | 0x4
            | 0x200
            | if src.bl { 0 } else { CE_LAUNCH_SRC_PITCH }
            | if dst.bl { 0 } else { CE_LAUNCH_DST_PITCH },
    );
    Ok(w)
}

/// Scratch (`SET_SHADER_LOCAL_MEMORY_*`) binding for a compute launch
/// (G:1931-1935). `per_tpc` is the per-TPC byte size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlmBinding {
    pub va: u64,
    pub per_tpc: u64,
}

/// Texture header / sampler pool window (G:1936-1949).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TexPool {
    pub tic_va: u64,
    pub tic_max: u32,
    pub tsc_va: u64,
    pub tsc_max: u32,
}

/// One-shot compute launch stream, exactly `nvGrLaunch` G:1926-1953.
///
/// The final word is the `IMMD(0x2C0, 3)` header. The C does **not** append
/// the three payload dwords the count field declares; the stream ends there
/// and the byte count submitted is the word count built here. See
/// `docs/PORT-nvmtl-core.md` §Unresolved.
pub fn compute_launch_stream(
    qmd_va: u64,
    slm: Option<SlmBinding>,
    pool: Option<TexPool>,
) -> Vec<u32> {
    let mut w = Vec::with_capacity(40);
    w.push(mthd(GR_SUBCH, 0x0, 1));
    w.push(GR_SET_OBJECT_CLASS);
    w.push(mthd(GR_SUBCH, 0x2A0, 2));
    w.extend([0, 0xFE00_0000]);
    w.push(mthd(GR_SUBCH, 0x7B0, 2));
    w.extend([0, 0xFF00_0000]);
    w.push(mthd(GR_SUBCH, 0x21C, 1));
    w.push(0x1011);
    if let Some(s) = slm {
        w.push(mthd(GR_SUBCH, 0x790, 2));
        w.extend([(s.va >> 32) as u32, s.va as u32]);
        w.push(mthd(GR_SUBCH, 0x2E4, 3));
        w.extend([(s.per_tpc >> 32) as u32, s.per_tpc as u32, 0xff]);
    }
    if let Some(p) = pool {
        w.push(mthd(GR_SUBCH, 0x1574, 3));
        w.extend([(p.tic_va >> 32) as u32, p.tic_va as u32, p.tic_max]);
        w.push(mthd(GR_SUBCH, 0x155C, 3));
        w.extend([(p.tsc_va >> 32) as u32, p.tsc_va as u32, p.tsc_max]);
        w.push(immd_gr(0x244, 0));
        w.push(immd_gr(0x1424, 0));
        w.push(immd_gr(0x1288, 0));
    }
    w.push(immd_gr(0x298, 0));
    w.push(mthd(GR_SUBCH, 0x2B4, 1));
    w.push((qmd_va >> 8) as u32);
    w.push(immd_gr(0x2C0, 3));
    w
}

/// `qset` (G:1738-1743): write bits `lo..=hi` of a little-endian word array.
/// Bit 0 is the LSB of word 0.
pub fn qset(words: &mut [u32], hi: u32, lo: u32, value: u64) {
    for b in lo..=hi {
        let mask = 1u32 << (b % 32);
        if (value >> (b - lo)) & 1 != 0 {
            words[(b / 32) as usize] |= mask;
        } else {
            words[(b / 32) as usize] &= !mask;
        }
    }
}

/// `buildQmd` (G:1809-1823). 256 bytes of QMD version `v03_00`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Qmd {
    pub words: [u32; QMD_WORDS],
}

impl Default for Qmd {
    fn default() -> Self {
        Self {
            words: [0; QMD_WORDS],
        }
    }
}

/// Layout fields of the QMD; offsets are bit positions, copied from
/// `buildQmd` / `qmdShared`.
pub const QMD_VERSION_HI: u32 = 583;
pub const QMD_VERSION_LO: u32 = 580;
pub const QMD_QMD_VERSION_VALUE: u64 = 3;
pub const QMD_SM_GLOBAL_CACHING_BIT: u32 = 134;
pub const QMD_API_VISIBLE_CALL_LIMIT_BIT: u32 = 378;
pub const QMD_GRID0: (u32, u32) = (415, 384);
pub const QMD_GRID1: (u32, u32) = (431, 416);
pub const QMD_GRID2: (u32, u32) = (463, 448);
pub const QMD_BLOCK0: (u32, u32) = (607, 592);
pub const QMD_BLOCK1: (u32, u32) = (623, 608);
pub const QMD_BLOCK2: (u32, u32) = (639, 624);
pub const QMD_PROG_LO: (u32, u32) = (1567, 1536);
pub const QMD_PROG_HI: (u32, u32) = (1584, 1568);
pub const QMD_REGS: (u32, u32) = (656, 648);
pub const QMD_SMEM_CFG1: (u32, u32) = (567, 562);
pub const QMD_SMEM_CFG2: (u32, u32) = (662, 657);
pub const QMD_SMEM_CFG3: (u32, u32) = (574, 569);
pub const QMD_CB0_VALID_BIT: u32 = 640;
pub const QMD_CB0_LO: (u32, u32) = (1055, 1024);
pub const QMD_CB0_HI: (u32, u32) = (1072, 1056);
pub const QMD_CB0_SIZE: (u32, u32) = (1087, 1075);
pub const QMD_SMEM_SIZE: (u32, u32) = (561, 544);
pub const QMD_SMEM_FIT1: (u32, u32) = (567, 562);
pub const QMD_SMEM_FITN: (u32, u32) = (662, 657);
pub const QMD_SMEM_FIT3: (u32, u32) = (574, 569);
pub const QMD_BARRIERS: (u32, u32) = (767, 763);
pub const QMD_SLM_SIZE: (u32, u32) = (759, 736);

/// `buildQmd` (G:1809-1823).
pub fn build_qmd(
    prog: u64,
    cb0: u64,
    cb0_bytes: u32,
    grid: [u32; 3],
    block: [u32; 3],
    regs: u32,
) -> Qmd {
    let mut q = Qmd::default();
    let w = &mut q.words;
    qset(w, QMD_VERSION_HI, QMD_VERSION_LO, QMD_QMD_VERSION_VALUE);
    qset(
        w,
        QMD_API_VISIBLE_CALL_LIMIT_BIT,
        QMD_API_VISIBLE_CALL_LIMIT_BIT,
        1,
    );
    qset(w, QMD_SM_GLOBAL_CACHING_BIT, QMD_SM_GLOBAL_CACHING_BIT, 1);
    qset(w, QMD_GRID0.0, QMD_GRID0.1, u64::from(grid[0]));
    qset(w, QMD_GRID1.0, QMD_GRID1.1, u64::from(grid[1]));
    qset(w, QMD_GRID2.0, QMD_GRID2.1, u64::from(grid[2]));
    qset(w, QMD_BLOCK0.0, QMD_BLOCK0.1, u64::from(block[0]));
    qset(w, QMD_BLOCK1.0, QMD_BLOCK1.1, u64::from(block[1]));
    qset(w, QMD_BLOCK2.0, QMD_BLOCK2.1, u64::from(block[2]));
    qset(w, QMD_PROG_LO.0, QMD_PROG_LO.1, prog & 0xffff_ffff);
    qset(w, QMD_PROG_HI.0, QMD_PROG_HI.1, prog >> 32);
    qset(w, QMD_REGS.0, QMD_REGS.1, u64::from(regs));
    // The three shared-memory fields get provisional values; qmdShared
    // overwrites them (G:1819 and G:1842-1845).
    qset(w, QMD_SMEM_CFG1.0, QMD_SMEM_CFG1.1, 1);
    qset(w, QMD_SMEM_CFG2.0, QMD_SMEM_CFG2.1, 1);
    qset(w, QMD_SMEM_CFG3.0, QMD_SMEM_CFG3.1, 26);
    qset(w, QMD_CB0_VALID_BIT, QMD_CB0_VALID_BIT, 1);
    qset(w, QMD_CB0_LO.0, QMD_CB0_LO.1, cb0 & 0xffff_ffff);
    qset(w, QMD_CB0_HI.0, QMD_CB0_HI.1, cb0 >> 32);
    qset(
        w,
        QMD_CB0_SIZE.0,
        QMD_CB0_SIZE.1,
        u64::from(((cb0_bytes + 15) & !15) >> 4),
    );
    q
}

/// `kb[]` of `qmdShared` (G:1828).
pub const QMD_SMEM_TABLE: [u32; 6] = [0, 8, 16, 32, 64, 100];

/// `qmdShared` (G:1826-1849): rounded shared memory, the two fit heights, the
/// barrier count and the scratch size.
pub fn qmd_shared(qmd: &mut Qmd, smem: u32, block: [u32; 3], barriers: u32, slm: u32) {
    let w = &mut qmd.words;
    let sm_aligned = (u64::from(smem) + 255) & !255u64;
    let mut sm = sm_aligned as u32;
    // 2 KiB slack per CTA (G:1830-1833).
    if sm != 0 && sm_aligned < MAX_CTA {
        sm = if sm_aligned + 2048 < MAX_CTA {
            (sm_aligned + 2048) as u32
        } else {
            MAX_CTA as u32
        };
    }
    let threads = u64::from(block[0])
        .saturating_mul(u64::from(block[1]))
        .saturating_mul(u64::from(block[2]));
    let warps = threads.div_ceil(32);
    let mut wgs = 48 / warps.max(1);
    let mut fit1 = 100u32;
    let mut fitn = 100u32;
    if sm != 0 && wgs > 100 * 1024 / u64::from(sm) {
        wgs = 100 * 1024 / u64::from(sm);
    }
    for i in (0..QMD_SMEM_TABLE.len()).rev() {
        let kb = u64::from(QMD_SMEM_TABLE[i]) * 1024;
        if kb >= u64::from(sm) {
            fit1 = QMD_SMEM_TABLE[i];
        }
        if kb >= u64::from(sm) * wgs {
            fitn = QMD_SMEM_TABLE[i];
        }
    }
    qset(w, QMD_SMEM_SIZE.0, QMD_SMEM_SIZE.1, u64::from(sm));
    qset(w, QMD_SMEM_FIT1.0, QMD_SMEM_FIT1.1, u64::from(fit1 / 4 + 1));
    qset(w, QMD_SMEM_FITN.0, QMD_SMEM_FITN.1, u64::from(fitn / 4 + 1));
    qset(w, QMD_SMEM_FIT3.0, QMD_SMEM_FIT3.1, 100 / 4 + 1);
    qset(w, QMD_BARRIERS.0, QMD_BARRIERS.1, u64::from(barriers));
    qset(
        w,
        QMD_SLM_SIZE.0,
        QMD_SLM_SIZE.1,
        u64::from((slm + 15) & !15),
    );
}

use crate::limits::MAX_SHARED_MEMORY_PER_CTA as MAX_CTA;

/// Compute buffer size for the push constants: `cbw = (npush + 3) & ~3`,
/// minimum 4 dwords (G:1916-1917, 2398-2399), in bytes.
pub fn cb0_bytes(npush: u32) -> Result<u32, MethodError> {
    if npush > 256 {
        return Err(MethodError::PushTooLarge { words: npush });
    }
    let cbw = ((npush + 3) & !3).max(4);
    Ok(cbw * 4)
}

/// Register-file guard from `grQueue` (G:2321-2330): the SM cannot hold the
/// block, so the launch would hang the channel.
pub fn sm_register_file_ok(block: [u32; 3], regs: u32) -> bool {
    if block[0] == 0 || block[1] == 0 || block[2] == 0 {
        return true;
    }
    let threads = u64::from(block[0]) * u64::from(block[1]) * u64::from(block[2]);
    let warps = threads.div_ceil(32);
    let r = u64::from((regs + 7) & !7u32);
    threads <= 1024 && warps * 32 * r <= 65536
}

/// `nvGrLaunch`'s one-shot code-slot rule (G:1905): code plus the 1 KiB pad
/// must fit the 64 KiB slot, else the batch path is used.
pub fn code_fits_slot(code_words: u32) -> bool {
    u64::from(code_words) * 4 + GR_CODE_PAD_BYTES <= GR_CODE_SLOT_BYTES
}

/// `grQueue`'s batch-area rule (G:2339): code + 1 KiB pad + 256 + 8 KiB must
/// fit after the push area.
pub fn code_fits_batch(code_words: u32, nvb_bytes: u64, nvb_push_max: u64) -> bool {
    code_words != 0
        && u64::from(code_words) * 4 + 1024 + 256 + 8192 <= nvb_bytes.saturating_sub(nvb_push_max)
}

/// The batch cursor room check (G:2349): `gBPush + 64 > push_max/4`.
pub fn batch_push_room(push_cursor_words: u32, nvb_push_max: u64) -> bool {
    u64::from(push_cursor_words) + 64 <= nvb_push_max / 4
}

/// `nvGrLaunch` refusal order that does not need device state:
/// no code (G:1901), empty grid (G:1907), push block over 1 KiB (G:1914).
///
/// The C's empty check is `!grid[0] || !block[0]` — **only the first axis**
/// of each size. A `(1, 0, 1)` grid is therefore not refused here; the
/// encoder-side `nvDispatchSizeOK` is what rejects it. The port reproduces
/// the GSP guard exactly.
pub fn launch_refusal(
    code_words: u32,
    grid: [u32; 3],
    block: [u32; 3],
    npush: u32,
) -> Option<&'static str> {
    if code_words == 0 {
        return Some("no code");
    }
    if grid[0] == 0 || block[0] == 0 {
        return Some("empty grid");
    }
    if npush > 256 {
        return Some("push block over 1 KiB");
    }
    None
}

/// `grQueue` refusal strings in their C order (G:2337-2344), for callers
/// that mirrored `nvGrWhy`. The grid/block check is the same first-axis
/// check as [`launch_refusal`].
pub fn queue_refusal(
    has_mapping: bool,
    code_words: u32,
    grid: [u32; 3],
    block: [u32; 3],
    npush: u32,
    smem_ok: bool,
) -> Option<&'static str> {
    if !has_mapping {
        return Some("no GPU mapping");
    }
    if !code_fits_batch(code_words, NVB_BYTES, NVB_PUSH_MAX) {
        return Some("code larger than the batch area");
    }
    if npush > 256 {
        return Some("push block over 1 KiB");
    }
    if grid[0] == 0 || block[0] == 0 {
        return Some("empty grid");
    }
    if !smem_ok {
        return Some("scratch (slm) allocation");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_words() {
        assert_eq!(mthd(CE_SUBCH, 0x400, 4), 0x2004_8100);
        assert_eq!(immd_gr(0x2C0, 3), 0x8003_20B0);
        assert_eq!(immd_gr(0x244, 0), 0x8000_2091);
    }
}
