//! Method-word goldens. Each expected array is the exact word sequence the C
//! writes into the push area for the same inputs.

use nvmtl_core::method::*;

#[test]
fn method_header_layout() {
    // (1<<29) | (count<<16) | (sub<<13) | (method>>2)
    assert_eq!(mthd(4, 0x400, 4), 0x2004_8100);
    assert_eq!(mthd(1, 0x0, 1), 0x2001_2000);
    assert_eq!(mthd(1, 0x2A0, 2), 0x2002_20A8);
    assert_eq!(mthd(1, 0x7B0, 2), 0x2002_21EC);
    assert_eq!(mthd(1, 0x21C, 1), 0x2001_2087);
    assert_eq!(mthd(1, 0x2E4, 3), 0x2003_20B9);
    assert_eq!(mthd(1, 0x1574, 3), 0x2003_255D);
    assert_eq!(mthd(1, 0x155C, 3), 0x2003_2557);
    assert_eq!(mthd(1, 0x2B4, 1), 0x2001_20AD);
    assert_eq!(mthd(4, 0x418, 2), 0x2002_8106);
    assert_eq!(mthd(4, 0x300, 1), 0x2001_80C0);
    assert_eq!(mthd(4, 0x408, 2), 0x2002_8102);
    assert_eq!(mthd(4, 0x700, 1), 0x2001_81C0);
    assert_eq!(mthd(4, 0x708, 1), 0x2001_81C2);
    assert_eq!(mthd(4, 0x70C, 6), 0x2006_81C3);
    assert_eq!(mthd(4, 0x728, 6), 0x2006_81CA);
    // Count and subchannel are masked, method is dword-aligned.
    assert_eq!(mthd(9, 0x403, 0x2001), mthd(1, 0x400, 1));
}

#[test]
fn immediate_headers() {
    assert_eq!(immd_gr(0x244, 0), 0x8000_2091);
    assert_eq!(immd_gr(0x1424, 0), 0x8000_2509);
    assert_eq!(immd_gr(0x1288, 0), 0x8000_24A2);
    assert_eq!(immd_gr(0x298, 0), 0x8000_20A6);
    assert_eq!(immd_gr(0x2C0, 3), 0x8003_20B0);
    assert_eq!(immd_3d(0x110, 0), 0x2000_0044);
    assert_eq!(immd_3d(0x0FE0, 5), 0x2005_03F8);
}

#[test]
fn ce_copy_golden() {
    let words = ce_copy(
        CeCopy {
            src: 0x1122_3344_5566_7788,
            dst: 0x99AA_BBCC_DDEE_FF00,
            bytes: 0x20000,
        },
        CE_PUSH_WORDS,
    )
    .unwrap();
    assert_eq!(
        words,
        vec![vec![
            0x2004_8100,
            0x1122_3344,
            0x5566_7788,
            0x99AA_BBCC,
            0xDDEE_FF00,
            0x2002_8106,
            0x0002_0000,
            0x0000_0001,
            0x2001_80C0,
            0x0000_0385,
        ]]
    );
}

#[test]
fn ce_copy_chunks_at_128k_and_splits_at_capacity() {
    let req = CeCopy {
        src: 0x1000,
        dst: 0x2000,
        bytes: 0x40000,
    };
    let words = ce_copy(req, CE_PUSH_WORDS).unwrap();
    assert_eq!(words.len(), 1);
    assert_eq!(words[0].len(), 20);
    assert_eq!(words[0][6], 0x20000);
    assert_eq!(words[0][16], 0x20000);
    // Second chunk's source has advanced by 128 KiB.
    assert_eq!(words[0][12], 0x1000 + 0x20000);

    // At capacity 12 the second chunk cannot join the first stream.
    let split = ce_copy(req, 12).unwrap();
    assert_eq!(split.len(), 2);
    assert_eq!(split[0].len(), 10);
    assert_eq!(split[1].len(), 10);

    assert!(ce_copy(req, 11).is_err());
    assert!(ce_copy(CeCopy { bytes: 0, ..req }, 12).is_err());
}

#[test]
fn ce_fill_golden() {
    let plan = ce_fill(0x1000_0000, 0x10000, 0xAABB_CCDD, CE_PUSH_WORDS).unwrap();
    assert_eq!(plan.streams.len(), 1);
    assert_eq!(plan.tail, None);
    assert_eq!(
        plan.streams[0],
        vec![
            0x2001_81C0,
            0xAABB_CCDD,
            0x2001_81C2,
            0x0003_4444,
            0x2002_8104,
            0x0002_0000,
            0x0002_0000,
            0x2002_8102,
            0x0000_0000,
            0x1000_0000,
            0x2002_8106,
            0x0000_4000,
            0x0000_0001,
            0x2001_80C0,
            0x0000_0585,
        ]
    );
}

#[test]
fn ce_fill_geometry_and_flags() {
    // 1 GiB: 32768 x 8192 words of fill, multi-line bit set.
    let plan = ce_fill(0, 1 << 30, 1, CE_PUSH_WORDS).unwrap();
    let s = &plan.streams[0];
    assert_eq!(s[10], 0x2002_8106);
    assert_eq!(s[11], 0x8000);
    assert_eq!(s[12], 0x2000);
    assert_eq!(s[14], 0x585 | 0x200);

    // 4 GiB + 8 bytes: the maximum square chunk, then 2 words, in the same
    // submission (the capacity is far from full).
    let plan = ce_fill(0, (4u64 << 30) + 8, 1, CE_PUSH_WORDS).unwrap();
    assert_eq!(plan.streams.len(), 1);
    let s = &plan.streams[0];
    assert_eq!(s[11], 0x8000);
    assert_eq!(s[12], 0x8000);
    assert_eq!(s.len(), 23);
    assert_eq!(s[19], 2);
    assert_eq!(s[20], 1);
    assert_eq!(plan.tail, None);

    // Tail bytes: not part of the word stream.
    let plan = ce_fill(0x40, 0x10003, 1, CE_PUSH_WORDS).unwrap();
    assert_eq!(plan.streams[0].len(), 15);
    assert_eq!(
        plan.tail,
        Some(CeFillTail {
            offset: 0x10000,
            bytes: 3
        })
    );

    assert!(ce_fill(0, 4, 1, 15).is_err());
}

#[test]
fn ce_copy_2d_bl_golden() {
    let w = ce_copy_2d_bl(true, 0x2000, 0x400, 0x8000, 0x200, 2, 0x200, 0x10).unwrap();
    assert_eq!(
        w,
        vec![
            0x2006_81C3,
            0x0000_1020,
            0x0000_0200,
            0x0000_0010,
            0x0000_0001,
            0x0000_0000,
            0x0000_0000,
            0x2004_8100,
            0x0000_0000,
            0x0000_2000,
            0x0000_0000,
            0x0000_8000,
            0x2004_8104,
            0x0000_0400,
            0x0000_0000,
            0x0000_0200,
            0x0000_0010,
            0x2001_80C0,
            0x0000_0286,
        ]
    );
}

#[test]
fn ce_copy_bl_region_golden() {
    let w = ce_copy_bl_region(
        false, 0x2000, 0x400, 0x9000, 0x200, 0x10, 2, 1, 2, 0x40, 3, 1, 0x100, 4,
    )
    .unwrap();
    assert_eq!(
        w,
        vec![
            0x2006_81CA,
            0x0000_1210,
            0x0000_0200,
            0x0000_0010,
            0x0000_0002,
            0x0000_0001,
            0x0003_0040,
            0x2004_8100,
            0x0000_0000,
            0x0000_9000,
            0x0000_0000,
            0x0000_2000,
            0x2004_8104,
            0x0000_0000,
            0x0000_0400,
            0x0000_0100,
            0x0000_0004,
            0x2001_80C0,
            0x0000_0306,
        ]
    );
}

#[test]
fn ce_copy_surf_golden() {
    let src = CeSurf {
        va: 0x9000,
        bl: true,
        pitch: 0,
        row_bytes: 0x200,
        rows: 0x10,
        depth: 2,
        ylog: 1,
        zlog: 2,
        x_bytes: 0x20,
        y: 2,
        z: 0,
    };
    let dst = CeSurf {
        va: 0x2000,
        bl: false,
        pitch: 0x400,
        row_bytes: 0,
        rows: 0,
        depth: 1,
        ylog: 0,
        zlog: 0,
        x_bytes: 0,
        y: 0,
        z: 0,
    };
    let w = ce_copy_surf(&src, &dst, 0x100, 4).unwrap();
    assert_eq!(
        w,
        vec![
            0x2006_81CA,
            0x0000_1210,
            0x0000_0200,
            0x0000_0010,
            0x0000_0002,
            0x0000_0000,
            0x0002_0020,
            0x2004_8100,
            0x0000_0000,
            0x0000_9000,
            0x0000_0000,
            0x0000_2000,
            0x2004_8104,
            0x0000_0000,
            0x0000_0400,
            0x0000_0100,
            0x0000_0004,
            0x2001_80C0,
            0x0000_0306,
        ]
    );

    // Both sides block-linear: destination setter first, then source.
    let both = ce_copy_surf(&src, &src, 0x100, 4).unwrap();
    assert_eq!(both.len(), 26);
    assert_eq!(both[1], 0x1210);
    assert_eq!(both[4], 2);
    assert_eq!(both[8], 0x1210);
    // Neither side pitch-linear: no pitch bits.
    assert_eq!(both[25], 0x0000_0206);
}

#[test]
fn compute_launch_full_golden() {
    let w = compute_launch_stream(
        0x1234_5600,
        Some(SlmBinding {
            va: 0x2A00_0000,
            per_tpc: 0x8000,
        }),
        Some(TexPool {
            tic_va: 0x3000_0000,
            tic_max: 0x3FFF,
            tsc_va: 0x3000_8000,
            tsc_max: 0xFFF,
        }),
    );
    assert_eq!(
        w,
        vec![
            0x2001_2000,
            0xC9C0,
            0x2002_20A8,
            0x0000_0000,
            0xFE00_0000,
            0x2002_21EC,
            0x0000_0000,
            0xFF00_0000,
            0x2001_2087,
            0x0000_1011,
            0x2002_21E4,
            0x0000_0000,
            0x2A00_0000,
            0x2003_20B9,
            0x0000_0000,
            0x0000_8000,
            0x0000_00FF,
            0x2003_255D,
            0x0000_0000,
            0x3000_0000,
            0x0000_3FFF,
            0x2003_2557,
            0x0000_0000,
            0x3000_8000,
            0x0000_0FFF,
            0x8000_2091,
            0x8000_2509,
            0x8000_24A2,
            0x8000_20A6,
            0x2001_20AD,
            0x0012_3456,
            0x8003_20B0,
        ]
    );
}

#[test]
fn compute_launch_without_optional_state() {
    let w = compute_launch_stream(0x100, None, None);
    assert_eq!(w.len(), 14);
    assert_eq!(
        w,
        vec![
            0x2001_2000,
            0xC9C0,
            0x2002_20A8,
            0,
            0xFE00_0000,
            0x2002_21EC,
            0,
            0xFF00_0000,
            0x2001_2087,
            0x1011,
            0x8000_20A6,
            0x2001_20AD,
            0x0000_0001,
            0x8003_20B0,
        ]
    );
    // The `IMMD(0x2C0, 3)` header is the last word: the C submits exactly
    // these words, with no payload.
    assert_eq!(*w.last().unwrap(), 0x8003_20B0);
}

#[test]
fn qmd_golden_fields() {
    let q = build_qmd(
        0x0000_0000_1234_5678,
        0x0000_2A00_0000_4000,
        64,
        [4, 2, 1],
        [128, 2, 1],
        32,
    );
    let w = &q.words;
    assert_eq!(get_qbits(w, QMD_VERSION_HI, QMD_VERSION_LO), 3);
    assert_eq!(get_qbits(w, QMD_GRID0.0, QMD_GRID0.1), 4);
    assert_eq!(get_qbits(w, QMD_GRID2.0, QMD_GRID2.1), 1);
    assert_eq!(get_qbits(w, QMD_BLOCK0.0, QMD_BLOCK0.1), 128);
    assert_eq!(get_qbits(w, QMD_BLOCK1.0, QMD_BLOCK1.1), 2);
    assert_eq!(get_qbits(w, QMD_PROG_LO.0, QMD_PROG_LO.1), 0x1234_5678);
    assert_eq!(get_qbits(w, QMD_PROG_HI.0, QMD_PROG_HI.1), 0);
    assert_eq!(get_qbits(w, QMD_REGS.0, QMD_REGS.1), 32);
    assert_eq!(get_qbits(w, QMD_CB0_LO.0, QMD_CB0_LO.1), 0x4000);
    assert_eq!(get_qbits(w, QMD_CB0_HI.0, QMD_CB0_HI.1), 0x2A00);
    assert_eq!(get_qbits(w, QMD_CB0_SIZE.0, QMD_CB0_SIZE.1), 4);
    assert_eq!(get_qbits(w, QMD_CB0_VALID_BIT, QMD_CB0_VALID_BIT), 1);
    assert_eq!(
        get_qbits(
            w,
            QMD_API_VISIBLE_CALL_LIMIT_BIT,
            QMD_API_VISIBLE_CALL_LIMIT_BIT
        ),
        1
    );
    assert_eq!(
        get_qbits(w, QMD_SM_GLOBAL_CACHING_BIT, QMD_SM_GLOBAL_CACHING_BIT),
        1
    );
    // Provisional shared-memory fields before qmdShared.
    assert_eq!(get_qbits(w, QMD_SMEM_FIT1.0, QMD_SMEM_FIT1.1), 1);
    assert_eq!(get_qbits(w, QMD_SMEM_FITN.0, QMD_SMEM_FITN.1), 1);
    assert_eq!(get_qbits(w, QMD_SMEM_FIT3.0, QMD_SMEM_FIT3.1), 26);

    // cb0 size is rounded to 16 bytes then divided by 16.
    let q = build_qmd(0, 0, 65, [1, 1, 1], [1, 1, 1], 1);
    assert_eq!(get_qbits(&q.words, QMD_CB0_SIZE.0, QMD_CB0_SIZE.1), 5);
}

#[test]
fn qmd_shared_packing() {
    let mut q = build_qmd(0, 0, 16, [1, 1, 1], [128, 2, 1], 8);
    qmd_shared(&mut q, 1024, [128, 2, 1], 2, 256);
    let w = &q.words;
    assert_eq!(get_qbits(w, QMD_SMEM_SIZE.0, QMD_SMEM_SIZE.1), 3072);
    assert_eq!(get_qbits(w, QMD_SMEM_FIT1.0, QMD_SMEM_FIT1.1), 8 / 4 + 1);
    assert_eq!(get_qbits(w, QMD_SMEM_FITN.0, QMD_SMEM_FITN.1), 32 / 4 + 1);
    assert_eq!(get_qbits(w, QMD_SMEM_FIT3.0, QMD_SMEM_FIT3.1), 26);
    assert_eq!(get_qbits(w, QMD_BARRIERS.0, QMD_BARRIERS.1), 2);
    assert_eq!(get_qbits(w, QMD_SLM_SIZE.0, QMD_SLM_SIZE.1), 256);

    // No shared memory: fit values collapse to 1 and the scratch size rounds
    // to 16 bytes.
    let mut q = build_qmd(0, 0, 16, [1, 1, 1], [32, 1, 1], 8);
    qmd_shared(&mut q, 0, [32, 1, 1], 0, 1);
    assert_eq!(get_qbits(&q.words, QMD_SMEM_SIZE.0, QMD_SMEM_SIZE.1), 0);
    assert_eq!(get_qbits(&q.words, QMD_SMEM_FIT1.0, QMD_SMEM_FIT1.1), 1);
    assert_eq!(get_qbits(&q.words, QMD_SMEM_FITN.0, QMD_SMEM_FITN.1), 1);
    assert_eq!(get_qbits(&q.words, QMD_SLM_SIZE.0, QMD_SLM_SIZE.1), 16);

    // 98 KiB + 2 KiB slack is still below the 99 KiB cap; 100 KiB is not
    // capped at all: the C only applies the slack/cap to values under it.
    let mut q = build_qmd(0, 0, 16, [1, 1, 1], [32, 1, 1], 8);
    qmd_shared(&mut q, 98 * 1024, [32, 1, 1], 0, 0);
    assert_eq!(
        get_qbits(&q.words, QMD_SMEM_SIZE.0, QMD_SMEM_SIZE.1),
        99 * 1024
    );
    let mut q = build_qmd(0, 0, 16, [1, 1, 1], [32, 1, 1], 8);
    qmd_shared(&mut q, 100 * 1024, [32, 1, 1], 0, 0);
    assert_eq!(
        get_qbits(&q.words, QMD_SMEM_SIZE.0, QMD_SMEM_SIZE.1),
        100 * 1024
    );
}

fn get_qbits(w: &[u32; 64], hi: u32, lo: u32) -> u64 {
    let mut v = 0u64;
    for b in lo..=hi {
        if w[(b / 32) as usize] & (1u32 << (b % 32)) != 0 {
            v |= 1u64 << (b - lo);
        }
    }
    v
}

#[test]
fn qset_writes_exact_bits() {
    let mut w = [0u32; 2];
    qset(&mut w, 3, 0, 0xA);
    assert_eq!(w[0], 0xA);
    qset(&mut w, 35, 32, 0x5);
    assert_eq!(w[1], 0x5);
    qset(&mut w, 3, 0, 0);
    assert_eq!(w[0], 0);
}

#[test]
fn register_file_guard() {
    assert!(sm_register_file_ok([1024, 1, 1], 64));
    assert!(!sm_register_file_ok([1024, 1, 1], 72));
    assert!(!sm_register_file_ok([1024, 2, 1], 1));
    assert!(!sm_register_file_ok([1024, 1024, 1], 1));
    assert!(sm_register_file_ok([0, 1, 1], 255)); // guard skipped
    assert!(sm_register_file_ok([256, 2, 1], 32));
    assert!(sm_register_file_ok([1, 1, 1], 255)); // r rounds up, still fits
}

#[test]
fn code_slot_and_batch_fit() {
    assert!(code_fits_slot(16128));
    assert!(!code_fits_slot(16129));
    assert!(code_fits_batch(915136, NVB_BYTES, NVB_PUSH_MAX));
    assert!(!code_fits_batch(915137, NVB_BYTES, NVB_PUSH_MAX));
    assert!(!code_fits_batch(0, NVB_BYTES, NVB_PUSH_MAX));
    assert!(batch_push_room(131072 - 64, NVB_PUSH_MAX));
    assert!(!batch_push_room(131072 - 63, NVB_PUSH_MAX));
}

#[test]
fn launch_refusal_strings() {
    assert_eq!(launch_refusal(0, [1, 1, 1], [1, 1, 1], 0), Some("no code"));
    assert_eq!(
        launch_refusal(1, [0, 1, 1], [1, 1, 1], 0),
        Some("empty grid")
    );
    assert_eq!(
        launch_refusal(1, [1, 1, 1], [0, 1, 1], 0),
        Some("empty grid")
    );
    // Only the first axis is checked by the GSP guard.
    assert_eq!(launch_refusal(1, [1, 0, 0], [1, 0, 0], 0), None);
    assert_eq!(
        launch_refusal(1, [1, 1, 1], [1, 1, 1], 257),
        Some("push block over 1 KiB")
    );
    assert_eq!(launch_refusal(1, [1, 1, 1], [1, 1, 1], 256), None);

    assert_eq!(
        queue_refusal(false, 1, [1, 1, 1], [1, 1, 1], 0, true),
        Some("no GPU mapping")
    );
    assert_eq!(
        queue_refusal(true, 0, [1, 1, 1], [1, 1, 1], 0, true),
        Some("code larger than the batch area")
    );
    assert_eq!(
        queue_refusal(true, 1, [1, 1, 1], [1, 1, 1], 257, true),
        Some("push block over 1 KiB")
    );
    assert_eq!(
        queue_refusal(true, 1, [0, 1, 1], [1, 1, 1], 0, true),
        Some("empty grid")
    );
    assert_eq!(
        queue_refusal(true, 1, [1, 1, 1], [1, 1, 1], 0, false),
        Some("scratch (slm) allocation")
    );
    assert_eq!(queue_refusal(true, 1, [1, 1, 1], [1, 1, 1], 0, true), None);
}

#[test]
fn empty_requests_are_refused() {
    // The C returns false before writing a word: `!bytes`,
    // `!widthBytes || !height` (G:1593, 1624, 1656, 1683, 2426).
    assert!(ce_fill(0, 0, 1, CE_PUSH_WORDS).is_err());
    assert!(
        ce_copy(
            CeCopy {
                src: 1,
                dst: 2,
                bytes: 0
            },
            CE_PUSH_WORDS
        )
        .is_err()
    );
    assert!(ce_copy_2d_bl(true, 0, 1, 0, 1, 0, 0, 1).is_err());
    assert!(ce_copy_2d_bl(true, 0, 1, 0, 1, 0, 1, 0).is_err());
    assert!(ce_copy_bl_region(false, 0, 1, 0, 1, 1, 1, 0, 0, 0, 0, 0, 0, 1).is_err());
    let s = CeSurf {
        va: 0,
        bl: false,
        pitch: 1,
        row_bytes: 0,
        rows: 0,
        depth: 1,
        ylog: 0,
        zlog: 0,
        x_bytes: 0,
        y: 0,
        z: 0,
    };
    assert!(ce_copy_surf(&s, &s, 0, 1).is_err());
    assert!(ce_copy_surf(&s, &s, 1, 0).is_err());
}

#[test]
fn push_block_and_cb0_sizes() {
    assert_eq!(cb0_bytes(0).unwrap(), 16);
    assert_eq!(cb0_bytes(1).unwrap(), 16);
    assert_eq!(cb0_bytes(4).unwrap(), 16);
    assert_eq!(cb0_bytes(5).unwrap(), 32);
    assert_eq!(cb0_bytes(256).unwrap(), 1024);
    assert!(cb0_bytes(257).is_err());
    assert_eq!(QMD_WORDS, 64);
    assert_eq!(ce_set_object(), [0x2001_8000, 0xC7B5]);
}
