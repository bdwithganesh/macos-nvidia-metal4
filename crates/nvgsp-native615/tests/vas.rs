//! VAS/window/page-tree validation, PTE kinds and the first-fit allocator plan.

use nvgsp_native615::vas::{
    CLIENT_ALLOC_MAX, CLIENT_GR_SCRATCH_BYTES, CLIENT_TREE_RESERVE, CLIENT_USER_BYTES,
    CLIENT_USER_WINDOW, CLIENT_WRAP_WINDOW, external_tree_bytes, external_tree_tables,
};
use nvgsp_native615::{
    AllocEnv, ExternalLayoutEnv, GrLayoutInput, LayoutError, PageKind, PteSpec, PteTarget,
    QueryEntry, QueryError, Return, WindowParams, alloc_plan, decode_aperture, decode_kind,
    decode_privileged, decode_read_only, decode_valid, encode_pte, encode_sys, encode_vid,
    external_layout, plan_map_run, plan_query_region, validate_window,
};

fn window() -> WindowParams {
    WindowParams {
        owner: 0xc0d0_0001,
        ty: 6,
        size: 0x1000,
        requested: 0x1000,
        limit: 0xfff,
        offset: 0x7000_2000,
        alignment: 0x2000,
        va_base: 0x7000_0000,
        va_size: 1 << 20,
    }
}

#[test]
fn window_accepts_one_valid_allocation() {
    let plan = validate_window(&window()).unwrap();
    assert_eq!(plan.offset, 0x7000_2000);
    assert_eq!(plan.end, 0x7000_3000);
    assert_eq!(plan.bytes, 0x1000);
}

#[test]
fn window_rejects_every_bad_field() {
    let cases: [(WindowParams, LayoutError); 10] = [
        (
            WindowParams {
                owner: 0x1234,
                ..window()
            },
            LayoutError::BadOwner,
        ),
        (WindowParams { ty: 5, ..window() }, LayoutError::BadType),
        (
            WindowParams {
                size: 0x2000,
                ..window()
            },
            LayoutError::BadSize,
        ),
        (
            WindowParams {
                requested: 0,
                size: 0,
                limit: 0,
                ..window()
            },
            LayoutError::BadSize,
        ),
        (
            WindowParams {
                limit: 0x1fff,
                ..window()
            },
            LayoutError::BadLimit,
        ),
        (
            WindowParams {
                alignment: 0x3000,
                ..window()
            },
            LayoutError::BadAlignment,
        ),
        (
            WindowParams {
                offset: 0x7000_1000,
                ..window()
            },
            LayoutError::Misaligned,
        ),
        (
            WindowParams {
                offset: 0x6fff_f000,
                ..window()
            },
            LayoutError::OutOfVas,
        ),
        (
            WindowParams {
                offset: 0x7010_0000,
                ..window()
            },
            LayoutError::OutOfVas,
        ),
        (
            WindowParams {
                va_base: u64::MAX - 0x10,
                ..window()
            },
            LayoutError::Overflow,
        ),
    ];
    for (params, expected) in cases {
        assert_eq!(validate_window(&params), Err(expected), "{params:?}");
    }
    let above = WindowParams {
        va_base: 0,
        va_size: 1 << 41,
        offset: 1 << 40,
        ..window()
    };
    assert_eq!(validate_window(&above), Err(LayoutError::Above40Bit));
}

fn layout_env() -> ExternalLayoutEnv {
    ExternalLayoutEnv {
        gr_va: 0x8000_0000,
        layout: GrLayoutInput {
            scratch_va_offset: 0x40_0000,
            client_bytes: 0x80_0000,
        },
        client_physical: 0x1_0000_0000,
        vas_base: 0x7000_0000,
        vas_size: 1 << 36,
        user_buffer: true,
    }
}

#[test]
fn external_layout_golden() {
    let layout = external_layout(&layout_env()).unwrap();
    assert_eq!(layout.ring_va, 0x7fff_f000);
    assert_eq!(layout.maint_va, 0x7fff_e000);
    assert_eq!(layout.tree_lo, 0x7fff_e000);
    let scratch_end = 0x8000_0000 + 0x40_0000 + CLIENT_GR_SCRATCH_BYTES;
    assert_eq!(
        layout.user_va,
        Some((scratch_end + (2 << 20) - 1) & !((2 << 20) - 1))
    );
    let user_va = layout.user_va.unwrap();
    assert_eq!(layout.user_next_va, Some(user_va + CLIENT_USER_BYTES));
    let hi = user_va + CLIENT_USER_WINDOW + CLIENT_WRAP_WINDOW;
    assert_eq!(layout.tree_hi, hi);
    let tables = external_tree_tables(layout.tree_lo, hi).unwrap();
    assert_eq!(layout.tables, tables);
    assert_eq!(
        external_tree_bytes(layout.tree_lo, hi).unwrap(),
        layout.tree_bytes
    );
    assert_eq!(
        layout.tree_bytes,
        (3 + u64::from(layout.slots) + u64::from(tables)) * 4096
    );
    assert!(layout.tree_bytes <= CLIENT_TREE_RESERVE);
    assert_eq!(layout.tree_physical, 0x1_0080_0000);
    assert_eq!(layout.tree_pd2, layout.tree_physical + 4096);
    assert_eq!(layout.tree_pd1, layout.tree_physical + 8192);
    assert_eq!(layout.tree_pd0, layout.tree_physical + 12288);
    assert_eq!(
        layout.table_base,
        layout.tree_physical + 12288 + u64::from(layout.slots) * 4096
    );
    assert!(layout.slots <= 64);
    assert_eq!(
        layout.reservation_bytes,
        layout_env().layout.client_bytes + CLIENT_TREE_RESERVE
    );
}

#[test]
fn external_layout_without_caller_window() {
    let mut env = layout_env();
    env.user_buffer = false;
    let layout = external_layout(&env).unwrap();
    assert_eq!(layout.user_va, None);
    assert_eq!(layout.user_next_va, None);
    let scratch_end = 0x8000_0000 + 0x40_0000 + CLIENT_GR_SCRATCH_BYTES;
    assert_eq!(layout.tree_hi, scratch_end);
    assert!(layout.tables < 4096, "root's GR range is far below 2 GiB");
}

#[test]
fn external_layout_rejects_bad_geometry() {
    let mut env = layout_env();
    env.gr_va += 0x100;
    assert_eq!(external_layout(&env), Err(LayoutError::Unaligned));
    let mut env = layout_env();
    env.layout.client_bytes = 0x80_1000;
    assert_eq!(external_layout(&env), Err(LayoutError::BadTreePhysical));
    let mut env = layout_env();
    env.client_physical = (1 << 37) - 0x40_0000;
    assert_eq!(external_layout(&env), Err(LayoutError::BadTreePhysical));
    let mut env = layout_env();
    env.vas_base = 0x9000_0000;
    assert_eq!(external_layout(&env), Err(LayoutError::OutOfVas));
    let mut env = layout_env();
    env.gr_va = (1 << 38) - (4 << 20);
    env.vas_base = 0;
    env.vas_size = 1 << 40;
    assert_eq!(external_layout(&env), Err(LayoutError::BadTables));
}

#[test]
fn map_runs_never_cross_a_leaf_or_256_pages() {
    let layout = external_layout(&layout_env()).unwrap();
    let room = |at: u64| 512 - ((at >> 12) & 511);
    let run = plan_map_run(&layout, layout.tree_lo, 600 * 4096, 0).unwrap();
    assert_eq!(
        run.pages as u64,
        (600u64).min(room(layout.tree_lo)).min(256)
    );
    assert_eq!(run.at, layout.tree_lo);
    let leaf = layout.table_base + ((layout.tree_lo >> 12) & 511) * 8;
    assert_eq!(run.leaf, leaf);
    // One leaf later the run is capped at 256 pages.
    let aligned = layout.tree_lo + (room(layout.tree_lo) * 4096);
    let run = plan_map_run(&layout, aligned, 600 * 4096, 0).unwrap();
    assert_eq!(run.pages, 256);
    // Close to the end of a leaf: the run is capped by the remaining entries.
    let at = layout.tree_lo + 4096 * 500;
    let run = plan_map_run(&layout, at, 4096 * 100, 0).unwrap();
    assert_eq!(run.pages as u64, (100u64).min(room(at)));
    assert_eq!(
        plan_map_run(&layout, layout.tree_lo - 4096, 4096, 0),
        Err(LayoutError::OutOfVas)
    );
    assert_eq!(
        plan_map_run(&layout, layout.tree_lo + 1, 4096, 0),
        Err(LayoutError::Unaligned)
    );
    assert_eq!(
        plan_map_run(&layout, layout.tree_lo, 0, 0),
        Err(LayoutError::EmptyRun)
    );
    assert_eq!(
        plan_map_run(&layout, layout.tree_lo, 4096, 10_240),
        Err(LayoutError::LeafExhausted)
    );
}

#[test]
fn query_region_golden_and_errors() {
    let entries = [QueryEntry {
        base: 0x1000_0000,
        page_size: 4096,
        level: 8,
        count: 0,
        coverage: 2 << 20,
    }];
    let region =
        plan_query_region(&entries, 0x1000_3000, 64 * 4096, 0x0800_0000, 0x1_0000_0000).unwrap();
    assert_eq!(region.base, 0x1000_0000);
    assert_eq!(region.coverage, 2 << 20);
    assert_eq!(region.table_bytes, 4096);
    assert_eq!(region.leaf, 0x1000_0000 + 3 * 8);
    assert_eq!(region.pages, 64);
    assert_eq!(
        plan_query_region(&entries, 0x1000_3000, 0, 0, u64::MAX),
        Err(QueryError::EmptyRun)
    );

    let mut ignored = entries;
    ignored[0].page_size = 64 * 1024;
    assert_eq!(
        plan_query_region(&ignored, 0x1000_3000, 64 * 4096, 0, u64::MAX),
        Err(QueryError::BadMatch)
    );
    let mut two = [entries[0], entries[0]];
    two[1].page_size = 4096;
    assert_eq!(
        plan_query_region(&two, 0x1000_3000, 64 * 4096, 0, u64::MAX),
        Err(QueryError::BadMatch)
    );
    let mut bad = entries;
    bad[0].level = 7;
    assert_eq!(
        plan_query_region(&bad, 0x1000_3000, 64 * 4096, 0, u64::MAX),
        Err(QueryError::BadEntry)
    );
    let mut bad = entries;
    bad[0].count = 1;
    assert_eq!(
        plan_query_region(&bad, 0x1000_3000, 64 * 4096, 0, u64::MAX),
        Err(QueryError::BadEntry)
    );
    let mut bad = entries;
    bad[0].coverage = 3000;
    assert_eq!(
        plan_query_region(&bad, 0x1000_3000, 64 * 4096, 0, u64::MAX),
        Err(QueryError::BadCoverage)
    );
    let mut bad = entries;
    bad[0].coverage = 2048;
    assert_eq!(
        plan_query_region(&bad, 0x1000_3000, 64 * 4096, 0, u64::MAX),
        Err(QueryError::BadCoverage)
    );
    assert_eq!(
        plan_query_region(&entries, 0x1000_3000, 64 * 4096, 0x2000_0000, u64::MAX),
        Err(QueryError::BadHeap)
    );
    assert_eq!(
        plan_query_region(&entries, 0x1000_3000, 64 * 4096, 0, 0x1000_0007),
        Err(QueryError::BadHeap)
    );
    assert_eq!(
        plan_query_region(&entries, 0x1000_3001, 64 * 4096, 0, u64::MAX),
        Err(QueryError::Unaligned)
    );
}

fn alloc_env() -> AllocEnv {
    AllocEnv {
        user_va: 0x1_0000_0000,
        user_next_va: 0x1_0000_0000 + CLIENT_USER_BYTES,
        ..AllocEnv::default()
    }
}

#[test]
fn alloc_first_fit_uses_and_reuses_the_window() {
    let mut env = alloc_env();
    let first = alloc_plan(0x1_0000 | (6 << 56), false, &env).unwrap();
    assert_eq!(first.slot, 0);
    assert_eq!(first.va, 0x1_0000_0000 + CLIENT_USER_BYTES);
    assert_eq!(first.bytes, 0x1_0000);
    assert_eq!(first.pages, 16);
    assert_eq!(first.kind, PageKind::Generic);
    assert_eq!(first.vram_bytes, 0);

    env.alloc_live = 1;
    env.alloc_va[0] = first.va;
    env.alloc_bytes[0] = first.bytes;
    let second = alloc_plan(0x1_0000 | (6 << 56), false, &env).unwrap();
    assert_eq!(second.slot, 1);
    assert_eq!(second.va, first.va + 0x1_0000);

    env.alloc_live = 0;
    let reused = alloc_plan(0x1_0000 | (6 << 56), false, &env).unwrap();
    assert_eq!(reused.slot, 0);
    assert_eq!(reused.va, first.va);
}

#[test]
fn alloc_skips_the_video_ring() {
    let mut env = alloc_env();
    env.nvdec_ring_va = env.user_va + CLIENT_USER_BYTES;
    let plan = alloc_plan(0x1_0000 | (6 << 56), false, &env).unwrap();
    assert_eq!(plan.va, env.nvdec_ring_va + 64 * 1024);
}

#[test]
fn alloc_refuses_bad_arguments_and_exhaustion() {
    let mut env = alloc_env();
    assert_eq!(alloc_plan(0, false, &env), Err(Return::BadArgument));
    assert_eq!(
        alloc_plan((8 << 56) | 0x1000, false, &env),
        Err(Return::BadArgument)
    );
    assert_eq!(
        alloc_plan((CLIENT_ALLOC_MAX + 1) | (6 << 56), false, &env),
        Err(Return::BadArgument)
    );
    env.alloc_live = u64::MAX;
    assert_eq!(
        alloc_plan(0x1000 | (6 << 56), false, &env),
        Err(Return::NoSpace)
    );
    let mut full = alloc_env();
    full.leaf_chunks = 10_239;
    assert_eq!(
        alloc_plan(0x1_0000 | (6 << 56), false, &full),
        Err(Return::NoSpace)
    );
    let mut small = alloc_env();
    small.user_window = CLIENT_USER_BYTES;
    assert_eq!(
        alloc_plan(0x1_0000 | (6 << 56), false, &small),
        Err(Return::NoSpace)
    );
}

#[test]
fn alloc_kind_bits_are_split_like_the_source() {
    let plan = alloc_plan(0x1_0000 | (0x10 << 56) | (2 << 56), false, &alloc_env()).unwrap();
    assert!(plan.cached);
    assert_eq!(plan.kind, PageKind::S8);
    let plan = alloc_plan(
        0x1_0000 | u64::from(PageKind::Zf32.code()) << 56,
        false,
        &alloc_env(),
    )
    .unwrap();
    assert!(!plan.cached);
    assert_eq!(plan.kind, PageKind::Zf32);
}

#[test]
fn alloc_vram_rounds_the_reservation_not_the_va() {
    let env = alloc_env();
    let plan = alloc_plan(0x1_0000 | (6 << 56), true, &env).unwrap();
    assert_eq!(plan.bytes, 0x1_0000);
    assert_eq!(plan.vram_bytes, 2 << 20);
    assert_eq!(plan.va, 0x1_0000_0000 + CLIENT_USER_BYTES);
}

#[test]
fn pte_kinds_and_policy_bits() {
    for code in 0..8u8 {
        let kind = PageKind::from_code(code).unwrap();
        assert_eq!(kind.code(), code);
        let word = encode_vid(
            PteSpec {
                kind,
                read_only: code & 1 != 0,
                privileged: code & 2 != 0,
                cached: false,
            },
            0x1000 * (u64::from(code) + 1),
        )
        .unwrap();
        assert!(decode_valid(word));
        assert_eq!(decode_aperture(word), 0);
        assert_eq!(decode_kind(word), code);
        assert_eq!(decode_read_only(word), code & 1 != 0);
        assert_eq!(decode_privileged(word), code & 2 != 0);
    }
    assert!(PageKind::from_code(8).is_none());
    assert!(encode_vid(PteSpec::user(PageKind::Generic), 0).is_none());
    assert!(encode_vid(PteSpec::user(PageKind::Generic), 0x1234_5001).is_none());
    assert!(encode_vid(PteSpec::user(PageKind::Generic), 1 << 37).is_none());
    assert!(encode_sys(PteSpec::user(PageKind::Generic), 0).is_none());
    assert!(encode_sys(PteSpec::user(PageKind::Generic), 1 << 54).is_none());
    let sys = encode_sys(
        PteSpec {
            kind: PageKind::Pitch,
            read_only: false,
            privileged: false,
            cached: true,
        },
        0x1_0000_0000,
    )
    .unwrap();
    assert_eq!(decode_aperture(sys), 2);
    assert_eq!(sys & (1 << 3), 0, "cached clears VOL");
    let uncached = encode_sys(
        PteSpec {
            kind: PageKind::Pitch,
            read_only: false,
            privileged: false,
            cached: false,
        },
        0x1_0000_0000,
    )
    .unwrap();
    assert_ne!(uncached & (1 << 3), 0);
    assert_eq!(
        encode_pte(
            PteSpec::user(PageKind::Pitch),
            PteTarget::Sys { bus: 0x1000 }
        ),
        encode_sys(PteSpec::user(PageKind::Pitch), 0x1000)
    );
    assert_eq!(
        encode_pte(
            PteSpec::user(PageKind::Pitch),
            PteTarget::Vid { physical: 0x1000 }
        ),
        encode_vid(PteSpec::user(PageKind::Pitch), 0x1000)
    );
}

#[test]
fn tree_limits_match_the_header() {
    assert_eq!(external_tree_tables(1 << 21, 2 << 21), Some(1));
    assert_eq!(external_tree_tables(0, 1 << 21), None);
    assert_eq!(external_tree_tables(4096, 4096), None);
    let crossing_lo = (1 << 38) - 4096;
    let crossing_hi = (1 << 38) + (1 << 21);
    assert_eq!(external_tree_tables(crossing_lo, crossing_hi), None);
    let lo = 0x7fff_e000u64;
    let hi = 0x7_8060_0000u64;
    let expected = ((hi - 1) >> 21) - (lo >> 21) + 1;
    assert_eq!(external_tree_tables(lo, hi), Some(expected as u32));
}
