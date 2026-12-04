//! Every export called through hand-written `extern "C"` declarations.
//!
//! Each test drives valid inputs and at least one invalid input per entry
//! point, and checks the status codes the header documents.  The memory and VA
//! tests use a real (in-memory) backend so `bind`/`unbind`/`plan_owner_remap`
//! execute the crate's page-table code, not a stub.

mod support;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr;

use nv_ffi_mm::common::{
    NV_ABI_VERSION, NV_CRATE_GSP_FIFO, NV_CRATE_GSP_MEM, NV_CRATE_GSP_VA, NV_ERR_ABI,
    NV_ERR_BAD_ARGUMENT, NV_ERR_FULL, NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND, NV_ERR_NOT_READY,
    NV_ERR_RANGE, NV_ERR_STATE, NV_ERR_UNSUPPORTED, NV_OK, NvAbi, NvSpan,
};
use nv_ffi_mm::fifo::{
    NV_GSP_FIFO_STAMP_QUEUE_CAPACITY, NvGspFifoFenceOutcome, NvGspFifoGpEntry, NvGspFifoHostBatch,
    NvGspFifoHostPlan, NvGspFifoRing, NvGspFifoScheduler, NvGspFifoSegment, NvGspFifoSegmentBatch,
    NvGspFifoSegmentPlan, NvGspFifoStamp, NvGspFifoStampIo, NvGspFifoStampQueue,
    NvGspFifoStampReport, NvGspFifoWaitIo,
};
use nv_ffi_mm::mem::{
    NV_GSP_MEM_DOMAIN_VRAM, NV_GSP_MEM_SAVED_NONE, NvGspMemAllocPlan, NvGspMemClock, NvGspMemHeap,
    NvGspMemOwners, NvGspMemPair, NvGspMemSavePlan, NvGspMemSaved, NvGspMemStaticConfig,
    NvGspMemUsage,
};
use nv_ffi_mm::va::{
    NvGspVaArena, NvGspVaBackend, NvGspVaBacking, NvGspVaRemapEntry, NvGspVaTranslation,
    NvGspVaWindowPlan,
};
use support::ffi::*;
use support::{abi_for, mem_object, short_abi};

// Header constants, repeated here so the test does not silently follow a crate
// change: they are part of the ABI text.
const ARENA_BASE: u64 = 0x28_0000_0000;
const ARENA_PAGE: u64 = 0x20_0000;
const ARENA_PAGES: u32 = 16384;
const TABLES_PHYS: u64 = 0x1000_0000;

// ---------------------------------------------------------------------------
// nv_gsp_mem.h
// ---------------------------------------------------------------------------

#[test]
fn mem_version_and_heap() {
    let mut abi = NvAbi {
        size: 16,
        ..Default::default()
    };
    // SAFETY: `abi` is a writable nv_abi.
    unsafe { assert_eq!(nv_gsp_mem_abi_info(&mut abi), NV_OK) };
    assert_eq!(abi.size, 16);
    assert_eq!(abi.abi_version, NV_ABI_VERSION);
    assert_eq!(abi.crate_id, NV_CRATE_GSP_MEM);
    assert_eq!(abi.flags, 0);
    // SAFETY: null is the documented invalid pointer.
    unsafe { assert_eq!(nv_gsp_mem_abi_info(ptr::null_mut()), NV_ERR_BAD_ARGUMENT) };
    let mut short = short_abi();
    // SAFETY: `short` is writable; its size is too small on purpose.
    unsafe { assert_eq!(nv_gsp_mem_abi_info(&mut short), NV_ERR_ABI) };
    // SAFETY: no arguments.
    assert_eq!(unsafe { nv_gsp_mem_function_count() }, 30);

    let mut heap: *mut NvGspMemHeap = ptr::null_mut();
    // SAFETY: `heap` is a writable handle slot.
    unsafe { assert_eq!(nv_gsp_mem_heap_create(&mut heap), NV_OK) };
    assert!(!heap.is_null());
    // SAFETY: null out pointer.
    unsafe { assert_eq!(nv_gsp_mem_heap_create(ptr::null_mut()), NV_ERR_BAD_ARGUMENT) };

    // SAFETY: `heap` is a live handle.
    unsafe {
        assert_eq!(nv_gsp_mem_heap_insert(heap, 0x4000_0000, 0x20_0000), NV_OK);
        // Overlap with the range that was just inserted.
        assert_eq!(
            nv_gsp_mem_heap_insert(heap, 0x4000_0000, 0x20_0000),
            NV_ERR_BAD_ARGUMENT
        );
        // Zero-length and wrapping ranges are arguments errors.
        assert_eq!(
            nv_gsp_mem_heap_insert(heap, 0x5000_0000, 0),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_heap_insert(heap, u64::MAX, 2),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_heap_insert(ptr::null_mut(), 0, 1),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut phys = 0u64;
    // SAFETY: all pointers are valid; the heap is live.
    unsafe {
        assert_eq!(
            nv_gsp_mem_heap_fit(
                heap,
                0x4000_0000,
                0x4200_0000,
                0x20_0000,
                0x20_0000,
                &mut phys
            ),
            NV_OK
        );
        assert_eq!(phys, 0x4020_0000);
        // Invalid alignment (not a power of two).
        assert_eq!(
            nv_gsp_mem_heap_fit(heap, 0x4000_0000, 0x4200_0000, 0x20_0000, 0x1800, &mut phys),
            NV_ERR_BAD_ARGUMENT
        );
        // Empty window.
        assert_eq!(
            nv_gsp_mem_heap_fit(
                heap,
                0x4100_0000,
                0x4100_0000,
                0x20_0000,
                0x20_0000,
                &mut phys
            ),
            NV_ERR_BAD_ARGUMENT
        );
        // The only room is the range that is already live.
        assert_eq!(
            nv_gsp_mem_heap_fit(
                heap,
                0x4000_0000,
                0x4020_0000,
                0x20_0000,
                0x20_0000,
                &mut phys
            ),
            NV_ERR_NOT_FOUND
        );
        assert_eq!(
            nv_gsp_mem_heap_fit(ptr::null(), 0, 1, 1, 1, &mut phys),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut count = 0u32;
    // SAFETY: `count` is writable; cap 0 needs no output array.
    unsafe {
        assert_eq!(
            nv_gsp_mem_heap_dump(heap, ptr::null_mut(), 0, &mut count),
            NV_OK
        );
        assert_eq!(count, 1);
        let mut spans = [NvSpan::default(); 2];
        assert_eq!(
            nv_gsp_mem_heap_dump(heap, spans.as_mut_ptr(), 2, &mut count),
            NV_OK
        );
        assert_eq!(count, 1);
        assert_eq!(
            spans[0],
            NvSpan {
                addr: 0x4000_0000,
                bytes: 0x20_0000
            }
        );
        assert_eq!(
            nv_gsp_mem_heap_dump(heap, ptr::null_mut(), 1, &mut count),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_heap_dump(ptr::null(), spans.as_mut_ptr(), 2, &mut count),
            NV_ERR_BAD_ARGUMENT
        );
    }

    // SAFETY: `heap` is a live handle.
    unsafe {
        assert_eq!(nv_gsp_mem_heap_remove(heap, 0x4000_0000), NV_OK);
        assert_eq!(nv_gsp_mem_heap_remove(heap, 0x4000_0000), NV_ERR_NOT_FOUND);
        assert_eq!(nv_gsp_mem_heap_destroy(heap), NV_OK);
        assert_eq!(
            nv_gsp_mem_heap_destroy(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

#[test]
fn mem_heap_capacity_is_the_header_cap() {
    let mut heap: *mut NvGspMemHeap = ptr::null_mut();
    // SAFETY: writable handle slot.
    unsafe { assert_eq!(nv_gsp_mem_heap_create(&mut heap), NV_OK) };
    // SAFETY: the heap is live; 512 ranges fill `NV_GSP_MEM_HEAP_CAP`.
    unsafe {
        for index in 0..512u64 {
            assert_eq!(
                nv_gsp_mem_heap_insert(heap, 0x4000_0000 + index * ARENA_PAGE, ARENA_PAGE),
                NV_OK,
                "range {index}"
            );
        }
        assert_eq!(
            nv_gsp_mem_heap_insert(heap, 0x6000_0000, ARENA_PAGE),
            NV_ERR_FULL
        );
        assert_eq!(nv_gsp_mem_heap_destroy(heap), NV_OK);
    }
}

#[test]
fn mem_quotas_and_placement() {
    let usage = NvGspMemUsage::default();
    let mut plan = NvGspMemAllocPlan {
        hdr: abi_for::<NvGspMemAllocPlan>(),
        ..Default::default()
    };
    // SAFETY: all pointers are valid.
    unsafe {
        assert_eq!(
            nv_gsp_mem_plan_alloc(ARENA_PAGE, 0, &usage, 0, &mut plan),
            NV_OK
        );
    }
    assert_eq!(plan.aligned_bytes, ARENA_PAGE);
    assert_eq!(plan.chunks, 1);
    assert_eq!(plan.domain, NV_GSP_MEM_DOMAIN_VRAM);
    assert_eq!(plan.cpu, 0);
    assert_eq!(plan.hdr.crate_id, NV_CRATE_GSP_MEM);

    let mut other = NvGspMemAllocPlan {
        hdr: abi_for::<NvGspMemAllocPlan>(),
        ..Default::default()
    };
    // SAFETY: all pointers are valid; the remaining cases are rejections.
    unsafe {
        // Domain 2 without a BAR1 window.
        assert_eq!(
            nv_gsp_mem_plan_alloc(ARENA_PAGE, 2, &usage, 0, &mut other),
            NV_ERR_UNSUPPORTED
        );
        // Domain 3 does not exist in `memAlloc`.
        assert_eq!(
            nv_gsp_mem_plan_alloc(ARENA_PAGE, 3, &usage, 0, &mut other),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_plan_alloc(0, 0, &usage, 0, &mut other),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_plan_alloc(ARENA_PAGE, 0, ptr::null(), 0, &mut other),
            NV_ERR_BAD_ARGUMENT
        );
        let mut small = NvGspMemAllocPlan {
            hdr: short_abi(),
            ..Default::default()
        };
        assert_eq!(
            nv_gsp_mem_plan_alloc(ARENA_PAGE, 0, &usage, 0, &mut small),
            NV_ERR_ABI
        );
        let full = NvGspMemUsage {
            object_count: 16384,
            ..Default::default()
        };
        assert_eq!(
            nv_gsp_mem_plan_alloc(ARENA_PAGE, 0, &full, 0, &mut other),
            NV_ERR_NO_SPACE
        );

        // Domain 2 inside a live CPU window: stored as VRAM plus the cpu flag.
        let mut cpu_plan = NvGspMemAllocPlan {
            hdr: abi_for::<NvGspMemAllocPlan>(),
            ..Default::default()
        };
        assert_eq!(
            nv_gsp_mem_plan_alloc(ARENA_PAGE, 2, &usage, 0x6000_0000, &mut cpu_plan),
            NV_OK
        );
        assert_eq!(cpu_plan.domain, NV_GSP_MEM_DOMAIN_VRAM);
        assert_eq!(cpu_plan.cpu, 1);

        assert_eq!(nv_gsp_mem_plan_user_mem(0x1000, &usage), NV_OK);
        assert_eq!(nv_gsp_mem_plan_user_mem(0x800, &usage), NV_ERR_BAD_ARGUMENT);
        assert_eq!(
            nv_gsp_mem_plan_user_mem(0x1000, ptr::null()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

#[test]
fn mem_heap_geometry_and_placement() {
    let mut value = 0u64;
    // SAFETY: `value` is writable.
    unsafe {
        assert_eq!(nv_gsp_mem_heap_end(0x1_0000_0000, &mut value), NV_OK);
        assert_eq!(value, 0xFC00_0000);
        assert_eq!(nv_gsp_mem_heap_end(u64::MAX, &mut value), NV_ERR_RANGE);
        assert_eq!(nv_gsp_mem_heap_end(0, &mut value), NV_ERR_RANGE);
        assert_eq!(
            nv_gsp_mem_heap_end(0x1_0000_0000, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );

        assert_eq!(nv_gsp_mem_heap_bytes(0x1_0000_0000, &mut value), NV_OK);
        assert_eq!(value, 0xBC00_0000);
        assert_eq!(nv_gsp_mem_heap_bytes(0, &mut value), NV_OK);
        assert_eq!(value, 0);

        assert_eq!(
            nv_gsp_mem_window_end(1, 0x2_0000_0000, 0x1_0000_0000, &mut value),
            NV_OK
        );
        assert_eq!(value, 0xFC00_0000);
        assert_eq!(
            nv_gsp_mem_window_end(0, 0x2_0000_0000, 0x1_0000_0000, &mut value),
            NV_OK
        );
        assert_eq!(value, 0);
    }

    let mut count = 0u32;
    // SAFETY: `count` is writable; cap 0 needs no array.
    unsafe {
        assert_eq!(
            nv_gsp_mem_placement_order(0, 0x6000_0000, 0xFC00_0000, ptr::null_mut(), 0, &mut count),
            NV_OK
        );
        assert_eq!(count, 2);

        let mut pairs = [NvGspMemPair::default(); 2];
        assert_eq!(
            nv_gsp_mem_placement_order(
                0,
                0x6000_0000,
                0xFC00_0000,
                pairs.as_mut_ptr(),
                2,
                &mut count
            ),
            NV_OK
        );
        assert_eq!(count, 2);
        assert_eq!(
            pairs[0],
            NvGspMemPair {
                start: 0x6000_0000,
                end: 0xFC00_0000
            }
        );
        assert_eq!(
            pairs[1],
            NvGspMemPair {
                start: 0x4000_0000,
                end: 0xFC00_0000
            }
        );

        // A CPU-visible object is confined to the window; a truncated array is
        // reported with the full count.
        assert_eq!(
            nv_gsp_mem_placement_order(
                1,
                0x6000_0000,
                0xFC00_0000,
                pairs.as_mut_ptr(),
                1,
                &mut count
            ),
            NV_OK
        );
        assert_eq!(count, 1);
        assert_eq!(pairs[0].start, 0x4000_0000);
        assert_eq!(pairs[0].end, 0x6000_0000);
        assert_eq!(
            nv_gsp_mem_placement_order(0, 0, 0, ptr::null_mut(), 1, &mut count),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_placement_order(0, 0, 0, pairs.as_mut_ptr(), 2, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

#[test]
fn mem_slot_arithmetic() {
    let mut value = 0u32;
    // SAFETY: `value` is writable.
    unsafe {
        assert_eq!(nv_gsp_mem_handle_for_slot(0, &mut value), NV_OK);
        assert_eq!(value, 1);
        assert_eq!(nv_gsp_mem_handle_for_slot(65533, &mut value), NV_OK);
        assert_eq!(value, 65534);
        assert_eq!(nv_gsp_mem_handle_for_slot(65534, &mut value), NV_ERR_RANGE);
        assert_eq!(
            nv_gsp_mem_handle_for_slot(0, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );

        let table = [1u8, 1, 0, 1];
        assert_eq!(
            nv_gsp_mem_first_free_slot(table.as_ptr(), table.len() as u32, &mut value),
            NV_OK
        );
        assert_eq!(value, 2);
        let occupied = [1u8, 1, 1];
        assert_eq!(
            nv_gsp_mem_first_free_slot(occupied.as_ptr(), 3, &mut value),
            NV_ERR_NOT_FOUND
        );
        assert_eq!(
            nv_gsp_mem_first_free_slot(ptr::null(), 0, &mut value),
            NV_ERR_NOT_FOUND
        );
        assert_eq!(
            nv_gsp_mem_first_free_slot(ptr::null(), 3, &mut value),
            NV_ERR_BAD_ARGUMENT
        );
        // A slot table larger than kMaxMem cannot name a real handle.
        assert_eq!(
            nv_gsp_mem_first_free_slot(table.as_ptr(), 70000, &mut value),
            NV_ERR_RANGE
        );
    }
}

#[test]
fn mem_clock_owners_and_victim() {
    let (mut clock, mut owners): (*mut NvGspMemClock, *mut NvGspMemOwners) =
        (ptr::null_mut(), ptr::null_mut());
    // SAFETY: writable handle slots.
    unsafe {
        assert_eq!(nv_gsp_mem_clock_create(&mut clock), NV_OK);
        assert_eq!(nv_gsp_mem_owners_create(&mut owners), NV_OK);
        assert_eq!(
            nv_gsp_mem_clock_create(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_owners_create(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut now = 0u64;
    // SAFETY: live handles and a writable output.
    unsafe {
        assert_eq!(nv_gsp_mem_clock_tick(clock, &mut now), NV_OK);
        assert_eq!(now, 1);
        assert_eq!(nv_gsp_mem_clock_tick(clock, &mut now), NV_OK);
        assert_eq!(now, 2);
        assert_eq!(
            nv_gsp_mem_clock_tick(clock, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_clock_tick(ptr::null_mut(), &mut now),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut stamp = 0u64;
    // SAFETY: live handles.
    unsafe {
        // Owner 0 is the "no owner" sentinel: a successful no-op.
        assert_eq!(nv_gsp_mem_owner_note(owners, 0, clock), NV_OK);
        assert_eq!(nv_gsp_mem_owner_note(owners, 1, clock), NV_OK);
        assert_eq!(nv_gsp_mem_owner_note(owners, 2, clock), NV_OK);
        assert_eq!(nv_gsp_mem_owner_stamp(owners, 1, &mut stamp), NV_OK);
        assert_eq!(stamp, 3);
        assert_eq!(nv_gsp_mem_owner_stamp(owners, 2, &mut stamp), NV_OK);
        assert_eq!(stamp, 4);
        // Never noted.
        assert_eq!(nv_gsp_mem_owner_stamp(owners, 9, &mut stamp), NV_OK);
        assert_eq!(stamp, 0);
        assert_eq!(
            nv_gsp_mem_owner_stamp(ptr::null(), 1, &mut stamp),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_owner_note(owners, 1, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let objects = [
        mem_object(1, ARENA_PAGE, 1, 1),
        mem_object(2, ARENA_PAGE, 1, 2),
    ];
    let mut slot = 0u32;
    // SAFETY: live handles; `objects` has two entries.
    unsafe {
        // Requester 2: the other owner (1) is preferred.
        assert_eq!(
            nv_gsp_mem_select_victim(
                objects.as_ptr(),
                objects.len() as u32,
                0,
                2,
                owners,
                &mut slot
            ),
            NV_OK
        );
        assert_eq!(slot, 0);
        assert_eq!(
            nv_gsp_mem_select_victim(
                objects.as_ptr(),
                objects.len() as u32,
                1,
                2,
                owners,
                &mut slot
            ),
            NV_OK
        );
        assert_eq!(slot, 1, "the presented slot is skipped");
        assert_eq!(
            nv_gsp_mem_select_victim(ptr::null(), 0, 0, 1, owners, &mut slot),
            NV_ERR_NOT_FOUND
        );
        assert_eq!(
            nv_gsp_mem_select_victim(objects.as_ptr(), 2, 0, 1, ptr::null(), &mut slot),
            NV_ERR_BAD_ARGUMENT
        );
    }

    // SAFETY: live handles, then destroy them.
    unsafe {
        assert_eq!(nv_gsp_mem_clock_destroy(clock), NV_OK);
        assert_eq!(nv_gsp_mem_owners_destroy(owners), NV_OK);
        assert_eq!(
            nv_gsp_mem_clock_destroy(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_owners_destroy(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

struct EvictRecord {
    slot: Cell<u32>,
}

unsafe extern "C" fn evict_ok(ctx: *mut c_void, slot: u32) -> i32 {
    if !ctx.is_null() {
        // SAFETY: the test passes a live `EvictRecord`.
        let record = unsafe { &*(ctx as *const EvictRecord) };
        record.slot.set(slot);
    }
    1
}

unsafe extern "C" fn evict_fail(_ctx: *mut c_void, _slot: u32) -> i32 {
    0
}

#[test]
fn mem_evict_one_results() {
    let mut owners: *mut NvGspMemOwners = ptr::null_mut();
    let mut clock: *mut NvGspMemClock = ptr::null_mut();
    // SAFETY: writable handle slots.
    unsafe {
        assert_eq!(nv_gsp_mem_owners_create(&mut owners), NV_OK);
        assert_eq!(nv_gsp_mem_clock_create(&mut clock), NV_OK);
        assert_eq!(nv_gsp_mem_owner_note(owners, 1, clock), NV_OK);
        assert_eq!(nv_gsp_mem_owner_note(owners, 2, clock), NV_OK);
    }

    let mut objects = [
        mem_object(1, ARENA_PAGE, 1, 1),
        mem_object(2, ARENA_PAGE, 1, 2),
    ];
    let record = EvictRecord {
        slot: Cell::new(99),
    };
    let context = &record as *const EvictRecord as *mut c_void;
    let mut result = 9u32;
    let mut slot = 9u32;
    // SAFETY: live handles and a live `EvictRecord` for the callback.
    unsafe {
        assert_eq!(
            nv_gsp_mem_evict_one(
                objects.as_mut_ptr(),
                objects.len() as u32,
                0,
                2,
                owners,
                Some(evict_ok),
                context,
                &mut result,
                &mut slot
            ),
            NV_OK
        );
    }
    assert_eq!(result, 1);
    assert_eq!(slot, 0);
    assert_eq!(record.slot.get(), 0);
    assert_eq!(objects[0].client, 1, "a successful move keeps the object");

    let mut result = 9u32;
    let mut slot = 9u32;
    // SAFETY: as above; the callback reports failure.
    unsafe {
        assert_eq!(
            nv_gsp_mem_evict_one(
                objects.as_mut_ptr(),
                objects.len() as u32,
                0,
                2,
                owners,
                Some(evict_fail),
                ptr::null_mut(),
                &mut result,
                &mut slot
            ),
            NV_OK
        );
    }
    assert_eq!(result, 2);
    assert_eq!(slot, 0);
    assert_eq!(
        objects[0].client, 0,
        "a failed move clears `client` so the slot is never picked again"
    );
    objects[1].client = 0;

    let mut result = 9u32;
    let mut slot = 9u32;
    // SAFETY: every object is now non-client, so there is no candidate.
    unsafe {
        assert_eq!(
            nv_gsp_mem_evict_one(
                objects.as_mut_ptr(),
                objects.len() as u32,
                0,
                2,
                owners,
                Some(evict_ok),
                context,
                &mut result,
                &mut slot
            ),
            NV_OK
        );
    }
    assert_eq!(result, 0);

    // SAFETY: invalid inputs.
    unsafe {
        assert_eq!(
            nv_gsp_mem_evict_one(
                objects.as_mut_ptr(),
                2,
                0,
                2,
                owners,
                None,
                ptr::null_mut(),
                &mut result,
                &mut slot
            ),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_evict_one(
                ptr::null_mut(),
                2,
                0,
                2,
                owners,
                Some(evict_ok),
                context,
                &mut result,
                &mut slot
            ),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(nv_gsp_mem_owners_destroy(owners), NV_OK);
        assert_eq!(nv_gsp_mem_clock_destroy(clock), NV_OK);
    }
}

#[test]
fn mem_save_and_restore() {
    let mut objects = [
        mem_object(1, ARENA_PAGE, 1, 1),
        mem_object(2, ARENA_PAGE, 1, 2),
    ];
    let mut plan = NvGspMemSavePlan {
        hdr: abi_for::<NvGspMemSavePlan>(),
        ..Default::default()
    };
    let mut saved = [NvGspMemSaved::default(); 2];
    // SAFETY: all pointers are valid.
    unsafe {
        assert_eq!(
            nv_gsp_mem_plan_save(
                objects.as_ptr(),
                2,
                1,
                0x40_0000,
                saved.as_mut_ptr(),
                2,
                &mut plan
            ),
            NV_OK
        );
    }
    assert_eq!(plan.count, 2);
    assert_eq!(plan.total_bytes, 0x40_0000);
    assert_eq!(
        saved[0],
        NvGspMemSaved {
            index: 0,
            chunks: 1
        }
    );

    // SAFETY: same objects, a one-entry output array.
    unsafe {
        assert_eq!(
            nv_gsp_mem_plan_save(
                objects.as_ptr(),
                2,
                1,
                0x40_0000,
                saved.as_mut_ptr(),
                1,
                &mut plan
            ),
            NV_ERR_NO_SPACE
        );
    }
    assert_eq!(plan.count, 1);
    assert_eq!(plan.total_bytes, 0x40_0000);

    let mut other = NvGspMemSavePlan {
        hdr: abi_for::<NvGspMemSavePlan>(),
        ..Default::default()
    };
    // SAFETY: the cap is below the plan total; the object is invalid.
    unsafe {
        assert_eq!(
            nv_gsp_mem_plan_save(
                objects.as_ptr(),
                2,
                1,
                0x20_0000,
                saved.as_mut_ptr(),
                2,
                &mut other
            ),
            NV_ERR_NO_SPACE
        );
        let broken = [mem_object(1, 0, 1, 1)];
        assert_eq!(
            nv_gsp_mem_plan_save(
                broken.as_ptr(),
                1,
                1,
                u64::MAX,
                saved.as_mut_ptr(),
                2,
                &mut other
            ),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_plan_save(
                objects.as_ptr(),
                2,
                1,
                0x40_0000,
                ptr::null_mut(),
                1,
                &mut other
            ),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_plan_save(
                objects.as_ptr(),
                2,
                1,
                0x40_0000,
                saved.as_mut_ptr(),
                2,
                ptr::null_mut()
            ),
            NV_ERR_BAD_ARGUMENT
        );
    }

    objects[0].saved_chunks = 4;
    // SAFETY: live array.
    unsafe { assert_eq!(nv_gsp_mem_clear_saved(objects.as_mut_ptr(), 2), NV_OK) };
    assert_eq!(objects[0].saved_chunks, NV_GSP_MEM_SAVED_NONE);
    assert_eq!(objects[1].saved_chunks, NV_GSP_MEM_SAVED_NONE);

    let mut skipped = 9u32;
    let mut ready = 9u32;
    // SAFETY: `objects` is readable; both outputs are writable.
    unsafe {
        assert_eq!(
            nv_gsp_mem_plan_restore(objects.as_ptr(), 2, &mut skipped, &mut ready),
            NV_OK
        );
    }
    assert_eq!(ready, 0);
    assert_eq!(skipped, 2);

    objects[0].saved_chunks = 1;
    objects[1].saved_chunks = 1;
    // SAFETY: same call with a complete set of copies.
    unsafe {
        assert_eq!(
            nv_gsp_mem_plan_restore(objects.as_ptr(), 2, &mut skipped, &mut ready),
            NV_OK
        );
    }
    assert_eq!(ready, 1);
    assert_eq!(skipped, 0);

    // SAFETY: invalid inputs.
    unsafe {
        assert_eq!(
            nv_gsp_mem_plan_restore(objects.as_ptr(), 2, ptr::null_mut(), &mut ready),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_plan_restore(ptr::null(), 2, &mut skipped, &mut ready),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

#[test]
fn mem_diagnostics() {
    let mut bytes = 0u64;
    // SAFETY: `bytes` is writable.
    unsafe {
        assert_eq!(nv_gsp_mem_diagnostic_size(0x1000, 0, 0, &mut bytes), NV_OK);
        assert_eq!(bytes, ARENA_PAGE);
        assert_eq!(
            nv_gsp_mem_diagnostic_size(0, 0, 0, &mut bytes),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_diagnostic_size(0x1800, 0, 0, &mut bytes),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_diagnostic_size(0x1000, 0, 40, &mut bytes),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_mem_diagnostic_size(0x1000, 1280 << 20, 0, &mut bytes),
            NV_ERR_NO_SPACE
        );
        assert_eq!(
            nv_gsp_mem_diagnostic_size(0x1000, 0, 0, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut config = NvGspMemStaticConfig {
        hdr: abi_for::<NvGspMemStaticConfig>(),
        fb_bytes: 0x2_0000_0000,
        region_count: 1,
        ..Default::default()
    };
    config.regions[0].base = 0x1_0000_0000;
    config.regions[0].limit = 0x1_8000_0000;
    config.regions[0].seen = 55;
    let mut start = 0u64;
    let mut end = 0u64;
    // SAFETY: config and both outputs are valid.
    unsafe {
        assert_eq!(
            nv_gsp_mem_diagnostic_bounds(&config, &mut start, &mut end),
            NV_OK
        );
    }
    assert_eq!(start, 0x1_0000_0000);
    assert_eq!(end, 0x1_7C00_0000);

    config.regions[0].tag = 1;
    // SAFETY: same pointers; the region no longer qualifies.
    unsafe {
        assert_eq!(
            nv_gsp_mem_diagnostic_bounds(&config, &mut start, &mut end),
            NV_ERR_NOT_FOUND
        );
    }
    config.regions[0].tag = 0;
    config.hdr = short_abi();
    // SAFETY: same pointers; the header is too small.
    unsafe {
        assert_eq!(
            nv_gsp_mem_diagnostic_bounds(&config, &mut start, &mut end),
            NV_ERR_ABI
        );
        assert_eq!(
            nv_gsp_mem_diagnostic_bounds(ptr::null(), &mut start, &mut end),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

// ---------------------------------------------------------------------------
// nv_gsp_va.h
// ---------------------------------------------------------------------------

#[derive(Default)]
struct WordStore {
    words: RefCell<HashMap<u64, u64>>,
    chunks: Cell<u64>,
    writes: Cell<u32>,
    fail_write_at: Cell<Option<u32>>,
    fail_address: Cell<Option<u64>>,
}

impl WordStore {
    fn read(&self, addr: u64) -> u64 {
        self.words.borrow().get(&addr).copied().unwrap_or(0)
    }

    fn backend(&self) -> NvGspVaBackend {
        NvGspVaBackend {
            ctx: self as *const WordStore as *mut c_void,
            read64: Some(store_read64),
            write64: Some(store_write64),
            zero: Some(store_zero),
            fill16: Some(store_fill16),
            alloc_chunk: Some(store_alloc_chunk),
        }
    }
}

unsafe extern "C" fn store_read64(ctx: *mut c_void, addr: u64, out: *mut u64) -> i32 {
    if ctx.is_null() || out.is_null() {
        return 0;
    }
    // SAFETY: the test passes a live `WordStore` and a writable `out`.
    let store = unsafe { &*(ctx as *const WordStore) };
    unsafe { *out = store.read(addr) };
    1
}

unsafe extern "C" fn store_write64(ctx: *mut c_void, addr: u64, value: u64) -> i32 {
    if ctx.is_null() {
        return 0;
    }
    // SAFETY: the test passes a live `WordStore`.
    let store = unsafe { &*(ctx as *const WordStore) };
    let attempt = store.writes.get() + 1;
    store.writes.set(attempt);
    if store.fail_write_at.get() == Some(attempt) {
        store.fail_write_at.set(None);
        return 0;
    }
    if store.fail_address.get() == Some(addr) {
        return 0;
    }
    store.words.borrow_mut().insert(addr, value);
    1
}

unsafe extern "C" fn store_zero(ctx: *mut c_void, addr: u64, bytes: u64) -> i32 {
    if ctx.is_null() {
        return 0;
    }
    // SAFETY: the test passes a live `WordStore`.
    let store = unsafe { &*(ctx as *const WordStore) };
    let mut map = store.words.borrow_mut();
    let mut word = addr;
    while word < addr + bytes {
        map.remove(&word);
        word += 8;
    }
    1
}

unsafe extern "C" fn store_fill16(
    ctx: *mut c_void,
    addr: u64,
    bytes: u64,
    q0: u64,
    q1: u64,
) -> i32 {
    if ctx.is_null() {
        return 0;
    }
    // SAFETY: the test passes a live `WordStore`.
    let store = unsafe { &*(ctx as *const WordStore) };
    let mut map = store.words.borrow_mut();
    let mut word = addr;
    while word < addr + bytes {
        map.insert(word, q0);
        map.insert(word + 8, q1);
        word += 16;
    }
    1
}

unsafe extern "C" fn store_alloc_chunk(ctx: *mut c_void, out: *mut u64) -> i32 {
    if ctx.is_null() || out.is_null() {
        return 0;
    }
    // SAFETY: the test passes a live `WordStore` and a writable `out`.
    let store = unsafe { &*(ctx as *const WordStore) };
    let chunk = store.chunks.get();
    store.chunks.set(chunk + 1);
    // SAFETY: `out` was checked non-null at the top of the function.
    unsafe { *out = 0x2000_0000 + chunk * ARENA_PAGE };
    1
}

fn translation(from: u64, to: u64, bytes: u64) -> NvGspVaTranslation {
    let backing = |base| NvGspVaBacking {
        base,
        bytes,
        chunks: ptr::null(),
        chunk_count: 0,
        reserved: 0,
    };
    NvGspVaTranslation {
        from: backing(from),
        to: backing(to),
    }
}

#[test]
fn va_version_and_arena_mapping() {
    let mut abi = NvAbi {
        size: 16,
        ..Default::default()
    };
    // SAFETY: `abi` is writable.
    unsafe { assert_eq!(nv_gsp_va_abi_info(&mut abi), NV_OK) };
    assert_eq!(abi.crate_id, NV_CRATE_GSP_VA);
    assert_eq!(abi.abi_version, NV_ABI_VERSION);
    // SAFETY: null is invalid.
    unsafe { assert_eq!(nv_gsp_va_abi_info(ptr::null_mut()), NV_ERR_BAD_ARGUMENT) };
    // SAFETY: no arguments.
    assert_eq!(unsafe { nv_gsp_va_function_count() }, 27);

    let store = WordStore::default();
    let mut backend = store.backend();
    let mut arena: *mut NvGspVaArena = ptr::null_mut();
    // SAFETY: writable handle slot.
    unsafe { assert_eq!(nv_gsp_va_arena_create(&mut arena), NV_OK) };
    assert!(!arena.is_null());
    // SAFETY: null out pointer.
    unsafe { assert_eq!(nv_gsp_va_arena_create(ptr::null_mut()), NV_ERR_BAD_ARGUMENT) };

    // SAFETY: live handle and backend.
    unsafe {
        assert_eq!(
            nv_gsp_va_arena_init(ptr::null_mut(), &mut backend, TABLES_PHYS),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_va_arena_init(arena, ptr::null_mut(), TABLES_PHYS),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_va_arena_init(arena, &mut backend, TABLES_PHYS),
            NV_OK
        );
    }

    let mut owner = 0u16;
    let mut how = 0u8;
    // SAFETY: live handle; the outputs are writable.
    unsafe {
        assert_eq!(
            nv_gsp_va_arena_bind(
                arena,
                &mut backend,
                ARENA_BASE,
                ARENA_PAGE,
                0x4000_0000,
                0,
                7
            ),
            NV_OK
        );
        assert_eq!(
            nv_gsp_va_arena_owner(arena, ARENA_BASE, &mut owner, &mut how),
            NV_OK
        );
    }
    assert_eq!((owner, how), (7, 1), "a whole 2 MiB PTE");

    let partial = ARENA_BASE + ARENA_PAGE + 0x1_0000;
    // SAFETY: live handles; the partial range forces an LPT.
    unsafe {
        assert_eq!(
            nv_gsp_va_arena_bind(arena, &mut backend, partial, 0x1_0000, 0x5000_0000, 0, 9),
            NV_OK
        );
        assert_eq!(
            nv_gsp_va_arena_owner(arena, partial, &mut owner, &mut how),
            NV_OK
        );
    }
    assert_eq!((owner, how), (9, 2), "a 64 KiB LPT entry");

    let mut tables = 0u64;
    let mut lpt_count = 0u32;
    let mut lpt_used = 0u32;
    let mut sparse = 0u32;
    // SAFETY: live handle; the outputs are writable.
    unsafe {
        assert_eq!(
            nv_gsp_va_arena_stats(
                arena,
                &mut tables,
                &mut lpt_count,
                &mut lpt_used,
                &mut sparse
            ),
            NV_OK
        );
    }
    assert_eq!(tables, TABLES_PHYS);
    assert_eq!(lpt_count, 1);
    assert_eq!(lpt_used, 1);
    assert_eq!(sparse, 0);

    let mut value = 0u32;
    let mut phys = 0u64;
    // SAFETY: live handle; the outputs are writable.
    unsafe {
        assert_eq!(nv_gsp_va_arena_lpt_slot(arena, 1, &mut value), NV_OK);
        assert_eq!(value, 0);
        assert_eq!(
            nv_gsp_va_arena_lpt_slot(arena, 0, &mut value),
            NV_ERR_NOT_FOUND
        );
        assert_eq!(
            nv_gsp_va_arena_lpt_slot(arena, ARENA_PAGES, &mut value),
            NV_ERR_RANGE
        );
        assert_eq!(nv_gsp_va_arena_pd0(arena, 0, &mut phys), NV_OK);
        assert_eq!(phys, TABLES_PHYS);
        assert_eq!(
            nv_gsp_va_arena_pd0(arena, ARENA_PAGES, &mut phys),
            NV_ERR_RANGE
        );
        assert_eq!(nv_gsp_va_arena_chunk(arena, 0, &mut phys), NV_OK);
        assert_eq!(phys, 0x2000_0000);
        assert_eq!(nv_gsp_va_arena_chunk(arena, 1, &mut phys), NV_ERR_NOT_FOUND);
        assert_eq!(nv_gsp_va_arena_chunk(arena, 2, &mut phys), NV_ERR_RANGE);
    }

    // SAFETY: live handles; invalid inputs first.
    unsafe {
        assert_eq!(
            nv_gsp_va_arena_bind(
                arena,
                &mut backend,
                ARENA_BASE + 1,
                ARENA_PAGE,
                0x4000_0000,
                0,
                7
            ),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_va_arena_bind(
                arena,
                &mut backend,
                ARENA_BASE,
                ARENA_PAGE,
                0x4000_0001,
                0,
                7
            ),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_va_arena_bind(
                arena,
                &mut backend,
                ARENA_BASE,
                ARENA_PAGE,
                0x4000_0000,
                0,
                0
            ),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_va_arena_owner(arena, 0x10, &mut owner, &mut how),
            NV_ERR_RANGE
        );
        assert_eq!(
            nv_gsp_va_arena_stats(
                arena,
                ptr::null_mut(),
                &mut lpt_count,
                &mut lpt_used,
                &mut sparse
            ),
            NV_ERR_BAD_ARGUMENT
        );
    }

    // SAFETY: live handles.
    unsafe {
        assert_eq!(
            nv_gsp_va_arena_unbind_owner(arena, &mut backend, ARENA_BASE, ARENA_PAGE, 7),
            NV_OK
        );
        assert_eq!(
            nv_gsp_va_arena_owner(arena, ARENA_BASE, &mut owner, &mut how),
            NV_OK
        );
    }
    assert_eq!((owner, how), (0, 0), "owner 7's page is gone");

    // SAFETY: live handles.
    unsafe {
        assert_eq!(
            nv_gsp_va_arena_owner(arena, partial, &mut owner, &mut how),
            NV_OK
        );
    }
    assert_eq!((owner, how), (9, 2), "another owner's page is untouched");

    // SAFETY: live handles.
    unsafe {
        assert_eq!(
            nv_gsp_va_arena_unbind(arena, &mut backend, partial, 0x1_0000),
            NV_OK
        );
        assert_eq!(
            nv_gsp_va_arena_unbind(arena, &mut backend, partial + 1, 0x1_0000),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(nv_gsp_va_arena_release(arena), NV_OK);
        assert_eq!(
            nv_gsp_va_arena_stats(
                arena,
                &mut tables,
                &mut lpt_count,
                &mut lpt_used,
                &mut sparse
            ),
            NV_OK
        );
    }
    assert_eq!(lpt_count, 0);
    assert_eq!(lpt_used, 0);

    // SAFETY: live handle, then destroy it.
    unsafe {
        assert_eq!(nv_gsp_va_arena_destroy(arena), NV_OK);
        assert_eq!(
            nv_gsp_va_arena_destroy(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

#[test]
fn va_remap_journal_and_rollback() {
    let store = WordStore::default();
    let mut backend = store.backend();
    let mut arena: *mut NvGspVaArena = ptr::null_mut();
    // SAFETY: writable handle slot.
    unsafe { assert_eq!(nv_gsp_va_arena_create(&mut arena), NV_OK) };

    // SAFETY: live handles.
    unsafe {
        assert_eq!(
            nv_gsp_va_arena_init(arena, &mut backend, TABLES_PHYS),
            NV_OK
        );
        assert_eq!(
            nv_gsp_va_arena_bind(
                arena,
                &mut backend,
                ARENA_BASE,
                ARENA_PAGE,
                0x4000_0000,
                0,
                7
            ),
            NV_OK
        );
    }

    let move_up = translation(0x4000_0000, 0x6000_0000, ARENA_PAGE);
    let mut count = 0u32;
    // SAFETY: live handles; the size-query form uses a null array.
    unsafe {
        assert_eq!(
            nv_gsp_va_plan_owner_remap(
                arena,
                &mut backend,
                7,
                &move_up,
                0,
                ptr::null_mut(),
                0,
                &mut count
            ),
            NV_ERR_NO_SPACE
        );
    }
    assert_eq!(count, 1);

    let mut entries = [NvGspVaRemapEntry::default(); 2];
    // SAFETY: the journal has room for the one entry.
    unsafe {
        assert_eq!(
            nv_gsp_va_plan_owner_remap(
                arena,
                &mut backend,
                7,
                &move_up,
                0,
                entries.as_mut_ptr(),
                entries.len() as u32,
                &mut count
            ),
            NV_OK
        );
    }
    assert_eq!(count, 1);
    assert_eq!(entries[0].address, TABLES_PHYS);
    assert_eq!(entries[0].before, (0x4000_0000u64 >> 4) | 1);
    assert_eq!(entries[0].after, (0x6000_0000u64 >> 4) | 1);

    let mut result = 9u32;
    // SAFETY: live backend; one readable entry.
    unsafe {
        assert_eq!(
            nv_gsp_va_apply_remap(&mut backend, entries.as_ptr(), 1, &mut result),
            NV_OK
        );
    }
    assert_eq!(result, 0);

    // The same journal is now stale.
    // SAFETY: as above.
    unsafe {
        assert_eq!(
            nv_gsp_va_apply_remap(&mut backend, entries.as_ptr(), 1, &mut result),
            NV_OK
        );
    }
    assert_eq!(result, 1);

    // A two-entry journal whose second write fails once is rolled back. The
    // addresses are outside the PD0 table block, so a zero `before` is not
    // stale.
    let rollback = [
        NvGspVaRemapEntry {
            address: 0x7000_0000,
            before: 0,
            after: 1,
        },
        NvGspVaRemapEntry {
            address: 0x7000_0008,
            before: 0,
            after: 2,
        },
    ];
    // Fail the second write of this call, then let the rollback writes through.
    store.fail_write_at.set(Some(store.writes.get() + 2));
    // SAFETY: live backend; two readable entries.
    unsafe {
        assert_eq!(
            nv_gsp_va_apply_remap(&mut backend, rollback.as_ptr(), 2, &mut result),
            NV_OK
        );
    }
    assert_eq!(result, 2);
    assert_eq!(store.read(0x7000_0000), 0, "the first write was restored");

    // A rollback write that also fails is reported as 3.
    store.fail_address.set(Some(0x7000_0008));
    // SAFETY: as above.
    unsafe {
        assert_eq!(
            nv_gsp_va_apply_remap(&mut backend, rollback.as_ptr(), 2, &mut result),
            NV_OK
        );
    }
    assert_eq!(result, 3);
    store.fail_address.set(None);

    let mut empty = [NvGspVaRemapEntry::default(); 1];
    // SAFETY: invalid inputs and an empty journal.
    unsafe {
        assert_eq!(
            nv_gsp_va_apply_remap(&mut backend, empty.as_mut_ptr(), 0, &mut result),
            NV_OK
        );
        assert_eq!(result, 0);
        assert_eq!(
            nv_gsp_va_apply_remap(&mut backend, ptr::null(), 1, &mut result),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_va_apply_remap(ptr::null_mut(), empty.as_ptr(), 1, &mut result),
            NV_ERR_BAD_ARGUMENT
        );
        // Raw-owner tags and unknown owners are rejected by the crate.
        assert_eq!(
            nv_gsp_va_plan_owner_remap(
                arena,
                &mut backend,
                0xffff,
                &move_up,
                0,
                entries.as_mut_ptr(),
                2,
                &mut count
            ),
            NV_ERR_BAD_ARGUMENT
        );
        // A translation whose halves differ in length.
        let mismatch = NvGspVaTranslation {
            from: NvGspVaBacking {
                base: 0x4000_0000,
                bytes: ARENA_PAGE,
                chunks: ptr::null(),
                chunk_count: 0,
                reserved: 0,
            },
            to: NvGspVaBacking {
                base: 0x6000_0000,
                bytes: 2 * ARENA_PAGE,
                chunks: ptr::null(),
                chunk_count: 0,
                reserved: 0,
            },
        };
        assert_eq!(
            nv_gsp_va_plan_owner_remap(
                arena,
                &mut backend,
                7,
                &mismatch,
                0,
                entries.as_mut_ptr(),
                2,
                &mut count
            ),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(nv_gsp_va_arena_destroy(arena), NV_OK);
    }
}

#[test]
fn va_geometry_helpers() {
    let mut region = 9u32;
    // SAFETY: `region` is writable.
    unsafe {
        assert_eq!(nv_gsp_va_region_of(ARENA_BASE, &mut region), NV_OK);
        assert_eq!(region, 0);
        assert_eq!(
            nv_gsp_va_region_of(ARENA_BASE + ARENA_PAGE, &mut region),
            NV_OK
        );
        assert_eq!(region, 1);
        assert_eq!(nv_gsp_va_region_of(0x10, &mut region), NV_ERR_RANGE);
        assert_eq!(
            nv_gsp_va_region_of(ARENA_BASE, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut index = 9u32;
    // SAFETY: `index` is writable.
    unsafe {
        assert_eq!(
            nv_gsp_va_entry_index(ARENA_BASE + 0x1_0000, &mut index),
            NV_OK
        );
        assert_eq!(index, 1);
        // Pure bit math, no arena precondition.
        assert_eq!(nv_gsp_va_entry_index(0, &mut index), NV_OK);
        assert_eq!(index, 0);
        assert_eq!(
            nv_gsp_va_entry_index(0, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut va = 0u64;
    // SAFETY: `va` is writable.
    unsafe {
        assert_eq!(nv_gsp_va_region_va(1, &mut va), NV_OK);
        assert_eq!(va, ARENA_BASE + ARENA_PAGE);
        assert_eq!(nv_gsp_va_region_va(ARENA_PAGES, &mut va), NV_ERR_RANGE);
        assert_eq!(nv_gsp_va_region_va(0, ptr::null_mut()), NV_ERR_BAD_ARGUMENT);
    }

    let mut phys = 0u64;
    // SAFETY: `phys` is writable.
    unsafe {
        assert_eq!(nv_gsp_va_pd0_address(TABLES_PHYS, 0, &mut phys), NV_OK);
        assert_eq!(phys, TABLES_PHYS);
        assert_eq!(nv_gsp_va_pd0_address(TABLES_PHYS, 256, &mut phys), NV_OK);
        assert_eq!(phys, TABLES_PHYS + 4096);
        assert_eq!(
            nv_gsp_va_pd0_address(TABLES_PHYS, ARENA_PAGES, &mut phys),
            NV_ERR_RANGE
        );

        assert_eq!(nv_gsp_va_pd1_pde(TABLES_PHYS, 0, &mut phys), NV_OK);
        assert_eq!(phys, ((TABLES_PHYS >> 12) << 8) | 2);
        assert_eq!(nv_gsp_va_pd1_pde(TABLES_PHYS, 64, &mut phys), NV_ERR_RANGE);

        assert_eq!(nv_gsp_va_pte_address(0x400_000D, &mut phys), NV_OK);
        assert_eq!(phys, 0x4000_0000);
        assert_eq!(
            nv_gsp_va_pte_address(0, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

#[test]
fn va_windows_and_shared_entries() {
    let mut plan = NvGspVaWindowPlan {
        hdr: abi_for::<NvGspVaWindowPlan>(),
        ..Default::default()
    };
    // SAFETY: `plan` is writable.
    unsafe {
        assert_eq!(
            nv_gsp_va_vram_window(0x1_0000_0000, 0x1000_0000, 0x2000_0000, &mut plan),
            NV_OK
        );
    }
    assert_eq!(plan.va_base, 0x20_0000_0000);
    assert_eq!(plan.pages, 2048);
    assert_eq!(plan.tables, 8);
    assert_eq!(plan.pd1_first, 256);
    assert_eq!(plan.table_base, 0x1000_0000 + 0x0F80_0000);
    assert_eq!(plan.table_bytes, 8 * 4096);
    assert_eq!(plan.chunks, 0);
    assert_eq!(plan.hdr.crate_id, NV_CRATE_GSP_VA);

    let mut other = NvGspVaWindowPlan {
        hdr: abi_for::<NvGspVaWindowPlan>(),
        ..Default::default()
    };
    // SAFETY: invalid inputs.
    unsafe {
        assert_eq!(
            nv_gsp_va_vram_window(u64::MAX, 0, 0, &mut other),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_va_vram_window(0, 0, 0, &mut other),
            NV_ERR_BAD_ARGUMENT
        );
        // 128 GiB needs 256 tables, above the 64-table limit.
        assert_eq!(
            nv_gsp_va_vram_window(0x20_0000_0000, 0, 0x4000_0000, &mut other),
            NV_ERR_RANGE
        );
        // A scratch object that cannot hold the tables.
        assert_eq!(
            nv_gsp_va_vram_window(0x1_0000_0000, 0, 0x1000, &mut other),
            NV_ERR_NO_SPACE
        );
        assert_eq!(
            nv_gsp_va_vram_window(0, 0, 0, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );

        assert_eq!(
            nv_gsp_va_shared_window(0x1000_0000, 0x2000_0000, 8, &mut other),
            NV_OK
        );
    }
    assert_eq!(other.va_base, 0x30_0000_0000);
    assert_eq!(other.pd1_first, 384);
    assert_eq!(other.chunks, 8);
    assert_eq!(other.table_bytes, 4096);
    assert_eq!(other.table_base, 0x1000_0000 + 0x0F84_0000);

    // SAFETY: invalid inputs.
    unsafe {
        assert_eq!(
            nv_gsp_va_shared_window(0, 0x2000_0000, 0, &mut other),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_va_shared_window(0, 0x2000_0000, 33, &mut other),
            NV_ERR_RANGE
        );
        assert_eq!(
            nv_gsp_va_shared_window(0, 0x1000, 1, &mut other),
            NV_ERR_NO_SPACE
        );
    }

    let mut pte = 0u64;
    // SAFETY: `pte` is writable.
    unsafe {
        assert_eq!(nv_gsp_va_shared_pte(0x4000_0000, &mut pte), NV_OK);
        assert_eq!(pte, 0x400_000D);
        assert_eq!(nv_gsp_va_shared_pte(0, &mut pte), NV_ERR_BAD_ARGUMENT);
        assert_eq!(
            nv_gsp_va_shared_pte(0x4000_0001, &mut pte),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(nv_gsp_va_shared_pte(1 << 49, &mut pte), NV_ERR_RANGE);
        assert_eq!(
            nv_gsp_va_shared_pte(0x4000_0000, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut pde = 0u64;
    // SAFETY: `pde` is writable.
    unsafe {
        assert_eq!(nv_gsp_va_shared_pde(0x1000_0000, &mut pde), NV_OK);
        assert_eq!(pde, 0x100_0002);
        assert_eq!(
            nv_gsp_va_shared_pde(0x1000_0001, &mut pde),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

// ---------------------------------------------------------------------------
// nv_gsp_fifo.h
// ---------------------------------------------------------------------------

#[test]
fn fifo_version_entry_codec_and_segments() {
    let mut abi = NvAbi {
        size: 16,
        ..Default::default()
    };
    // SAFETY: `abi` is writable.
    unsafe { assert_eq!(nv_gsp_fifo_abi_info(&mut abi), NV_OK) };
    assert_eq!(abi.crate_id, NV_CRATE_GSP_FIFO);
    // SAFETY: null is invalid.
    unsafe { assert_eq!(nv_gsp_fifo_abi_info(ptr::null_mut()), NV_ERR_BAD_ARGUMENT) };
    // SAFETY: no arguments.
    assert_eq!(unsafe { nv_gsp_fifo_function_count() }, 31);

    let mut words = [0u32; 2];
    // SAFETY: `words` is a writable two-dword array.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_entry_encode(0x10699_0000, 10, 0, words.as_mut_ptr()),
            NV_OK
        );
    }
    assert_eq!(words, [0x0699_0000, 0x0000_2801]);

    // SAFETY: invalid inputs.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_entry_encode(1, 10, 0, words.as_mut_ptr()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_entry_encode(0, 0, 0, words.as_mut_ptr()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_entry_encode(0, 1, 2, words.as_mut_ptr()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_entry_encode(0, 1, 0, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(nv_gsp_fifo_segment_valid(0, 1, 0), 1);
        assert_eq!(nv_gsp_fifo_segment_valid(2, 1, 0), 0);
        assert_eq!(nv_gsp_fifo_segment_valid(0, 0, 0), 0);
        assert_eq!(nv_gsp_fifo_segment_valid((1 << 40) - 4, 1, 0), 1);
        assert_eq!(nv_gsp_fifo_segment_valid((1 << 40) - 4, 2, 0), 0);
    }

    let mut entry = NvGspFifoGpEntry {
        hdr: abi_for::<NvGspFifoGpEntry>(),
        ..Default::default()
    };
    // SAFETY: `words` is readable and `entry` is writable.
    unsafe {
        assert_eq!(nv_gsp_fifo_entry_decode(words.as_ptr(), &mut entry), NV_OK);
    }
    assert_eq!(entry.va, 0x10699_0000);
    assert_eq!(entry.dwords, 10);
    assert_eq!(entry.flags, 0);
    assert_eq!(entry.sync_wait, 0);
    assert_eq!(entry.words, words);

    // SAFETY: invalid and reserved-bit inputs.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_entry_decode(ptr::null(), &mut entry),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_entry_decode(words.as_ptr(), ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        let mut short = NvGspFifoGpEntry {
            hdr: short_abi(),
            ..Default::default()
        };
        assert_eq!(
            nv_gsp_fifo_entry_decode(words.as_ptr(), &mut short),
            NV_ERR_ABI
        );
        // Reserved low bits of the low word and bits 9:8 of the high word are
        // ignored by the decoder.
        let noisy = [0x0699_0003u32, 0x0000_2b01];
        assert_eq!(nv_gsp_fifo_entry_decode(noisy.as_ptr(), &mut entry), NV_OK);
        assert_eq!(entry.va, 0x10699_0000);
        assert_eq!(entry.sync_wait, 0);
    }
}

#[test]
fn fifo_tails() {
    let mut words = [0u32; 8];
    // SAFETY: `words` is a writable eight-dword array.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_tail_sem(0x1069_ff000, 1, 1, words.as_mut_ptr()),
            NV_OK
        );
    }
    assert_eq!(
        words,
        [
            0x2005_0017,
            0x069f_f000,
            0x0000_0001,
            0x0000_0001,
            0,
            0x0010_0001,
            0x2001_0008,
            0
        ]
    );

    // SAFETY: the no-WFI variant and invalid inputs.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_tail_sem(0x1069_ff000, 1, 0, words.as_mut_ptr()),
            NV_OK
        );
        assert_eq!(words[5], 0x0000_0001);
        assert_eq!(words[7], 0);
        assert_eq!(
            nv_gsp_fifo_tail_sem(0, 0, 1, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut stamp = [0u32; 6];
    // SAFETY: `stamp` is a writable six-dword array.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_tail_stamp(0x1069_f0040, 7, stamp.as_mut_ptr()),
            NV_OK
        );
    }
    assert_eq!(
        stamp,
        [0x2005_0017, 0x069f_0040, 0x0000_0001, 7, 0, 0x0010_0001]
    );

    let mut tail = [0u32; 15];
    let mut count = 0u32;
    // SAFETY: `tail` is writable and `count` is a writable scalar.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_tail_segment(
                1,
                1,
                1,
                0x1069_f0040,
                7,
                0x1069_ff000,
                2,
                tail.as_mut_ptr(),
                tail.len() as u32,
                &mut count
            ),
            NV_OK
        );
    }
    assert_eq!(count, 15);
    assert_eq!(tail[0], 0x8000_0014);
    assert_eq!(&tail[1..7], &stamp);
    assert_eq!(tail[7], 0x2005_0017);
    assert_eq!(tail[13], 0x2001_0008);
    assert_eq!(tail[14], 0);

    let mut small = [0u32; 3];
    // SAFETY: the array is deliberately too small; `count` is writable.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_tail_segment(
                1,
                1,
                1,
                0x1069_f0040,
                7,
                0x1069_ff000,
                2,
                small.as_mut_ptr(),
                small.len() as u32,
                &mut count
            ),
            NV_ERR_NO_SPACE
        );
    }
    assert_eq!(count, 15, "the full length is reported");
    assert_eq!(small, [0x8000_0014, 0x2005_0017, 0x069f_0040]);

    // SAFETY: size query and invalid inputs.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_tail_segment(
                0,
                1,
                0,
                0,
                0,
                0x1069_ff000,
                3,
                ptr::null_mut(),
                0,
                &mut count
            ),
            NV_OK
        );
        assert_eq!(count, 8);
        assert_eq!(
            nv_gsp_fifo_tail_segment(0, 1, 0, 0, 0, 0, 0, ptr::null_mut(), 1, &mut count),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_tail_segment(0, 1, 0, 0, 0, 0, 0, tail.as_mut_ptr(), 8, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

#[test]
fn fifo_ring_submit_planning() {
    let mut ring: *mut NvGspFifoRing = ptr::null_mut();
    // SAFETY: writable handle slot.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_ring_create(0, 0x60000, 0x10699_0000, 0x1069_ff000, &mut ring),
            NV_OK
        )
    };
    assert!(!ring.is_null());
    // SAFETY: invalid role, capacity and out pointer.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_ring_create(2, 0x60000, 0, 0, &mut ring),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_ring_create(0, 100, 0, 0, &mut ring),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_ring_create(0, 0x60000, 0, 0, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
    // Re-create since the failed calls left `ring` untouched (it is still the
    // first handle).
    assert!(!ring.is_null());

    let mut plan = NvGspFifoHostPlan {
        hdr: abi_for::<NvGspFifoHostPlan>(),
        ..Default::default()
    };
    // SAFETY: live handle and writable output.
    unsafe { assert_eq!(nv_gsp_fifo_ring_plan_host(ring, 10, &mut plan), NV_OK) };
    assert_eq!(plan.bytes, 72);
    assert_eq!(plan.slot_bytes, 256);
    assert_eq!(plan.drain, 0);
    assert_eq!(plan.wrap, 0);
    assert_eq!(plan.hdr.crate_id, NV_CRATE_GSP_FIFO);

    let mut seq = 0u32;
    // SAFETY: live handle and writable output.
    unsafe { assert_eq!(nv_gsp_fifo_ring_begin_host(ring, &mut seq), NV_OK) };
    assert_eq!(seq, 1);

    let mut batch = NvGspFifoHostBatch {
        hdr: abi_for::<NvGspFifoHostBatch>(),
        ..Default::default()
    };
    // SAFETY: live handle and writable output.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_ring_build_host(ring, 10, seq, &mut batch),
            NV_OK
        )
    };
    assert_eq!(batch.tail_words, 8);
    assert_eq!(batch.tail_va, 0x10699_0000);
    assert_eq!(batch.tail[0], 0x2005_0017);
    assert_eq!(batch.slot_bytes, 256);
    assert_eq!(batch.entry.va, batch.tail_va);
    assert_eq!(batch.entry.dwords, 18);
    assert_eq!(batch.entry.flags, 0);

    // SAFETY: live handle.
    unsafe {
        assert_eq!(nv_gsp_fifo_ring_commit_host(ring, plan.bytes, 0), NV_OK);
        assert_eq!(nv_gsp_fifo_ring_commit_host(ring, plan.bytes, 1), NV_OK);
        assert_eq!(
            nv_gsp_fifo_ring_commit_host(ptr::null_mut(), 72, 0),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_ring_plan_host(ring, u32::MAX, &mut plan),
            NV_ERR_NO_SPACE
        );
        assert_eq!(
            nv_gsp_fifo_ring_plan_host(ring, 1, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut segment_plan = NvGspFifoSegmentPlan {
        hdr: abi_for::<NvGspFifoSegmentPlan>(),
        ..Default::default()
    };
    // SAFETY: live handle and writable output.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_ring_plan_segments(ring, 1, &mut segment_plan),
            NV_OK
        );
        assert_eq!(segment_plan.drain, 0);
        assert_eq!(segment_plan.wrap, 0);
        assert_eq!(
            nv_gsp_fifo_ring_plan_segments(ring, 0, &mut segment_plan),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_ring_plan_segments(ring, 65, &mut segment_plan),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(nv_gsp_fifo_ring_commit_segments(ring, 1, 0), NV_OK);
        assert_eq!(
            nv_gsp_fifo_ring_commit_segments(ptr::null_mut(), 1, 0),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let segments = [
        NvGspFifoSegment {
            va: 0x1041_0000,
            dwords: 16,
            flags: 0,
        },
        NvGspFifoSegment {
            va: 0x1041_1000,
            dwords: 4,
            flags: 1,
        },
    ];
    let mut segment_batch = NvGspFifoSegmentBatch {
        hdr: abi_for::<NvGspFifoSegmentBatch>(),
        ..Default::default()
    };
    // SAFETY: live handle, readable segments, writable output.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_ring_build_segments(
                ring,
                segments.as_ptr(),
                segments.len() as u32,
                2,
                1,
                0,
                1,
                0x1069_f0040,
                7,
                &mut segment_batch
            ),
            NV_OK
        );
    }
    assert_eq!(segment_batch.tail_count, 15);
    assert_eq!(segment_batch.prologue_present, 1);
    assert_eq!(segment_batch.entry_count, 4);
    assert_eq!(segment_batch.entries[0].dwords, 3, "coherence prologue");
    assert_eq!(segment_batch.entries[1], segments[0]);
    assert_eq!(segment_batch.entries[2], segments[1]);
    assert_eq!(segment_batch.entries[3].dwords, 15, "the tail entry");
    assert_eq!(
        segment_batch.prologue_va,
        segment_batch.entries[3].va + 15 * 4
    );

    // SAFETY: invalid inputs.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_ring_build_segments(
                ring,
                segments.as_ptr(),
                0,
                2,
                0,
                0,
                0,
                0,
                0,
                &mut segment_batch
            ),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_ring_build_segments(
                ring,
                segments.as_ptr(),
                2,
                2,
                0,
                0,
                0,
                0,
                0,
                ptr::null_mut()
            ),
            NV_ERR_BAD_ARGUMENT
        );
        let bad = [NvGspFifoSegment {
            va: 1,
            dwords: 4,
            flags: 0,
        }];
        assert_eq!(
            nv_gsp_fifo_ring_build_segments(
                ring,
                bad.as_ptr(),
                1,
                2,
                0,
                0,
                0,
                0,
                0,
                &mut segment_batch
            ),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_ring_build_segments(
                ptr::null_mut(),
                segments.as_ptr(),
                1,
                2,
                0,
                0,
                0,
                0,
                0,
                &mut segment_batch
            ),
            NV_ERR_BAD_ARGUMENT
        );
    }

    // SAFETY: live handle, then destroy it.
    unsafe {
        assert_eq!(nv_gsp_fifo_ring_destroy(ring), NV_OK);
        assert_eq!(
            nv_gsp_fifo_ring_destroy(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

#[test]
fn fifo_fence_predicate() {
    // SAFETY: no pointers.
    unsafe {
        assert_eq!(nv_gsp_fifo_fence_reached(1, 1), 1);
        assert_eq!(nv_gsp_fifo_fence_reached(0, 1), 0);
        // Wrap-safe: 0 is "after" u32::MAX.
        assert_eq!(nv_gsp_fifo_fence_reached(0, u32::MAX), 1);
        assert_eq!(nv_gsp_fifo_fence_reached(u32::MAX, 0), 0);
    }
}

struct WaitState {
    now: Cell<u64>,
    sem: Cell<u32>,
    jump: Cell<u64>,
}

unsafe extern "C" fn wait_now(ctx: *mut c_void) -> u64 {
    if ctx.is_null() {
        return 0;
    }
    // SAFETY: the test passes a live `WaitState`.
    unsafe { &*(ctx as *const WaitState) }.now.get()
}

unsafe extern "C" fn wait_delay(ctx: *mut c_void, us: u32) {
    if ctx.is_null() {
        return;
    }
    // SAFETY: the test passes a live `WaitState`.
    let state = unsafe { &*(ctx as *const WaitState) };
    state
        .now
        .set(state.now.get() + state.jump.get() * u64::from(us));
}

unsafe extern "C" fn wait_read_sem(ctx: *mut c_void, engine: u32, out: *mut u32) -> i32 {
    if ctx.is_null() || out.is_null() {
        return 0;
    }
    let _ = engine;
    // SAFETY: the test passes a live `WaitState` and a writable `out`.
    let state = unsafe { &*(ctx as *const WaitState) };
    unsafe { *out = state.sem.get() };
    1
}

fn wait_io(state: &WaitState) -> NvGspFifoWaitIo {
    NvGspFifoWaitIo {
        ctx: state as *const WaitState as *mut c_void,
        now_us: Some(wait_now),
        delay_us: Some(wait_delay),
        sleep_us: Some(wait_delay),
        read_sem: Some(wait_read_sem),
    }
}

#[test]
fn fifo_scheduler_wait_sync_and_recovery() {
    let mut ring: *mut NvGspFifoRing = ptr::null_mut();
    // SAFETY: writable handle slot.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_ring_create(0, 0x60000, 0x10699_0000, 0x1069_ff000, &mut ring),
            NV_OK
        )
    };
    let mut seq = 0u32;
    // SAFETY: live handle; bump the sequence so it has something to wait for.
    unsafe { assert_eq!(nv_gsp_fifo_ring_begin_host(ring, &mut seq), NV_OK) };
    assert_eq!(seq, 1);

    let mut scheduler: *mut NvGspFifoScheduler = ptr::null_mut();
    // SAFETY: live ring handle and writable output.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_scheduler_create(ring, ptr::null_mut(), &mut scheduler),
            NV_OK
        )
    };
    assert!(!scheduler.is_null());
    // SAFETY: invalid inputs: the same pointer for both engines, null out, and
    // a second scheduler over an already-borrowed ring.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_scheduler_create(ring, ring, &mut scheduler),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_scheduler_create(ring, ptr::null_mut(), ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        let mut second_scheduler: *mut NvGspFifoScheduler = ptr::null_mut();
        assert_eq!(
            nv_gsp_fifo_scheduler_create(ring, ptr::null_mut(), &mut second_scheduler),
            NV_ERR_STATE
        );
        // The ring is borrowed by the scheduler, so it cannot be destroyed.
        assert_eq!(nv_gsp_fifo_ring_destroy(ring), NV_ERR_STATE);
    }

    let state = WaitState {
        now: Cell::new(0),
        sem: Cell::new(5),
        jump: Cell::new(1),
    };
    let io = wait_io(&state);
    let mut resynced = 9u32;
    // SAFETY: live scheduler, live ring, readable io, writable output.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_scheduler_sync(scheduler, 1, 0, &io, &mut resynced),
            NV_OK
        );
    }
    assert_eq!(resynced, 1, "ring.seq becomes the restored semaphore");

    let mut outcome = NvGspFifoFenceOutcome {
        hdr: abi_for::<NvGspFifoFenceOutcome>(),
        ..Default::default()
    };
    // SAFETY: live scheduler and io; writable outcome.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_scheduler_wait(scheduler, 0, 5, 1000, &io, &mut outcome),
            NV_OK
        );
    }
    assert_eq!(outcome.reached, 1);
    assert_eq!(outcome.completed, 5);
    assert_eq!(outcome.sem_read_ok, 1);
    assert_eq!(outcome.advance_stamps, 1);
    assert_eq!(
        outcome.outstanding_cleared, 1,
        "the fence caught up with ring.seq"
    );
    assert_eq!(outcome.hdr.crate_id, NV_CRATE_GSP_FIFO);

    // SAFETY: invalid engine, missing callbacks and null outputs.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_scheduler_wait(scheduler, 2, 5, 1000, &io, &mut outcome),
            NV_ERR_BAD_ARGUMENT
        );
        let missing = NvGspFifoWaitIo {
            ctx: ptr::null_mut(),
            now_us: None,
            delay_us: None,
            sleep_us: None,
            read_sem: None,
        };
        assert_eq!(
            nv_gsp_fifo_scheduler_wait(scheduler, 0, 5, 1000, &missing, &mut outcome),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_scheduler_wait(scheduler, 0, 5, 1000, &io, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_scheduler_sync(scheduler, 1, 0, &missing, &mut resynced),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(nv_gsp_fifo_scheduler_reset(scheduler, 1, 0), NV_OK);
        assert_eq!(
            nv_gsp_fifo_scheduler_reset(ptr::null_mut(), 1, 0),
            NV_ERR_BAD_ARGUMENT
        );
    }

    // A frozen semaphore, 20 ms timeouts and a clock that jumps 1 ms per
    // microsecond of delay: the first wait starts the stall, the second crosses
    // the 5 s no-progress rule and produces a Recovery.
    let stalled = WaitState {
        now: Cell::new(0),
        sem: Cell::new(0),
        jump: Cell::new(1000),
    };
    let stalled_io = wait_io(&stalled);
    let mut first = NvGspFifoFenceOutcome {
        hdr: abi_for::<NvGspFifoFenceOutcome>(),
        ..Default::default()
    };
    let mut second = NvGspFifoFenceOutcome {
        hdr: abi_for::<NvGspFifoFenceOutcome>(),
        ..Default::default()
    };
    // SAFETY: live scheduler, io and outputs.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_scheduler_wait(scheduler, 0, 9, 20_000, &stalled_io, &mut first),
            NV_OK
        );
        assert_eq!(first.reached, 0);
        assert_eq!(first.recovery, 0);
        assert_eq!(first.note, 1, "a missed wait applies the note");
        assert_eq!(
            nv_gsp_fifo_scheduler_wait(scheduler, 0, 9, 20_000, &stalled_io, &mut second),
            NV_OK
        );
    }
    assert_eq!(second.reached, 0);
    assert_eq!(second.recovery, 1);
    assert_eq!(second.recovery_engine, 0);
    assert_eq!(second.note, 2, "a hung transition");

    let mut count = 0u32;
    // SAFETY: cap 0 is the size query; no arrays are touched.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_scheduler_recoveries(
                scheduler,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                &mut count
            ),
            NV_ERR_NO_SPACE
        );
    }
    assert_eq!(count, 1);

    let mut engine = 9u32;
    let mut sem = 9u32;
    let mut since = 9u64;
    // SAFETY: live scheduler, one triple of writable arrays.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_scheduler_recoveries(
                scheduler,
                &mut engine,
                &mut sem,
                &mut since,
                1,
                &mut count
            ),
            NV_OK
        );
    }
    assert_eq!(count, 1);
    assert_eq!(engine, 0);
    assert_eq!(sem, 0);
    assert!(since > 0, "the stall began during the first wait");

    // The GR ring was dropped by the hang, so a wait is no longer ready.
    // SAFETY: live scheduler.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_scheduler_wait(scheduler, 0, 9, 1000, &io, &mut first),
            NV_ERR_NOT_READY
        );
        assert_eq!(nv_gsp_fifo_scheduler_destroy(scheduler), NV_OK);
        assert_eq!(
            nv_gsp_fifo_scheduler_destroy(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(nv_gsp_fifo_ring_destroy(ring), NV_OK);
    }
}

struct StampState {
    state: Cell<i32>,
    value: Cell<u32>,
    writes: RefCell<Vec<(u32, u32)>>,
}

unsafe extern "C" fn stamp_state_for(
    ctx: *mut c_void,
    _stamp: *const NvGspFifoStamp,
    out: *mut u32,
) -> i32 {
    if ctx.is_null() || out.is_null() {
        return 2;
    }
    // SAFETY: the test passes a live `StampState` and a writable `out`.
    let state = unsafe { &*(ctx as *const StampState) };
    unsafe { *out = state.value.get() };
    state.state.get()
}

unsafe extern "C" fn stamp_write(ctx: *mut c_void, offset: u32, value: u32) -> i32 {
    if ctx.is_null() {
        return 0;
    }
    // SAFETY: the test passes a live `StampState`.
    let state = unsafe { &*(ctx as *const StampState) };
    state.writes.borrow_mut().push((offset, value));
    1
}

#[test]
fn fifo_stamp_queue() {
    let mut queue: *mut NvGspFifoStampQueue = ptr::null_mut();
    // SAFETY: writable handle slot.
    unsafe { assert_eq!(nv_gsp_fifo_stamp_queue_create(&mut queue), NV_OK) };
    assert!(!queue.is_null());
    // SAFETY: null out pointer.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_stamp_queue_create(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        )
    };

    let stamp = NvGspFifoStamp {
        value: 10,
        seq: 5,
        offset: 40,
        serial: 1,
        slot: 0xffff,
        reserved0: 0,
        reserved1: 0,
    };
    // SAFETY: live queue and readable stamp.
    unsafe {
        assert_eq!(nv_gsp_fifo_stamp_push(queue, &stamp), NV_OK);
        assert_eq!(
            nv_gsp_fifo_stamp_push(queue, ptr::null()),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let mut read = NvGspFifoStamp::default();
    // SAFETY: live queue and writable output.
    unsafe {
        assert_eq!(nv_gsp_fifo_stamp_entry(queue, 0, &mut read), NV_OK);
        assert_eq!(read, stamp);
        assert_eq!(
            nv_gsp_fifo_stamp_entry(queue, 1, &mut read),
            NV_ERR_NOT_FOUND
        );
        assert_eq!(
            nv_gsp_fifo_stamp_entry(queue, 0, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }

    let state = StampState {
        state: Cell::new(0),
        value: Cell::new(5),
        writes: RefCell::new(Vec::new()),
    };
    let io = NvGspFifoStampIo {
        ctx: &state as *const StampState as *mut c_void,
        state_for: Some(stamp_state_for),
        write_stamp: Some(stamp_write),
    };
    let mut report = NvGspFifoStampReport {
        hdr: abi_for::<NvGspFifoStampReport>(),
        ..Default::default()
    };
    // SAFETY: live queue, io and output.
    unsafe {
        assert_eq!(nv_gsp_fifo_stamp_advance(queue, 1, &io, &mut report), NV_OK);
    }
    assert_eq!(report.moved, 1);
    assert_eq!(report.advanced, 1);
    assert_eq!(report.written, 10);
    assert_eq!(report.pending, 0);
    assert_eq!(state.writes.borrow().as_slice(), &[(40, 10)]);

    // Disabled: the queue must not move.
    // SAFETY: live queue.
    unsafe {
        assert_eq!(nv_gsp_fifo_stamp_push(queue, &stamp), NV_OK);
        assert_eq!(nv_gsp_fifo_stamp_advance(queue, 0, &io, &mut report), NV_OK);
    }
    assert_eq!(report.advanced, 0);
    assert_eq!(report.pending, 1);

    // Missing callback and null output.
    // SAFETY: invalid inputs.
    unsafe {
        let missing = NvGspFifoStampIo {
            ctx: ptr::null_mut(),
            state_for: None,
            write_stamp: None,
        };
        assert_eq!(
            nv_gsp_fifo_stamp_advance(queue, 1, &missing, &mut report),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            nv_gsp_fifo_stamp_advance(queue, 1, &io, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(nv_gsp_fifo_stamp_reset(queue), NV_OK);
        assert_eq!(
            nv_gsp_fifo_stamp_reset(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
    // SAFETY: the queue is empty after reset.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_stamp_entry(queue, 0, &mut read),
            NV_ERR_NOT_FOUND
        )
    };

    // Fill all 4096 slots, then the next push is FULL.
    // SAFETY: live queue and readable stamp.
    unsafe {
        for _ in 0..NV_GSP_FIFO_STAMP_QUEUE_CAPACITY {
            assert_eq!(nv_gsp_fifo_stamp_push(queue, &stamp), NV_OK);
        }
        assert_eq!(nv_gsp_fifo_stamp_push(queue, &stamp), NV_ERR_FULL);
        assert_eq!(nv_gsp_fifo_stamp_queue_destroy(queue), NV_OK);
        assert_eq!(
            nv_gsp_fifo_stamp_queue_destroy(ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}

#[test]
fn fifo_stamp_mode_selection() {
    let mut mode = 9u32;
    // SAFETY: `mode` is writable.
    unsafe {
        assert_eq!(nv_gsp_fifo_stamp_mode(0, 1, 1, 0, &mut mode), NV_OK);
        assert_eq!(mode, 0);
        assert_eq!(nv_gsp_fifo_stamp_mode(1, 1, 1, 0, &mut mode), NV_OK);
        assert_eq!(mode, 2);
        assert_eq!(nv_gsp_fifo_stamp_mode(1, 1, 1, 4096, &mut mode), NV_OK);
        assert_eq!(mode, 1);
        assert_eq!(nv_gsp_fifo_stamp_mode(1, 0, 1, 0, &mut mode), NV_OK);
        assert_eq!(mode, 1);
        assert_eq!(
            nv_gsp_fifo_stamp_mode(1, 1, 1, 0, ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}
