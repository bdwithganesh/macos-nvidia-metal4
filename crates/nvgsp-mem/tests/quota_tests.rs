//! Golden tests for per-call limits, per-client quotas, handle space and
//! placement windows.

use nvgsp_mem::{
    ALLOC_ALIGNMENT, AllocError, ClientUsage, MAX_ALLOC_BYTES, MAX_OBJECTS, MAX_OBJECTS_PER_CLIENT,
    MAX_SYS_ALLOC_BYTES, MAX_VRAM_BYTES_PER_CLIENT, MAX_WIRED_BYTES_PER_CLIENT, MemoryDomain,
    OwnerId, RESERVED_RAW_OWNER, StoredDomain, USER_MEM_MAX_BYTES, VramHeap, VramObject,
    first_free_slot, handle_for_slot, heap_bytes, heap_end, placement_order, plan_alloc,
    plan_user_mem, vram_cpu_window_end,
};

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

fn object(owner: OwnerId, domain: MemoryDomain, bytes: u64) -> VramObject {
    VramObject {
        owner: Some(owner),
        bytes,
        domain,
        client: true,
        ..VramObject::default()
    }
}

#[test]
fn per_call_limits_golden() {
    let free = ClientUsage::default();
    // 4 GiB is the largest single allocation.
    let plan = plan_alloc(MAX_ALLOC_BYTES, 0, &free, 0).unwrap();
    assert_eq!(plan.aligned_bytes, 4 * GIB);
    assert_eq!(plan.chunks, 2048);
    assert_eq!(plan.domain, StoredDomain::Vram);
    assert!(!plan.cpu);
    assert_eq!(
        plan_alloc(MAX_ALLOC_BYTES + 1, 0, &free, 0),
        Err(AllocError::BadArgument)
    );
    assert_eq!(
        plan_alloc(4 * GIB - 1, 0, &free, 0).unwrap().aligned_bytes,
        4 * GIB
    );
    // Domain 1 has its own 2 GiB per-call cap.
    assert_eq!(
        plan_alloc(MAX_SYS_ALLOC_BYTES, 1, &free, 0).unwrap().domain,
        StoredDomain::Sys
    );
    assert_eq!(
        plan_alloc(MAX_SYS_ALLOC_BYTES + 1, 1, &free, 0),
        Err(AllocError::BadArgument)
    );
    // Rounding to 2 MiB chunks.
    let plan = plan_alloc(1, 0, &free, 0).unwrap();
    assert_eq!(plan.aligned_bytes, ALLOC_ALIGNMENT);
    assert_eq!(plan.chunks, 1);
    assert_eq!(
        plan_alloc(2 * MIB + 1, 0, &free, 0).unwrap().aligned_bytes,
        4 * MIB
    );
    // Domain 2 is rejected up front / without a CPU window.
    assert_eq!(
        plan_alloc(2 * MIB, 3, &free, 0),
        Err(AllocError::BadArgument)
    );
    assert_eq!(plan_alloc(0, 0, &free, 0), Err(AllocError::BadArgument));
    assert_eq!(
        plan_alloc(2 * MIB, 2, &free, 0),
        Err(AllocError::Unsupported)
    );
    let plan = plan_alloc(2 * MIB, 2, &free, 2 * GIB).unwrap();
    assert!(plan.cpu);
    assert_eq!(plan.domain, StoredDomain::Vram);
}

#[test]
fn vram_quota_boundaries_golden() {
    // Exactly 12 GiB is allowed.
    let usage = ClientUsage {
        object_count: 1,
        vram_bytes: MAX_VRAM_BYTES_PER_CLIENT - 2 * MIB,
        ..ClientUsage::default()
    };
    assert!(plan_alloc(2 * MIB, 0, &usage, 0).is_ok());
    assert!(plan_alloc(2 * MIB, 2, &usage, 2 * GIB).is_ok());
    assert_eq!(
        plan_alloc(4 * MIB, 0, &usage, 0),
        Err(AllocError::NoResources)
    );
    // Full quota.
    let full = ClientUsage {
        vram_bytes: MAX_VRAM_BYTES_PER_CLIENT,
        ..ClientUsage::default()
    };
    assert_eq!(
        plan_alloc(2 * MIB, 0, &full, 0),
        Err(AllocError::NoResources)
    );
    // A request larger than the remaining quota must not underflow the
    // comparison (C++ `used > limit - aligned`).
    let tiny = ClientUsage {
        vram_bytes: 0,
        ..ClientUsage::default()
    };
    assert!(plan_alloc(MAX_ALLOC_BYTES, 0, &tiny, 0).is_ok());
}

#[test]
fn sys_quota_boundaries_golden() {
    let usage = ClientUsage {
        sys_bytes: MAX_WIRED_BYTES_PER_CLIENT - 2 * MIB,
        ..ClientUsage::default()
    };
    assert!(plan_alloc(2 * MIB, 1, &usage, 0).is_ok());
    assert_eq!(
        plan_alloc(4 * MIB, 1, &usage, 0),
        Err(AllocError::NoResources)
    );
    let full = ClientUsage {
        sys_bytes: MAX_WIRED_BYTES_PER_CLIENT,
        ..ClientUsage::default()
    };
    assert_eq!(
        plan_alloc(2 * MIB, 1, &full, 0),
        Err(AllocError::NoResources)
    );
    // System allocations do not consume the VRAM quota.
    let vram_full = ClientUsage {
        vram_bytes: MAX_VRAM_BYTES_PER_CLIENT,
        ..ClientUsage::default()
    };
    assert!(plan_alloc(2 * MIB, 1, &vram_full, 0).is_ok());
}

#[test]
fn object_count_boundary_golden() {
    // 16383 live objects: the next allocation is the 16384th and is allowed.
    let usage = ClientUsage {
        object_count: MAX_OBJECTS_PER_CLIENT - 1,
        ..ClientUsage::default()
    };
    assert!(plan_alloc(2 * MIB, 0, &usage, 0).is_ok());
    let full = ClientUsage {
        object_count: MAX_OBJECTS_PER_CLIENT,
        ..ClientUsage::default()
    };
    assert_eq!(
        plan_alloc(2 * MIB, 0, &full, 0),
        Err(AllocError::NoResources)
    );
    assert_eq!(
        plan_alloc(2 * MIB, 1, &full, 0),
        Err(AllocError::NoResources)
    );
}

#[test]
fn wired_user_memory_boundaries_golden() {
    let usage = ClientUsage {
        object_count: 1,
        wired_bytes: MAX_WIRED_BYTES_PER_CLIENT - 4096,
        ..ClientUsage::default()
    };
    assert!(plan_user_mem(4096, &usage).is_ok());
    assert_eq!(plan_user_mem(8192, &usage), Err(AllocError::NoResources));
    assert_eq!(plan_user_mem(0, &usage), Err(AllocError::BadArgument));
    assert_eq!(plan_user_mem(4095, &usage), Err(AllocError::BadArgument));
    assert_eq!(
        plan_user_mem(USER_MEM_MAX_BYTES + 4096, &usage),
        Err(AllocError::BadArgument)
    );
    let full = ClientUsage {
        object_count: MAX_OBJECTS_PER_CLIENT,
        ..ClientUsage::default()
    };
    assert_eq!(plan_user_mem(4096, &full), Err(AllocError::NoResources));
}

#[test]
fn usage_aggregation_matches_client_object_scans() {
    let a = OwnerId(7);
    let b = OwnerId(8);
    let objects = vec![
        object(a, MemoryDomain::Vram, 2 * MIB),
        object(a, MemoryDomain::Vram, 4 * MIB),
        object(a, MemoryDomain::Sys, 8 * MIB),
        object(a, MemoryDomain::Wired, MIB),
        object(b, MemoryDomain::Vram, 16 * MIB),
        VramObject::default(), // free slot
    ];
    let usage = ClientUsage::from_objects(&objects, a);
    assert_eq!(usage.object_count, 4);
    assert_eq!(usage.vram_bytes, 6 * MIB);
    assert_eq!(usage.sys_bytes, 8 * MIB);
    assert_eq!(usage.wired_bytes, MIB);
    assert_eq!(ClientUsage::from_objects(&objects, b).vram_bytes, 16 * MIB);
    assert_eq!(
        ClientUsage::from_objects(&objects, OwnerId(9)),
        ClientUsage::default()
    );
}

#[test]
fn handle_space_reserves_raw_owner() {
    assert_eq!(MAX_OBJECTS, 65534);
    assert_eq!(RESERVED_RAW_OWNER, 0xffff);
    assert_eq!(handle_for_slot(0), Some(1));
    assert_eq!(handle_for_slot(65532), Some(65533));
    assert_eq!(handle_for_slot(65533), Some(65534));
    assert_eq!(handle_for_slot(65534), None);
    assert_eq!(handle_for_slot(usize::MAX), None);

    let mut slots = vec![true; 8];
    assert_eq!(first_free_slot(&slots), None);
    slots[3] = false;
    slots[5] = false;
    assert_eq!(first_free_slot(&slots), Some(3));
    slots[3] = true;
    assert_eq!(first_free_slot(&slots), Some(5));
    assert_eq!(first_free_slot(&[]), None);
}

#[test]
fn heap_end_and_info_golden() {
    let fb_limit = 8 * GIB - 1;
    assert_eq!(heap_end(fb_limit), Some(8 * GIB - 64 * MIB));
    assert_eq!(heap_bytes(fb_limit), 7 * GIB - 64 * MIB);
    // The C++ arithmetic would wrap for these pre-initialisation inputs; the
    // Rust helper reports them as invalid instead of inventing a huge heap.
    assert_eq!(heap_end(0), None);
    assert_eq!(heap_end(u64::MAX), None);
    assert_eq!(heap_bytes(0), 0);
    // 1 GiB or less leaves no heap.
    assert_eq!(heap_bytes(GIB - 1), 0);
}

#[test]
fn cpu_window_golden() {
    assert_eq!(vram_cpu_window_end(false, 8 * GIB, 16 * GIB - 1), 0);
    assert_eq!(vram_cpu_window_end(true, 8 * GIB, 16 * GIB - 1), 8 * GIB);
    // BAR1 must reach past 1 GiB.
    assert_eq!(vram_cpu_window_end(true, GIB, 16 * GIB - 1), 0);
    assert_eq!(vram_cpu_window_end(true, 256 * MIB, 16 * GIB - 1), 0);
    // BAR1 capped by the heap end, rounded down to 2 MiB.
    assert_eq!(
        vram_cpu_window_end(true, 16 * GIB, 8 * GIB - 1),
        8 * GIB - 64 * MIB
    );
    assert_eq!(
        vram_cpu_window_end(true, 2 * GIB + MIB, 8 * GIB - 1),
        2 * GIB
    );
}

#[test]
fn placement_order_golden() {
    assert_eq!(
        placement_order(false, 2 * GIB, 8 * GIB),
        vec![(2 * GIB, 8 * GIB), (GIB, 8 * GIB)]
    );
    assert_eq!(
        placement_order(true, 2 * GIB, 8 * GIB),
        vec![(GIB, 2 * GIB)]
    );
    assert_eq!(placement_order(false, 0, 8 * GIB), vec![(GIB, 8 * GIB)]);
    assert!(placement_order(true, 0, 8 * GIB).is_empty());
}

#[test]
fn placement_falls_back_below_cpu_window() {
    // Above the window only 2 MiB is left; a 4 MiB plain allocation must go
    // below the window instead.
    let window = 2 * GIB;
    let heap_end = 8 * GIB;
    let mut heap: VramHeap<4> = VramHeap::new();
    assert!(heap.insert(window, heap_end - 2 * MIB - window));
    let windows = placement_order(false, window, heap_end);
    let placed = windows
        .iter()
        .find_map(|&(start, end)| heap.fit(start, end, 4 * MIB, 1));
    assert_eq!(placed, Some(GIB));
    // CPU-visible allocations never leave the window.
    let mut cpu_heap: VramHeap<4> = VramHeap::new();
    assert!(cpu_heap.insert(GIB, GIB));
    let windows = placement_order(true, window, heap_end);
    let placed = windows
        .iter()
        .find_map(|&(start, end)| cpu_heap.fit(start, end, 2 * MIB, 1));
    assert_eq!(placed, None);
}
