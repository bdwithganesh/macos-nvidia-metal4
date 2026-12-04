//! Determinism: identical inputs produce identical outputs.
//!
//! These tests run the same sequence twice (with fresh handles where a handle
//! is involved) and compare the results field for field.  The heap sequence is
//! also run with the insertion order reversed to show that the sorted range
//! index, not the call order, decides the dump.

mod support;

use std::ptr;

use nv_ffi_mm::common::{NV_OK, NvSpan};
use nv_ffi_mm::fifo::{
    NvGspFifoHostBatch, NvGspFifoHostPlan, NvGspFifoRing, NvGspFifoSegment, NvGspFifoSegmentBatch,
    NvGspFifoSegmentPlan,
};
use nv_ffi_mm::mem::{NvGspMemAllocPlan, NvGspMemHeap, NvGspMemPair, NvGspMemUsage};
use nv_ffi_mm::va::NvGspVaWindowPlan;
use support::abi_for;
use support::ffi::*;

const ARENA_BASE: u64 = 0x28_0000_0000;
const ARENA_PAGE: u64 = 0x20_0000;
const TABLES_PHYS: u64 = 0x1000_0000;

fn heap_dump(descending: bool) -> Vec<NvSpan> {
    let mut heap: *mut NvGspMemHeap = ptr::null_mut();
    // SAFETY: writable handle slot.
    unsafe { assert_eq!(nv_gsp_mem_heap_create(&mut heap), NV_OK) };
    let order: Vec<u64> = if descending {
        (0..8u64).rev().collect()
    } else {
        (0..8u64).collect()
    };
    for index in order {
        // SAFETY: live heap; ranges are 2 MiB at 4 MiB spacing.
        unsafe {
            assert_eq!(
                nv_gsp_mem_heap_insert(heap, 0x4000_0000 + index * 0x40_0000, ARENA_PAGE),
                NV_OK
            );
        }
    }
    let mut spans = [NvSpan::default(); 16];
    let mut count = 0u32;
    // SAFETY: live heap, writable array and count.
    unsafe {
        assert_eq!(
            nv_gsp_mem_heap_dump(heap, spans.as_mut_ptr(), 16, &mut count),
            NV_OK
        );
        assert_eq!(nv_gsp_mem_heap_destroy(heap), NV_OK);
    }
    spans[..count as usize].to_vec()
}

#[test]
fn heap_dump_is_order_independent() {
    let ascending = heap_dump(false);
    let descending = heap_dump(true);
    assert_eq!(ascending, descending);
    assert_eq!(ascending.len(), 8);
    assert_eq!(ascending[0].addr, 0x4000_0000);
    assert_eq!(ascending[7].addr, 0x4000_0000 + 7 * 0x40_0000);
}

#[test]
fn mem_outputs_are_deterministic() {
    let usage = NvGspMemUsage {
        object_count: 3,
        reserved: 0,
        vram_bytes: ARENA_PAGE,
        sys_bytes: 0,
        wired_bytes: 0,
    };
    let run = || {
        let mut plan = NvGspMemAllocPlan {
            hdr: abi_for::<NvGspMemAllocPlan>(),
            ..Default::default()
        };
        // SAFETY: all pointers are valid.
        let alloc = unsafe { nv_gsp_mem_plan_alloc(0x30_0000, 0, &usage, 0x6000_0000, &mut plan) };
        let mut count = 0u32;
        let mut pairs = [NvGspMemPair::default(); 2];
        // SAFETY: the array holds two pairs.
        let order = unsafe {
            nv_gsp_mem_placement_order(
                0,
                0x6000_0000,
                0xFC00_0000,
                pairs.as_mut_ptr(),
                2,
                &mut count,
            )
        };
        (alloc, plan, order, count, pairs)
    };
    assert_eq!(run(), run());
}

#[test]
fn va_geometry_is_deterministic() {
    let run = || {
        let mut vram = NvGspVaWindowPlan {
            hdr: abi_for::<NvGspVaWindowPlan>(),
            ..Default::default()
        };
        let mut shared = NvGspVaWindowPlan {
            hdr: abi_for::<NvGspVaWindowPlan>(),
            ..Default::default()
        };
        let mut pte = 0u64;
        let mut pde = 0u64;
        let mut phys = 0u64;
        let mut region = 0u32;
        // SAFETY: every pointer is valid.
        let status = unsafe {
            (
                nv_gsp_va_vram_window(0x1_0000_0000, 0x1000_0000, 0x2000_0000, &mut vram),
                nv_gsp_va_shared_window(0x1000_0000, 0x2000_0000, 8, &mut shared),
                nv_gsp_va_shared_pte(0x4000_0000, &mut pte),
                nv_gsp_va_shared_pde(0x1000_0000, &mut pde),
                nv_gsp_va_pd0_address(TABLES_PHYS, 300, &mut phys),
                nv_gsp_va_region_of(ARENA_BASE + 5 * ARENA_PAGE, &mut region),
            )
        };
        (status, vram, shared, pte, pde, phys, region)
    };
    assert_eq!(run(), run());
}

#[test]
fn fifo_words_are_deterministic() {
    let run = || {
        let mut entry = [0u32; 2];
        let mut sem = [0u32; 8];
        let mut stamp = [0u32; 6];
        let mut tail = [0u32; 15];
        let mut tail_count = 0u32;
        // SAFETY: all arrays are writable.
        let status = unsafe {
            (
                nv_gsp_fifo_entry_encode(0x10699_0000, 10, 0, entry.as_mut_ptr()),
                nv_gsp_fifo_tail_sem(0x1069_ff000, 4, 1, sem.as_mut_ptr()),
                nv_gsp_fifo_tail_stamp(0x1069_f0040, 7, stamp.as_mut_ptr()),
                nv_gsp_fifo_tail_segment(
                    1,
                    1,
                    1,
                    0x1069_f0040,
                    7,
                    0x1069_ff000,
                    4,
                    tail.as_mut_ptr(),
                    tail.len() as u32,
                    &mut tail_count,
                ),
            )
        };
        (status, entry, sem, stamp, tail, tail_count)
    };
    assert_eq!(run(), run());
}

fn ring_round() -> (
    NvGspFifoHostPlan,
    NvGspFifoSegmentPlan,
    NvGspFifoHostBatch,
    NvGspFifoSegmentBatch,
) {
    let mut ring: *mut NvGspFifoRing = ptr::null_mut();
    // SAFETY: writable handle slot.
    unsafe {
        assert_eq!(
            nv_gsp_fifo_ring_create(0, 0x60000, 0x10699_0000, 0x1069_ff000, &mut ring),
            NV_OK
        );
    }
    let mut host_plan = NvGspFifoHostPlan {
        hdr: abi_for::<NvGspFifoHostPlan>(),
        ..Default::default()
    };
    let mut segment_plan = NvGspFifoSegmentPlan {
        hdr: abi_for::<NvGspFifoSegmentPlan>(),
        ..Default::default()
    };
    let mut batch = NvGspFifoHostBatch {
        hdr: abi_for::<NvGspFifoHostBatch>(),
        ..Default::default()
    };
    let mut segment_batch = NvGspFifoSegmentBatch {
        hdr: abi_for::<NvGspFifoSegmentBatch>(),
        ..Default::default()
    };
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
    let mut seq = 0u32;
    // SAFETY: live ring; all outputs are writable.
    unsafe {
        assert_eq!(nv_gsp_fifo_ring_plan_host(ring, 10, &mut host_plan), NV_OK);
        assert_eq!(
            nv_gsp_fifo_ring_plan_segments(ring, segments.len() as u32, &mut segment_plan),
            NV_OK
        );
        assert_eq!(nv_gsp_fifo_ring_begin_host(ring, &mut seq), NV_OK);
        assert_eq!(
            nv_gsp_fifo_ring_build_host(ring, 10, seq, &mut batch),
            NV_OK
        );
        assert_eq!(
            nv_gsp_fifo_ring_build_segments(
                ring,
                segments.as_ptr(),
                segments.len() as u32,
                seq,
                1,
                0,
                1,
                0x1069_f0040,
                7,
                &mut segment_batch
            ),
            NV_OK
        );
        assert_eq!(nv_gsp_fifo_ring_destroy(ring), NV_OK);
    }
    (host_plan, segment_plan, batch, segment_batch)
}

#[test]
fn ring_batches_are_deterministic() {
    assert_eq!(ring_round(), ring_round());
}
