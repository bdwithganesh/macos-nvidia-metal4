//! Fixed 3D state encodings and small pipeline tables.
//!
//! Source: `NVMTLDriver/NVMTLDevice.m`
//!
//! * `nvColorTargetFormat` — D:2770-2798 (`SET_COLOR_TARGET_FORMAT`)
//! * `nvVertexFormat` — D:2800-2835 (`SET_VERTEX_ATTRIBUTE_A` widths/type/swap)
//! * `nvBlendFactor` — D:2837-2849
//! * `nvBlendOp` — D:2851-2857
//! * draw topology table — D:3316-3318
//! * `maxTotalThreadsPerThreadgroup` / `threadExecutionWidth` — D:2759-2765
//!
//! These are the driver's state tables: the values a draw or pipeline pushes
//! into the GR class. They are pure mappings and are tested one row at a
//! time against the C.

#![allow(non_camel_case_types)]

use crate::texhw::PixelFormat;

/// `SET_COLOR_TARGET_FORMAT` for a render target (`nvColorTargetFormat`,
/// D:2770-2798). `0` means the format is not a render target.
pub fn color_target_format(f: PixelFormat) -> u32 {
    use PixelFormat::*;
    match f {
        BGRA8Unorm => 0xCF,
        BGRA8Unorm_sRGB => 0xD0,
        RGBA8Unorm => 0xD5,
        RGBA8Unorm_sRGB => 0xD6,
        RGBA8Uint => 0xD9,
        RGB10A2Unorm => 0xD1,
        BGR10A2Unorm => 0xDF,
        RGBA16Float => 0xCA,
        RGBA32Float => 0xC0,
        RG32Float => 0xCB,
        RG16Float => 0xDE,
        RG16Unorm => 0xDA,
        RG11B10Float => 0xE0,
        R32Uint => 0xE4,
        R32Float => 0xE5,
        RG8Unorm => 0xEA,
        R16Unorm => 0xEE,
        R16Uint => 0xF1,
        R16Float => 0xF2,
        R8Unorm => 0xF3,
        R8Uint => 0xF6,
        RG16Uint => 0xDD,
        RGBA16Uint => 0xC9,
        RGBA16Sint => 0xC8,
        RGBA16Unorm => 0xC6,
        RGBA32Uint => 0xC2,
        RGBA32Sint => 0xC1,
        RG32Uint => 0xCD,
        RGBA8Sint => 0xD8,
        R32Sint => 0xE3,
        R16Sint => 0xF0,
        R8Sint => 0xF5,
        R8Snorm => 0xF4,
        RG8Snorm => 0xEB,
        RGBA8Snorm => 0xD7,
        R16Snorm => 0xEF,
        RG16Snorm => 0xDB,
        RGBA16Snorm => 0xC7,
        RG8Sint => 0xEC,
        RG8Uint => 0xED,
        RG16Sint => 0xDC,
        RG32Sint => 0xCC,
        _ => 0,
    }
}

/// `COMPONENT_BIT_WIDTHS` numeric-type codes (`nvVertexFormat`, D:2802).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexType {
    SNorm = 1,
    UNorm = 2,
    SInt = 3,
    UInt = 4,
    Float = 7,
}

/// `SET_VERTEX_ATTRIBUTE_A` fields for one vertex format (D:2801-2835).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VertexAttr {
    pub widths: u32,
    pub ty: VertexType,
    pub swap_rb: bool,
}

/// `MTLVertexFormat` values the driver lowers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexFormat {
    Float,
    Float2,
    Float3,
    Float4,
    Half,
    Half2,
    Half3,
    Half4,
    Int,
    Int2,
    Int3,
    Int4,
    UInt,
    UInt2,
    UInt3,
    UInt4,
    UChar4Normalized,
    UChar4Normalized_BGRA,
    Char4Normalized,
    UChar4,
    UChar2Normalized,
    UShort2Normalized,
    Short2Normalized,
    UShort4Normalized,
    Short4Normalized,
    UShort2,
    Short2,
    UInt1010102Normalized,
}

impl VertexFormat {
    pub const ALL: &'static [VertexFormat] = &[
        VertexFormat::Float,
        VertexFormat::Float2,
        VertexFormat::Float3,
        VertexFormat::Float4,
        VertexFormat::Half,
        VertexFormat::Half2,
        VertexFormat::Half3,
        VertexFormat::Half4,
        VertexFormat::Int,
        VertexFormat::Int2,
        VertexFormat::Int3,
        VertexFormat::Int4,
        VertexFormat::UInt,
        VertexFormat::UInt2,
        VertexFormat::UInt3,
        VertexFormat::UInt4,
        VertexFormat::UChar4Normalized,
        VertexFormat::UChar4Normalized_BGRA,
        VertexFormat::Char4Normalized,
        VertexFormat::UChar4,
        VertexFormat::UChar2Normalized,
        VertexFormat::UShort2Normalized,
        VertexFormat::Short2Normalized,
        VertexFormat::UShort4Normalized,
        VertexFormat::Short4Normalized,
        VertexFormat::UShort2,
        VertexFormat::Short2,
        VertexFormat::UInt1010102Normalized,
    ];
}

/// `nvVertexFormat` (D:2801-2835). `None` is the C's `return false`.
pub fn vertex_format(f: VertexFormat) -> Option<VertexAttr> {
    use VertexFormat::*;
    let (widths, ty, swap) = match f {
        Float => (0x12, VertexType::Float, false),
        Float2 => (0x04, VertexType::Float, false),
        Float3 => (0x02, VertexType::Float, false),
        Float4 => (0x01, VertexType::Float, false),
        Half => (0x1b, VertexType::Float, false),
        Half2 => (0x0f, VertexType::Float, false),
        Half3 => (0x05, VertexType::Float, false),
        Half4 => (0x03, VertexType::Float, false),
        Int => (0x12, VertexType::SInt, false),
        Int2 => (0x04, VertexType::SInt, false),
        Int3 => (0x02, VertexType::SInt, false),
        Int4 => (0x01, VertexType::SInt, false),
        UInt => (0x12, VertexType::UInt, false),
        UInt2 => (0x04, VertexType::UInt, false),
        UInt3 => (0x02, VertexType::UInt, false),
        UInt4 => (0x01, VertexType::UInt, false),
        UChar4Normalized => (0x0a, VertexType::UNorm, false),
        UChar4Normalized_BGRA => (0x0a, VertexType::UNorm, true),
        Char4Normalized => (0x0a, VertexType::SNorm, false),
        UChar4 => (0x0a, VertexType::UInt, false),
        UChar2Normalized => (0x18, VertexType::UNorm, false),
        UShort2Normalized => (0x0f, VertexType::UNorm, false),
        Short2Normalized => (0x0f, VertexType::SNorm, false),
        UShort4Normalized => (0x03, VertexType::UNorm, false),
        Short4Normalized => (0x03, VertexType::SNorm, false),
        UShort2 => (0x0f, VertexType::UInt, false),
        Short2 => (0x0f, VertexType::SInt, false),
        UInt1010102Normalized => (0x30, VertexType::UNorm, false),
    };
    Some(VertexAttr {
        widths,
        ty,
        swap_rb: swap,
    })
}

/// `MTLBlendFactor` values the driver maps (`nvBlendFactor`, D:2839-2847).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendFactor {
    Zero,
    One,
    SourceColor,
    OneMinusSourceColor,
    SourceAlpha,
    OneMinusSourceAlpha,
    DestinationColor,
    OneMinusDestinationColor,
    DestinationAlpha,
    OneMinusDestinationAlpha,
    SourceAlphaSaturated,
    BlendColor,
    OneMinusBlendColor,
    BlendAlpha,
    OneMinusBlendAlpha,
}

/// `nvBlendFactor` (D:2837-2849). The `default:` arm is `0x4001`.
pub fn blend_factor(f: BlendFactor) -> u32 {
    use BlendFactor::*;
    match f {
        Zero => 0x4000,
        One => 0x4001,
        SourceColor => 0x4300,
        OneMinusSourceColor => 0x4301,
        SourceAlpha => 0x4302,
        OneMinusSourceAlpha => 0x4303,
        DestinationAlpha => 0x4304,
        OneMinusDestinationAlpha => 0x4305,
        DestinationColor => 0x4306,
        OneMinusDestinationColor => 0x4307,
        SourceAlphaSaturated => 0x4308,
        BlendColor => 0xC001,
        OneMinusBlendColor => 0xC002,
        BlendAlpha => 0xC003,
        OneMinusBlendAlpha => 0xC004,
    }
}

/// `MTLBlendOperation`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendOperation {
    Add,
    Subtract,
    ReverseSubtract,
    Min,
    Max,
}

/// `nvBlendOp` (D:2851-2857). The `default:` arm is `0x8006` (add).
pub fn blend_op(o: BlendOperation) -> u32 {
    match o {
        BlendOperation::Add => 0x8006,
        BlendOperation::Subtract => 0x800A,
        BlendOperation::ReverseSubtract => 0x800B,
        BlendOperation::Min => 0x8007,
        BlendOperation::Max => 0x8008,
    }
}

/// The draw topology table (D:3316): point, line, line strip, triangle,
/// triangle strip.
pub const TOPOLOGY: [u32; 5] = [0, 1, 3, 4, 5];
/// `0xe` is `PATCH` for a tessellated draw (D:3318).
pub const TOPOLOGY_PATCH: u32 = 0xE;

/// `d.topology` from `MTLPrimitiveType` and the patch flag (D:3316-3318).
/// Unknown primitive values use the triangle code 4.
pub fn topology(primitive: u64, patch: bool) -> u32 {
    if patch {
        return TOPOLOGY_PATCH;
    }
    if primitive < 5 {
        TOPOLOGY[primitive as usize]
    } else {
        4
    }
}

/// `threadExecutionWidth` (D:2765).
pub const THREAD_EXECUTION_WIDTH: u32 = 32;

/// `maxTotalThreadsPerThreadgroup` (D:2759-2764): the largest multiple of the
/// warp size that fits the 64K-register file in 8-register units.
pub fn max_total_threads_per_threadgroup(regs: u32) -> u32 {
    let r = (regs + 7) & !7u32;
    if r == 0 {
        return 1024;
    }
    let warps = 65536 / (u64::from(r) * 32);
    if warps >= 32 {
        1024
    } else {
        (warps * 32) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_target_rows() {
        assert_eq!(color_target_format(PixelFormat::BGRA8Unorm), 0xCF);
        assert_eq!(color_target_format(PixelFormat::R32Float), 0xE5);
        assert_eq!(color_target_format(PixelFormat::RGBA8Unorm), 0xD5);
        assert_eq!(color_target_format(PixelFormat::RGBA16Float), 0xCA);
        assert_eq!(color_target_format(PixelFormat::R8Unorm), 0xF3);
        assert_eq!(color_target_format(PixelFormat::R32Uint), 0xE4);
        assert_eq!(color_target_format(PixelFormat::Depth32Float), 0);
        assert_eq!(color_target_format(PixelFormat::BC1_RGBA), 0);
    }

    #[test]
    fn vertex_rows() {
        for f in VertexFormat::ALL {
            assert!(vertex_format(*f).is_some(), "{f:?}");
        }
        assert_eq!(
            vertex_format(VertexFormat::Float4),
            Some(VertexAttr {
                widths: 0x01,
                ty: VertexType::Float,
                swap_rb: false
            })
        );
        assert_eq!(
            vertex_format(VertexFormat::UChar4Normalized_BGRA),
            Some(VertexAttr {
                widths: 0x0a,
                ty: VertexType::UNorm,
                swap_rb: true
            })
        );
        assert_eq!(vertex_format(VertexFormat::UShort2).unwrap().widths, 0x0f);
        assert_eq!(
            vertex_format(VertexFormat::UShort2).unwrap().ty,
            VertexType::UInt
        );
        assert_eq!(
            vertex_format(VertexFormat::Short2).unwrap().ty,
            VertexType::SInt
        );
    }

    #[test]
    fn blend_rows() {
        assert_eq!(blend_factor(BlendFactor::Zero), 0x4000);
        assert_eq!(blend_factor(BlendFactor::One), 0x4001);
        assert_eq!(blend_factor(BlendFactor::SourceColor), 0x4300);
        assert_eq!(blend_factor(BlendFactor::SourceAlphaSaturated), 0x4308);
        assert_eq!(blend_factor(BlendFactor::BlendColor), 0xC001);
        assert_eq!(blend_factor(BlendFactor::OneMinusBlendAlpha), 0xC004);
        assert_eq!(blend_op(BlendOperation::Add), 0x8006);
        assert_eq!(blend_op(BlendOperation::Subtract), 0x800A);
        assert_eq!(blend_op(BlendOperation::ReverseSubtract), 0x800B);
        assert_eq!(blend_op(BlendOperation::Min), 0x8007);
        assert_eq!(blend_op(BlendOperation::Max), 0x8008);
    }

    #[test]
    fn topology_rows() {
        assert_eq!(topology(0, false), 0);
        assert_eq!(topology(1, false), 1);
        assert_eq!(topology(2, false), 3);
        assert_eq!(topology(3, false), 4);
        assert_eq!(topology(4, false), 5);
        assert_eq!(topology(5, false), 4);
        assert_eq!(topology(99, false), 4);
        assert_eq!(topology(3, true), TOPOLOGY_PATCH);
    }

    #[test]
    fn threadgroup_sizing() {
        assert_eq!(max_total_threads_per_threadgroup(0), 1024);
        assert_eq!(max_total_threads_per_threadgroup(1), 1024);
        assert_eq!(max_total_threads_per_threadgroup(64), 1024);
        // 65 regs rounds to 72: 65536 / (72*32) = 28 warps -> 896 threads.
        assert_eq!(max_total_threads_per_threadgroup(65), 896);
        // 128 regs: 65536 / 4096 = 16 warps -> 512 threads.
        assert_eq!(max_total_threads_per_threadgroup(128), 512);
        assert_eq!(max_total_threads_per_threadgroup(255), 256);
    }
}
