//! Tile / block-linear layout round-trips and descriptor-bit goldens.

use std::collections::HashSet;

use nvmtl_core::texhw::fields::*;
use nvmtl_core::texhw::*;

fn bits(d: &[u32; 8], span: (u32, u32)) -> u64 {
    get_bits(d, span.0, span.1)
}

#[test]
fn layout_golden_256_square_rgba8() {
    let l = tex_layout(256, 256, 1, 1, 1, 4, false, 1);
    assert_eq!(l.block_dim, 1);
    assert_eq!((l.width, l.height, l.depth), (256, 256, 1));
    assert_eq!((l.layers, l.levels), (1, 1));
    assert_eq!((l.y0, l.z0), (5, 0));
    assert_eq!(l.row_bytes[0], 1024);
    assert_eq!(l.rows[0], 256);
    assert_eq!(l.depth_per_level[0], 1);
    assert_eq!(l.ylog[0], 5);
    assert_eq!(l.zlog[0], 0);
    assert_eq!(l.offset[0], 0);
    // 64 * (8 << 5) * (1 << 0) = 16 KiB tile, one tile per level here.
    assert_eq!(l.array_stride, 262144);
    assert_eq!(l.size, 262144);
}

#[test]
fn layout_golden_3d() {
    let l = tex_layout(64, 64, 64, 1, 1, 4, true, 1);
    assert_eq!((l.y0, l.z0), (3, 5));
    assert_eq!(l.row_bytes[0], 256);
    assert_eq!(l.rows[0], 64);
    assert_eq!(l.depth_per_level[0], 64);
    assert_eq!(l.offset[0], 0);
    assert_eq!(l.array_stride, 1048576);
    assert_eq!(l.size, 1048576);
    // A non-3D view of the same shape collapses depth to one.
    let l2 = tex_layout(64, 64, 64, 1, 1, 4, false, 1);
    assert_eq!(l2.depth, 1);
    assert_eq!(l2.z0, 0);
}

#[test]
fn layout_mips_are_monotonic_and_aligned() {
    let l = tex_layout(256, 256, 1, 1, 9, 4, false, 1);
    assert_eq!(l.levels, 9);
    assert_eq!(l.offset[0], 0);
    assert_eq!(l.offset[1], 262144);
    assert_eq!(l.row_bytes[1], 512);
    assert_eq!(l.rows[1], 128);
    for i in 1..l.levels as usize {
        assert!(l.offset[i] > l.offset[i - 1]);
        assert_eq!(l.offset[i] % 64, 0);
        assert!(l.ylog[i] <= l.y0);
    }
    let tile = 64u64 << (l.y0 + l.z0);
    assert_eq!(l.array_stride % tile, 0);
    assert!(l.array_stride >= l.offset[8] + u64::from(l.row_bytes[8]) * u64::from(l.rows[8]));
}

#[test]
fn layout_defaults_and_clamps() {
    let l = tex_layout(8, 8, 1, 0, 0, 4, false, 1);
    assert_eq!(l.layers, 1);
    assert_eq!(l.levels, 1);
    let l = tex_layout(1, 1, 1, 2, 99, 4, false, 1);
    assert_eq!(l.levels, 16);
    assert_eq!(l.size, l.array_stride * 2);

    // BC block dimension: 8x8 texels is 2x2 blocks, so width/height are the
    // block counts in the layout.
    let l = tex_layout(8, 8, 1, 1, 1, 4, false, 4);
    assert_eq!(l.block_dim, 4);
    assert_eq!(l.y0, 0); // ceil(8/4)=2 rows -> ceil(2/8)=1 GOB row
    assert_eq!(l.row_bytes[0], 64);
    assert_eq!(l.rows[0], 8);
}

#[test]
fn level_dimensions() {
    let l = tex_layout(256, 128, 8, 1, 9, 4, true, 1);
    assert_eq!(l.level_dims(0), (256, 128, 8));
    assert_eq!(l.level_dims(1), (128, 64, 4));
    assert_eq!(l.level_dims(7), (2, 1, 1));
    assert_eq!(l.level_dims(30), (1, 1, 1));
    assert_eq!(l.level_offset(0), 0);
    assert_eq!(l.level_offset(100), l.offset[15]);
}

#[test]
fn ilog2ceil_values() {
    assert_eq!(ilog2ceil(0), 0);
    assert_eq!(ilog2ceil(1), 0);
    assert_eq!(ilog2ceil(2), 1);
    assert_eq!(ilog2ceil(3), 2);
    assert_eq!(ilog2ceil(4), 2);
    assert_eq!(ilog2ceil(5), 3);
    assert_eq!(ilog2ceil(1024), 10);
    assert_eq!(ilog2ceil(1025), 11);
    assert_eq!(ilog2ceil(1 << 31), 31);
    assert_eq!(ilog2ceil((1 << 31) + 1), 32);
}

fn enumerate_bl(b: &Bl) -> (HashSet<u64>, std::ops::Range<u64>) {
    let bytes = bl_bytes(b);
    let mut seen = HashSet::new();
    for z in 0..b.depth {
        for y in 0..b.rows {
            for x in 0..b.row_bytes {
                let off = bl_offset(b, x, y, z);
                assert!(off < bytes, "({x},{y},{z}) -> {off} >= {bytes}");
                assert!(seen.insert(off), "duplicate offset {off} at ({x},{y},{z})");
            }
        }
    }
    (seen, 0..bytes)
}

#[test]
fn block_linear_offset_is_a_bijection() {
    // 128 bytes wide = two GOB columns; 16 rows; 2^1 GOB rows.
    let b = Bl {
        row_bytes: 128,
        rows: 16,
        depth: 1,
        ylog: 1,
        zlog: 0,
        gob: 0,
    };
    let (seen, range) = enumerate_bl(&b);
    assert_eq!(seen.len(), 128 * 16);
    assert_eq!(seen, range.collect());

    // Depth blocks.
    let b = Bl {
        row_bytes: 128,
        rows: 16,
        depth: 2,
        ylog: 1,
        zlog: 1,
        gob: 0,
    };
    let (seen, _) = enumerate_bl(&b);
    assert_eq!(seen.len(), 128 * 16 * 2);

    for gob in [0, 1, 2] {
        let b = Bl {
            row_bytes: 64,
            rows: 32,
            depth: 1,
            ylog: 2,
            zlog: 0,
            gob,
        };
        let (seen, _) = enumerate_bl(&b);
        assert_eq!(seen.len(), 64 * 32, "gob {gob}");
    }
}

#[test]
fn block_linear_bytes_formula() {
    let b = Bl {
        row_bytes: 128,
        rows: 16,
        depth: 1,
        ylog: 1,
        zlog: 0,
        gob: 0,
    };
    // 2 GOB columns * 1 block row * 1 block depth * 2 GOBs per block * 512.
    assert_eq!(bl_bytes(&b), 2048);
    let padded = Bl { rows: 17, ..b };
    assert_eq!(bl_bytes(&padded), 4096);
    let deep = Bl {
        row_bytes: 64,
        rows: 8,
        depth: 3,
        ylog: 0,
        zlog: 1,
        gob: 0,
    };
    assert_eq!(bl_bytes(&deep), 2048);
}

#[test]
fn gob4_planar_byte_mapping() {
    // gob 4 pairs two 1-GOB blocks side by side, so a block-row must be an
    // even number of GOBs (128 bytes) for the pair to exist. `bl_bytes` is
    // the C formula and does not pad a lone GOB.
    let b = Bl {
        row_bytes: 128,
        rows: 8,
        depth: 1,
        ylog: 0,
        zlog: 0,
        gob: 4,
    };
    assert_eq!(bl_bytes(&b), 1024);
    let mut seen = HashSet::new();
    for y in 0..8 {
        for x in 0..128 {
            match bl_offset_gob4(&b, x, y) {
                Some(off) => {
                    assert!(off < 1024, "({x},{y}) -> {off}");
                    assert!(seen.insert(off), "duplicate {off} at ({x},{y})");
                }
                None => assert!(x % 8 > 4, "unexpected hole at x={x}"),
            }
        }
    }
    assert_eq!(seen.len(), 8 * 128 / 8 * 5);

    // With a 2-GOB block the pair is the block's own two GOBs.
    let b = Bl {
        row_bytes: 64,
        rows: 16,
        depth: 1,
        ylog: 1,
        zlog: 0,
        gob: 4,
    };
    assert_eq!(bl_bytes(&b), 1024);
    let mut seen = HashSet::new();
    for y in 0..16 {
        for x in 0..64 {
            if let Some(off) = bl_offset_gob4(&b, x, y) {
                assert!(off < 1024);
                assert!(seen.insert(off));
            }
        }
    }
    assert_eq!(seen.len(), 16 * 64 / 8 * 5);
    assert_eq!(
        bl_offset_gob4(
            &Bl {
                gob: 0,
                ylog: 0,
                zlog: 0,
                row_bytes: 64,
                rows: 8,
                depth: 1
            },
            0,
            0
        ),
        None
    );
}

#[test]
fn linear_tic_golden() {
    let d = tic_build(&TicDesc {
        format: PixelFormat::R8Unorm,
        va: 0x1000,
        pitch: 0x100,
        width: 64,
        height: 32,
    })
    .unwrap();
    assert_eq!(
        d,
        [
            0x7012_491D,
            0x0000_1000,
            0x0040_0000,
            0x0007_0008,
            0xE380_003F,
            0x8000_001F,
            0x0300_0000,
            0x0000_0000,
        ]
    );
    // The address round-trips through its two split fields.
    let va = (bits(&d, TIC_VA_LO) << 5) | (bits(&d, TIC_VA_HI) << 32);
    assert_eq!(va, 0x1000);
    assert_eq!(bits(&d, TIC_PITCH) << 5, 0x100);
    assert_eq!(bits(&d, TIC_WIDTH) + 1, 64);
    assert_eq!(bits(&d, TIC_HEIGHT) + 1, 32);
    assert_eq!(bits(&d, TIC_HEADER_VERSION), 2);
    assert_eq!(bits(&d, TIC_NORMALIZED), 1);
    assert_eq!(bits(&d, TIC_SRGB), 0);
}

#[test]
fn linear_tic_validation_boundaries() {
    let base = TicDesc {
        format: PixelFormat::RGBA8Unorm,
        va: 0x1000,
        pitch: 0x100,
        width: 16,
        height: 16,
    };
    assert!(tic_build(&base).is_some());
    assert!(tic_build(&TicDesc { width: 0, ..base }).is_none());
    assert!(tic_build(&TicDesc { height: 0, ..base }).is_none());
    assert!(tic_build(&TicDesc { va: 0x1001, ..base }).is_none());
    assert!(
        tic_build(&TicDesc {
            pitch: 0x101,
            ..base
        })
        .is_none()
    );
    assert!(tic_build(&TicDesc { va: 64, ..base }).is_some());
    assert!(
        tic_build(&TicDesc {
            pitch: (1 << 21) - 32,
            ..base
        })
        .is_some()
    );
    assert!(
        tic_build(&TicDesc {
            pitch: 1 << 21,
            ..base
        })
        .is_none()
    );
    assert!(
        tic_build(&TicDesc {
            width: 65536,
            ..base
        })
        .is_some()
    );
    assert!(
        tic_build(&TicDesc {
            width: 65537,
            ..base
        })
        .is_none()
    );
    assert!(
        tic_build(&TicDesc {
            height: 131072,
            ..base
        })
        .is_some()
    );
    assert!(
        tic_build(&TicDesc {
            height: 131073,
            ..base
        })
        .is_none()
    );
    assert!(
        tic_build(&TicDesc {
            va: 1 << 48,
            ..base
        })
        .is_none()
    );
}

#[test]
fn linear_tic_srgb_and_depth_stencil() {
    let srgb = tic_build(&TicDesc {
        format: PixelFormat::RGBA8Unorm_sRGB,
        va: 0,
        pitch: 0,
        width: 1,
        height: 1,
    })
    .unwrap();
    assert_eq!(bits(&srgb, TIC_SRGB), 1);

    let ds = tic_build(&TicDesc {
        format: PixelFormat::Depth32Float_Stencil8,
        va: 0,
        pitch: 0,
        width: 1,
        height: 1,
    })
    .unwrap();
    // R/G/B/A data types are FLOAT, except G which is UINT for stencil.
    assert_eq!(bits(&ds, (7, 9)), 7);
    assert_eq!(bits(&ds, (10, 12)), 4);
    assert_eq!(bits(&ds, (13, 15)), 7);
    assert_eq!(bits(&ds, (16, 18)), 7);

    // BGRA swaps R and B sources.
    let bgra = tic_build(&TicDesc {
        format: PixelFormat::BGRA8Unorm,
        va: 0,
        pitch: 0,
        width: 1,
        height: 1,
    })
    .unwrap();
    assert_eq!(get_bits(&bgra, 19, 21), 4);
    assert_eq!(get_bits(&bgra, 22, 24), 3);
    assert_eq!(get_bits(&bgra, 25, 27), 2);
}

#[test]
fn block_linear_tic_golden() {
    let layout = tex_layout(64, 64, 1, 4, 3, 4, false, 1);
    let d = tic_build_bl(&TicBlDesc {
        format: PixelFormat::RGBA8Unorm,
        va: 0x2000,
        texture_type: texture_type_tic(TextureType::Type2DArray),
        layout: &layout,
    })
    .unwrap();
    assert_eq!(bits(&d, TIC_HEADER_VERSION), 3);
    assert_eq!(bits(&d, TIC_BL_VA), 0x10); // 0x2000 >> 9
    assert_eq!(bits(&d, TIC_BL_Y0), 3);
    assert_eq!(bits(&d, TIC_BL_Z0), 0);
    assert_eq!(bits(&d, TIC_BL_MAX_MIP), 2);
    assert_eq!(bits(&d, TIC_WIDTH) + 1, 64);
    assert_eq!(bits(&d, TIC_HEIGHT) + 1, 64);
    // type 5 (2DArray): DEPTH_MINUS_ONE = layers - 1 = 3.
    assert_eq!(bits(&d, TIC_TEXTURE_TYPE), 5);
    assert_eq!(bits(&d, TIC_DEPTH), 3);
    assert_eq!(bits(&d, TIC_DEPTH_BIT14), 0);
    assert_eq!(bits(&d, TIC_BL_RES_MIN_MIP), 0);
    assert_eq!(bits(&d, TIC_BL_RES_MAX_MIP), 2);

    // 1DArray type 4: height minus one is forced to 0.
    let d = tic_build_bl(&TicBlDesc {
        format: PixelFormat::R8Unorm,
        va: 0,
        texture_type: 4,
        layout: &layout,
    })
    .unwrap();
    assert_eq!(bits(&d, TIC_HEIGHT), 0);
    assert_eq!(bits(&d, TIC_HEIGHT_BIT16), 0);
    assert_eq!(bits(&d, TIC_DEPTH), 3);

    // Cube array: layers / 6 - 1.
    let cube = tex_layout(16, 16, 1, 12, 1, 4, false, 1);
    let d = tic_build_bl(&TicBlDesc {
        format: PixelFormat::RGBA8Unorm,
        va: 0,
        texture_type: 8,
        layout: &cube,
    })
    .unwrap();
    assert_eq!(bits(&d, TIC_DEPTH), 1);

    // 3D: depth - 1.
    let l3 = tex_layout(16, 16, 8, 1, 1, 4, true, 1);
    let d = tic_build_bl(&TicBlDesc {
        format: PixelFormat::RGBA8Unorm,
        va: 0,
        texture_type: 2,
        layout: &l3,
    })
    .unwrap();
    assert_eq!(bits(&d, TIC_DEPTH), 7);

    // Alignment and 48-bit address gate.
    assert!(
        tic_build_bl(&TicBlDesc {
            format: PixelFormat::RGBA8Unorm,
            va: 0x2001,
            texture_type: 5,
            layout: &layout
        })
        .is_none()
    );
    assert!(
        tic_build_bl(&TicBlDesc {
            format: PixelFormat::RGBA8Unorm,
            va: 1 << 48,
            texture_type: 5,
            layout: &layout
        })
        .is_none()
    );
}

#[test]
fn swizzle_rewrites_component_sources() {
    let mut d = tic_build(&TicDesc {
        format: PixelFormat::RG8Unorm,
        va: 0,
        pitch: 0,
        width: 1,
        height: 1,
    })
    .unwrap();
    assert!(tic_apply_swizzle(
        &mut d,
        PixelFormat::RG8Unorm,
        [Swizzle::Zero, Swizzle::One, Swizzle::Red, Swizzle::Green]
    ));
    // RG8: sx = R (2), sy = G (3), one = 7 (UNORM).
    assert_eq!(get_bits(&d, 19, 21), 0);
    assert_eq!(get_bits(&d, 22, 24), 7);
    assert_eq!(get_bits(&d, 25, 27), 2);
    assert_eq!(get_bits(&d, 28, 30), 3);

    // Integer formats use 6 for "one".
    let mut d = tic_build(&TicDesc {
        format: PixelFormat::R8Uint,
        va: 0,
        pitch: 0,
        width: 1,
        height: 1,
    })
    .unwrap();
    tic_apply_swizzle(&mut d, PixelFormat::R8Uint, [Swizzle::One; 4]);
    for c in 0..4 {
        assert_eq!(get_bits(&d, 19 + 3 * c, 21 + 3 * c), 6);
    }
}

#[test]
fn sampler_descriptor_golden() {
    let t = TscDesc {
        min_filter: 2,
        mag_filter: 2,
        mip_filter: 2,
        lod_max: 15.0,
        ..TscDesc::default()
    };
    assert_eq!(
        tsc_descriptor(&t),
        [
            0x0000_2092,
            0x0000_02A2,
            0x00F0_0000,
            0x0000_0000,
            0x0000_0000,
            0x0000_0000,
            0x0000_0000,
            0x0000_0000,
        ]
    );
    // FLOAT_COORD_NORMALIZATION is the *inverse*: set only for 0..1 off.
    let t = TscDesc {
        normalized: false,
        ..TscDesc::default()
    };
    assert_eq!(bits(&tsc_descriptor(&t), (57, 57)), 1);

    // Compare: bit 9 and compare-1 in 10..12.
    let t = TscDesc {
        compare: 2,
        ..TscDesc::default()
    };
    let d = tsc_descriptor(&t);
    assert_eq!(bits(&d, TSC_COMPARE_ENABLE), 1);
    assert_eq!(bits(&d, TSC_COMPARE), 1);

    // 16x anisotropy: MAX_ANISOTROPY 7, MIN_FILTER aniso, tri 0.
    let t = TscDesc {
        min_filter: 2,
        anisotropy: 16,
        ..TscDesc::default()
    };
    let d = tsc_descriptor(&t);
    assert_eq!(bits(&d, TSC_ANISO_MAX), 7);
    assert_eq!(bits(&d, TSC_MIN), 3);
    let t = TscDesc {
        min_filter: 2,
        anisotropy: 4,
        ..TscDesc::default()
    };
    assert_eq!(bits(&tsc_descriptor(&t), (58, 62)), 6);
    let t = TscDesc {
        min_filter: 2,
        anisotropy: 2,
        ..TscDesc::default()
    };
    let d = tsc_descriptor(&t);
    assert_eq!(bits(&d, TSC_ANISO_MAX), 1);
    assert_eq!(bits(&d, (58, 62)), 4);

    // Border colours.
    let t = TscDesc {
        border: 2,
        ..TscDesc::default()
    };
    assert_eq!(&tsc_descriptor(&t)[4..8], &[0x3F80_0000; 4]);
    let t = TscDesc {
        border: 1,
        ..TscDesc::default()
    };
    assert_eq!(tsc_descriptor(&t)[4..8], [0, 0, 0, 0x3F80_0000]);
}

#[test]
fn sampler_from_metal_descriptor() {
    let t = sampler_desc(
        MinMagFilter::Linear,
        MinMagFilter::Linear,
        MipFilter::Linear,
        AddressMode::Repeat,
        AddressMode::MirrorRepeat,
        AddressMode::ClampToEdge,
        false,
        -1.0,
        100.0,
        CompareFunction::GreaterEqual,
        BorderColor::OpaqueWhite,
        8,
    );
    assert_eq!(t.min_filter, 2);
    assert_eq!(t.mag_filter, 2);
    assert_eq!(t.mip_filter, 3);
    assert_eq!((t.addr_u, t.addr_v, t.addr_w), (0, 1, 2));
    assert_eq!(t.compare, 5); // GreaterEqual = 4, +1
    assert_eq!(t.border, 0); // no ClampToBorderColor address mode
    assert_eq!(t.lod_min, -1.0);
    assert_eq!(ufix48(t.lod_min), 0); // negative clamps to 0
    assert_eq!(ufix48(t.lod_max), 4093);

    // Border is only selected by a ClampToBorderColor address mode.
    let t = sampler_desc(
        MinMagFilter::Nearest,
        MinMagFilter::Nearest,
        MipFilter::NotMipmapped,
        AddressMode::ClampToEdge,
        AddressMode::ClampToZero,
        AddressMode::ClampToEdge,
        true,
        0.0,
        0.0,
        CompareFunction::Never,
        BorderColor::OpaqueWhite,
        1,
    );
    assert_eq!(t.border, 0);
    assert_eq!(t.compare, 0);
    assert_eq!(t.addr_v, 3);
    assert_eq!(t.mip_filter, 1);
    assert_eq!(addr_mode(AddressMode::MirrorClampToEdge), 5);
    assert_eq!(addr_mode(AddressMode::ClampToBorderColor), 3);
}

#[test]
fn air_sampler_word_decodes() {
    let mut bits_in = 0u64;
    bits_in |= 2; // s repeat
    bits_in |= 3 << 3; // t mirror repeat
    bits_in |= 1 << 6; // r clamp to edge
    bits_in |= 1 << 9; // mag linear
    bits_in |= 1 << 11; // min linear
    bits_in |= 2 << 13; // mip linear
    bits_in |= 1 << 15; // pixel coordinates
    bits_in |= 1 << 16; // compare = 1 (less)
    bits_in |= 0x3C00 << 24; // lod min 1.0
    bits_in |= 0x3800 << 40; // lod max 0.5
    bits_in |= 2 << 56; // border white

    let t = tsc_from_air_bits(bits_in);
    assert_eq!(t.min_filter, 2);
    assert_eq!(t.mag_filter, 2);
    assert_eq!(t.mip_filter, 3);
    assert_eq!((t.addr_u, t.addr_v, t.addr_w), (0, 1, 2));
    assert!(!t.normalized);
    assert_eq!(t.lod_min, 1.0);
    assert_eq!(t.lod_max, 0.5);
    assert_eq!(t.compare, 2); // cmp[1]
    assert_eq!(t.border, 2);
    assert_eq!(t.anisotropy, 1);

    // Bits 16..19 outside the 9-entry compare table mean "no compare".
    let t = tsc_from_air_bits(15 << 16);
    assert_eq!(t.compare, 0);
    // Out-of-range border bits are masked to two bits.
    assert_eq!(tsc_from_air_bits(3 << 56).border, 3);
}

#[test]
fn address_mode_and_half_decoder() {
    assert_eq!(half2f(0x3C00), 1.0);
    assert_eq!(half2f(0x3800), 0.5);
    assert_eq!(half2f(0x0000), 0.0);
    assert_eq!(half2f(0xC000), -2.0);
    assert_eq!(half2f(0x0001), 1.0 / 16777216.0);
    assert_eq!(ufix48(0.0), 0);
    assert_eq!(ufix48(-1.0), 0);
    assert_eq!(ufix48(1.0), 256);
    assert_eq!(ufix48(15.99), 4093);
    assert_eq!(ufix48(100.0), 4093);
}

#[test]
fn format_tables() {
    assert_eq!(TIC_FORMATS.len(), 64);
    assert_eq!(TIC_FORMATS.len(), PixelFormat::ALL.len());
    for fmt in PixelFormat::ALL {
        assert!(tic_format(*fmt).is_some(), "{fmt:?}");
        assert!(format_bytes(*fmt) > 0, "{fmt:?}");
    }
    for fmt in [
        PixelFormat::BC1_RGBA,
        PixelFormat::BC1_RGBA_sRGB,
        PixelFormat::BC2_RGBA,
        PixelFormat::BC2_RGBA_sRGB,
        PixelFormat::BC3_RGBA,
        PixelFormat::BC3_RGBA_sRGB,
        PixelFormat::BC4_RUnorm,
        PixelFormat::BC4_RSnorm,
        PixelFormat::BC5_RGUnorm,
        PixelFormat::BC5_RGSnorm,
        PixelFormat::BC6H_RGBFloat,
        PixelFormat::BC6H_RGBUfloat,
        PixelFormat::BC7_RGBAUnorm,
        PixelFormat::BC7_RGBAUnorm_sRGB,
    ] {
        assert_eq!(format_block_dim(fmt), 4, "{fmt:?}");
    }
    assert_eq!(format_block_dim(PixelFormat::RGBA8Unorm), 1);

    assert_eq!(format_bytes(PixelFormat::R8Unorm), 1);
    assert_eq!(format_bytes(PixelFormat::RG8Unorm), 2);
    assert_eq!(format_bytes(PixelFormat::RGBA8Unorm), 4);
    assert_eq!(format_bytes(PixelFormat::BC1_RGBA), 8);
    assert_eq!(format_bytes(PixelFormat::BC3_RGBA), 16);
    assert_eq!(format_bytes(PixelFormat::Depth32Float_Stencil8), 8);
    assert_eq!(format_bytes(PixelFormat::X32_Stencil8), 4);
    assert_eq!(format_bytes(PixelFormat::RGBA32Float), 16);
    assert_eq!(format_bytes(PixelFormat::RG16Unorm), 4);
    assert_eq!(format_bytes(PixelFormat::RGB10A2Unorm), 4);

    assert_eq!(format_int_kind(PixelFormat::R8Uint), 1);
    assert_eq!(format_int_kind(PixelFormat::R8Sint), 2);
    assert_eq!(format_int_kind(PixelFormat::R8Unorm), 0);

    assert_eq!(legacy_format_code(PixelFormat::BGRA8Unorm), (4, 4));
    assert_eq!(legacy_format_code(PixelFormat::RGBA16Float), (7, 8));
    assert_eq!(legacy_format_code(PixelFormat::Depth32Float), (8, 4));
    assert_eq!(legacy_format_code(PixelFormat::RGBA32Uint), (13, 16));
    assert_eq!(legacy_format_code(PixelFormat::BC1_RGBA), (0, 0));
}

#[test]
fn zeta_tables() {
    let z = zeta_format(PixelFormat::Depth24Unorm_Stencil8).unwrap();
    assert_eq!((z.zt, z.has_depth, z.has_stencil), (0x16, true, true));
    assert_eq!(zeta_format(PixelFormat::RGBA8Unorm), None);
    assert_eq!(zeta_kind(PixelFormat::Depth16Unorm), 0x01);
    assert_eq!(zeta_kind(PixelFormat::Stencil8), 0x02);
    assert_eq!(zeta_kind(PixelFormat::Depth24Unorm_Stencil8), 0x03);
    assert_eq!(zeta_kind(PixelFormat::Depth32Float_Stencil8), 0x04);
    assert_eq!(zeta_kind(PixelFormat::Depth32Float), 0x06);
    assert_eq!(zeta_bytes(PixelFormat::Depth16Unorm), 2);
    assert_eq!(zeta_bytes(PixelFormat::Stencil8), 1);
    assert_eq!(zeta_bytes(PixelFormat::Depth24Unorm_Stencil8), 4);
    assert_eq!(zeta_bytes(PixelFormat::Depth32Float_Stencil8), 8);
    assert_eq!(zeta_bytes(PixelFormat::R8Unorm), 0);
}

#[test]
fn texture_type_codes() {
    assert_eq!(texture_type_tic(TextureType::Type1D), 0);
    assert_eq!(texture_type_tic(TextureType::Type2D), 1);
    assert_eq!(texture_type_tic(TextureType::Type3D), 2);
    assert_eq!(texture_type_tic(TextureType::TypeCube), 3);
    assert_eq!(texture_type_tic(TextureType::Type1DArray), 4);
    assert_eq!(texture_type_tic(TextureType::Type2DArray), 5);
    assert_eq!(texture_type_tic(TextureType::TypeCubeArray), 8);
    assert_eq!(texture_type_tic(TextureType::Type2DMultisample), 1);
}

#[test]
fn clear_word_conversions() {
    assert_eq!(clear_word(3, [1.0, 0.5, 0.0, 1.0]), Some(0xFF00_80FF));
    assert_eq!(clear_word(4, [1.0, 0.5, 0.0, 1.0]), Some(0xFFFF_8000));
    assert_eq!(clear_word(6, [1.0, 0.5, 0.0, 0.0]), Some(0x3800_3C00));
    assert_eq!(clear_word(8, [1.5, 0.0, 0.0, 0.0]), Some(0x3FC0_0000));
    assert_eq!(clear_word(11, [7.9, 0.0, 0.0, 0.0]), Some(7));
    assert_eq!(clear_word(12, [1.0, 2.0, 3.0, 4.0]), Some(0x0403_0201));
    assert_eq!(clear_word(1, [0.0; 4]), None);

    assert_eq!(
        clear_word_fmt(PixelFormat::RG8Uint, [1.0, 2.0, 0.0, 0.0]),
        Some(0x0201_0201)
    );
    assert_eq!(
        clear_word_fmt(PixelFormat::R16Unorm, [1.0, 0.0, 0.0, 0.0]),
        Some(0xFFFF_FFFF)
    );
    assert_eq!(
        clear_word_fmt(PixelFormat::RG16Unorm, [0.5, 1.0, 0.0, 0.0]),
        Some(0xFFFF_8000)
    );
    assert_eq!(
        clear_word_fmt(PixelFormat::RGBA8Sint, [1.0, 2.0, 3.0, 4.0]),
        Some(0x0403_0201)
    );
    assert_eq!(
        clear_word_fmt(PixelFormat::R16Uint, [3.0, 0.0, 0.0, 0.0]),
        Some(0x0003_0003)
    );
    assert_eq!(clear_word_fmt(PixelFormat::R8Unorm, [0.0; 4]), None);
}
