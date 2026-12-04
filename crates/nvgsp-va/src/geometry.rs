//! GPU VA arena geometry and page-table encodings.
//!
//! Constants and predicates from `NVGspCore/NVGspArenaPages.hpp`,
//! `NVGspCore/NVGspArenaMap.hpp` and the per-client arena setup in
//! `NVGspControl.cpp:3018-3068, 3198-3250`. Every value here is derived from
//! the C++ literals; see `docs/PORT-nvgsp-mem-va.md`.

/// First user-arena GPU VA (`kArenaBase`): 0x28_0000_0000.
pub const ARENA_BASE: u64 = 0x28_0000_0000;
/// End of the user-arena GPU VA (`kArenaEnd`): 0x30_0000_0000.
pub const ARENA_END: u64 = 0x30_0000_0000;
/// 2 MiB region / big-page table granularity.
pub const ARENA_PAGE_BYTES: u64 = 0x20_0000;
/// Number of 2 MiB regions in the arena (`kArenaPages`).
pub const ARENA_PAGES: u32 = 16384;
/// 64 KiB big page.
pub const BIG_PAGE_BYTES: u64 = 0x1_0000;
/// Entries in one 64 KiB page table (LPT).
pub const LPT_ENTRIES: u32 = 32;
/// Bytes in one LPT (`kLptBytes`).
pub const LPT_BYTES: u64 = 256;
/// Unmapped LPT entry in faulting mode (VALID=0, PRIV=1).
pub const LPT_INVALID: u64 = 1 << 5;
/// Unmapped entry in sparse mode (VALID=0, VOL=1).
pub const SPARSE: u64 = 1 << 3;
/// LPTs per 2 MiB VRAM chunk (`kLptPerChunk`).
pub const LPT_PER_CHUNK: u32 = 8192;
/// LPT chunks per arena (`kLptChunks`).
pub const LPT_CHUNKS: usize = 2;
/// Physical address bits of a PTE: 0x00FF_FFFF_FFFF_FF00 (`kPteAddrMask`).
pub const PTE_ADDR_MASK: u64 = 0x00FF_FFFF_FFFF_FF00;
/// 64 PD0 tables, 4 KiB each (`kArenaTablesBytes`).
pub const ARENA_TABLES_BYTES: u64 = 64 * 4096;
/// PD0 tables in the per-client arena pool.
pub const PD0_TABLES: u32 = 64;
/// First PD1 entry used by the user arena: PD1[320..383].
pub const PD1_FIRST: u32 = 320;
/// Number of PD1 entries owned by one client arena.
pub const PD1_SLOTS: u32 = 64;
/// Raw physical bind owner tag (`kArenaRawOwner`).
pub const RAW_OWNER: u16 = 0xffff;
/// Largest object handle/tag the kext hands out (`NVGspControl::kMaxMem`).
pub const MAX_OBJECT_TAGS: u16 = 65534;
/// 49-bit GPU physical address limit (`kResidencyAddressEnd`).
pub const RESIDENCY_ADDRESS_END: u64 = 1 << 49;
/// 2 MiB chunk / residency granularity.
pub const RESIDENCY_CHUNK_BYTES: u64 = 0x20_0000;

// The PD1 window must cover exactly the arena: 64 tables x 512 MiB.
const _: () = assert!((ARENA_END - ARENA_BASE) / ARENA_PAGE_BYTES == ARENA_PAGES as u64);
const _: () = assert!((PD1_SLOTS as u64) * 512 * 1024 * 1024 == ARENA_END - ARENA_BASE);
const _: () = assert!(((ARENA_BASE >> 29) & 0x1ff) == PD1_FIRST as u64);
const _: () = assert!(RAW_OWNER as u32 > MAX_OBJECT_TAGS as u32);
// Every LPT slot in `[0, ARENA_PAGES)` maps to a chunk inside `LPT_CHUNKS`;
// the arena's chunk indexing relies on this (`slot / LPT_PER_CHUNK`).
const _: () = assert!(ARENA_PAGES == LPT_CHUNKS as u32 * LPT_PER_CHUNK);

/// `pteAddress` (`NVGspArenaMap.hpp:53`): recover the physical address.
pub fn pte_address(pte: u64) -> u64 {
    (pte & PTE_ADDR_MASK) << 4
}

/// `pdeVram` (`NVGspArenaMap.hpp:54`): PDE pointing at an LPT in VRAM.
pub fn pde_vram(table: u64) -> u64 {
    (table >> 4) | (1 << 1)
}

/// 2 MiB region index containing `va`, or `None` outside the arena.
pub fn region_of(va: u64) -> Option<u32> {
    if !(ARENA_BASE..ARENA_END).contains(&va) {
        return None;
    }
    Some(((va - ARENA_BASE) / ARENA_PAGE_BYTES) as u32)
}

/// 64 KiB LPT entry index inside a 2 MiB region (`entry`).
pub fn entry_index(va: u64) -> u32 {
    ((va >> 16) & (LPT_ENTRIES as u64 - 1)) as u32
}

/// Base VA of 2 MiB region `region` (`arenaPageVa`).
pub fn region_va(region: u32) -> u64 {
    ARENA_BASE + u64::from(region) * ARENA_PAGE_BYTES
}

/// Address of region `region`'s dual PD0 entry inside the 64-table block
/// (`pd0Addr`): one 4 KiB PD0 table per 512 MiB, 16 bytes per region.
pub fn pd0_address(tables: u64, region: u32) -> Option<u64> {
    if region >= ARENA_PAGES {
        return None;
    }
    Some(tables + u64::from(region / 256) * 4096 + u64::from(region % 256) * 16)
}

/// `arenaWritePd1Locked`'s PDE for one of the 64 PD0 tables of a client
/// arena: `((tables + slot*4096) >> 12) << 8 | 2` (`NVGspControl.cpp:3246`).
/// `None` for a slot outside PD1[320..383].
pub fn pd1_pde(tables: u64, slot: u32) -> Option<u64> {
    if slot >= PD1_SLOTS {
        return None;
    }
    let table = tables + u64::from(slot) * 4096;
    Some(((table >> 12) << 8) | 2)
}

/// Value written to PD1[320..383] when no client arena is installed.
pub const PD1_EMPTY: u64 = 0;

/// `arenaRange` (`NVGspArenaPages.hpp:28-36`): `[va, va + bytes)` must be
/// non-empty, 2 MiB aligned and inside the arena; returns `(first, count)`.
pub fn arena_range(va: u64, bytes: u64) -> Option<(u32, u32)> {
    if bytes == 0
        || ((va | bytes) & (ARENA_PAGE_BYTES - 1)) != 0
        || !(ARENA_BASE..ARENA_END).contains(&va)
        || bytes > ARENA_END - va
    {
        return None;
    }
    Some((
        ((va - ARENA_BASE) / ARENA_PAGE_BYTES) as u32,
        (bytes / ARENA_PAGE_BYTES) as u32,
    ))
}

/// `arenaPageVa` (`NVGspArenaPages.hpp:38-40`).
pub fn arena_page_va(page: u32) -> u64 {
    ARENA_BASE + u64::from(page) * ARENA_PAGE_BYTES
}

/// `ArenaMap::rangeOk` (`NVGspArenaMap.hpp:348-351`): bind/unbind ranges are
/// 64 KiB aligned and inside the arena.
pub fn range_ok(va: u64, bytes: u64) -> bool {
    bytes != 0
        && ((va | bytes) & (BIG_PAGE_BYTES - 1)) == 0
        && (ARENA_BASE..ARENA_END).contains(&va)
        && bytes <= ARENA_END - va
}
