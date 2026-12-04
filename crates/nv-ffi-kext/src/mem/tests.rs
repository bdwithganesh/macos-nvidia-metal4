//! Host tests for `nv_gsp_mem.h`. Each test calls the `extern "C"` exports and
//! compares the result with the `nvgsp-mem` crate on the same input.
//!
//! The handles are statics, so the tests take a module lock; `create` at the
//! start of a test re-initialises the instance.

use std::sync::{Mutex, MutexGuard};

use nvgsp_mem::{EvictionClock, GmcFbRegion, GmcStaticConfig, MemoryDomain, OwnerId, VramObject};

use super::*;

static TEST_LOCK: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    TEST_LOCK.lock().unwrap_or_else(|error| error.into_inner())
}

fn hdr(size: u32) -> NvAbi {
    NvAbi {
        size,
        ..NvAbi::default()
    }
}

fn usage(object_count: u32, vram: u64, sys: u64, wired: u64) -> NvGspMemUsage {
    NvGspMemUsage {
        object_count,
        reserved: 0,
        vram_bytes: vram,
        sys_bytes: sys,
        wired_bytes: wired,
    }
}

#[allow(clippy::too_many_arguments)]
fn object(
    owner: u64,
    bytes: u64,
    domain: u32,
    client: u32,
    cpu: u32,
    presented: u32,
    saved_chunks: u32,
    stamp: u64,
) -> NvGspMemObject {
    NvGspMemObject {
        hdr: hdr(64),
        owner,
        bytes,
        domain,
        client,
        cpu,
        presented,
        saved_chunks,
        reserved: 0,
        stamp,
    }
}

fn crate_object(object: &NvGspMemObject) -> VramObject {
    VramObject {
        owner: (object.owner != 0).then_some(OwnerId(object.owner)),
        bytes: object.bytes,
        domain: match object.domain {
            1 => MemoryDomain::Sys,
            2 => MemoryDomain::Wired,
            _ => MemoryDomain::Vram,
        },
        client: object.client != 0,
        cpu: object.cpu != 0,
        presented: object.presented != 0,
        saved_chunks: (object.saved_chunks != SAVED_NONE).then_some(object.saved_chunks),
        stamp: object.stamp,
    }
}

// ---------------------------------------------------------------------------
// ABI
// ---------------------------------------------------------------------------

#[test]
fn abi_info_and_function_count() {
    let _guard = lock();
    let mut abi = hdr(16);
    assert_eq!(nv_gsp_mem_abi_info(&mut abi), NV_OK);
    assert_eq!(abi.size, 16);
    assert_eq!(abi.abi_version, 1);
    assert_eq!(abi.crate_id, NV_CRATE_GSP_MEM);
    assert_eq!(abi.crate_version, 0x0001_0000);
    assert_eq!(nv_gsp_mem_function_count(), 30);

    let mut small = hdr(8);
    assert_eq!(nv_gsp_mem_abi_info(&mut small), NV_ERR_ABI);
    assert_eq!(
        nv_gsp_mem_abi_info(core::ptr::null_mut()),
        NV_ERR_BAD_ARGUMENT
    );
}

// ---------------------------------------------------------------------------
// Heap
// ---------------------------------------------------------------------------

#[test]
fn zeroed_heap_starts_empty() {
    let _guard = lock();
    let mut heap = core::ptr::null_mut();
    assert_eq!(nv_gsp_mem_heap_create(&mut heap), NV_OK);
    let mut count = 99u32;
    assert_eq!(heap_dump(heap, core::ptr::null_mut(), 0, &mut count), 0);
    assert_eq!(count, 0);
    let mut phys = 0u64;
    assert_eq!(
        heap_fit(
            heap,
            0x4000_0000,
            0x5000_0000,
            0x20_0000,
            0x20_0000,
            &mut phys
        ),
        NV_OK
    );
    assert_eq!(phys, 0x4000_0000);
}

fn heap_dump(heap: *const NvGspMemHeap, out: *mut NvSpan, cap: u32, count: &mut u32) -> i32 {
    nv_gsp_mem_heap_dump(heap, out, cap, count)
}

fn heap_fit(
    heap: *const NvGspMemHeap,
    start: u64,
    end: u64,
    bytes: u64,
    align: u64,
    phys: &mut u64,
) -> i32 {
    nv_gsp_mem_heap_fit(heap, start, end, bytes, align, phys)
}

#[test]
fn heap_insert_fit_remove_statuses() {
    let _guard = lock();
    let mut heap = core::ptr::null_mut();
    assert_eq!(nv_gsp_mem_heap_create(&mut heap), NV_OK);

    assert_eq!(nv_gsp_mem_heap_insert(heap, 0x4000_0000, 0x20_0000), NV_OK);
    assert_eq!(
        nv_gsp_mem_heap_insert(heap, 0x4000_0000, 0x200_0000),
        NV_ERR_STATE
    );
    assert_eq!(
        nv_gsp_mem_heap_insert(heap, 0x4010_0000, 0x200_0000),
        NV_ERR_STATE
    );
    assert_eq!(
        nv_gsp_mem_heap_insert(heap, 0x4000_0000, 0),
        NV_ERR_BAD_ARGUMENT
    );
    assert_eq!(nv_gsp_mem_heap_insert(heap, u64::MAX - 3, 8), NV_ERR_RANGE);

    let mut phys = 0u64;
    assert_eq!(
        heap_fit(
            heap,
            0x4000_0000,
            0x4040_0000,
            0x20_0000,
            0x20_0000,
            &mut phys
        ),
        NV_OK
    );
    assert_eq!(phys, 0x4020_0000);
    assert_eq!(nv_gsp_mem_heap_insert(heap, phys, 0x20_0000), NV_OK);
    assert_eq!(
        heap_fit(
            heap,
            0x4000_0000,
            0x4040_0000,
            0x20_0000,
            0x20_0000,
            &mut phys
        ),
        NV_ERR_NO_SPACE
    );
    assert_eq!(
        heap_fit(
            heap,
            0x4000_0000,
            0x4040_0000,
            0x20_0000,
            0x30_0000,
            &mut phys
        ),
        NV_ERR_BAD_ARGUMENT
    );

    assert_eq!(nv_gsp_mem_heap_remove(heap, 0x4000_0000), NV_OK);
    assert_eq!(nv_gsp_mem_heap_remove(heap, 0x4000_0000), NV_ERR_NOT_FOUND);
}

#[test]
fn heap_fit_matches_the_crate() {
    let _guard = lock();
    let mut heap = core::ptr::null_mut();
    assert_eq!(nv_gsp_mem_heap_create(&mut heap), NV_OK);
    let mut reference: VramHeap<512> = VramHeap::new();
    let ranges = [
        (0x4000_0000u64, 0x20_0000u64),
        (0x4100_0000, 0x40_0000),
        (0x4200_0000, 0x1000_0000),
        (0x6000_0000, 0x200_0000),
    ];
    for (phys, bytes) in ranges {
        assert_eq!(nv_gsp_mem_heap_insert(heap, phys, bytes), NV_OK);
        assert!(reference.insert(phys, bytes));
    }
    for start in [0x4000_0000u64, 0x4010_0000, 0x4300_0000, 0x5000_0000] {
        for end in [0x4020_0000u64, 0x5000_0000, 0x6100_0000] {
            for bytes in [0x20_0000u64, 0x10_0000, 0x20_0000 * 3] {
                for align in [0x20_0000u64, 0x10_0000] {
                    let mut got = 0u64;
                    let status = heap_fit(heap, start, end, bytes, align, &mut got);
                    match reference.fit(start, end, bytes, align) {
                        Some(expected) => {
                            assert_eq!(status, NV_OK, "{start:#x}..{end:#x} {bytes:#x}");
                            assert_eq!(got, expected, "{start:#x}..{end:#x} {bytes:#x}");
                        }
                        None => assert_eq!(status, NV_ERR_NO_SPACE, "{start:#x}..{end:#x}"),
                    }
                }
            }
        }
    }
}

#[test]
fn heap_dump_honours_cap_and_returns_total() {
    let _guard = lock();
    let mut heap = core::ptr::null_mut();
    assert_eq!(nv_gsp_mem_heap_create(&mut heap), NV_OK);
    for i in 0..3u64 {
        assert_eq!(
            nv_gsp_mem_heap_insert(heap, 0x4000_0000 + i * 0x20_0000, 0x10_0000),
            NV_OK
        );
    }
    let mut spans = [NvSpan::default(); 2];
    let mut written = 0u32;
    let total = heap_dump(heap, spans.as_mut_ptr(), 2, &mut written);
    assert_eq!(total, 3);
    assert_eq!(written, 2);
    assert_eq!(spans[0].addr, 0x4000_0000);
    assert_eq!(spans[1].addr, 0x4020_0000);

    let mut all = [NvSpan::default(); 3];
    let total = heap_dump(heap, all.as_mut_ptr(), 3, &mut written);
    assert_eq!(total, 3);
    assert_eq!(written, 3);
    assert_eq!(all[2].bytes, 0x10_0000);
}

// ---------------------------------------------------------------------------
// Quotas and geometry
// ---------------------------------------------------------------------------

#[test]
fn plan_alloc_matches_the_crate() {
    let _guard = lock();
    let cases = [
        (0x1000u64, 0u32, usage(0, 0, 0, 0), 0u64),
        (0x20_0000, 0, usage(0, 0, 0, 0), 0),
        (0x20_0001, 0, usage(0, 0, 0, 0), 0),
        (0x20_0000, 1, usage(0, 0, 0, 0), 0),
        (0x20_0000, 2, usage(0, 0, 0, 0), 0x8000_0000),
        (0x20_0000, 2, usage(0, 0, 0, 0), 0),
        (0x20_0000, 3, usage(0, 0, 0, 0), 0),
        (0, 0, usage(0, 0, 0, 0), 0),
        (0x20_0000, 0, usage(16384, 0, 0, 0), 0),
        (0x20_0000, 0, usage(0, 12 << 30, 0, 0), 0),
        (0x20_0000, 1, usage(0, 0, 4 << 30, 0), 0),
        (5 << 30, 0, usage(0, 0, 0, 0), 0),
    ];
    for (requested, domain, usage, window) in cases {
        let mut out = NvGspMemAllocPlan {
            hdr: hdr(40),
            aligned_bytes: 0,
            chunks: 0,
            domain: 99,
            cpu: 99,
            reserved: 99,
        };
        let status = nv_gsp_mem_plan_alloc(requested, domain, &usage, window, &mut out);
        let client_usage = ClientUsage {
            object_count: usage.object_count,
            vram_bytes: usage.vram_bytes,
            sys_bytes: usage.sys_bytes,
            wired_bytes: usage.wired_bytes,
        };
        match plan_alloc(requested, domain, &client_usage, window) {
            Ok(expected) => {
                assert_eq!(status, NV_OK);
                assert_eq!(out.aligned_bytes, expected.aligned_bytes);
                assert_eq!(out.chunks, expected.chunks);
                assert_eq!(
                    out.domain,
                    match expected.domain {
                        nvgsp_mem::StoredDomain::Vram => 0,
                        nvgsp_mem::StoredDomain::Sys => 1,
                    }
                );
                assert_eq!(out.cpu, expected.cpu as u32);
                assert_eq!(out.hdr.size, 40);
                assert_eq!(out.hdr.crate_id, NV_CRATE_GSP_MEM);
            }
            Err(nvgsp_mem::AllocError::BadArgument) => {
                assert_eq!(status, NV_ERR_BAD_ARGUMENT)
            }
            Err(nvgsp_mem::AllocError::NoResources) => assert_eq!(status, NV_ERR_NO_MEMORY),
            Err(nvgsp_mem::AllocError::Unsupported) => assert_eq!(status, NV_ERR_UNSUPPORTED),
        }
    }

    let mut out = NvGspMemAllocPlan {
        hdr: hdr(16),
        aligned_bytes: 0,
        chunks: 0,
        domain: 0,
        cpu: 0,
        reserved: 0,
    };
    assert_eq!(
        nv_gsp_mem_plan_alloc(0x20_0000, 0, &usage(0, 0, 0, 0), 0, &mut out),
        NV_ERR_ABI
    );
    assert_eq!(
        nv_gsp_mem_plan_alloc(0x20_0000, 0, core::ptr::null(), 0, &mut out),
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn plan_user_mem_matches_the_crate() {
    let _guard = lock();
    let cases = [
        (0x1000u64, usage(0, 0, 0, 0)),
        (0x1001, usage(0, 0, 0, 0)),
        (0, usage(0, 0, 0, 0)),
        (1 << 30, usage(0, 0, 0, 0)),
        (1 << 30, usage(0, 0, 0, 4 << 30)),
        ((1 << 30) + 0x1000, usage(0, 0, 0, 0)),
        (0x1000, usage(16384, 0, 0, 0)),
    ];
    for (bytes, usage) in cases {
        let status = nv_gsp_mem_plan_user_mem(bytes, &usage);
        let client_usage = ClientUsage {
            object_count: usage.object_count,
            vram_bytes: usage.vram_bytes,
            sys_bytes: usage.sys_bytes,
            wired_bytes: usage.wired_bytes,
        };
        match plan_user_mem(bytes, &client_usage) {
            Ok(()) => assert_eq!(status, NV_OK),
            Err(nvgsp_mem::AllocError::BadArgument) => {
                assert_eq!(status, NV_ERR_BAD_ARGUMENT)
            }
            Err(_) => assert_eq!(status, NV_ERR_NO_MEMORY),
        }
    }
}

#[test]
fn heap_geometry_matches_the_crate() {
    let _guard = lock();
    for fb in [0u64, 0x3fff_ffff, 0x4000_0000, 1 << 30, 8 << 30, u64::MAX] {
        let mut end = 0u64;
        match heap_end(fb) {
            Some(expected) => {
                assert_eq!(nv_gsp_mem_heap_end(fb, &mut end), NV_OK);
                assert_eq!(end, expected);
            }
            None => assert_eq!(nv_gsp_mem_heap_end(fb, &mut end), NV_ERR_RANGE),
        }
        let mut bytes = 0u64;
        assert_eq!(nv_gsp_mem_heap_bytes(fb, &mut bytes), NV_OK);
        assert_eq!(bytes, heap_bytes(fb));

        for (live, bar1) in [(0i32, 0u64), (1, 0), (1, 2 << 30), (1, 64 << 30)] {
            let mut window = 0u64;
            assert_eq!(nv_gsp_mem_window_end(live, bar1, fb, &mut window), NV_OK);
            assert_eq!(window, vram_cpu_window_end(live != 0, bar1, fb));
        }
    }
}

#[test]
fn placement_order_matches_the_crate() {
    let _guard = lock();
    for cpu in [0i32, 1] {
        for window in [0u64, 1 << 30, 2 << 30, 7 << 30] {
            for end in [2 << 30u64, 8 << 30] {
                let mut pairs = [NvGspMemPair::default(); 2];
                let mut written = 0u32;
                let total = nv_gsp_mem_placement_order(
                    cpu,
                    window,
                    end,
                    pairs.as_mut_ptr(),
                    2,
                    &mut written,
                );
                let expected = nvgsp_mem::placement_order(cpu != 0, window, end);
                assert_eq!(total as usize, expected.len());
                assert_eq!(written as usize, expected.len());
                for (i, (start, stop)) in expected.iter().enumerate() {
                    assert_eq!(pairs[i].start, *start);
                    assert_eq!(pairs[i].end, *stop);
                }
            }
        }
    }
}

#[test]
fn handle_and_slot_helpers() {
    let _guard = lock();
    let mut handle = 0u32;
    assert_eq!(nv_gsp_mem_handle_for_slot(0, &mut handle), NV_OK);
    assert_eq!(handle, 1);
    assert_eq!(nv_gsp_mem_handle_for_slot(65533, &mut handle), NV_OK);
    assert_eq!(handle, 65534);
    assert_eq!(nv_gsp_mem_handle_for_slot(65534, &mut handle), NV_ERR_RANGE);

    let occupied = [1u8, 1, 0, 1];
    let mut slot = 99u32;
    assert_eq!(
        nv_gsp_mem_first_free_slot(occupied.as_ptr(), 4, &mut slot),
        NV_OK
    );
    assert_eq!(slot, 2);
    assert_eq!(
        nv_gsp_mem_first_free_slot([1u8, 1].as_ptr(), 2, &mut slot),
        NV_ERR_FULL
    );
    assert_eq!(
        nv_gsp_mem_first_free_slot(core::ptr::null(), 1, &mut slot),
        NV_ERR_BAD_ARGUMENT
    );
}

// ---------------------------------------------------------------------------
// Clock, owners, eviction
// ---------------------------------------------------------------------------

#[test]
fn clock_and_owners_match_the_crate() {
    let _guard = lock();
    let mut clock = core::ptr::null_mut();
    let mut owners = core::ptr::null_mut();
    assert_eq!(nv_gsp_mem_clock_create(&mut clock), NV_OK);
    assert_eq!(nv_gsp_mem_owners_create(&mut owners), NV_OK);

    let mut reference_clock = EvictionClock::new();
    let mut reference_owners = OwnerUseTable::new();
    for owner in [7u64, 9, 7, 11, 9, 7] {
        let mut now = 0u64;
        assert_eq!(nv_gsp_mem_clock_tick(clock, &mut now), NV_OK);
        assert_eq!(now, reference_clock.tick());
        assert_eq!(nv_gsp_mem_owner_note(owners, owner, clock), NV_OK);
        reference_owners.note_use(OwnerId(owner), &mut reference_clock);
    }
    // `note_use` advances the clock again; compare the resulting stamps.
    for owner in [7u64, 9, 11, 12] {
        let mut stamp = 0u64;
        assert_eq!(nv_gsp_mem_owner_stamp(owners, owner, &mut stamp), NV_OK);
        assert_eq!(stamp, reference_owners.stamp(OwnerId(owner)));
    }
}

#[test]
fn select_victim_matches_the_crate() {
    let _guard = lock();
    let mut clock = core::ptr::null_mut();
    let mut owners = core::ptr::null_mut();
    assert_eq!(nv_gsp_mem_clock_create(&mut clock), NV_OK);
    assert_eq!(nv_gsp_mem_owners_create(&mut owners), NV_OK);
    let mut reference_clock = EvictionClock::new();
    let mut reference = OwnerUseTable::new();
    for owner in [11u64, 22, 33] {
        assert_eq!(nv_gsp_mem_owner_note(owners, owner, clock), NV_OK);
        reference.note_use(OwnerId(owner), &mut reference_clock);
    }

    let objects = [
        // eligible, foreign owner, oldest owner stamp
        object(11, 0x20_0000, 0, 1, 0, 0, SAVED_NONE, 1),
        // presented: never
        object(22, 0x20_0000, 0, 1, 0, 1, SAVED_NONE, 2),
        // cpu window: never
        object(22, 0x20_0000, 0, 1, 1, 0, SAVED_NONE, 3),
        // has a saved copy: never
        object(22, 0x20_0000, 0, 1, 0, 0, 2, 4),
        // sys domain: never
        object(22, 0x20_0000, 1, 1, 0, 0, SAVED_NONE, 5),
        // client == 0: never
        object(33, 0x20_0000, 0, 0, 0, 0, SAVED_NONE, 6),
        // eligible, requester's own, older stamp
        object(33, 0x20_0000, 0, 1, 0, 0, SAVED_NONE, 7),
        // eligible, present handle: never
        object(11, 0x20_0000, 0, 1, 0, 0, SAVED_NONE, 8),
    ];
    let reference_objects: Vec<VramObject> = objects.iter().map(crate_object).collect();

    let mut slot = 99u32;
    let status = nv_gsp_mem_select_victim(
        objects.as_ptr(),
        objects.len() as u32,
        8, // present handle = slot + 1
        33,
        owners,
        &mut slot,
    );
    let expected = nvgsp_mem::select_victim(&reference_objects, 8, OwnerId(33), &reference);
    assert_eq!(
        status,
        expected.map_or(NV_ERR_NOT_FOUND, |index| index as i32)
    );
    if let Some(index) = expected {
        assert_eq!(slot, index as u32);
    }

    // A requester with no objects of its own takes a foreign victim.
    let status = nv_gsp_mem_select_victim(
        objects.as_ptr(),
        objects.len() as u32,
        0,
        44,
        owners,
        &mut slot,
    );
    let expected = nvgsp_mem::select_victim(&reference_objects, 0, OwnerId(44), &reference);
    assert_eq!(status, expected.unwrap() as i32);
    assert_eq!(slot, expected.unwrap() as u32);
}

#[test]
fn evict_one_calls_back_and_sets_aside_on_failure() {
    let _guard = lock();
    let mut clock = core::ptr::null_mut();
    let mut owners = core::ptr::null_mut();
    assert_eq!(nv_gsp_mem_clock_create(&mut clock), NV_OK);
    assert_eq!(nv_gsp_mem_owners_create(&mut owners), NV_OK);
    assert_eq!(nv_gsp_mem_owner_note(owners, 5, clock), NV_OK);

    let mut objects = [object(5, 0x20_0000, 0, 1, 0, 0, SAVED_NONE, 1)];
    let mut result = 99u32;
    let mut slot = 99u32;

    // The callback refuses: result 2, and `client` is cleared.
    extern "C" fn refuse(_ctx: *mut core::ffi::c_void, _slot: u32) -> i32 {
        0
    }
    assert_eq!(
        nv_gsp_mem_evict_one(
            objects.as_mut_ptr(),
            1,
            0,
            9,
            owners,
            Some(refuse),
            core::ptr::null_mut(),
            &mut result,
            &mut slot,
        ),
        NV_OK
    );
    assert_eq!(result, 2);
    assert_eq!(slot, 0);
    assert_eq!(objects[0].client, 0);
    // Cleared objects are no longer candidates.
    assert_eq!(
        nv_gsp_mem_evict_one(
            objects.as_mut_ptr(),
            1,
            0,
            9,
            owners,
            Some(refuse),
            core::ptr::null_mut(),
            &mut result,
            &mut slot,
        ),
        NV_ERR_NOT_FOUND
    );
    assert_eq!(result, 0);

    // A successful move returns result 1.
    objects[0].client = 1;
    extern "C" fn move_ok(_ctx: *mut core::ffi::c_void, _slot: u32) -> i32 {
        1
    }
    assert_eq!(
        nv_gsp_mem_evict_one(
            objects.as_mut_ptr(),
            1,
            0,
            9,
            owners,
            Some(move_ok),
            core::ptr::null_mut(),
            &mut result,
            &mut slot,
        ),
        NV_OK
    );
    assert_eq!(result, 1);
    assert_eq!(slot, 0);
    assert_eq!(objects[0].client, 1);
}

// ---------------------------------------------------------------------------
// S3 save / restore
// ---------------------------------------------------------------------------

fn save_objects() -> [NvGspMemObject; 4] {
    [
        object(1, 0x40_0000, 0, 1, 0, 0, SAVED_NONE, 1),
        object(0, 0x20_0000, 0, 1, 0, 0, SAVED_NONE, 2),
        object(2, 0x20_0000, 0, 0, 0, 0, SAVED_NONE, 3),
        object(2, 0x20_0001, 0, 1, 0, 0, SAVED_NONE, 4),
    ]
}

#[test]
fn plan_save_matches_the_crate() {
    let _guard = lock();
    let objects = save_objects();
    let reference: Vec<VramObject> = objects.iter().map(crate_object).collect();
    for client_only in [0i32, 1] {
        for cap_bytes in [0u64, 0x40_0000, 0x60_0000, 4 << 30] {
            let mut saved = [NvGspMemSaved::default(); 4];
            let mut plan = NvGspMemSavePlan {
                hdr: hdr(32),
                count: 99,
                reserved: 99,
                total_bytes: 99,
            };
            let status = nv_gsp_mem_plan_save(
                objects.as_ptr(),
                objects.len() as u32,
                client_only,
                cap_bytes,
                saved.as_mut_ptr(),
                4,
                &mut plan,
            );
            let expected = nvgsp_mem::plan_save(&reference, client_only != 0, cap_bytes);
            match expected {
                Ok(expected) => {
                    assert_eq!(status, expected.objects.len() as i32);
                    assert_eq!(plan.count as usize, expected.objects.len());
                    assert_eq!(plan.total_bytes, expected.total_bytes);
                    for (i, selected) in expected.objects.iter().enumerate() {
                        assert_eq!(saved[i].index, selected.index as u32);
                        assert_eq!(saved[i].chunks, selected.chunks);
                    }
                }
                Err(nvgsp_mem::SavePlanError::CapExceeded) => {
                    assert_eq!(status, NV_ERR_NO_SPACE)
                }
                Err(nvgsp_mem::SavePlanError::InvalidObject) => {
                    assert_eq!(status, NV_ERR_BAD_ARGUMENT)
                }
            }
        }
    }
}

#[test]
fn plan_save_short_buffer_reports_required_count() {
    let _guard = lock();
    let objects = save_objects();
    let mut saved = [NvGspMemSaved::default(); 1];
    let mut plan = NvGspMemSavePlan {
        hdr: hdr(32),
        count: 0,
        reserved: 0,
        total_bytes: 0,
    };
    let status = nv_gsp_mem_plan_save(
        objects.as_ptr(),
        objects.len() as u32,
        1,
        4 << 30,
        saved.as_mut_ptr(),
        1,
        &mut plan,
    );
    assert_eq!(status, 2); // two client objects fit the cap
    assert_eq!(plan.count, 1);
    assert_eq!(saved[0].index, 0);
    assert_eq!(saved[0].chunks, 2);
}

#[test]
fn clear_saved_and_plan_restore() {
    let _guard = lock();
    let mut objects = save_objects();
    let reference: Vec<VramObject> = objects.iter().map(crate_object).collect();

    let mut skipped = 99u32;
    let mut ready = 99u32;
    assert_eq!(
        nv_gsp_mem_plan_restore(
            objects.as_ptr(),
            objects.len() as u32,
            &mut skipped,
            &mut ready
        ),
        NV_ERR_NOT_READY
    );
    let mut reference_skipped = 0u32;
    assert!(!nvgsp_mem::plan_restore(&reference, None));
    let _ = nvgsp_mem::plan_restore(&reference, Some(&mut reference_skipped));
    assert_eq!(skipped, reference_skipped);
    assert_eq!(ready, 0);

    // Give the three live VRAM objects a matching copy.
    objects[0].saved_chunks = 2;
    objects[2].saved_chunks = 1;
    objects[3].saved_chunks = 2;
    let reference: Vec<VramObject> = objects.iter().map(crate_object).collect();
    assert!(nvgsp_mem::plan_restore(&reference, None));
    assert_eq!(
        nv_gsp_mem_plan_restore(
            objects.as_ptr(),
            objects.len() as u32,
            &mut skipped,
            &mut ready
        ),
        NV_OK
    );
    assert_eq!(skipped, 0);
    assert_eq!(ready, 3);

    // A short copy is not a match.
    objects[3].saved_chunks = 1;
    let reference: Vec<VramObject> = objects.iter().map(crate_object).collect();
    let mut reference_skipped = 0u32;
    assert!(!nvgsp_mem::plan_restore(&reference, None));
    let _ = nvgsp_mem::plan_restore(&reference, Some(&mut reference_skipped));
    assert_eq!(
        nv_gsp_mem_plan_restore(
            objects.as_ptr(),
            objects.len() as u32,
            &mut skipped,
            &mut ready
        ),
        NV_ERR_NOT_READY
    );
    assert_eq!(skipped, reference_skipped);
    assert_eq!(skipped, 1);

    assert_eq!(
        nv_gsp_mem_clear_saved(objects.as_mut_ptr(), objects.len() as u32),
        NV_OK
    );
    assert!(
        objects
            .iter()
            .all(|object| object.saved_chunks == SAVED_NONE)
    );
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

#[test]
fn diagnostic_size_matches_the_crate() {
    let _guard = lock();
    for (requested, used, slots) in [
        (0u64, 0u64, 0u32),
        (0x1000, 0, 0),
        (0x200_000, 0, 0),
        (0x200_001, 0, 0),
        (128 << 20, 0, 0),
        ((128 << 20) + 0x1000, 0, 0),
        (0x200_000, 1280 << 20, 0),
        (0x200_000, 0, 40),
    ] {
        let mut bytes = 0u64;
        let status = nv_gsp_mem_diagnostic_size(requested, used, slots, &mut bytes);
        match nvgsp_mem::diagnostic_vram_size_615(requested, used, slots) {
            Some(expected) => {
                assert_eq!(status, NV_OK);
                assert_eq!(bytes, expected);
            }
            None if slots >= 40 => assert_eq!(status, NV_ERR_FULL),
            None => assert_eq!(status, NV_ERR_NO_SPACE),
        }
    }
}

#[test]
fn diagnostic_bounds_matches_the_crate() {
    let _guard = lock();
    let mut config = NvGspMemStaticConfig {
        hdr: hdr(672),
        fb_bytes: 8 << 30,
        region_count: 2,
        reserved: 0,
        regions: [NvGspMemFbRegion::default(); 16],
    };
    let made = |base: u64, limit: u64, seen: u32, tag: u32| NvGspMemFbRegion {
        base,
        limit,
        reserved: 0,
        performance: 1,
        flags: 0,
        tag,
        seen,
    };
    config.regions[0] = made(0x4000_0000, 0x8000_0000, 55, 0);
    config.regions[1] = made(0x1_0000_0000, 0x1_8000_0000, 55, 0);

    let mut start = 0u64;
    let mut end = 0u64;
    assert_eq!(
        nv_gsp_mem_diagnostic_bounds(&config, &mut start, &mut end),
        NV_OK
    );
    let mut reference = GmcStaticConfig {
        fb_bytes: config.fb_bytes,
        region_count: config.region_count,
        ..GmcStaticConfig::default()
    };
    for (dst, src) in reference.regions.iter_mut().zip(config.regions.iter()) {
        *dst = GmcFbRegion {
            base: src.base,
            limit: src.limit,
            reserved: src.reserved,
            performance: src.performance,
            flags: src.flags,
            tag: src.tag,
            seen: src.seen,
        };
    }
    let (expected_start, expected_end) = nvgsp_mem::diagnostic_vram_bounds_615(&reference).unwrap();
    assert_eq!((start, end), (expected_start, expected_end));

    // A region that does not qualify (tag != 0) and a too-small one.
    config.regions[0].tag = 1;
    config.region_count = 1;
    let mut reference = GmcStaticConfig {
        fb_bytes: config.fb_bytes,
        region_count: 1,
        ..GmcStaticConfig::default()
    };
    reference.regions[0] = GmcFbRegion {
        tag: 1,
        ..GmcFbRegion::default()
    };
    assert_eq!(
        nv_gsp_mem_diagnostic_bounds(&config, &mut start, &mut end),
        NV_ERR_NO_SPACE
    );
    assert!(nvgsp_mem::diagnostic_vram_bounds_615(&reference).is_none());
}

// ---------------------------------------------------------------------------
// Handle lifetime
// ---------------------------------------------------------------------------

#[test]
fn destroyed_handles_are_rejected() {
    let _guard = lock();
    let mut heap = core::ptr::null_mut();
    assert_eq!(nv_gsp_mem_heap_create(&mut heap), NV_OK);
    assert_eq!(nv_gsp_mem_heap_destroy(heap), NV_OK);
    assert_eq!(
        nv_gsp_mem_heap_insert(heap, 0x4000_0000, 0x20_0000),
        NV_ERR_STATE
    );
    let mut count = 0u32;
    assert_eq!(
        heap_dump(heap, core::ptr::null_mut(), 0, &mut count),
        NV_ERR_STATE
    );

    let mut clock = core::ptr::null_mut();
    assert_eq!(nv_gsp_mem_clock_create(&mut clock), NV_OK);
    assert_eq!(nv_gsp_mem_clock_destroy(clock), NV_OK);
    let mut now = 0u64;
    assert_eq!(nv_gsp_mem_clock_tick(clock, &mut now), NV_ERR_STATE);

    let mut owners = core::ptr::null_mut();
    assert_eq!(nv_gsp_mem_owners_create(&mut owners), NV_OK);
    assert_eq!(nv_gsp_mem_owners_destroy(owners), NV_OK);
    let mut stamp = 0u64;
    assert_eq!(nv_gsp_mem_owner_stamp(owners, 1, &mut stamp), NV_ERR_STATE);

    // Foreign pointers are refused without being dereferenced.
    let mut foreign = 0u8;
    assert_eq!(
        nv_gsp_mem_heap_insert(
            &mut foreign as *mut u8 as *mut NvGspMemHeap,
            0x4000_0000,
            0x20_0000
        ),
        NV_ERR_BAD_ARGUMENT
    );
    assert_eq!(
        nv_gsp_mem_heap_insert(core::ptr::null_mut(), 0, 1),
        NV_ERR_BAD_ARGUMENT
    );
}
