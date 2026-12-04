//! Golden tests for arena page-table encoding, bind/unbind, owner tags,
//! journaled remap and the range-ownership predicate.

mod common;

use common::{Rng, Store};

use nvgsp_va::{
    ARENA_BASE, ARENA_END, ARENA_PAGE_BYTES, ARENA_PAGES, ArenaMap, ArenaRemapResult,
    BIG_PAGE_BYTES, LPT_INVALID, MAX_OBJECT_TAGS, PD1_EMPTY, PD1_FIRST, PD1_SLOTS, RAW_OWNER,
    ResidencyBacking, ResidencyTranslation, SPARSE, arena_owns_range, arena_page_va, arena_range,
    pd0_address, pd1_pde, pde_vram, pte_address, shared_window_pd1_index, shared_window_pde,
    shared_window_plan, shared_window_pte, vram_window_pd1_index, vram_window_plan,
};

const TABLES: u64 = 0x1000_0000;
const CHUNK0: u64 = 0x8000_0000;
const VRAM: u64 = 0x1_0000_0000;
const MIB: u64 = 1 << 20;

fn vram_pte(phys: u64, kind: u64) -> u64 {
    (phys >> 4) | 1 | (kind << 56)
}

fn arena(sparse: bool) -> (ArenaMap, Store) {
    let mut map = ArenaMap::new();
    map.set_sparse(sparse);
    let mut store = Store::new();
    assert!(map.init(&mut store, TABLES));
    (map, store)
}

fn successful_remap_fixture() -> (ArenaMap, Store) {
    let (mut map, mut store) = arena(false);
    assert!(map.bind(&mut store, ARENA_BASE, 2 * MIB, VRAM, 5 << 56, 7));
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 2 * MIB + BIG_PAGE_BYTES,
        3 * BIG_PAGE_BYTES,
        VRAM + 2 * MIB + BIG_PAGE_BYTES,
        5 << 56,
        7
    ));
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 4 * MIB,
        2 * MIB,
        VRAM + 4 * MIB,
        5 << 56,
        7
    ));
    (map, store)
}

#[test]
fn geometry_and_encodings_golden() {
    assert_eq!(ARENA_BASE, 0x28_0000_0000);
    assert_eq!(ARENA_END, 0x30_0000_0000);
    assert_eq!(ARENA_PAGES, 16384);
    assert_eq!(ARENA_PAGE_BYTES, 0x20_0000);
    assert_eq!(PD1_FIRST, 320);
    assert_eq!(PD1_SLOTS, 64);
    assert_eq!((ARENA_END - ARENA_BASE) / ARENA_PAGE_BYTES, 16384);
    assert_eq!(((ARENA_BASE >> 29) & 0x1ff), 320);
    assert_eq!((((ARENA_END - 1) >> 29) & 0x1ff), 383);

    assert_eq!(pd0_address(TABLES, 0), Some(TABLES));
    assert_eq!(pd0_address(TABLES, 255), Some(TABLES + 255 * 16));
    assert_eq!(pd0_address(TABLES, 256), Some(TABLES + 4096));
    assert_eq!(
        pd0_address(TABLES, 16383),
        Some(TABLES + 63 * 4096 + 255 * 16)
    );
    assert_eq!(pd0_address(TABLES, 16384), None);

    assert_eq!(pd1_pde(TABLES, 0), Some(0x0100_0002));
    assert_eq!(pd1_pde(TABLES, 63), Some(0x0100_3F02));
    assert_eq!(pd1_pde(TABLES, 64), None);
    assert_eq!(PD1_EMPTY, 0);

    assert_eq!(pde_vram(CHUNK0), 0x0800_0002);
    assert_eq!(pte_address(vram_pte(VRAM, 6)), VRAM);
    assert_eq!(vram_pte(VRAM, 6), 0x0600_0000_1000_0001);

    assert_eq!(arena_range(ARENA_BASE, 4 * MIB), Some((0, 2)));
    assert_eq!(arena_range(ARENA_BASE + 0x1000, 2 * MIB), None);
    assert_eq!(arena_range(ARENA_END - 2 * MIB, 4 * MIB), None);
    assert_eq!(arena_range(ARENA_END, 2 * MIB), None);
    assert_eq!(arena_range(ARENA_BASE, 0), None);
    assert_eq!(arena_page_va(1), ARENA_BASE + 2 * MIB);
}

#[test]
fn windows_geometry_golden() {
    assert_eq!(vram_window_pd1_index(), 256);
    assert_eq!(shared_window_pd1_index(), 384);

    let plan = vram_window_plan(16 * (1 << 30) - 1, 0x4000_0000, 0x1000_0000).unwrap();
    assert_eq!(plan.va_base, 0x20_0000_0000);
    assert_eq!(plan.pd1_first, 256);
    assert_eq!(plan.pages, 8192);
    assert_eq!(plan.tables, 32);
    assert_eq!(plan.table_base, 0x4F80_0000);
    assert_eq!(plan.table_bytes, 0x2_0000);
    assert_eq!(vram_window_plan(0, 0x4000_0000, 0x1000_0000), None);
    // 64 tables cover 32 GiB; one more table fails the cap.
    assert!(vram_window_plan(32 * (1 << 30) - 1, 0, 0x2000_0000).is_some());
    assert_eq!(
        vram_window_plan(32 * (1 << 30) + 2 * MIB - 1, 0, 0x2000_0000),
        None
    );
    // Scratch too small for the tables.
    assert_eq!(
        vram_window_plan(16 * (1 << 30) - 1, 0, 0x0F82_0000 - 1),
        None
    );

    let plan = shared_window_plan(0x4000_0000, 0x1000_0000, 8).unwrap();
    assert_eq!(plan.va_base, 0x30_0000_0000);
    assert_eq!(plan.pd1_first, 384);
    assert_eq!(plan.table_base, 0x4F84_0000);
    assert_eq!(plan.table_bytes, 4096);
    assert_eq!(plan.chunks, 8);
    assert_eq!(shared_window_plan(0x4000_0000, 0x1000_0000, 0), None);
    assert_eq!(shared_window_plan(0x4000_0000, 0x1000_0000, 33), None);
    assert_eq!(shared_window_plan(0, 0x0F84_0000, 1), None);

    assert_eq!(shared_window_pte(CHUNK0), Some(0x0800_000D));
    assert_eq!(shared_window_pte(CHUNK0 + 0x1000), None);
    assert_eq!(shared_window_pte(0), None);
    assert_eq!(shared_window_pde(0x4F84_0000), Some(0x04F8_4002));
    assert_eq!(shared_window_pde(0x4F84_0001), None);
}

#[test]
fn bind_big_page_golden() {
    let (mut map, mut store) = arena(false);
    assert!(map.bind(&mut store, ARENA_BASE, 2 * MIB, VRAM, 6 << 56, 7));
    assert_eq!(store.word(TABLES), 0x0600_0000_1000_0001);
    assert_eq!(store.word(TABLES + 8), 0);
    assert_eq!(map.lpt_count(), 0);
    assert_eq!(map.owner_at(ARENA_BASE), 7);
    assert_eq!(map.owner_at_how(ARENA_BASE), (7, 1));
    assert_eq!(map.owner_at(ARENA_BASE + 2 * MIB - 1), 7);

    // System-memory flags: aperture 0xC is kept in the PTE.
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 2 * MIB,
        2 * MIB,
        VRAM + 2 * MIB,
        (2 << 56) | 0xC,
        8
    ));
    assert_eq!(store.word(TABLES + 16), 0x0200_0000_1002_000D);
    assert_eq!(map.owner_at(ARENA_BASE + 2 * MIB), 8);
}

#[test]
fn bind_partial_creates_lpt_golden() {
    let (mut map, mut store) = arena(false);
    let va = ARENA_BASE + BIG_PAGE_BYTES;
    let phys = VRAM + BIG_PAGE_BYTES;
    assert!(map.bind(&mut store, va, BIG_PAGE_BYTES, phys, 4 << 56, 9));
    assert_eq!(map.lpt_count(), 1);
    assert_eq!(map.lpt_slot(0), Some(0));
    assert_eq!(map.chunk_phys(0), Some(CHUNK0));
    assert_eq!(store.word(TABLES), 0x0800_0002); // pdeVram(chunk 0)
    assert_eq!(store.word(TABLES + 8), 0);
    // Slot 0, entry 0 empty (PRIV), entry 1 the requested page.
    assert_eq!(store.word(CHUNK0), LPT_INVALID);
    assert_eq!(store.word(CHUNK0 + 8), 0x0400_0000_1000_1001);
    assert_eq!(store.word(CHUNK0 + 16), LPT_INVALID);
    assert_eq!(map.owner_at(va), 9);
    assert_eq!(map.owner_at_how(va), (9, 2));
    // The rest of the region is now in LPT mode with no owner.
    assert_eq!(map.owner_at_how(ARENA_BASE), (0, 2));
    assert_eq!(map.owner_at(ARENA_BASE), 0);

    // A second partial region reuses slot 1 in the same chunk.
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 2 * MIB,
        2 * BIG_PAGE_BYTES,
        VRAM + 2 * MIB,
        4 << 56,
        9
    ));
    assert_eq!(map.lpt_count(), 2);
    assert_eq!(map.lpt_slot(1), Some(1));
    assert_eq!(store.word(CHUNK0 + 256), 0x0400_0000_1002_0001);
}

#[test]
fn split_preserves_translation_golden() {
    let (mut map, mut store) = arena(false);
    let base = ARENA_BASE + 2 * MIB;
    let phys = 0x2_0000_0000;
    assert!(map.bind(&mut store, base, 2 * MIB, phys, 3 << 56, 5));
    assert_eq!(map.owner_at_how(base), (5, 1));

    // Unbind one 64 KiB page inside: the 2 MiB PTE becomes an LPT.
    assert!(map.unbind(&mut store, base + BIG_PAGE_BYTES, BIG_PAGE_BYTES));
    assert_eq!(map.lpt_count(), 1);
    assert_eq!(map.lpt_slot(1), Some(0));
    assert_eq!(store.word(pd0_address(TABLES, 1).unwrap()), 0x0800_0002);
    for i in 0..32u64 {
        let expected = if i == 1 {
            LPT_INVALID
        } else {
            ((phys + i * BIG_PAGE_BYTES) >> 4) | 1 | (3 << 56)
        };
        assert_eq!(store.word(CHUNK0 + i * 8), expected, "entry {i}");
    }
    assert_eq!(map.owner_at(base), 5);
    assert_eq!(map.owner_at_how(base), (5, 2));
    assert_eq!(map.owner_at(base + BIG_PAGE_BYTES), 0);
    assert_eq!(map.owner_at_how(base + BIG_PAGE_BYTES), (0, 2));
    assert_eq!(map.owner_at(base + 2 * BIG_PAGE_BYTES), 5);

    // Unbinding the whole 2 MiB now frees the LPT and restores an empty PD0.
    assert!(map.unbind(&mut store, base, 2 * MIB));
    assert_eq!(map.lpt_count(), 0);
    assert_eq!(map.lpt_slots_used(), 0);
    assert_eq!(map.lpt_slot(1), None);
    assert_eq!(store.word(pd0_address(TABLES, 1).unwrap()), 0);
    assert_eq!(map.owner_at_how(base), (0, 0));
}

#[test]
fn unbind_owner_clears_only_that_owner() {
    let (mut map, mut store) = arena(false);
    assert!(map.bind(&mut store, ARENA_BASE, 2 * MIB, VRAM, 0, 7));
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 2 * MIB,
        2 * BIG_PAGE_BYTES,
        VRAM + 2 * MIB,
        0,
        7
    ));
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 4 * MIB,
        2 * MIB,
        VRAM + 4 * MIB,
        0,
        8
    ));
    // Owner 8 in the same LPT region as owner 7's partial mapping.
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 2 * MIB + 3 * BIG_PAGE_BYTES,
        2 * BIG_PAGE_BYTES,
        VRAM + 2 * MIB + 3 * BIG_PAGE_BYTES,
        0,
        8
    ));
    assert_eq!(map.owner_at(ARENA_BASE + 2 * MIB), 7);
    assert_eq!(map.owner_at(ARENA_BASE + 2 * MIB + 3 * BIG_PAGE_BYTES), 8);

    let mut any = false;
    assert!(map.unbind_owner(&mut store, 7, &mut any));
    assert!(any);
    assert_eq!(map.owner_at_how(ARENA_BASE), (0, 0));
    assert_eq!(map.owner_at(ARENA_BASE + 2 * MIB), 0);
    assert_eq!(map.owner_at(ARENA_BASE + 2 * MIB + BIG_PAGE_BYTES), 0);
    assert_eq!(map.owner_at(ARENA_BASE + 2 * MIB + 3 * BIG_PAGE_BYTES), 8);
    assert_eq!(map.owner_at(ARENA_BASE + 4 * MIB), 8);
    assert_eq!(map.lpt_count(), 1); // region 1 still has owner 8

    // Nothing left of owner 7.
    let mut any = true;
    assert!(map.unbind_owner(&mut store, 7, &mut any));
    assert!(!any);

    assert!(map.unbind_owner(&mut store, 8, &mut any));
    assert!(any);
    assert_eq!(map.lpt_count(), 0);
    assert_eq!(map.owner_at(ARENA_BASE + 2 * MIB + 3 * BIG_PAGE_BYTES), 0);
    assert_eq!(map.owner_at(ARENA_BASE + 4 * MIB), 0);
    assert_eq!(store.word(pd0_address(TABLES, 1).unwrap()), 0);
    assert_eq!(store.word(pd0_address(TABLES, 2).unwrap()), 0);
}

#[test]
fn rebind_replaces_owner_and_old_unbind_cannot_clear_it() {
    let (mut map, mut store) = arena(false);
    assert!(map.bind(&mut store, ARENA_BASE, 2 * MIB, VRAM, 0, 3));
    // A newer bind over the first 64 KiB splits the region and owns entry 0.
    assert!(map.bind(&mut store, ARENA_BASE, BIG_PAGE_BYTES, VRAM + 8 * MIB, 0, 4));
    assert_eq!(map.owner_at(ARENA_BASE), 4);
    assert_eq!(map.owner_at(ARENA_BASE + BIG_PAGE_BYTES), 3);

    let mut any = false;
    assert!(map.unbind_owner(&mut store, 3, &mut any));
    assert!(any);
    assert_eq!(map.owner_at(ARENA_BASE), 4);
    assert_eq!(map.owner_at(ARENA_BASE + BIG_PAGE_BYTES), 0);
    assert_eq!(map.lpt_count(), 1);

    assert!(map.unbind_owner(&mut store, 4, &mut any));
    assert!(any);
    assert_eq!(map.lpt_count(), 0);
    assert_eq!(map.owner_at(ARENA_BASE), 0);
}

#[test]
fn bind_and_unbind_reject_invalid_ranges() {
    let (mut map, mut store) = arena(false);
    assert!(map.bind(&mut store, ARENA_BASE, 2 * MIB, VRAM, 0, 1));
    // Unaligned VA / length.
    assert!(!map.bind(&mut store, ARENA_BASE + 0x8000, BIG_PAGE_BYTES, VRAM, 0, 1));
    assert!(!map.bind(&mut store, ARENA_BASE, 0x1000, VRAM, 0, 1));
    // Outside the arena.
    assert!(!map.bind(&mut store, ARENA_BASE - 2 * MIB, 2 * MIB, VRAM, 0, 1));
    assert!(!map.bind(&mut store, ARENA_END, 2 * MIB, VRAM, 0, 1));
    assert!(!map.bind(&mut store, ARENA_END - 2 * MIB, 4 * MIB, VRAM, 0, 1));
    assert!(!map.bind(&mut store, ARENA_BASE, 0, VRAM, 0, 1));
    assert!(!map.bind(&mut store, ARENA_BASE, 2 * MIB, VRAM, 0, 0));
    // Physical alignment, zero, and the 49-bit limit.
    assert!(!map.bind(&mut store, ARENA_BASE, 2 * MIB, VRAM + 0x1000, 0, 1));
    assert!(!map.bind(&mut store, ARENA_BASE, 2 * MIB, 0, 0, 1));
    assert!(!map.bind(&mut store, ARENA_BASE, 2 * MIB, 1 << 49, 0, 1));
    assert!(!map.bind(
        &mut store,
        ARENA_BASE,
        2 * MIB,
        (1 << 49) - BIG_PAGE_BYTES,
        0,
        1
    ));
    // Unbind validation.
    assert!(!map.unbind(&mut store, ARENA_BASE + 0x8000, BIG_PAGE_BYTES));
    assert!(!map.unbind(&mut store, ARENA_BASE, 0));
    assert!(!map.unbind(&mut store, ARENA_END, 2 * MIB));
    // The untouched mapping is still there.
    assert_eq!(map.owner_at(ARENA_BASE), 1);
}

#[test]
fn sparse_and_fault_empty_encodings() {
    let (map, store) = arena(false);
    assert_eq!(map.empty_pd0(), 0);
    assert_eq!(map.empty_lpt(), LPT_INVALID);
    assert_eq!(store.word(TABLES), 0);
    assert_eq!(store.word(TABLES + 8), 0);

    let (map, store) = arena(true);
    assert_eq!(map.empty_pd0(), SPARSE);
    assert_eq!(map.empty_lpt(), SPARSE);
    for entry in 0..8 {
        assert_eq!(store.word(TABLES + entry * 16), SPARSE);
        assert_eq!(store.word(TABLES + entry * 16 + 8), 0);
    }

    // A sparse LPT empty entry is VOL, not PRIV.
    let (mut map, mut store) = arena(true);
    assert!(map.bind(&mut store, ARENA_BASE, BIG_PAGE_BYTES, VRAM, 0, 2));
    assert_eq!(store.word(CHUNK0), 0x1000_0001); // entry 0 mapped
    assert_eq!(store.word(CHUNK0 + 8), SPARSE); // entry 1 empty
    // Clearing the only mapping restores the sparse PD0 value.
    assert!(map.unbind(&mut store, ARENA_BASE, BIG_PAGE_BYTES));
    assert_eq!(map.lpt_count(), 0);
    assert_eq!(store.word(TABLES), SPARSE);
}

#[test]
fn release_clears_software_state() {
    let (mut map, mut store) = arena(false);
    assert!(map.bind(&mut store, ARENA_BASE, 2 * BIG_PAGE_BYTES, VRAM, 0, 1));
    assert_eq!(map.lpt_count(), 1);
    map.release();
    assert_eq!(map.lpt_count(), 0);
    assert_eq!(map.lpt_slots_used(), 0);
    assert_eq!(map.owner_at(ARENA_BASE), 0);
    assert_eq!(map.lpt_slot(0), None);
    // Re-init after release builds fresh tables at the same address.
    assert!(map.init(&mut store, TABLES));
    assert_eq!(store.word(TABLES), 0);
}

#[test]
fn range_ownership_predicate_golden() {
    let (mut map, mut store) = arena(false);
    // Object 100 and 101 both belong to client 9; object 200 belongs to 10.
    assert!(map.bind(&mut store, ARENA_BASE, 2 * MIB, VRAM, 0, 100));
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 2 * MIB,
        2 * MIB,
        VRAM + 2 * MIB,
        0,
        101
    ));
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 4 * MIB,
        2 * MIB,
        VRAM + 4 * MIB,
        0,
        200
    ));
    let owners = |tag: u16| match tag {
        100 | 101 => Some(9u64),
        200 => Some(10u64),
        _ => None,
    };
    assert!(arena_owns_range(&map, 9, ARENA_BASE, 4 * MIB, owners));
    // One page from another client fails the whole range.
    assert!(!arena_owns_range(&map, 9, ARENA_BASE, 6 * MIB, owners));
    // Unaligned start/end still checks every touched 4 KiB page.
    assert!(arena_owns_range(
        &map,
        9,
        ARENA_BASE + 0x800,
        0x1800,
        owners
    ));
    // Crosses from object 101 (client 9) into object 200 (client 10).
    assert!(!arena_owns_range(
        &map,
        9,
        ARENA_BASE + 4 * MIB - 0x800,
        0x1000,
        owners
    ));

    // Hole: unbind one 64 KiB page inside object 100's page.
    assert!(map.unbind(&mut store, ARENA_BASE + BIG_PAGE_BYTES, BIG_PAGE_BYTES));
    assert!(!arena_owns_range(&map, 9, ARENA_BASE, 2 * MIB, owners));

    // Raw bind: never owned by an object.
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 6 * MIB,
        2 * MIB,
        VRAM + 6 * MIB,
        0,
        RAW_OWNER
    ));
    assert!(!arena_owns_range(
        &map,
        9,
        ARENA_BASE + 6 * MIB,
        2 * MIB,
        owners
    ));

    // Missing object entry, zero bytes, outside the arena, and owner 0.
    assert!(!arena_owns_range(&map, 9, ARENA_BASE, 2 * MIB, |tag| {
        if tag == 100 { None } else { owners(tag) }
    }));
    assert!(!arena_owns_range(&map, 9, ARENA_BASE, 0, owners));
    assert!(!arena_owns_range(
        &map,
        9,
        ARENA_BASE - 0x1000,
        0x1000,
        owners
    ));
    assert!(!arena_owns_range(
        &map,
        9,
        ARENA_END - 0x1000,
        0x2000,
        owners
    ));
    assert!(!arena_owns_range(&map, 0, ARENA_BASE, 2 * MIB, owners));
    // The largest ordinary handle tag (65534) is accepted; 0xFFFF is not.
    assert_eq!(MAX_OBJECT_TAGS, 65534);
    assert!(map.bind(
        &mut store,
        ARENA_BASE + 8 * MIB,
        2 * MIB,
        VRAM + 8 * MIB,
        0,
        MAX_OBJECT_TAGS
    ));
    assert!(arena_owns_range(
        &map,
        9,
        ARENA_BASE + 8 * MIB,
        2 * MIB,
        |tag| if tag == MAX_OBJECT_TAGS {
            Some(9)
        } else {
            None
        }
    ));
}

#[test]
fn plan_remap_count_and_journal_match() {
    let (map, mut store) = successful_remap_fixture();
    let chunks = [0x9000_0000u64, 0x9020_0000, 0x9040_0000];
    let translation = ResidencyTranslation {
        from: ResidencyBacking::contiguous(VRAM, 6 * MIB),
        to: ResidencyBacking::chunked(6 * MIB, &chunks),
    };
    let writes_before = store.writes;
    let mut count = 0u32;
    assert!(map.plan_owner_remap(&mut store, 7, &translation, 0xC, None, &mut count));
    assert_eq!(count, 5); // 1 big page + 3 LPT entries + 1 big page
    assert_eq!(store.writes, writes_before, "planning must not write");

    let mut journal = vec![
        nvgsp_va::ArenaRemapEntry {
            address: 0,
            before: 0,
            after: 0,
        };
        count as usize
    ];
    let mut again = 0u32;
    assert!(map.plan_owner_remap(
        &mut store,
        7,
        &translation,
        0xC,
        Some(&mut journal),
        &mut again
    ));
    assert_eq!(again, count);
    assert_eq!(journal.len(), 5);
    assert_eq!(journal[0].address, TABLES);
    assert_eq!(journal[0].before, vram_pte(VRAM, 5));
    assert_eq!(pte_address(journal[0].after), 0x9000_0000);
    assert_eq!(journal[1].address, CHUNK0 + 8); // region 1, LPT entry 1
    assert_eq!(pte_address(journal[1].after), 0x9021_0000);
    assert_eq!(journal[2].address, CHUNK0 + 16);
    assert_eq!(pte_address(journal[2].after), 0x9022_0000);
    assert_eq!(journal[3].address, CHUNK0 + 24);
    assert_eq!(pte_address(journal[3].after), 0x9023_0000);
    assert_eq!(journal[4].address, TABLES + 2 * 16);
    assert_eq!(pte_address(journal[4].after), 0x9040_0000);
    for entry in &journal {
        assert_eq!(entry.after & 0xE, 0xC);
        assert_eq!((entry.after >> 56) & 0xff, 5); // kind preserved
    }
}

#[test]
fn plan_remap_rejects_bad_owner_flags_translation_and_stale_pte() {
    let (map, mut store) = successful_remap_fixture();
    let chunks = [0x9000_0000u64];
    let good = ResidencyTranslation {
        from: ResidencyBacking::contiguous(VRAM, 2 * MIB),
        to: ResidencyBacking::chunked(2 * MIB, &chunks),
    };
    let mut count = 9u32;
    assert!(!map.plan_owner_remap(&mut store, 0, &good, 0, None, &mut count));
    assert_eq!(count, 0);
    assert!(!map.plan_owner_remap(&mut store, RAW_OWNER, &good, 0, None, &mut count));
    assert!(!map.plan_owner_remap(&mut store, 7, &good, 0x10, None, &mut count));

    // Owner not mapped: a successful plan with zero entries.
    assert!(map.plan_owner_remap(&mut store, 9, &good, 0, None, &mut count));
    assert_eq!(count, 0);

    // Invalid translation backing.
    let bad = ResidencyTranslation {
        from: ResidencyBacking::contiguous(VRAM, 0),
        to: ResidencyBacking::chunked(2 * MIB, &chunks),
    };
    assert!(!map.plan_owner_remap(&mut store, 7, &bad, 0, None, &mut count));

    // A cleared VALID bit makes the PTE unreadable/untranslatable.
    store.set_word(TABLES, 0);
    assert!(!map.plan_owner_remap(&mut store, 7, &good, 0, None, &mut count));
}

#[test]
fn apply_remap_success_stale_and_rollback() {
    let (map, mut store) = successful_remap_fixture();
    let chunks = [0x9000_0000u64, 0x9020_0000, 0x9040_0000];
    let translation = ResidencyTranslation {
        from: ResidencyBacking::contiguous(VRAM, 6 * MIB),
        to: ResidencyBacking::chunked(6 * MIB, &chunks),
    };
    let mut journal = Vec::new();
    let mut count = 0u32;
    assert!(map.plan_owner_remap(&mut store, 7, &translation, 0xC, None, &mut count));
    journal.resize(
        count as usize,
        nvgsp_va::ArenaRemapEntry {
            address: 0,
            before: 0,
            after: 0,
        },
    );
    assert!(map.plan_owner_remap(
        &mut store,
        7,
        &translation,
        0xC,
        Some(&mut journal),
        &mut count
    ));
    assert_eq!(
        nvgsp_va::apply_arena_remap(&mut store, &journal),
        ArenaRemapResult::Success
    );
    for entry in &journal {
        assert_eq!(store.word(entry.address), entry.after);
    }
    // Ownership tags are unchanged by the remap.
    assert_eq!(map.owner_at(ARENA_BASE), 7);

    // Stale: a PTE changed after planning -> nothing is written.
    let (map, mut store) = successful_remap_fixture();
    let mut count = 0u32;
    assert!(map.plan_owner_remap(&mut store, 7, &translation, 0xC, None, &mut count));
    let mut journal = vec![
        nvgsp_va::ArenaRemapEntry {
            address: 0,
            before: 0,
            after: 0,
        };
        count as usize
    ];
    assert!(map.plan_owner_remap(
        &mut store,
        7,
        &translation,
        0xC,
        Some(&mut journal),
        &mut count
    ));
    let snapshot = store.snapshot();
    store.set_word(journal[2].address, 0x1234);
    assert_eq!(
        nvgsp_va::apply_arena_remap(&mut store, &journal),
        ArenaRemapResult::Stale
    );
    // Only the deliberate mutation differs from the snapshot.
    for entry in &journal {
        if entry.address == journal[2].address {
            assert_eq!(store.word(entry.address), 0x1234);
        } else {
            assert_eq!(store.word(entry.address), snapshot[&entry.address]);
        }
    }

    // Rollback: every possible failing write restores all `before` values.
    for fail_at in 1..=5usize {
        let (map, mut store) = successful_remap_fixture();
        let mut count = 0u32;
        assert!(map.plan_owner_remap(&mut store, 7, &translation, 0xC, None, &mut count));
        let mut journal = vec![
            nvgsp_va::ArenaRemapEntry {
                address: 0,
                before: 0,
                after: 0,
            };
            count as usize
        ];
        assert!(map.plan_owner_remap(
            &mut store,
            7,
            &translation,
            0xC,
            Some(&mut journal),
            &mut count
        ));
        let base_writes = store.writes;
        store.fail_write_at = Some(base_writes + fail_at);
        assert_eq!(
            nvgsp_va::apply_arena_remap(&mut store, &journal),
            ArenaRemapResult::RolledBack,
            "fail_at {fail_at}"
        );
        store.fail_write_at = None;
        for entry in &journal {
            assert_eq!(store.word(entry.address), entry.before, "fail_at {fail_at}");
        }
    }

    // A rollback write failure is reported, not hidden.
    let (map, mut store) = successful_remap_fixture();
    let mut count = 0u32;
    assert!(map.plan_owner_remap(&mut store, 7, &translation, 0xC, None, &mut count));
    let mut journal = vec![
        nvgsp_va::ArenaRemapEntry {
            address: 0,
            before: 0,
            after: 0,
        };
        count as usize
    ];
    assert!(map.plan_owner_remap(
        &mut store,
        7,
        &translation,
        0xC,
        Some(&mut journal),
        &mut count
    ));
    store.fail_writes_from = Some(1);
    assert_eq!(
        nvgsp_va::apply_arena_remap(&mut store, &journal),
        ArenaRemapResult::RollbackFailed
    );
}

#[test]
fn remap_then_reverse_restores_original_ptes() {
    let (map, mut store) = successful_remap_fixture();
    let vram_chunks = [0x9000_0000u64, 0x9020_0000, 0x9040_0000];
    let forward = ResidencyTranslation {
        from: ResidencyBacking::contiguous(VRAM, 6 * MIB),
        to: ResidencyBacking::chunked(6 * MIB, &vram_chunks),
    };
    let mut count = 0u32;
    assert!(map.plan_owner_remap(&mut store, 7, &forward, 0xC, None, &mut count));
    let mut forward_journal = vec![
        nvgsp_va::ArenaRemapEntry {
            address: 0,
            before: 0,
            after: 0,
        };
        count as usize
    ];
    assert!(map.plan_owner_remap(
        &mut store,
        7,
        &forward,
        0xC,
        Some(&mut forward_journal),
        &mut count
    ));
    assert_eq!(
        nvgsp_va::apply_arena_remap(&mut store, &forward_journal),
        ArenaRemapResult::Success
    );

    let reverse = ResidencyTranslation {
        from: ResidencyBacking::chunked(6 * MIB, &vram_chunks),
        to: ResidencyBacking::contiguous(VRAM, 6 * MIB),
    };
    let mut back_count = 0u32;
    assert!(map.plan_owner_remap(&mut store, 7, &reverse, 0, None, &mut back_count));
    assert_eq!(back_count, count);
    let mut back_journal = vec![
        nvgsp_va::ArenaRemapEntry {
            address: 0,
            before: 0,
            after: 0,
        };
        back_count as usize
    ];
    assert!(map.plan_owner_remap(
        &mut store,
        7,
        &reverse,
        0,
        Some(&mut back_journal),
        &mut back_count
    ));
    assert_eq!(
        nvgsp_va::apply_arena_remap(&mut store, &back_journal),
        ArenaRemapResult::Success
    );
    for (forward, back) in forward_journal.iter().zip(back_journal.iter()) {
        assert_eq!(forward.address, back.address);
        assert_eq!(back.before, forward.after);
        assert_eq!(back.after, forward.before, "reverse must restore the PTE");
        assert_eq!(store.word(forward.address), forward.before);
    }
}

#[test]
fn property_random_bind_unbind_owner_matches_model() {
    // Eight regions (16 MiB) of the arena, tracked at 64 KiB granularity.
    const REGIONS: usize = 8;
    const CELLS: usize = REGIONS * 32;
    let window = REGIONS as u64 * 2 * MIB;
    let mut rng = Rng::new(0x000A_11CE_5157);
    let (mut map, mut store) = arena(false);
    let mut model = vec![0u16; CELLS];

    for step in 0..1500 {
        match rng.below(10) {
            0..=4 => {
                let cell = rng.below(CELLS as u64) as usize;
                let len = 1 + rng.below((CELLS - cell).min(32) as u64) as usize;
                let bytes = len as u64 * BIG_PAGE_BYTES;
                let phys = (0x1_0000_0000 + rng.below(4) * MIB + rng.below(64) * BIG_PAGE_BYTES)
                    & !(BIG_PAGE_BYTES - 1);
                let owner = 1 + rng.below(6) as u16;
                assert!(map.bind(
                    &mut store,
                    ARENA_BASE + cell as u64 * BIG_PAGE_BYTES,
                    bytes,
                    phys,
                    (owner as u64 % 4) << 56,
                    owner
                ));
                for m in &mut model[cell..cell + len] {
                    *m = owner;
                }
            }
            5..=8 => {
                let cell = rng.below(CELLS as u64) as usize;
                let len = 1 + rng.below((CELLS - cell).min(64) as u64) as usize;
                assert!(map.unbind(
                    &mut store,
                    ARENA_BASE + cell as u64 * BIG_PAGE_BYTES,
                    len as u64 * BIG_PAGE_BYTES
                ));
                for m in &mut model[cell..cell + len] {
                    *m = 0;
                }
            }
            _ => {
                let owner = 1 + rng.below(6) as u16;
                let mut any = false;
                assert!(map.unbind_owner(&mut store, owner, &mut any));
                for m in &mut model {
                    if *m == owner {
                        *m = 0;
                    }
                }
            }
        }

        // Visible ownership matches the model on every 64 KiB cell.
        for (cell, &expected) in model.iter().enumerate() {
            let va = ARENA_BASE + cell as u64 * BIG_PAGE_BYTES;
            let (tag, how) = map.owner_at_how(va);
            assert_eq!(tag, expected, "step {step} cell {cell}");
            if expected != 0 {
                assert!(how == 1 || how == 2, "step {step} cell {cell} how {how}");
            }
        }

        // Bitmap and slot bookkeeping.
        assert_eq!(map.lpt_slots_used(), map.lpt_count(), "step {step}");
        let mut seen = std::collections::BTreeSet::new();
        for r in 0..REGIONS as u32 {
            if let Some(slot) = map.lpt_slot(r) {
                assert!(seen.insert(slot), "duplicate LPT slot {slot}");
            }
        }
        assert_eq!(seen.len(), map.lpt_count() as usize, "step {step}");
        assert!(
            (map.lpt_count() as u64) <= ARENA_PAGES as u64,
            "step {step}"
        );

        // Every region's PD0 entry is consistent with the software state.
        for r in 0..REGIONS as u32 {
            let q0 = store.word(pd0_address(TABLES, r).unwrap());
            let lpt_mode = map.lpt_slot(r).is_some();
            if lpt_mode {
                assert_eq!(q0 & 3, 2, "step {step} region {r} PDE {q0:#x}");
                let any_owner = model[r as usize * 32..(r as usize + 1) * 32]
                    .iter()
                    .any(|&o| o != 0);
                assert!(any_owner, "step {step} empty LPT left allocated");
            } else {
                assert_eq!(q0 & 2, 0, "step {step} region {r} unexpected PDE");
            }
        }
    }

    // Unbind every owner: the whole window returns to empty tables.
    for owner in 1..=6u16 {
        let mut any = false;
        assert!(map.unbind_owner(&mut store, owner, &mut any));
    }
    for (cell, _) in model.iter().enumerate() {
        assert_eq!(map.owner_at(ARENA_BASE + cell as u64 * BIG_PAGE_BYTES), 0);
    }
    assert_eq!(map.lpt_count(), 0);
    assert_eq!(map.lpt_slots_used(), 0);
    for r in 0..REGIONS as u32 {
        assert_eq!(store.word(pd0_address(TABLES, r).unwrap()), 0);
    }
    assert!(window <= ARENA_END - ARENA_BASE);
}
