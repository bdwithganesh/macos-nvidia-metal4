//! Texture/sampler descriptor bitfields, format tables, and the tile /
//! block-linear layout math.
//!
//! Source:
//!
//! * `NVMTLDriver/NVMTLTexHw.m` — `kFmts` (T:60-134), `nvFormatBlockDim`
//!   (T:135-137), `ticBuild` (T:162-192), `nvTicAllocBL` (T:389-437),
//!   `nvTicSwizzle` (T:201-220), `ufix48` (T:229-234), `nvTscAllocAniso`
//!   (T:245-287), `addrMode` (T:289-298), `nvTscAlloc` (T:300-314),
//!   `half2f` (T:331-335), `nvTscFromAirBits` (T:337-348), `ilog2ceil`
//!   (T:351), `nvTexLayoutInitBlk` (T:357-387), `nvFormatIntKind` /
//!   `nvFormatBytes` (T:439-460).
//! * `NVMTLDriver/NVMTLDevice.m` — `nvSampleLayout` (D:503-517),
//!   `nvZetaFormat` / `nvZetaKind` / `nvZetaBytes` (D:468-501),
//!   `nvTexFormat` (D:519-533), `nvTicType` (D:620-629), `nvClearWord` /
//!   `nvClearWordFmt` (D:3819-3860).
//! * `NVMTLDriver/NVMTLGsp.m` — native615 GOB math `nv615BlBytes` /
//!   `nv615BlOffset` (G:205-223) and the planar `gob == 4` byte mapping in
//!   `nv615BlCopy` (G:237-258).
//!
//! `MTLPixelFormat` numeric values are deliberately **not** repeated here:
//! the ObjC shell maps the SDK enum to [`PixelFormat`] at the FFI boundary.
//! Every field value below is copied from the C tables.
//!
//! The variant names keep Metal's spelling (`RGBA8Unorm_sRGB`,
//! `BC1_RGBA_sRGB`, `X24_Stencil8`) so a source row can be matched by eye.

#![allow(non_camel_case_types)]

/// `T_*` data-type codes (T:63).
pub const T_SNORM: u8 = 1;
pub const T_UNORM: u8 = 2;
pub const T_SINT: u8 = 3;
pub const T_UINT: u8 = 4;
pub const T_FLOAT: u8 = 7;

/// One row of `kFmts` (T:62-134).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TicFormat {
    pub format: PixelFormat,
    pub comp: u8,
    pub ty: u8,
    pub sx: u8,
    pub sy: u8,
    pub sz: u8,
    pub sw: u8,
    pub srgb: bool,
    pub swap: bool,
}

macro_rules! pixel_formats {
    ($($variant:ident),* $(,)?) => {
        /// Metal texture formats the driver has a TIC mapping for.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum PixelFormat { $($variant),* }

        impl PixelFormat {
            /// Every format with a TIC row.
            pub const ALL: &'static [PixelFormat] = &[$(PixelFormat::$variant),*];
        }
    };
}

pixel_formats!(
    R8Unorm,
    R8Snorm,
    R8Uint,
    R8Sint,
    A8Unorm,
    RG8Unorm,
    RG8Snorm,
    RG8Uint,
    RG8Sint,
    R16Unorm,
    R16Snorm,
    R16Float,
    R16Uint,
    R16Sint,
    RGBA8Unorm,
    RGBA8Unorm_sRGB,
    RGBA8Snorm,
    RGBA8Uint,
    RGBA8Sint,
    BGRA8Unorm,
    BGRA8Unorm_sRGB,
    RGB10A2Unorm,
    BGR10A2Unorm,
    Depth32Float,
    Depth16Unorm,
    Depth24Unorm_Stencil8,
    Depth32Float_Stencil8,
    Stencil8,
    X24_Stencil8,
    X32_Stencil8,
    RG11B10Float,
    RG16Unorm,
    RG16Snorm,
    RG16Float,
    RG16Uint,
    RG16Sint,
    R32Float,
    R32Uint,
    R32Sint,
    RGBA16Unorm,
    RGBA16Snorm,
    RGBA16Float,
    RGBA16Uint,
    RGBA16Sint,
    RG32Float,
    RG32Uint,
    RG32Sint,
    RGBA32Float,
    RGBA32Uint,
    RGBA32Sint,
    BC1_RGBA,
    BC1_RGBA_sRGB,
    BC2_RGBA,
    BC2_RGBA_sRGB,
    BC3_RGBA,
    BC3_RGBA_sRGB,
    BC4_RUnorm,
    BC4_RSnorm,
    BC5_RGUnorm,
    BC5_RGSnorm,
    BC6H_RGBFloat,
    BC6H_RGBUfloat,
    BC7_RGBAUnorm,
    BC7_RGBAUnorm_sRGB,
);

use PixelFormat::*;

#[allow(clippy::too_many_arguments)]
const fn f(
    format: PixelFormat,
    comp: u8,
    ty: u8,
    sx: u8,
    sy: u8,
    sz: u8,
    sw: u8,
    srgb: bool,
    swap: bool,
) -> TicFormat {
    TicFormat {
        format,
        comp,
        ty,
        sx,
        sy,
        sz,
        sw,
        srgb,
        swap,
    }
}

/// `kFmts` in source order (T:64-134).
pub const TIC_FORMATS: &[TicFormat] = &[
    f(R8Unorm, 0x1d, T_UNORM, 2, 0, 0, 7, false, false),
    f(R8Snorm, 0x1d, T_SNORM, 2, 0, 0, 7, false, false),
    f(R8Uint, 0x1d, T_UINT, 2, 0, 0, 6, false, false),
    f(R8Sint, 0x1d, T_SINT, 2, 0, 0, 6, false, false),
    f(A8Unorm, 0x1d, T_UNORM, 0, 0, 0, 2, false, false),
    f(RG8Unorm, 0x18, T_UNORM, 2, 3, 0, 7, false, false),
    f(RG8Snorm, 0x18, T_SNORM, 2, 3, 0, 7, false, false),
    f(RG8Uint, 0x18, T_UINT, 2, 3, 0, 6, false, false),
    f(RG8Sint, 0x18, T_SINT, 2, 3, 0, 6, false, false),
    f(R16Unorm, 0x1b, T_UNORM, 2, 0, 0, 7, false, false),
    f(R16Snorm, 0x1b, T_SNORM, 2, 0, 0, 7, false, false),
    f(R16Float, 0x1b, T_FLOAT, 2, 0, 0, 7, false, false),
    f(R16Uint, 0x1b, T_UINT, 2, 0, 0, 6, false, false),
    f(R16Sint, 0x1b, T_SINT, 2, 0, 0, 6, false, false),
    f(RGBA8Unorm, 0x08, T_UNORM, 2, 3, 4, 5, false, false),
    f(RGBA8Unorm_sRGB, 0x08, T_UNORM, 2, 3, 4, 5, true, false),
    f(RGBA8Snorm, 0x08, T_SNORM, 2, 3, 4, 5, false, false),
    f(RGBA8Uint, 0x08, T_UINT, 2, 3, 4, 5, false, false),
    f(RGBA8Sint, 0x08, T_SINT, 2, 3, 4, 5, false, false),
    f(BGRA8Unorm, 0x08, T_UNORM, 4, 3, 2, 5, false, true),
    f(BGRA8Unorm_sRGB, 0x08, T_UNORM, 4, 3, 2, 5, true, true),
    f(RGB10A2Unorm, 0x09, T_UNORM, 2, 3, 4, 5, false, false),
    f(BGR10A2Unorm, 0x09, T_UNORM, 4, 3, 2, 5, false, true),
    f(Depth32Float, 0x0f, T_FLOAT, 2, 0, 0, 7, false, false),
    f(Depth16Unorm, 0x1b, T_UNORM, 2, 0, 0, 7, false, false),
    f(
        Depth24Unorm_Stencil8,
        0x0d,
        T_UNORM,
        2,
        0,
        0,
        7,
        false,
        false,
    ),
    f(
        Depth32Float_Stencil8,
        0x05,
        T_FLOAT,
        2,
        0,
        0,
        7,
        false,
        false,
    ),
    f(Stencil8, 0x1d, T_UINT, 2, 0, 0, 6, false, false),
    f(X24_Stencil8, 0x0d, T_UINT, 3, 0, 0, 6, false, false),
    f(X32_Stencil8, 0x05, T_UINT, 3, 0, 0, 6, false, false),
    f(RG11B10Float, 0x21, T_FLOAT, 2, 3, 4, 7, false, false),
    f(RG16Unorm, 0x0c, T_UNORM, 2, 3, 0, 7, false, false),
    f(RG16Snorm, 0x0c, T_SNORM, 2, 3, 0, 7, false, false),
    f(RG16Float, 0x0c, T_FLOAT, 2, 3, 0, 7, false, false),
    f(RG16Uint, 0x0c, T_UINT, 2, 3, 0, 6, false, false),
    f(RG16Sint, 0x0c, T_SINT, 2, 3, 0, 6, false, false),
    f(R32Float, 0x0f, T_FLOAT, 2, 0, 0, 7, false, false),
    f(R32Uint, 0x0f, T_UINT, 2, 0, 0, 6, false, false),
    f(R32Sint, 0x0f, T_SINT, 2, 0, 0, 6, false, false),
    f(RGBA16Unorm, 0x03, T_UNORM, 2, 3, 4, 5, false, false),
    f(RGBA16Snorm, 0x03, T_SNORM, 2, 3, 4, 5, false, false),
    f(RGBA16Float, 0x03, T_FLOAT, 2, 3, 4, 5, false, false),
    f(RGBA16Uint, 0x03, T_UINT, 2, 3, 4, 5, false, false),
    f(RGBA16Sint, 0x03, T_SINT, 2, 3, 4, 5, false, false),
    f(RG32Float, 0x04, T_FLOAT, 2, 3, 0, 7, false, false),
    f(RG32Uint, 0x04, T_UINT, 2, 3, 0, 6, false, false),
    f(RG32Sint, 0x04, T_SINT, 2, 3, 0, 6, false, false),
    f(RGBA32Float, 0x01, T_FLOAT, 2, 3, 4, 5, false, false),
    f(RGBA32Uint, 0x01, T_UINT, 2, 3, 4, 5, false, false),
    f(RGBA32Sint, 0x01, T_SINT, 2, 3, 4, 5, false, false),
    f(BC1_RGBA, 0x24, T_UNORM, 2, 3, 4, 5, false, false),
    f(BC1_RGBA_sRGB, 0x24, T_UNORM, 2, 3, 4, 5, true, false),
    f(BC2_RGBA, 0x25, T_UNORM, 2, 3, 4, 5, false, false),
    f(BC2_RGBA_sRGB, 0x25, T_UNORM, 2, 3, 4, 5, true, false),
    f(BC3_RGBA, 0x26, T_UNORM, 2, 3, 4, 5, false, false),
    f(BC3_RGBA_sRGB, 0x26, T_UNORM, 2, 3, 4, 5, true, false),
    f(BC4_RUnorm, 0x27, T_UNORM, 2, 0, 0, 7, false, false),
    f(BC4_RSnorm, 0x27, T_SNORM, 2, 0, 0, 7, false, false),
    f(BC5_RGUnorm, 0x28, T_UNORM, 2, 3, 0, 7, false, false),
    f(BC5_RGSnorm, 0x28, T_SNORM, 2, 3, 0, 7, false, false),
    f(BC6H_RGBFloat, 0x10, T_FLOAT, 2, 3, 4, 7, false, false),
    f(BC6H_RGBUfloat, 0x11, T_FLOAT, 2, 3, 4, 7, false, false),
    f(BC7_RGBAUnorm, 0x17, T_UNORM, 2, 3, 4, 5, false, false),
    f(BC7_RGBAUnorm_sRGB, 0x17, T_UNORM, 2, 3, 4, 5, true, false),
];

/// Row lookup for a format.
pub fn tic_format(fmt: PixelFormat) -> Option<&'static TicFormat> {
    TIC_FORMATS.iter().find(|r| r.format == fmt)
}

/// `nvFormatBlockDim` (T:135-137): BC formats address 4x4 texels per element.
pub fn format_block_dim(fmt: PixelFormat) -> u32 {
    match fmt {
        BC1_RGBA | BC1_RGBA_sRGB | BC2_RGBA | BC2_RGBA_sRGB | BC3_RGBA | BC3_RGBA_sRGB
        | BC4_RUnorm | BC4_RSnorm | BC5_RGUnorm | BC5_RGSnorm | BC6H_RGBFloat | BC6H_RGBUfloat
        | BC7_RGBAUnorm | BC7_RGBAUnorm_sRGB => 4,
        _ => 1,
    }
}

/// `nvFormatIntKind` (T:439-443): 1 unsigned, 2 signed, 0 float/other.
pub fn format_int_kind(fmt: PixelFormat) -> u32 {
    match tic_format(fmt).map(|r| r.ty) {
        Some(T_UINT) => 1,
        Some(T_SINT) => 2,
        _ => 0,
    }
}

/// `nvFormatBytes` (T:445-460): bytes per texel, or per BC block.
pub fn format_bytes(fmt: PixelFormat) -> u32 {
    let Some(r) = tic_format(fmt) else {
        return 0;
    };
    match r.comp {
        0x1d => 1,
        0x18 | 0x1b => 2,
        0x24 | 0x27 => 8,
        0x25 | 0x26 | 0x28 | 0x10 | 0x11 | 0x17 => 16,
        0x05 => {
            if fmt == X32_Stencil8 {
                4
            } else {
                8
            }
        }
        0x03 | 0x04 => 8,
        0x01 => 16,
        _ => 4,
    }
}

/// `nvTexFormat` (D:519-533): the compiler's `pc.tF*` code and bytes per
/// texel. Returns `(code, bpp)`, `(0, 0)` for an unsupported format.
pub fn legacy_format_code(fmt: PixelFormat) -> (u32, u32) {
    match fmt {
        R8Unorm => (1, 1),
        RG8Unorm => (2, 2),
        RGBA8Unorm => (3, 4),
        BGRA8Unorm => (4, 4),
        R16Float => (5, 2),
        RG16Float => (6, 4),
        RGBA16Float => (7, 8),
        R32Float => (8, 4),
        RG32Float => (9, 8),
        RGBA32Float => (10, 16),
        R32Uint => (11, 4),
        RGBA8Uint => (12, 4),
        RGBA32Uint => (13, 16),
        R8Uint => (14, 1),
        Depth32Float => (8, 4),
        _ => (0, 0),
    }
}

/// Zeta surface description (`nvZetaFormat`, D:468-482).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZetaFormat {
    /// `SET_ZT_FORMAT` value.
    pub zt: u32,
    pub has_depth: bool,
    pub has_stencil: bool,
}

/// `nvZetaFormat` (D:468-482).
pub fn zeta_format(fmt: PixelFormat) -> Option<ZetaFormat> {
    let (zt, depth, stencil) = match fmt {
        Depth16Unorm => (0x13, true, false),
        Depth32Float => (0x0a, true, false),
        Stencil8 => (0x17, false, true),
        Depth24Unorm_Stencil8 => (0x16, true, true),
        Depth32Float_Stencil8 => (0x19, true, true),
        _ => return None,
    };
    Some(ZetaFormat {
        zt,
        has_depth: depth,
        has_stencil: stencil,
    })
}

/// `nvZetaKind` (D:484-492): PTE kind (NIL's `tu102_choose_pte_kind`,
/// uncompressed).
pub fn zeta_kind(fmt: PixelFormat) -> u32 {
    match fmt {
        Depth16Unorm => 0x01,
        Stencil8 => 0x02,
        Depth24Unorm_Stencil8 => 0x03,
        Depth32Float_Stencil8 => 0x04,
        _ => 0x06,
    }
}

/// `nvZetaBytes` (D:493-501).
pub fn zeta_bytes(fmt: PixelFormat) -> u32 {
    match fmt {
        Depth16Unorm => 2,
        Stencil8 => 1,
        Depth32Float_Stencil8 => 8,
        Depth24Unorm_Stencil8 | Depth32Float => 4,
        _ => 0,
    }
}

/// `MTLTextureType` mapped to the TIC `TEXTURE_TYPE` field (`nvTicType`,
/// D:622-629).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextureType {
    Type1D,
    Type1DArray,
    Type2D,
    Type2DArray,
    Type2DMultisample,
    Type2DMultisampleArray,
    TypeCube,
    TypeCubeArray,
    Type3D,
    Type2DArrayMultisample,
}

/// `nvTicType` (D:622-629). The `default:` arm is 1 (2D).
pub fn texture_type_tic(t: TextureType) -> u32 {
    match t {
        TextureType::Type1D => 0,
        TextureType::Type1DArray => 4,
        TextureType::Type3D => 2,
        TextureType::TypeCube => 3,
        TextureType::Type2DArray => 5,
        TextureType::TypeCubeArray => 8,
        _ => 1,
    }
}

/// Bit-write helper `put(d, lo, hi, v)` (T:54-58). Bit 0 is the LSB of word
/// 0.
pub fn put_bits(d: &mut [u32; 8], lo: u32, hi: u32, v: u64) {
    for bit in lo..=hi {
        let mask = 1u32 << (bit % 32);
        if (v >> (bit - lo)) & 1 != 0 {
            d[(bit / 32) as usize] |= mask;
        } else {
            d[(bit / 32) as usize] &= !mask;
        }
    }
}

/// Bit-read helper for tests and validation.
pub fn get_bits(d: &[u32; 8], lo: u32, hi: u32) -> u64 {
    let mut v = 0u64;
    for bit in lo..=hi {
        if d[(bit / 32) as usize] & (1u32 << (bit % 32)) != 0 {
            v |= 1u64 << (bit - lo);
        }
    }
    v
}

/// Linear TIC descriptor input (`ticBuild`, T:139-192).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TicDesc {
    pub format: PixelFormat,
    pub va: u64,
    pub pitch: u32,
    pub width: u32,
    pub height: u32,
}

/// `ticBuild` (T:162-192). `None` when the format has no row or a validation
/// clause fails:
///
/// * `w == 0 || h == 0`
/// * `va & 31`
/// * `pitch & 31`
/// * `pitch >= 1 << 21`
/// * `w > 65536`
/// * `h > 131072`
/// * `va >> 48 != 0`
pub fn tic_build(desc: &TicDesc) -> Option<[u32; 8]> {
    let f = tic_format(desc.format)?;
    if desc.width == 0
        || desc.height == 0
        || desc.va & 31 != 0
        || desc.pitch & 31 != 0
        || desc.pitch >= (1 << 21)
        || desc.width > 65536
        || desc.height > 131072
        || desc.va >> 48 != 0
    {
        return None;
    }
    let mut d = [0u32; 8];
    put_bits(&mut d, 0, 6, u64::from(f.comp));
    for (lo, hi) in [(7, 9), (10, 12), (13, 15), (16, 18)] {
        put_bits(&mut d, lo, hi, u64::from(f.ty));
    }
    if desc.format == Depth32Float_Stencil8 {
        put_bits(&mut d, 10, 12, u64::from(T_UINT));
    }
    put_bits(&mut d, 19, 21, u64::from(f.sx));
    put_bits(&mut d, 22, 24, u64::from(f.sy));
    put_bits(&mut d, 25, 27, u64::from(f.sz));
    put_bits(&mut d, 28, 30, u64::from(f.sw));
    put_bits(&mut d, 37, 63, (desc.va >> 5) & 0x7ff_ffff);
    put_bits(&mut d, 64, 79, (desc.va >> 32) & 0xffff);
    put_bits(&mut d, 85, 87, 2); // HEADER_VERSION SELECT_PITCH
    put_bits(&mut d, 96, 111, u64::from(desc.pitch >> 5));
    for bit in 112..=114 {
        put_bits(&mut d, bit, bit, 1);
    }
    put_bits(&mut d, 128, 143, u64::from(desc.width - 1));
    put_bits(&mut d, 150, 150, u64::from(f.srgb));
    put_bits(&mut d, 151, 154, 7); // TEXTURE_TYPE TWO_D_NO_MIPMAP
    put_bits(&mut d, 157, 159, 7); // BORDER_SIZE BORDER_SAMPLER_COLOR
    put_bits(&mut d, 160, 175, u64::from((desc.height - 1) & 0xffff));
    put_bits(&mut d, 146, 146, u64::from((desc.height - 1) >> 16) & 1);
    put_bits(&mut d, 191, 191, 1); // NORMALIZED_COORDS
    put_bits(&mut d, 215, 216, 2);
    put_bits(&mut d, 217, 218, 1);
    Some(d)
}

/// Block-linear TIC input (`nvTicAllocBL`, T:389-437).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TicBlDesc<'a> {
    pub format: PixelFormat,
    pub va: u64,
    /// TIC `TEXTURE_TYPE` (`nvTicType`).
    pub texture_type: u32,
    pub layout: &'a TexLayout,
}

/// `nvTicAllocBL` (T:389-437), allocator removed.
///
/// `va` must be 512-byte aligned and fit in 48 bits; the layout must have a
/// non-zero width and at least one level (the C would underflow `w - 1`;
/// texture creation guarantees these).
pub fn tic_build_bl(desc: &TicBlDesc<'_>) -> Option<[u32; 8]> {
    let f = tic_format(desc.format)?;
    let l = desc.layout;
    if desc.va & 511 != 0 || desc.va >> 48 != 0 || l.width == 0 || l.levels == 0 {
        return None;
    }
    let mut d = [0u32; 8];
    put_bits(&mut d, 0, 6, u64::from(f.comp));
    for (lo, hi) in [(7, 9), (10, 12), (13, 15), (16, 18)] {
        put_bits(&mut d, lo, hi, u64::from(f.ty));
    }
    if desc.format == Depth32Float_Stencil8 {
        put_bits(&mut d, 10, 12, u64::from(T_UINT));
    }
    put_bits(&mut d, 19, 21, u64::from(f.sx));
    put_bits(&mut d, 22, 24, u64::from(f.sy));
    put_bits(&mut d, 25, 27, u64::from(f.sz));
    put_bits(&mut d, 28, 30, u64::from(f.sw));
    put_bits(&mut d, 41, 63, (desc.va >> 9) & 0x7f_ffff);
    put_bits(&mut d, 64, 79, (desc.va >> 32) & 0xffff);
    put_bits(&mut d, 85, 87, 3); // HEADER_VERSION SELECT_BLOCKLINEAR
    put_bits(&mut d, 96, 98, 0); // GOBS_PER_BLOCK_WIDTH
    put_bits(&mut d, 99, 101, u64::from(l.y0));
    put_bits(&mut d, 102, 104, u64::from(l.z0));
    put_bits(&mut d, 106, 108, 0); // TILE_WIDTH_IN_GOBS
    for bit in 112..=114 {
        put_bits(&mut d, bit, bit, 1);
    }
    put_bits(&mut d, 124, 127, u64::from(l.levels - 1));
    put_bits(&mut d, 128, 143, u64::from(l.width - 1));
    put_bits(&mut d, 150, 150, u64::from(f.srgb));
    put_bits(&mut d, 151, 154, u64::from(desc.texture_type));
    put_bits(&mut d, 157, 159, 7);
    let hm1 = if desc.texture_type == 0 || desc.texture_type == 4 {
        0
    } else {
        l.height.wrapping_sub(1)
    };
    put_bits(&mut d, 160, 175, u64::from(hm1 & 0xffff));
    put_bits(&mut d, 146, 146, u64::from((hm1 >> 16) & 1));
    let dm1 = match desc.texture_type {
        2 => l.depth.wrapping_sub(1),
        4 | 5 => l.layers.wrapping_sub(1),
        8 => (l.layers / 6).wrapping_sub(1),
        _ => 0,
    };
    put_bits(&mut d, 176, 189, u64::from(dm1 & 0x3fff));
    put_bits(&mut d, 145, 145, u64::from((dm1 >> 14) & 1));
    put_bits(&mut d, 191, 191, 1);
    put_bits(&mut d, 215, 216, 2);
    put_bits(&mut d, 217, 218, 1);
    put_bits(&mut d, 224, 227, 0); // RES_VIEW_MIN_MIP_LEVEL
    put_bits(&mut d, 228, 231, u64::from(l.levels - 1));
    Some(d)
}

/// `MTLTextureSwizzle` values (`nvTicSwizzle`, T:212).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Swizzle {
    Zero,
    One,
    Red,
    Green,
    Blue,
    Alpha,
}

/// `nvTicSwizzle` (T:205-220): rewrite X/Y/Z/W_SOURCE (bits 19..30 of word
/// 0) from a per-channel swizzle. Values outside 0..=5 write zero.
pub fn tic_apply_swizzle(d: &mut [u32; 8], fmt: PixelFormat, sw: [Swizzle; 4]) -> bool {
    let Some(f) = tic_format(fmt) else {
        return false;
    };
    let one = if f.ty == T_SINT || f.ty == T_UINT {
        6
    } else {
        7
    };
    let src = [0u8, one, f.sx, f.sy, f.sz, f.sw];
    for (c, s) in sw.into_iter().enumerate() {
        let v = match s {
            Swizzle::Zero => src[0],
            Swizzle::One => src[1],
            Swizzle::Red => src[2],
            Swizzle::Green => src[3],
            Swizzle::Blue => src[4],
            Swizzle::Alpha => src[5],
        };
        let lo = 19 + 3 * c as u32;
        put_bits(d, lo, lo + 2, u64::from(v));
    }
    true
}

/// `ufix48` (T:230-234): unsigned 4.8 fixed point, clamped to 15.99.
///
/// The C uses `!(v > 0)`, which is also true for NaN; `v <= 0` would let a
/// NaN through, so the negated comparison is intentional.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
pub fn ufix48(v: f32) -> u32 {
    if !(v > 0.0) {
        return 0;
    }
    let v = if v > 15.99 { 15.99 } else { v };
    (v * 256.0 + 0.5) as u32
}

/// `half2f` (T:331-335). This is the C's own decoder, not `f16`; it is used
/// only for the AIR constexpr-sampler words.
pub fn half2f(h: u32) -> f32 {
    let e = (h >> 10) & 31;
    let m = h & 1023;
    let v = if e != 0 {
        (1.0 + m as f32 / 1024.0) * (1u32 << e) as f32 / 32768.0
    } else {
        m as f32 / 16777216.0
    };
    if h & 0x8000 != 0 { -v } else { v }
}

/// `MTLMinMagFilter` (`MTLSamplerMinMagFilter`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinMagFilter {
    Nearest,
    Linear,
}

/// `MTLSamplerMipFilter`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MipFilter {
    NotMipmapped,
    Nearest,
    Linear,
}

/// `MTLSamplerAddressMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddressMode {
    ClampToEdge,
    Repeat,
    MirrorRepeat,
    ClampToZero,
    ClampToBorderColor,
    MirrorClampToEdge,
}

/// `MTLCompareFunction` (`Never = 0` … `Always = 7`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompareFunction {
    Never,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
    Always,
}

impl CompareFunction {
    fn raw(self) -> u32 {
        self as u32
    }
}

/// `MTLSamplerBorderColor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BorderColor {
    TransparentBlack,
    OpaqueBlack,
    OpaqueWhite,
}

/// `addrMode` (T:289-298).
pub fn addr_mode(m: AddressMode) -> u32 {
    match m {
        AddressMode::Repeat => 0,
        AddressMode::MirrorRepeat => 1,
        AddressMode::MirrorClampToEdge => 5,
        AddressMode::ClampToZero | AddressMode::ClampToBorderColor => 3,
        AddressMode::ClampToEdge => 2,
    }
}

/// Raw TSC fields, matching the values `nvTscAllocAniso` takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TscDesc {
    pub min_filter: u32,
    pub mag_filter: u32,
    pub mip_filter: u32,
    pub addr_u: u32,
    pub addr_v: u32,
    pub addr_w: u32,
    pub normalized: bool,
    pub lod_min: f32,
    pub lod_max: f32,
    /// 0 = no compare; otherwise `MTLCompareFunction + 1`.
    pub compare: u32,
    /// 0 transparent black, 1 opaque black, 2 opaque white.
    pub border: u32,
    pub anisotropy: u32,
}

impl Default for TscDesc {
    fn default() -> Self {
        Self {
            min_filter: 1,
            mag_filter: 1,
            mip_filter: 1,
            addr_u: 2,
            addr_v: 2,
            addr_w: 2,
            normalized: true,
            lod_min: 0.0,
            lod_max: 0.0,
            compare: 0,
            border: 0,
            anisotropy: 1,
        }
    }
}

/// `sampler_desc` (T:300-314): descriptor fields from a Metal sampler
/// descriptor.
#[allow(clippy::too_many_arguments)]
pub fn sampler_desc(
    min_filter: MinMagFilter,
    mag_filter: MinMagFilter,
    mip_filter: MipFilter,
    s_address: AddressMode,
    t_address: AddressMode,
    r_address: AddressMode,
    normalized: bool,
    lod_min: f32,
    lod_max: f32,
    compare: CompareFunction,
    border_color: BorderColor,
    max_anisotropy: u32,
) -> TscDesc {
    let min_f = if min_filter == MinMagFilter::Linear {
        2
    } else {
        1
    };
    let mag_f = if mag_filter == MinMagFilter::Linear {
        2
    } else {
        1
    };
    let mip_f = match mip_filter {
        MipFilter::Linear => 3,
        MipFilter::Nearest => 2,
        MipFilter::NotMipmapped => 1,
    };
    let mut border = 0;
    if s_address == AddressMode::ClampToBorderColor || t_address == AddressMode::ClampToBorderColor
    {
        border = match border_color {
            BorderColor::OpaqueWhite => 2,
            BorderColor::OpaqueBlack => 1,
            BorderColor::TransparentBlack => 0,
        };
    }
    let cmp = if compare == CompareFunction::Never {
        0
    } else {
        compare.raw() + 1
    };
    TscDesc {
        min_filter: min_f,
        mag_filter: mag_f,
        mip_filter: mip_f,
        addr_u: addr_mode(s_address),
        addr_v: addr_mode(t_address),
        addr_w: addr_mode(r_address),
        normalized,
        lod_min,
        lod_max,
        compare: cmp,
        border,
        anisotropy: max_anisotropy,
    }
}

/// `nvTscAllocAniso` (T:245-287), allocator removed. The border colours are
/// written as four 32-bit words: opaque white is `1.0f` in R/G/B/A, opaque
/// black only in alpha, transparent black all zero.
pub fn tsc_descriptor(t: &TscDesc) -> [u32; 8] {
    let mut d = [0u32; 8];
    put_bits(&mut d, 0, 2, u64::from(t.addr_u));
    put_bits(&mut d, 3, 5, u64::from(t.addr_v));
    put_bits(&mut d, 6, 8, u64::from(t.addr_w));
    if t.compare != 0 {
        put_bits(&mut d, 9, 9, 1);
        put_bits(&mut d, 10, 12, u64::from(t.compare - 1));
    }
    put_bits(&mut d, 13, 13, 1); // SRGB_CONVERSION
    put_bits(&mut d, 32, 34, u64::from(t.mag_filter));
    put_bits(&mut d, 36, 37, u64::from(t.min_filter));
    put_bits(&mut d, 38, 39, u64::from(t.mip_filter));
    put_bits(&mut d, 40, 41, 2); // CUBEMAP_INTERFACE_FILTERING AUTO_SPAN_SEAM
    put_bits(&mut d, 57, 57, u64::from(!t.normalized));
    if t.anisotropy > 1 && t.min_filter == 2 {
        let max_aniso = if t.anisotropy >= 16 {
            7
        } else if t.anisotropy >= 12 {
            6
        } else {
            u64::from(t.anisotropy >> 1)
        };
        put_bits(&mut d, 20, 22, max_aniso);
        put_bits(&mut d, 36, 37, 3);
        let tri = if t.anisotropy >= 12 {
            0
        } else if t.anisotropy >= 4 {
            6
        } else {
            4
        };
        put_bits(&mut d, 58, 62, tri);
    }
    put_bits(&mut d, 64, 75, u64::from(ufix48(t.lod_min)));
    put_bits(&mut d, 76, 87, u64::from(ufix48(t.lod_max)));
    let one = 0x3f80_0000u32;
    d[4] = if t.border == 2 { one } else { 0 };
    d[5] = if t.border == 2 { one } else { 0 };
    d[6] = if t.border == 2 { one } else { 0 };
    d[7] = if t.border != 0 { one } else { 0 };
    d
}

/// `nvTscFromAirBits` (T:337-348): decode the compiler's constexpr sampler
/// word into descriptor fields. `anisotropy` is always 1 (the AIR word has
/// no anisotropy field).
pub fn tsc_from_air_bits(bits: u64) -> TscDesc {
    const ADDR: [u32; 8] = [3, 2, 0, 1, 5, 2, 2, 2];
    const CMP: [u32; 9] = [1, 2, 4, 5, 7, 3, 6, 8, 0];
    let mip = ((bits >> 13) & 3) as u32;
    let c = ((bits >> 16) & 15) as usize;
    TscDesc {
        min_filter: if (bits >> 11) & 1 != 0 { 2 } else { 1 },
        mag_filter: if (bits >> 9) & 1 != 0 { 2 } else { 1 },
        mip_filter: match mip {
            2 => 3,
            1 => 2,
            _ => 1,
        },
        addr_u: ADDR[(bits & 7) as usize],
        addr_v: ADDR[((bits >> 3) & 7) as usize],
        addr_w: ADDR[((bits >> 6) & 7) as usize],
        normalized: (bits >> 15) & 1 == 0,
        lod_min: half2f((bits >> 24) as u32 & 0xffff),
        lod_max: half2f((bits >> 40) as u32 & 0xffff),
        compare: if c < CMP.len() { CMP[c] } else { 0 },
        border: (bits >> 56) as u32 & 3,
        anisotropy: 1,
    }
}

/// `ilog2ceil` (T:351). Values above 2^31 return 32 (the C's `1u << r`
/// would be undefined there; texture dimensions are far below that).
pub fn ilog2ceil(v: u32) -> u32 {
    let mut r = 0;
    while (1u64 << r) < u64::from(v) {
        r += 1;
    }
    r
}

/// `NVTexLayout` (T:353-387), 16 mip levels maximum.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TexLayout {
    /// `blk`: BC block dimension (1 or 4).
    pub block_dim: u32,
    pub width: u32,
    pub height: u32,
    /// `d`: 1 unless the texture is 3D.
    pub depth: u32,
    pub layers: u32,
    pub levels: u32,
    pub bytes_per_element: u32,
    /// Level-0 GOB height log2 (≤ 5).
    pub y0: u32,
    /// Level-0 GOB depth log2 (≤ 5, 0 for 2D).
    pub z0: u32,
    pub offset: [u64; 16],
    pub row_bytes: [u32; 16],
    pub rows: [u32; 16],
    pub depth_per_level: [u32; 16],
    pub ylog: [u32; 16],
    pub zlog: [u32; 16],
    /// One layer's size, rounded to the level-0 tile/GOB size.
    pub array_stride: u64,
    /// `array_stride * layers`.
    pub size: u64,
}

/// `nvTexLayoutInit` / `nvTexLayoutInitBlk` (T:353-387).
///
/// The C reads `NVMTL_Z0` for a 3D surface's level-0 depth log2 (T:364); the
/// environment override is shim-side, so this always uses 5 like the default
/// path. `levels == 0` means one; `layers == 0` means one; levels clamp at 16.
#[allow(clippy::too_many_arguments)]
pub fn tex_layout(
    width: u32,
    height: u32,
    depth: u32,
    layers: u32,
    levels: u32,
    bytes_per_element: u32,
    is_3d: bool,
    block_dim: u32,
) -> TexLayout {
    let blk = block_dim.max(1);
    let mut l = TexLayout {
        block_dim: blk,
        width,
        height,
        depth: if is_3d { depth } else { 1 },
        layers: layers.max(1),
        levels: if levels == 0 { 1 } else { levels.min(16) },
        bytes_per_element,
        y0: 0,
        z0: 0,
        offset: [0; 16],
        row_bytes: [0; 16],
        rows: [0; 16],
        depth_per_level: [0; 16],
        ylog: [0; 16],
        zlog: [0; 16],
        array_stride: 0,
        size: 0,
    };
    let mut y: u32 = 5;
    let mut z: u32 = if is_3d { 5 } else { 0 };
    let hg0 = u64::from(height)
        .div_ceil(u64::from(blk))
        .div_ceil(8)
        .min(u64::from(u32::MAX)) as u32;
    y = y.min(ilog2ceil(hg0));
    z = z.min(ilog2ceil(l.depth));
    l.y0 = y;
    l.z0 = z;
    let mut off: u64 = 0;
    for i in 0..l.levels {
        let tw = (width >> i).max(1);
        let th = (height >> i).max(1);
        let lw = tw.div_ceil(blk);
        let lh = th.div_ceil(blk);
        let ld = (l.depth >> i).max(1);
        let ly = y.min(ilog2ceil(lh.div_ceil(8)));
        let lz = z.min(ilog2ceil(ld));
        let rb = (lw * bytes_per_element + 63) & !63;
        let tr = 8u32 << ly;
        let td = 1u32 << lz;
        let rows = lh.div_ceil(tr) * tr;
        let dep = ld.div_ceil(td) * td;
        let idx = i as usize;
        l.offset[idx] = off;
        l.row_bytes[idx] = rb;
        l.rows[idx] = rows;
        l.depth_per_level[idx] = dep;
        l.ylog[idx] = ly;
        l.zlog[idx] = lz;
        off += u64::from(rb) * u64::from(rows) * u64::from(dep);
    }
    let tile0 = 64u64 * (8u64 << y) * (1u64 << z);
    l.array_stride = off.div_ceil(tile0) * tile0;
    l.size = l.array_stride * u64::from(l.layers);
    l
}

impl TexLayout {
    /// `max(w >> level, 1)` etc., as `nvTexRegionFits` computes them.
    pub fn level_dims(&self, level: u32) -> (u32, u32, u32) {
        (
            (self.width >> level.min(31)).max(1),
            (self.height >> level.min(31)).max(1),
            (self.depth >> level.min(31)).max(1),
        )
    }

    /// Offset of a level's first byte in a layer.
    pub fn level_offset(&self, level: u32) -> u64 {
        self.offset[(level as usize).min(15)]
    }
}

/// Native615 block-linear surface (`NV615Bl`, G:205).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bl {
    pub row_bytes: u32,
    pub rows: u32,
    pub depth: u32,
    /// Block height log2 (1 GOB = 8 rows).
    pub ylog: u32,
    /// Block depth log2.
    pub zlog: u32,
    /// 0 generic, 1 Z16, 2 S8, 4 ZF32_X24S8 (G:199-204).
    pub gob: u32,
}

impl Bl {
    fn block_w(&self) -> u64 {
        u64::from(self.row_bytes).div_ceil(64)
    }
    fn block_h(&self) -> u64 {
        u64::from(self.rows).div_ceil(8u64 << self.ylog)
    }
    fn block_d(&self) -> u64 {
        u64::from(self.depth).div_ceil(1u64 << self.zlog)
    }
}

/// `nv615BlBytes` (G:206-210): GOB count × GOB bytes.
pub fn bl_bytes(b: &Bl) -> u64 {
    b.block_w() * b.block_h() * b.block_d() * (512u64 << (b.ylog + b.zlog))
}

/// `nv615BlOffset` (G:211-223): byte offset of texel `(x, y, z)`.
///
/// Block order is x, then y, then z. Inside a GOB the byte interleaves x and
/// y bits; the three measured variants are copied exactly (`gob == 1` Z16,
/// `gob == 2` S8, everything else the generic layout).
pub fn bl_offset(b: &Bl, x: u32, y: u32, z: u32) -> u64 {
    let block_h = 8u32 << b.ylog;
    let block_d = 1u32 << b.zlog;
    let bw = b.block_w();
    let bh = b.block_h();
    let block = (u64::from(z / block_d) * bh + u64::from(y / block_h)) * bw + u64::from(x / 64);
    let gob = (z % block_d) * (1u32 << b.ylog) + (y % block_h) / 8;
    let gx = x % 64;
    let gy = y % 8;
    let inner = match b.gob {
        1 => (gx & 15) | gy << 4 | ((gx >> 4) & 1) << 7 | ((gx >> 5) & 1) << 8,
        2 => ((gx & 7) | gy << 3 | (gx >> 3) << 6) ^ ((gx >> 3) & 1) << 5,
        _ => {
            (gx & 15)
                | (gy & 1) << 4
                | ((gy >> 1) & 1) << 5
                | ((gx >> 4) & 1) << 6
                | ((gy >> 2) & 1) << 7
                | ((gx >> 5) & 1) << 8
        }
    };
    block * (512u64 << (b.ylog + b.zlog)) + u64::from(gob) * 512 + u64::from(inner)
}

/// The planar `gob == 4` byte mapping of `nv615BlCopy` (G:237-258):
/// `byte_x` is a byte column in `[0, row_bytes)`, `y` a row.
///
/// Bytes at `byte_x % 8 > 4` have no image (the C skips them). `b.ylog == 0`
/// pairs two 1-GOB blocks side by side; with `ylog > 0` the pair is the two
/// GOBs of one block.
pub fn bl_offset_gob4(b: &Bl, byte_x: u32, y: u32) -> Option<u64> {
    if b.gob != 4 {
        return None;
    }
    let bw = b.block_w();
    let block_h = 8u32 << b.ylog;
    let px = byte_x / 8;
    let k = byte_x % 8;
    let gc = px / 8;
    let lx = px % 8;
    let ly = y % 8;
    let (pair, member) = if b.ylog != 0 {
        let g = (y % block_h) / 8;
        (
            ((u64::from(y / block_h) * bw + u64::from(gc)) * (512u64 << b.ylog))
                + u64::from(g >> 1) * 1024,
            g & 1,
        )
    } else {
        (((u64::from(y / 8) * bw) + u64::from(gc & !1)) * 512, gc & 1)
    };
    if k > 4 {
        return None;
    }
    let inner = if k < 4 {
        u64::from((lx & 3) * 4 + ly * 16 + (lx >> 2) * 128 + k)
    } else {
        512 + u64::from((lx & 3) + ly * 4 + (lx >> 2) * 32)
    };
    Some(pair + u64::from(member) * 256 + inner)
}

/// `nvSampleLayout` re-exported convenience (`NVMTLDevice.m:504-517`).
pub use crate::limits::{SampleLayout, sample_layout};

/// Float32 to IEEE half bits, round-to-nearest-even. The C casts to `__fp16`
/// (`nvHalf`, D:3819-3823).
pub fn f32_to_f16_bits(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let mut exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;
    if exp == 0xff {
        return sign
            | 0x7c00
            | if mant != 0 {
                0x200 | ((mant >> 13) as u16 & 0x03ff)
            } else {
                0
            };
    }
    exp = exp - 127 + 15;
    if exp >= 0x1f {
        return sign | 0x7c00;
    }
    if exp <= 0 {
        if exp < -10 {
            return sign;
        }
        let m = mant | 0x0080_0000;
        let shift = (14 - exp) as u32;
        let half = m >> shift;
        let rem = m & ((1 << shift) - 1);
        let halfway = 1u32 << (shift - 1);
        let round = rem > halfway || (rem == halfway && (half & 1) == 1);
        return sign | ((half + u32::from(round)) as u16 & 0x7fff);
    }
    let mut half = ((exp as u32) << 10 | (mant >> 13)) as u16;
    let rem = mant & 0x1fff;
    if rem > 0x1000 || (rem == 0x1000 && (half & 1) == 1) {
        half = half.wrapping_add(1);
    }
    sign | half
}

/// `nvClearWord` (D:3826-3839): a 32-bit copy-engine fill word for the v1
/// texture format codes. Returns `false` for codes it does not handle.
///
/// Unorm channels clamp to `0..=1` and round; `R32Uint` truncates (the C
/// casts a `double`, undefined outside the unsigned range; Rust saturates).
pub fn clear_word(fcode: u32, c: [f64; 4]) -> Option<u32> {
    let to8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let r = to8(c[0]);
    let g = to8(c[1]);
    let b = to8(c[2]);
    let a = to8(c[3]);
    match fcode {
        3 => Some(r | g << 8 | b << 16 | a << 24),
        4 => Some(b | g << 8 | r << 16 | a << 24),
        6 => Some(
            u32::from(f32_to_f16_bits(c[0] as f32)) | u32::from(f32_to_f16_bits(c[1] as f32)) << 16,
        ),
        8 => Some((c[0] as f32).to_bits()),
        11 => Some(c[0] as u32),
        12 => Some((c[0] as u32) | (c[1] as u32) << 8 | (c[2] as u32) << 16 | (c[3] as u32) << 24),
        _ => None,
    }
}

/// `nvClearWordFmt` (D:3843-3860): 32-bit fill words for formats without a
/// v1 code. The copy engine writes 32-bit words, so 1- and 2-byte texels
/// repeat inside the word.
pub fn clear_word_fmt(fmt: PixelFormat, c: [f64; 4]) -> Option<u32> {
    let u = |v: f64| v as i64 as u32;
    let un16 = |v: f64| (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u32;
    match fmt {
        RG16Uint | RG16Sint => Some((u(c[0]) & 0xffff) | u(c[1]) << 16),
        RG16Unorm => Some(un16(c[0]) | un16(c[1]) << 16),
        R32Sint => Some(u(c[0])),
        RGBA8Sint => {
            Some((u(c[0]) & 0xff) | (u(c[1]) & 0xff) << 8 | (u(c[2]) & 0xff) << 16 | u(c[3]) << 24)
        }
        RG8Uint | RG8Sint => Some(((u(c[0]) & 0xff) | (u(c[1]) & 0xff) << 8) * 0x1_0001),
        R16Uint | R16Sint => Some((u(c[0]) & 0xffff) * 0x1_0001),
        R16Unorm => Some(un16(c[0]) * 0x1_0001),
        R8Sint => Some((u(c[0]) & 0xff) * 0x0101_0101),
        _ => None,
    }
}

/// Bit-field spans the tests and the shim's fault dumps use.
pub mod fields {
    pub const TIC_COMP: (u32, u32) = (0, 6);
    pub const TIC_VA_LO: (u32, u32) = (37, 63);
    pub const TIC_VA_HI: (u32, u32) = (64, 79);
    pub const TIC_HEADER_VERSION: (u32, u32) = (85, 87);
    pub const TIC_PITCH: (u32, u32) = (96, 111);
    pub const TIC_WIDTH: (u32, u32) = (128, 143);
    pub const TIC_SRGB: (u32, u32) = (150, 150);
    pub const TIC_TEXTURE_TYPE: (u32, u32) = (151, 154);
    pub const TIC_HEIGHT: (u32, u32) = (160, 175);
    pub const TIC_HEIGHT_BIT16: (u32, u32) = (146, 146);
    pub const TIC_DEPTH: (u32, u32) = (176, 189);
    pub const TIC_DEPTH_BIT14: (u32, u32) = (145, 145);
    pub const TIC_NORMALIZED: (u32, u32) = (191, 191);
    pub const TIC_BL_VA: (u32, u32) = (41, 63);
    pub const TIC_BL_Y0: (u32, u32) = (99, 101);
    pub const TIC_BL_Z0: (u32, u32) = (102, 104);
    pub const TIC_BL_MAX_MIP: (u32, u32) = (124, 127);
    pub const TIC_BL_RES_MIN_MIP: (u32, u32) = (224, 227);
    pub const TIC_BL_RES_MAX_MIP: (u32, u32) = (228, 231);
    pub const TSC_ADDR_U: (u32, u32) = (0, 2);
    pub const TSC_ADDR_V: (u32, u32) = (3, 5);
    pub const TSC_ADDR_W: (u32, u32) = (6, 8);
    pub const TSC_COMPARE_ENABLE: (u32, u32) = (9, 9);
    pub const TSC_COMPARE: (u32, u32) = (10, 12);
    pub const TSC_MAG: (u32, u32) = (32, 34);
    pub const TSC_MIN: (u32, u32) = (36, 37);
    pub const TSC_MIP: (u32, u32) = (38, 39);
    pub const TSC_ANISO_MAX: (u32, u32) = (20, 22);
    pub const TSC_LOD_MIN: (u32, u32) = (64, 75);
    pub const TSC_LOD_MAX: (u32, u32) = (76, 87);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_row_round_trips() {
        for row in TIC_FORMATS {
            assert_eq!(tic_format(row.format).unwrap().format, row.format);
        }
        assert_eq!(TIC_FORMATS.len(), PixelFormat::ALL.len());
    }

    #[test]
    fn float_to_half_basics() {
        assert_eq!(f32_to_f16_bits(0.0), 0x0000);
        assert_eq!(f32_to_f16_bits(1.0), 0x3c00);
        assert_eq!(f32_to_f16_bits(0.5), 0x3800);
        assert_eq!(f32_to_f16_bits(-2.0), 0xc000);
        assert_eq!(f32_to_f16_bits(65504.0), 0x7bff);
    }
}
