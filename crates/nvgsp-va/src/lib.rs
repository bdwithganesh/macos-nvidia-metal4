//! GPU VA arena planning ported from the macOS NVIDIA kext.
//!
//! Pure page-table planning: dual PD0 entries, 2 MiB PTEs, 64 KiB LPTs, owner
//! tags, the remap journal and the range-ownership predicate. PRAMIN access,
//! PD1 programming, TLB flushes and engine drains are hardware and stay in the
//! kext; [`PageTableBackend`] is the seam.
//!
//! Source of truth (read-only):
//!
//! | C++ | Lines | Contents |
//! |---|---|---|
//! | `NVGspCore/NVGspArenaMap.hpp` | 1-414 | `ArenaMap`: bind/unbind/owner/plan/journal |
//! | `NVGspCore/NVGspArenaPages.hpp` | 1-64 | arena VA constants, `arenaRange`, `arenaPageVa` |
//! | `NVGspCore/NVGspResidency.hpp` | 1-118 | backing/translation, journal apply |
//! | `NVGspControl/NVGspControl.cpp` | 2892-2986, 3018-3250, 3445-3494 | window geometry, PD1, ownership predicate |
//! | `NVGspControl/NVGspControl.hpp` | 719-720, 830-869 | arena context, shared-window chunks |

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod arena;
pub mod geometry;
pub mod ownership;
pub mod remap;
pub mod windows;

pub use arena::{ArenaMap, PageTableBackend};
pub use geometry::{
    ARENA_BASE, ARENA_END, ARENA_PAGE_BYTES, ARENA_PAGES, ARENA_TABLES_BYTES, BIG_PAGE_BYTES,
    LPT_CHUNKS, LPT_ENTRIES, LPT_INVALID, LPT_PER_CHUNK, MAX_OBJECT_TAGS, PD0_TABLES, PD1_EMPTY,
    PD1_FIRST, PD1_SLOTS, PTE_ADDR_MASK, RAW_OWNER, RESIDENCY_ADDRESS_END, RESIDENCY_CHUNK_BYTES,
    SPARSE, arena_page_va, arena_range, entry_index, pd0_address, pd1_pde, pde_vram, pte_address,
    range_ok, region_of, region_va,
};
pub use ownership::{SMALL_PAGE_BYTES, arena_owns_range};
pub use remap::{
    ArenaRemapEntry, ArenaRemapResult, ResidencyBacking, ResidencyTranslation, Translation,
    apply_arena_remap,
};
pub use windows::{
    SHARED_WINDOW_MAX_CHUNKS, SHARED_WINDOW_PTE_FLAGS, SHARED_WINDOW_TABLE_BYTES,
    SHARED_WINDOW_TABLE_OFFSET, SHARED_WINDOW_VA, SharedWindowPlan, VRAM_WINDOW_MAX_TABLES,
    VRAM_WINDOW_TABLE_OFFSET, VRAM_WINDOW_VA, VramWindowPlan, shared_window_pd1_index,
    shared_window_pde, shared_window_plan, shared_window_pte, vram_window_pd1_index,
    vram_window_plan,
};

/// Compile-time `no_std` smoke check.
///
/// Built only when the `std` feature is off, i.e. by
/// `cargo check -p nvgsp-va --no-default-features`. Nothing here is executed;
/// type-checking these bodies against `core` + `alloc` is the assertion that
/// the arena planner and its backend trait have no `std` dependency.
#[cfg(not(feature = "std"))]
mod nostd_smoke {
    use crate::{
        ARENA_BASE, ARENA_PAGE_BYTES, ArenaMap, PageTableBackend, RESIDENCY_CHUNK_BYTES,
        ResidencyBacking, ResidencyTranslation, apply_arena_remap, region_of,
    };

    struct ZeroBackend;

    impl PageTableBackend for ZeroBackend {
        fn read64(&mut self, _addr: u64, out: &mut u64) -> bool {
            *out = 0;
            true
        }

        fn write64(&mut self, _addr: u64, _value: u64) -> bool {
            true
        }

        fn zero(&mut self, _addr: u64, _bytes: u64) -> bool {
            true
        }

        fn fill16(&mut self, _addr: u64, _bytes: u64, _q0: u64, _q1: u64) -> bool {
            true
        }

        fn alloc_chunk(&mut self, phys: &mut u64) -> bool {
            *phys = 0x20_0000;
            true
        }
    }

    #[allow(dead_code)]
    fn arena_surface_uses_core_and_alloc() {
        let mut arena = ArenaMap::new();
        let mut backend = ZeroBackend;
        let _ = arena.init(&mut backend, 0x1000);
        let _ = arena.bind(&mut backend, ARENA_BASE, ARENA_PAGE_BYTES, 0x20_0000, 0, 1);
        let _ = (arena.owner_at(ARENA_BASE), arena.lpt_count());
        let from = ResidencyBacking::contiguous(0x20_0000, RESIDENCY_CHUNK_BYTES);
        let to = ResidencyBacking::contiguous(0x40_0000, RESIDENCY_CHUNK_BYTES);
        let translation = ResidencyTranslation { from, to };
        let _ = translation.valid();
        let _ = apply_arena_remap(&mut backend, &[]);
        let _ = region_of(ARENA_BASE);
    }
}
