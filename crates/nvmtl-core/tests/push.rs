//! Constant-buffer layout and fill tests for the two `nv*Push` builders.

use nvmtl_core::push::*;

#[test]
fn stage_layout_offsets() {
    let shape = StageShape {
        nbuf: 1,
        ntex: 1,
        nsamp: 1,
        nconst_samp: 1,
        cdata_dword: 0,
        rt_read_mask: 0,
        rt_read_dword: 0,
    };
    let l = stage_push_layout(shape).unwrap();
    assert_eq!(l.tex_base, 2);
    assert_eq!(l.samp_base, 4);
    assert_eq!(l.base_word, 6);
    assert_eq!(l.total, 8);
    assert_eq!(l.buffer(0), 0);
    assert_eq!(l.texture(0), 2);
    assert_eq!(l.sampler(0), 4);
    assert_eq!(l.const_sampler(0, 1), 5);
    assert_eq!(l.rt_read_dword, 0);

    // Constant data pointer can extend the record.
    let l = stage_push_layout(StageShape {
        cdata_dword: 20,
        ..shape
    })
    .unwrap();
    assert_eq!(l.total, 22);
}

#[test]
fn stage_layout_framebuffer_fetch() {
    // Bits 1 and 3 set: four slots starting at dword 10.
    let shape = StageShape {
        nbuf: 1,
        ntex: 0,
        nsamp: 0,
        nconst_samp: 0,
        cdata_dword: 0,
        rt_read_mask: 0b1010,
        rt_read_dword: 10,
    };
    let l = stage_push_layout(shape).unwrap();
    assert_eq!(l.rt_read_bits, 4);
    assert_eq!(l.total, 18);
    assert_eq!(l.rt_read(1), 12);
    assert_eq!(l.rt_read(3), 16);
}

#[test]
fn stage_layout_limits() {
    let base = StageShape::default();
    assert!(stage_push_layout(StageShape { nbuf: 256, ..base }).is_some());
    assert!(stage_push_layout(StageShape { nbuf: 257, ..base }).is_none());
    assert!(stage_push_layout(StageShape { ntex: 257, ..base }).is_none());
    assert!(stage_push_layout(StageShape { nsamp: 65, ..base }).is_none());
    assert!(
        stage_push_layout(StageShape {
            nconst_samp: 65,
            ..base
        })
        .is_none()
    );
    assert!(
        stage_push_layout(StageShape {
            cdata_dword: 1023,
            ..base
        })
        .is_none()
    );
    // rtReadDword > 1024 is refused.
    assert!(
        stage_push_layout(StageShape {
            rt_read_mask: 1,
            rt_read_dword: 1025,
            ..base
        })
        .is_none()
    );
    // 1024 dwords total is the ceiling.
    assert!(
        stage_push_layout(StageShape {
            nbuf: 256,
            ntex: 256,
            nsamp: 64,
            nconst_samp: 64,
            ..base
        })
        .is_none()
    );
}

#[test]
fn stage_fill_golden() {
    let shape = StageShape {
        nbuf: 2,
        ntex: 1,
        nsamp: 1,
        nconst_samp: 2,
        cdata_dword: 16,
        rt_read_mask: 1,
        rt_read_dword: 20,
    };
    let l = stage_push_layout(shape).unwrap();
    assert_eq!(l.tex_base, 4);
    assert_eq!(l.samp_base, 6);
    assert_eq!(l.base_word, 9);
    assert_eq!(l.total, 22);
    let push = fill_stage_push(
        l,
        shape,
        &[Some(0x1122_3344_5566_7788), None],
        0xDEAD_0000,
        &[Some(0x99AA_BBCC_DDEE_FF00)],
        &[Some(7)],
        &[9, 10],
        -3,
        0x42,
        Some(0x2A00_0000_4000),
        &[Some(0x5151_6162)],
    )
    .unwrap();
    assert_eq!(push.len(), 22);
    assert_eq!(&push[0..2], &[0x5566_7788, 0x1122_3344]);
    // Second buffer is unbound: null-page fallback.
    assert_eq!(&push[2..4], &[0xDEAD_0000, 0]);
    assert_eq!(&push[4..6], &[0xDDEE_FF00, 0x99AA_BBCC]);
    assert_eq!(push[6], 7);
    assert_eq!(&push[7..9], &[9, 10]);
    assert_eq!(push[9], (-3i32) as u32);
    assert_eq!(push[10], 0x42);
    assert_eq!(&push[16..18], &[0x0000_4000, 0x0000_2A00]);
    assert_eq!(&push[20..22], &[0x5151_6162, 0x0000_0000]);

    // Unbound texture: zero handle, not an error.
    let push = fill_stage_push(
        l,
        shape,
        &[Some(1), Some(2)],
        1,
        &[None],
        &[None],
        &[],
        0,
        0,
        Some(1),
        &[],
    )
    .unwrap();
    assert_eq!(&push[4..6], &[0, 0]);
    assert_eq!(push[6], 0);
}

#[test]
fn stage_fill_errors() {
    let shape = StageShape {
        nbuf: 1,
        cdata_dword: 16,
        ..StageShape::default()
    };
    let l = stage_push_layout(shape).unwrap();
    assert_eq!(
        fill_stage_push(l, shape, &[None], 0, &[], &[], &[], 0, 0, None, &[]),
        Err(PushError::BufferWithoutAddress(0))
    );
    assert_eq!(
        fill_stage_push(l, shape, &[Some(1)], 0, &[], &[], &[], 0, 0, None, &[]),
        Err(PushError::ConstantsWithoutAddress)
    );
    // A zero constant pointer is also refused.
    assert_eq!(
        fill_stage_push(l, shape, &[Some(1)], 0, &[], &[], &[], 0, 0, Some(0), &[]),
        Err(PushError::ConstantsWithoutAddress)
    );
}

#[test]
fn resource_layout_offsets() {
    let l = resource_push_layout(2, 1, 1, 64).unwrap();
    assert_eq!(l.tex_base, 4);
    assert_eq!(l.tex_info, 6);
    assert_eq!(l.samp_base, 10);
    assert_eq!(l.total, 11);
    assert!(resource_push_layout(2, 1, 1, 10).is_none());
}

#[test]
fn resource_fill_golden() {
    let l = resource_push_layout(2, 2, 1, 64).unwrap();
    let textures = [
        TexturePush {
            va: 0x2000,
            info: TextureInfo {
                pitch: 0x100,
                width: 64,
                height: 32,
                fcode: 3,
            },
            bound: true,
        },
        TexturePush {
            va: 0x4000,
            info: TextureInfo {
                pitch: 0x80,
                width: 32,
                height: 16,
                fcode: 1,
            },
            bound: true,
        },
    ];
    let push = fill_resource_push(
        l,
        2,
        2,
        1,
        &[Some(0xAAAA_BBBB_CCCC_DDDD), Some(0x1111_2222_3333_4444)],
        &textures,
        &[Some(5)],
    )
    .unwrap();
    assert_eq!(push.len(), 17);
    assert_eq!(&push[0..2], &[0xCCCC_DDDD, 0xAAAA_BBBB]);
    assert_eq!(&push[2..4], &[0x3333_4444, 0x1111_2222]);
    assert_eq!(&push[4..6], &[0x2000, 0]);
    assert_eq!(&push[6..8], &[0x4000, 0]);
    assert_eq!(&push[8..12], &[0x100, 64, 32, 3]);
    assert_eq!(&push[12..16], &[0x80, 32, 16, 1]);
    assert_eq!(push[16], 5);
}

#[test]
fn resource_fill_errors() {
    let l = resource_push_layout(0, 1, 0, 8).unwrap();
    let unbound = [TexturePush {
        va: 0,
        info: TextureInfo {
            pitch: 0,
            width: 0,
            height: 0,
            fcode: 0,
        },
        bound: false,
    }];
    assert_eq!(
        fill_resource_push(l, 0, 1, 0, &[], &unbound, &[]),
        Err(PushError::TextureUnbound(0))
    );
    assert_eq!(
        fill_resource_push(l, 0, 1, 0, &[], &[], &[]),
        Err(PushError::TextureInfoMissing(0))
    );
    let bound = [TexturePush {
        va: 0,
        info: TextureInfo {
            pitch: 0,
            width: 0,
            height: 0,
            fcode: 0,
        },
        bound: true,
    }];
    assert_eq!(
        fill_resource_push(l, 0, 1, 0, &[], &bound, &[]),
        Err(PushError::TextureUnbound(0))
    );
}
