//! Shared test support: the `extern "C"` declarations of every export and the
//! generated name -> address table.
//!
//! The declarations are written by hand from `shims/include/*.h` so a caller in
//! `tests/abi_calls.rs` goes through the real C ABI (not through the safe Rust
//! path).  `exported_symbols()` references every one of them, which forces the
//! linker to resolve each symbol from the rlib: a declaration that lost its
//! `#[unsafe(no_mangle)]` export fails the link, and an export missing from the
//! inventory table fails `tests/header_agreement.rs`.

#![allow(dead_code)]

use core::ffi::c_void;

use nv_ffi_mm::common::{NvAbi, NvSpan};
use nv_ffi_mm::fifo::{
    NvGspFifoFenceOutcome, NvGspFifoGpEntry, NvGspFifoHostBatch, NvGspFifoHostPlan, NvGspFifoRing,
    NvGspFifoScheduler, NvGspFifoSegment, NvGspFifoSegmentBatch, NvGspFifoSegmentPlan,
    NvGspFifoStamp, NvGspFifoStampIo, NvGspFifoStampQueue, NvGspFifoStampReport, NvGspFifoWaitIo,
};
use nv_ffi_mm::mem::{
    NvGspMemAllocPlan, NvGspMemClock, NvGspMemEvictFn, NvGspMemHeap, NvGspMemObject,
    NvGspMemOwners, NvGspMemPair, NvGspMemSavePlan, NvGspMemSaved, NvGspMemStaticConfig,
    NvGspMemUsage,
};
use nv_ffi_mm::va::{
    NvGspVaArena, NvGspVaBackend, NvGspVaRemapEntry, NvGspVaTranslation, NvGspVaWindowPlan,
};

#[allow(non_snake_case)]
pub mod ffi {
    use super::*;

    // The opaque handle types are Rust structs behind pointers.  Their pointee
    // layout is never part of the ABI (only the pointer value crosses), so the
    // `improper_ctypes` lint does not apply to these declarations.
    #[allow(improper_ctypes)]
    unsafe extern "C" {
        // ----- nv_gsp_mem.h (30) --------------------------------------------
        pub fn nv_gsp_mem_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_gsp_mem_function_count() -> i32;
        pub fn nv_gsp_mem_heap_create(out: *mut *mut NvGspMemHeap) -> i32;
        pub fn nv_gsp_mem_heap_destroy(heap: *mut NvGspMemHeap) -> i32;
        pub fn nv_gsp_mem_heap_insert(heap: *mut NvGspMemHeap, phys: u64, bytes: u64) -> i32;
        pub fn nv_gsp_mem_heap_remove(heap: *mut NvGspMemHeap, phys: u64) -> i32;
        pub fn nv_gsp_mem_heap_fit(
            heap: *const NvGspMemHeap,
            start: u64,
            end: u64,
            bytes: u64,
            align: u64,
            out_phys: *mut u64,
        ) -> i32;
        pub fn nv_gsp_mem_heap_dump(
            heap: *const NvGspMemHeap,
            out: *mut NvSpan,
            cap: u32,
            out_count: *mut u32,
        ) -> i32;
        pub fn nv_gsp_mem_plan_alloc(
            requested: u64,
            domain: u32,
            usage: *const NvGspMemUsage,
            cpu_window_end: u64,
            out: *mut NvGspMemAllocPlan,
        ) -> i32;
        pub fn nv_gsp_mem_plan_user_mem(bytes: u64, usage: *const NvGspMemUsage) -> i32;
        pub fn nv_gsp_mem_heap_end(fb_free_limit: u64, out_end: *mut u64) -> i32;
        pub fn nv_gsp_mem_heap_bytes(fb_free_limit: u64, out_bytes: *mut u64) -> i32;
        pub fn nv_gsp_mem_window_end(
            bar1_live: i32,
            bar1_bytes: u64,
            fb_free_limit: u64,
            out_end: *mut u64,
        ) -> i32;
        pub fn nv_gsp_mem_placement_order(
            cpu: i32,
            window: u64,
            heap_end: u64,
            out: *mut NvGspMemPair,
            cap: u32,
            out_count: *mut u32,
        ) -> i32;
        pub fn nv_gsp_mem_handle_for_slot(slot: u32, out_handle: *mut u32) -> i32;
        pub fn nv_gsp_mem_first_free_slot(
            occupied: *const u8,
            count: u32,
            out_slot: *mut u32,
        ) -> i32;
        pub fn nv_gsp_mem_clock_create(out: *mut *mut NvGspMemClock) -> i32;
        pub fn nv_gsp_mem_clock_destroy(clock: *mut NvGspMemClock) -> i32;
        pub fn nv_gsp_mem_clock_tick(clock: *mut NvGspMemClock, out_now: *mut u64) -> i32;
        pub fn nv_gsp_mem_owners_create(out: *mut *mut NvGspMemOwners) -> i32;
        pub fn nv_gsp_mem_owners_destroy(owners: *mut NvGspMemOwners) -> i32;
        pub fn nv_gsp_mem_owner_note(
            owners: *mut NvGspMemOwners,
            owner: u64,
            clock: *mut NvGspMemClock,
        ) -> i32;
        pub fn nv_gsp_mem_owner_stamp(
            owners: *const NvGspMemOwners,
            owner: u64,
            out_stamp: *mut u64,
        ) -> i32;
        pub fn nv_gsp_mem_select_victim(
            objects: *const NvGspMemObject,
            count: u32,
            present_handle: u32,
            requester: u64,
            owners: *const NvGspMemOwners,
            out_slot: *mut u32,
        ) -> i32;
        pub fn nv_gsp_mem_evict_one(
            objects: *mut NvGspMemObject,
            count: u32,
            present_handle: u32,
            requester: u64,
            owners: *const NvGspMemOwners,
            evict: Option<NvGspMemEvictFn>,
            ctx: *mut c_void,
            out_result: *mut u32,
            out_slot: *mut u32,
        ) -> i32;
        pub fn nv_gsp_mem_plan_save(
            objects: *const NvGspMemObject,
            count: u32,
            client_only: i32,
            cap_bytes: u64,
            out: *mut NvGspMemSaved,
            cap: u32,
            out_plan: *mut NvGspMemSavePlan,
        ) -> i32;
        pub fn nv_gsp_mem_clear_saved(objects: *mut NvGspMemObject, count: u32) -> i32;
        pub fn nv_gsp_mem_plan_restore(
            objects: *const NvGspMemObject,
            count: u32,
            out_skipped: *mut u32,
            out_ready: *mut u32,
        ) -> i32;
        pub fn nv_gsp_mem_diagnostic_size(
            requested: u64,
            used: u64,
            slots: u32,
            out_bytes: *mut u64,
        ) -> i32;
        pub fn nv_gsp_mem_diagnostic_bounds(
            config: *const NvGspMemStaticConfig,
            out_start: *mut u64,
            out_end: *mut u64,
        ) -> i32;

        // ----- nv_gsp_va.h (27, one deferred) -------------------------------
        pub fn nv_gsp_va_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_gsp_va_function_count() -> i32;
        pub fn nv_gsp_va_arena_create(out: *mut *mut NvGspVaArena) -> i32;
        pub fn nv_gsp_va_arena_destroy(arena: *mut NvGspVaArena) -> i32;
        pub fn nv_gsp_va_arena_init(
            arena: *mut NvGspVaArena,
            backend: *mut NvGspVaBackend,
            tables_phys: u64,
        ) -> i32;
        pub fn nv_gsp_va_arena_release(arena: *mut NvGspVaArena) -> i32;
        pub fn nv_gsp_va_arena_bind(
            arena: *mut NvGspVaArena,
            backend: *mut NvGspVaBackend,
            va: u64,
            bytes: u64,
            phys: u64,
            flags: u64,
            owner: u16,
        ) -> i32;
        pub fn nv_gsp_va_arena_unbind(
            arena: *mut NvGspVaArena,
            backend: *mut NvGspVaBackend,
            va: u64,
            bytes: u64,
        ) -> i32;
        pub fn nv_gsp_va_arena_unbind_owner(
            arena: *mut NvGspVaArena,
            backend: *mut NvGspVaBackend,
            va: u64,
            bytes: u64,
            owner: u16,
        ) -> i32;
        pub fn nv_gsp_va_arena_owner(
            arena: *const NvGspVaArena,
            va: u64,
            out_owner: *mut u16,
            out_how: *mut u8,
        ) -> i32;
        pub fn nv_gsp_va_arena_stats(
            arena: *const NvGspVaArena,
            out_tables: *mut u64,
            out_lpt_count: *mut u32,
            out_lpt_used: *mut u32,
            out_sparse: *mut u32,
        ) -> i32;
        pub fn nv_gsp_va_arena_lpt_slot(
            arena: *const NvGspVaArena,
            region: u32,
            out_slot: *mut u32,
        ) -> i32;
        pub fn nv_gsp_va_arena_pd0(
            arena: *const NvGspVaArena,
            region: u32,
            out_phys: *mut u64,
        ) -> i32;
        pub fn nv_gsp_va_arena_chunk(
            arena: *const NvGspVaArena,
            chunk: u32,
            out_phys: *mut u64,
        ) -> i32;
        pub fn nv_gsp_va_plan_owner_remap(
            arena: *mut NvGspVaArena,
            backend: *mut NvGspVaBackend,
            owner: u16,
            translation: *const NvGspVaTranslation,
            memory_flags: u64,
            out: *mut NvGspVaRemapEntry,
            cap: u32,
            out_count: *mut u32,
        ) -> i32;
        pub fn nv_gsp_va_apply_remap(
            backend: *mut NvGspVaBackend,
            entries: *const NvGspVaRemapEntry,
            count: u32,
            out_result: *mut u32,
        ) -> i32;
        pub fn nv_gsp_va_region_of(va: u64, out_region: *mut u32) -> i32;
        pub fn nv_gsp_va_entry_index(va: u64, out_index: *mut u32) -> i32;
        pub fn nv_gsp_va_region_va(region: u32, out_va: *mut u64) -> i32;
        pub fn nv_gsp_va_pd0_address(tables: u64, region: u32, out_phys: *mut u64) -> i32;
        pub fn nv_gsp_va_pd1_pde(tables: u64, slot: u32, out_pde: *mut u64) -> i32;
        pub fn nv_gsp_va_pte_address(pte: u64, out_phys: *mut u64) -> i32;
        pub fn nv_gsp_va_vram_window(
            fb_free_limit: u64,
            scratch_offset: u64,
            scratch_try: u64,
            out: *mut NvGspVaWindowPlan,
        ) -> i32;
        pub fn nv_gsp_va_shared_window(
            scratch_offset: u64,
            scratch_try: u64,
            chunks: u32,
            out: *mut NvGspVaWindowPlan,
        ) -> i32;
        pub fn nv_gsp_va_shared_pte(phys: u64, out_pte: *mut u64) -> i32;
        pub fn nv_gsp_va_shared_pde(table: u64, out_pde: *mut u64) -> i32;

        // ----- nv_gsp_fifo.h (31) -------------------------------------------
        pub fn nv_gsp_fifo_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_gsp_fifo_function_count() -> i32;
        pub fn nv_gsp_fifo_entry_encode(
            va: u64,
            dwords: u32,
            flags: u32,
            out_words: *mut u32,
        ) -> i32;
        pub fn nv_gsp_fifo_entry_decode(words: *const u32, out: *mut NvGspFifoGpEntry) -> i32;
        pub fn nv_gsp_fifo_segment_valid(va: u64, dwords: u32, flags: u32) -> i32;
        pub fn nv_gsp_fifo_tail_sem(sem_va: u64, seq: u32, wfi: i32, out_words: *mut u32) -> i32;
        pub fn nv_gsp_fifo_tail_stamp(stamp_va: u64, value: u32, out_words: *mut u32) -> i32;
        pub fn nv_gsp_fifo_tail_segment(
            coherent: i32,
            wfi: i32,
            has_stamp: i32,
            stamp_va: u64,
            stamp_value: u32,
            sem_va: u64,
            seq: u32,
            out_words: *mut u32,
            cap: u32,
            out_count: *mut u32,
        ) -> i32;
        pub fn nv_gsp_fifo_ring_create(
            role: u32,
            pb_bytes: u32,
            pb_va: u64,
            sem_va: u64,
            out: *mut *mut NvGspFifoRing,
        ) -> i32;
        pub fn nv_gsp_fifo_ring_destroy(ring: *mut NvGspFifoRing) -> i32;
        pub fn nv_gsp_fifo_ring_plan_host(
            ring: *mut NvGspFifoRing,
            count_dwords: u32,
            out: *mut NvGspFifoHostPlan,
        ) -> i32;
        pub fn nv_gsp_fifo_ring_begin_host(ring: *mut NvGspFifoRing, out_seq: *mut u32) -> i32;
        pub fn nv_gsp_fifo_ring_commit_host(
            ring: *mut NvGspFifoRing,
            bytes: u32,
            async_: i32,
        ) -> i32;
        pub fn nv_gsp_fifo_ring_build_host(
            ring: *const NvGspFifoRing,
            count_dwords: u32,
            seq: u32,
            out: *mut NvGspFifoHostBatch,
        ) -> i32;
        pub fn nv_gsp_fifo_ring_plan_segments(
            ring: *mut NvGspFifoRing,
            count: u32,
            out: *mut NvGspFifoSegmentPlan,
        ) -> i32;
        pub fn nv_gsp_fifo_ring_commit_segments(
            ring: *mut NvGspFifoRing,
            count: u32,
            coherent: i32,
        ) -> i32;
        pub fn nv_gsp_fifo_ring_build_segments(
            ring: *mut NvGspFifoRing,
            segments: *const NvGspFifoSegment,
            count: u32,
            seq: u32,
            coherent: i32,
            no_wfi: i32,
            has_stamp: i32,
            stamp_va: u64,
            stamp_value: u32,
            out: *mut NvGspFifoSegmentBatch,
        ) -> i32;
        pub fn nv_gsp_fifo_fence_reached(value: u32, seq: u32) -> i32;
        pub fn nv_gsp_fifo_scheduler_create(
            gr: *mut NvGspFifoRing,
            ce: *mut NvGspFifoRing,
            out: *mut *mut NvGspFifoScheduler,
        ) -> i32;
        pub fn nv_gsp_fifo_scheduler_destroy(sched: *mut NvGspFifoScheduler) -> i32;
        pub fn nv_gsp_fifo_scheduler_reset(
            sched: *mut NvGspFifoScheduler,
            gr_persistent: i32,
            ce_persistent: i32,
        ) -> i32;
        pub fn nv_gsp_fifo_scheduler_wait(
            sched: *mut NvGspFifoScheduler,
            engine: u32,
            seq: u32,
            timeout_us: u32,
            io: *const NvGspFifoWaitIo,
            out: *mut NvGspFifoFenceOutcome,
        ) -> i32;
        pub fn nv_gsp_fifo_scheduler_recoveries(
            sched: *mut NvGspFifoScheduler,
            out_engine: *mut u32,
            out_sem: *mut u32,
            out_since_us: *mut u64,
            cap: u32,
            out_count: *mut u32,
        ) -> i32;
        pub fn nv_gsp_fifo_scheduler_sync(
            sched: *mut NvGspFifoScheduler,
            gr: i32,
            ce: i32,
            io: *const NvGspFifoWaitIo,
            out_resynced: *mut u32,
        ) -> i32;
        pub fn nv_gsp_fifo_stamp_queue_create(out: *mut *mut NvGspFifoStampQueue) -> i32;
        pub fn nv_gsp_fifo_stamp_queue_destroy(queue: *mut NvGspFifoStampQueue) -> i32;
        pub fn nv_gsp_fifo_stamp_push(
            queue: *mut NvGspFifoStampQueue,
            stamp: *const NvGspFifoStamp,
        ) -> i32;
        pub fn nv_gsp_fifo_stamp_entry(
            queue: *const NvGspFifoStampQueue,
            index: u32,
            out: *mut NvGspFifoStamp,
        ) -> i32;
        pub fn nv_gsp_fifo_stamp_reset(queue: *mut NvGspFifoStampQueue) -> i32;
        pub fn nv_gsp_fifo_stamp_advance(
            queue: *mut NvGspFifoStampQueue,
            enabled: i32,
            io: *const NvGspFifoStampIo,
            out: *mut NvGspFifoStampReport,
        ) -> i32;
        pub fn nv_gsp_fifo_stamp_mode(
            stamp_present: i32,
            engine_is_gr: i32,
            any_client_channel: i32,
            queue_len: u32,
            out_mode: *mut u32,
        ) -> i32;
    }
}

macro_rules! sym {
    ($name:ident) => {
        (stringify!($name), ffi::$name as *const () as usize)
    };
}

/// Every export, by the exact symbol name from the headers.
pub fn exported_symbols() -> Vec<(&'static str, usize)> {
    vec![
        // mem (30)
        sym!(nv_gsp_mem_abi_info),
        sym!(nv_gsp_mem_function_count),
        sym!(nv_gsp_mem_heap_create),
        sym!(nv_gsp_mem_heap_destroy),
        sym!(nv_gsp_mem_heap_insert),
        sym!(nv_gsp_mem_heap_remove),
        sym!(nv_gsp_mem_heap_fit),
        sym!(nv_gsp_mem_heap_dump),
        sym!(nv_gsp_mem_plan_alloc),
        sym!(nv_gsp_mem_plan_user_mem),
        sym!(nv_gsp_mem_heap_end),
        sym!(nv_gsp_mem_heap_bytes),
        sym!(nv_gsp_mem_window_end),
        sym!(nv_gsp_mem_placement_order),
        sym!(nv_gsp_mem_handle_for_slot),
        sym!(nv_gsp_mem_first_free_slot),
        sym!(nv_gsp_mem_clock_create),
        sym!(nv_gsp_mem_clock_destroy),
        sym!(nv_gsp_mem_clock_tick),
        sym!(nv_gsp_mem_owners_create),
        sym!(nv_gsp_mem_owners_destroy),
        sym!(nv_gsp_mem_owner_note),
        sym!(nv_gsp_mem_owner_stamp),
        sym!(nv_gsp_mem_select_victim),
        sym!(nv_gsp_mem_evict_one),
        sym!(nv_gsp_mem_plan_save),
        sym!(nv_gsp_mem_clear_saved),
        sym!(nv_gsp_mem_plan_restore),
        sym!(nv_gsp_mem_diagnostic_size),
        sym!(nv_gsp_mem_diagnostic_bounds),
        // va (26, `nv_gsp_va_owns_range` is deferred)
        sym!(nv_gsp_va_abi_info),
        sym!(nv_gsp_va_function_count),
        sym!(nv_gsp_va_arena_create),
        sym!(nv_gsp_va_arena_destroy),
        sym!(nv_gsp_va_arena_init),
        sym!(nv_gsp_va_arena_release),
        sym!(nv_gsp_va_arena_bind),
        sym!(nv_gsp_va_arena_unbind),
        sym!(nv_gsp_va_arena_unbind_owner),
        sym!(nv_gsp_va_arena_owner),
        sym!(nv_gsp_va_arena_stats),
        sym!(nv_gsp_va_arena_lpt_slot),
        sym!(nv_gsp_va_arena_pd0),
        sym!(nv_gsp_va_arena_chunk),
        sym!(nv_gsp_va_plan_owner_remap),
        sym!(nv_gsp_va_apply_remap),
        sym!(nv_gsp_va_region_of),
        sym!(nv_gsp_va_entry_index),
        sym!(nv_gsp_va_region_va),
        sym!(nv_gsp_va_pd0_address),
        sym!(nv_gsp_va_pd1_pde),
        sym!(nv_gsp_va_pte_address),
        sym!(nv_gsp_va_vram_window),
        sym!(nv_gsp_va_shared_window),
        sym!(nv_gsp_va_shared_pte),
        sym!(nv_gsp_va_shared_pde),
        // fifo (31)
        sym!(nv_gsp_fifo_abi_info),
        sym!(nv_gsp_fifo_function_count),
        sym!(nv_gsp_fifo_entry_encode),
        sym!(nv_gsp_fifo_entry_decode),
        sym!(nv_gsp_fifo_segment_valid),
        sym!(nv_gsp_fifo_tail_sem),
        sym!(nv_gsp_fifo_tail_stamp),
        sym!(nv_gsp_fifo_tail_segment),
        sym!(nv_gsp_fifo_ring_create),
        sym!(nv_gsp_fifo_ring_destroy),
        sym!(nv_gsp_fifo_ring_plan_host),
        sym!(nv_gsp_fifo_ring_begin_host),
        sym!(nv_gsp_fifo_ring_commit_host),
        sym!(nv_gsp_fifo_ring_build_host),
        sym!(nv_gsp_fifo_ring_plan_segments),
        sym!(nv_gsp_fifo_ring_commit_segments),
        sym!(nv_gsp_fifo_ring_build_segments),
        sym!(nv_gsp_fifo_fence_reached),
        sym!(nv_gsp_fifo_scheduler_create),
        sym!(nv_gsp_fifo_scheduler_destroy),
        sym!(nv_gsp_fifo_scheduler_reset),
        sym!(nv_gsp_fifo_scheduler_wait),
        sym!(nv_gsp_fifo_scheduler_recoveries),
        sym!(nv_gsp_fifo_scheduler_sync),
        sym!(nv_gsp_fifo_stamp_queue_create),
        sym!(nv_gsp_fifo_stamp_queue_destroy),
        sym!(nv_gsp_fifo_stamp_push),
        sym!(nv_gsp_fifo_stamp_entry),
        sym!(nv_gsp_fifo_stamp_reset),
        sym!(nv_gsp_fifo_stamp_advance),
        sym!(nv_gsp_fifo_stamp_mode),
    ]
}

/// An `nv_abi` header sized for an output/input struct `T`.
pub fn abi_for<T>() -> NvAbi {
    NvAbi {
        size: core::mem::size_of::<T>() as u32,
        abi_version: 0,
        flags: 0,
        crate_id: 0,
        crate_version: 0,
    }
}

/// An `nv_abi` header of the wrong (too small) size.
pub fn short_abi() -> NvAbi {
    NvAbi {
        size: 8,
        abi_version: 0,
        flags: 0,
        crate_id: 0,
        crate_version: 0,
    }
}

/// `nv_gsp_mem_object` with the header pre-filled.
pub fn mem_object(owner: u64, bytes: u64, client: u32, stamp: u64) -> NvGspMemObject {
    NvGspMemObject {
        hdr: abi_for::<NvGspMemObject>(),
        owner,
        bytes,
        domain: 0,
        client,
        cpu: 0,
        presented: 0,
        saved_chunks: u32::MAX,
        reserved: 0,
        stamp,
    }
}
