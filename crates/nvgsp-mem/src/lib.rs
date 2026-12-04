//! VRAM allocation policy ported from the macOS NVIDIA kext.
//!
//! Every item in this crate is pure data-structure / policy code: no IOKit, no
//! PRAMIN, no copy engine. The hardware steps (CE copies, TLB flushes, PRAMIN
//! word access, `IOBufferMemoryDescriptor` allocation) stay in the kext and are
//! named in `docs/PORT-nvgsp-mem-va.md`.
//!
//! Source of truth (read-only):
//!
//! | C++ | Lines | Contents |
//! |---|---|---|
//! | `NVGspCore/NVGspVramHeap.hpp` | 17-72 | `VramHeap<Cap>`: sorted first-fit range index |
//! | `NVGspCore/NVGspEvict.hpp` | 18-19, 33-34, 132-137 | 2 MiB chunk math, batch size |
//! | `NVGspCore/NVGspDiagnosticVram615.hpp` | 5-43 | diagnostic reservation size/bounds |
//! | `NVGspControl/NVGspControl.cpp` | 1816-1824, 3198-3234, 3496-3512, 3515-3634, 3656-3750, 3947-4184 | heap placement, quotas, save/restore, eviction policy |
//! | `NVGspControl/NVGspControl.hpp` | 761-795, 817-829, 875-889 | `GpuMem`, quota constants, owner-use table |

#![cfg_attr(not(feature = "std"), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod diagnostic;
pub mod evict;
pub mod heap;
pub mod policy;
pub mod quota;

pub use diagnostic::{
    DIAGNOSTIC_VRAM_ALIGNMENT_615, DIAGNOSTIC_VRAM_BUDGET_615, DIAGNOSTIC_VRAM_MAX_REQUEST_615,
    DIAGNOSTIC_VRAM_SLOTS_615, GmcFbRegion, GmcStaticConfig, diagnostic_vram_bounds_615,
    diagnostic_vram_size_615,
};
pub use evict::{
    EVICT_BATCH_COPIES, EVICT_CHUNK_BYTES, EVICT_SAVE_CAP_BYTES, SavePlan, SavePlanError,
    SavedObject, clear_saved, evict_chunks, object_chunks, plan_restore, plan_save,
};
pub use heap::{VramHeap, VramRange};
pub use policy::{
    EvictOne, EvictionClock, MemoryDomain, OWNER_USE_SLOTS, OwnerId, OwnerUse, OwnerUseTable,
    VramObject, evict_one, note_allocated, select_victim,
};
pub use quota::{
    ALLOC_ALIGNMENT, AllocError, AllocPlan, ClientUsage, HEAP_BASE, HEAP_TOP_MARGIN,
    MAX_ALLOC_BYTES, MAX_OBJECTS, MAX_OBJECTS_PER_CLIENT, MAX_SYS_ALLOC_BYTES,
    MAX_VRAM_BYTES_PER_CLIENT, MAX_WIRED_BYTES_PER_CLIENT, RESERVED_RAW_OWNER, StoredDomain,
    USER_MEM_MAX_BYTES, first_free_slot, handle_for_slot, heap_bytes, heap_end, placement_order,
    plan_alloc, plan_user_mem, vram_cpu_window_end,
};

/// Compile-time `no_std` smoke check.
///
/// Built only when the `std` feature is off, i.e. by
/// `cargo check -p nvgsp-mem --no-default-features`. Nothing here is executed;
/// type-checking these bodies against `core` + `alloc` is the assertion that
/// the surface the kext shim needs has no `std` dependency.
#[cfg(not(feature = "std"))]
mod nostd_smoke {
    use alloc::vec::Vec;

    use crate::{
        ClientUsage, EvictionClock, OwnerUseTable, VramHeap, VramObject, first_free_slot,
        placement_order, plan_alloc, plan_save,
    };

    #[allow(dead_code)]
    fn heap_and_policy_use_core_and_alloc() {
        let heap: VramHeap<8> = VramHeap::new();
        let _ = (heap.capacity(), heap.count(), heap.is_empty());
        let mut clock = EvictionClock::new();
        let _ = clock.tick();
        let owners = OwnerUseTable::new();
        let _ = owners.slots().len();
        let usage = ClientUsage::default();
        let plan = plan_alloc(1 << 21, 0, &usage, 0);
        let windows: Vec<(u64, u64)> = placement_order(false, 0, 1 << 30);
        let objects: [VramObject; 0] = [];
        let save = plan_save(&objects, false, 0);
        let _ = (
            plan,
            windows.len(),
            save.map(|s| s.objects.len()),
            first_free_slot(&[false]),
        );
    }
}
