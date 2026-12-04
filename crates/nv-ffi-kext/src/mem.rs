//! `nv_gsp_mem.h`: all 30 declarations, allocator-free.
//!
//! The crate's policy functions are called directly wherever the C ABI can
//! express their arguments. The three opaque handles are static instances
//! (`NV_GSP_MEM_HEAP_CAP` is fixed at 512 by this header, and the driver has
//! one heap, one use clock and one owner-use table), so `create` never
//! allocates; see `static_cell`.
//!
//! Three entry points (`select_victim`, `evict_one`, `plan_save`) walk the
//! caller's `nv_gsp_mem_object[]`. They cannot borrow it as `VramObject[]`
//! (different layout, 65534 entries), so they reproduce the crate loops over
//! the C array; the tests in this module compare them with the crate
//! implementations on the same inputs.

use core::mem::size_of;

use nvgsp_mem::{
    ALLOC_ALIGNMENT, ClientUsage, EvictionClock, GmcFbRegion, GmcStaticConfig, HEAP_BASE,
    MAX_OBJECTS, OwnerId, OwnerUseTable, VramHeap, diagnostic_vram_bounds_615,
    diagnostic_vram_size_615, evict_chunks, heap_bytes, heap_end, plan_alloc, plan_user_mem,
    vram_cpu_window_end,
};

use crate::abi::{
    NV_CRATE_GSP_MEM, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_FULL, NV_ERR_NO_MEMORY,
    NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND, NV_ERR_NOT_READY, NV_ERR_RANGE, NV_ERR_STATE,
    NV_ERR_UNSUPPORTED, NV_OK, NvAbi, NvSpan, hdr_for, out_covers,
};
use crate::static_cell::StaticCell;

// ---------------------------------------------------------------------------
// ABI mirrors
// ---------------------------------------------------------------------------

/// `NV_GSP_MEM_HEAP_CAP`: the capacity is part of the Rust type, so this ABI
/// fixes it at 512 (largest free-range count the kext can produce).
const HEAP_CAP: usize = 512;

/// `0xFFFFFFFF` in `nv_gsp_mem_object.saved_chunks` means "no copy".
const SAVED_NONE: u32 = u32::MAX;

/// `nv_gsp_mem_domain` values (literal header enum: 0 VRAM, 1 SYS, 2 WIRED).
///
/// Note the header's own inconsistency: `plan_alloc`'s `domain` argument 2
/// means *CPU-window VRAM* (stored as domain 0 plus `cpu`), while the enum
/// assigns 2 to wired memory. The two entry points are documented separately
/// below; `plan_alloc` passes its argument straight to the crate, which is
/// what the header text describes.
const DOMAIN_VRAM: u32 = 0;

/// `nv_gsp_mem_object`: policy view of one `GpuMem` slot.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspMemObject {
    pub hdr: NvAbi,
    /// 0 = none (`OwnerId::NONE`).
    pub owner: u64,
    pub bytes: u64,
    pub domain: u32,
    /// Allocated through the user `memAlloc` path.
    pub client: u32,
    /// Inside the BAR1 window (domain 2 in `memAllocLocked`).
    pub cpu: u32,
    pub presented: u32,
    /// `0xFFFFFFFF` = none.
    pub saved_chunks: u32,
    pub reserved: u32,
    pub stamp: u64,
}

/// `nv_gsp_mem_usage`: `ClientUsage`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspMemUsage {
    pub object_count: u32,
    pub reserved: u32,
    pub vram_bytes: u64,
    pub sys_bytes: u64,
    pub wired_bytes: u64,
}

/// `nv_gsp_mem_alloc_plan`: `AllocPlan`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspMemAllocPlan {
    pub hdr: NvAbi,
    pub aligned_bytes: u64,
    pub chunks: u32,
    /// `StoredDomain`: 0 = VRAM, 1 = SYS.
    pub domain: u32,
    /// Domain 2 request: the object must sit inside the CPU window.
    pub cpu: u32,
    pub reserved: u32,
}

/// `nv_gsp_mem_saved`: one object selected by `plan_save`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspMemSaved {
    pub index: u32,
    pub chunks: u32,
}

/// `nv_gsp_mem_save_plan`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspMemSavePlan {
    pub hdr: NvAbi,
    /// Entries written to the caller's array (<= `cap`).
    pub count: u32,
    pub reserved: u32,
    pub total_bytes: u64,
}

/// `nv_gsp_mem_fb_region`: `GmcFbRegion`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspMemFbRegion {
    pub base: u64,
    pub limit: u64,
    pub reserved: u64,
    pub performance: u32,
    pub flags: u32,
    pub tag: u32,
    pub seen: u32,
}

/// `nv_gsp_mem_static_config`: the `GmcStaticConfig` subset the bounds rule
/// reads.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspMemStaticConfig {
    pub hdr: NvAbi,
    pub fb_bytes: u64,
    pub region_count: u32,
    pub reserved: u32,
    pub regions: [NvGspMemFbRegion; 16],
}

/// `nv_gsp_mem_pair`: a `(start, end)` placement candidate.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspMemPair {
    pub start: u64,
    pub end: u64,
}

/// `struct nv_gsp_mem_heap` (opaque).
#[repr(C)]
pub struct NvGspMemHeap {
    _private: [u8; 0],
}

/// `struct nv_gsp_mem_clock` (opaque).
#[repr(C)]
pub struct NvGspMemClock {
    _private: [u8; 0],
}

/// `struct nv_gsp_mem_owners` (opaque).
#[repr(C)]
pub struct NvGspMemOwners {
    _private: [u8; 0],
}

/// `nv_gsp_mem_evict_fn`: performs the hardware move, non-zero on success.
pub type NvGspMemEvictFn = extern "C" fn(ctx: *mut core::ffi::c_void, slot: u32) -> i32;

const _: () = assert!(size_of::<NvGspMemObject>() == 64);
const _: () = assert!(size_of::<NvGspMemUsage>() == 32);
const _: () = assert!(size_of::<NvGspMemAllocPlan>() == 40);
const _: () = assert!(size_of::<NvGspMemSaved>() == 8);
const _: () = assert!(size_of::<NvGspMemSavePlan>() == 32);
const _: () = assert!(size_of::<NvGspMemFbRegion>() == 40);
const _: () = assert!(size_of::<NvGspMemStaticConfig>() == 672);
const _: () = assert!(size_of::<NvGspMemPair>() == 16);

// ---------------------------------------------------------------------------
// Static handles
// ---------------------------------------------------------------------------

struct MemState {
    heap: StaticCell<VramHeap<HEAP_CAP>>,
    clock: StaticCell<EvictionClock>,
    owners: StaticCell<OwnerUseTable>,
}

static MEM: MemState = MemState {
    heap: StaticCell::new(),
    clock: StaticCell::new(),
    owners: StaticCell::new(),
};

fn heap_handle() -> *mut NvGspMemHeap {
    MEM.heap.handle().cast::<NvGspMemHeap>()
}

fn clock_handle() -> *mut NvGspMemClock {
    MEM.clock.handle().cast::<NvGspMemClock>()
}

fn owners_handle() -> *mut NvGspMemOwners {
    MEM.owners.handle().cast::<NvGspMemOwners>()
}

fn is_heap(handle: *const NvGspMemHeap) -> bool {
    MEM.heap.is_handle(handle.cast())
}

fn is_clock(handle: *const NvGspMemClock) -> bool {
    MEM.clock.is_handle(handle.cast())
}

fn is_owners(handle: *const NvGspMemOwners) -> bool {
    MEM.owners.is_handle(handle.cast())
}

/// Reject a null `hdr` before reading it, and a declared size smaller than
/// the output struct this build writes.
macro_rules! require_out {
    ($out:expr, $ty:ty) => {{
        if $out.is_null() {
            return NV_ERR_BAD_ARGUMENT;
        }
        if !unsafe { out_covers::<$ty>($out.cast::<NvAbi>()) } {
            return NV_ERR_ABI;
        }
    }};
}

// ---------------------------------------------------------------------------
// ABI / count
// ---------------------------------------------------------------------------

/// `nv_gsp_mem_abi_info`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_abi_info(out: *mut NvAbi) -> i32 {
    // SAFETY: forwarded caller contract.
    unsafe { crate::abi::abi_info(out, NV_CRATE_GSP_MEM) }
}

/// Declarations in `nv_gsp_mem.h` implemented by this build.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_function_count() -> i32 {
    30
}

// ---------------------------------------------------------------------------
// VramHeap<512>
// ---------------------------------------------------------------------------

/// `VramHeap::new()`/`clear()`. The handle is the one static heap; a second
/// call resets it.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_create(out: *mut *mut NvGspMemHeap) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // All-zero is the empty `VramHeap`: `count == 0` and every `VramRange` is
    // `{0, 0}`. Avoiding `VramHeap::new()` keeps an 8 KiB temporary off the
    // 16 KiB kernel stack. `tests::zeroed_heap_matches_new` pins the invariant.
    MEM.heap.create_zeroed();
    // SAFETY: `out` is non-null and writable.
    unsafe { *out = heap_handle() };
    NV_OK
}

/// `VramHeap::clear()` and release the handle. Idempotent.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_destroy(heap: *mut NvGspMemHeap) -> i32 {
    if !is_heap(heap) {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.heap.destroy();
    NV_OK
}

/// `VramHeap::insert()`.
///
/// `NV_ERR_BAD_ARGUMENT` zero length, `NV_ERR_FULL` heap full, `NV_ERR_RANGE`
/// wrapping range, `NV_ERR_STATE` overlap.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_insert(heap: *mut NvGspMemHeap, phys: u64, bytes: u64) -> i32 {
    if !is_heap(heap) {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.heap
        .with_mut(|h| {
            if bytes == 0 {
                return NV_ERR_BAD_ARGUMENT;
            }
            if h.count() == h.capacity() {
                return NV_ERR_FULL;
            }
            if phys.checked_add(bytes).is_none() {
                return NV_ERR_RANGE;
            }
            if h.insert(phys, bytes) {
                NV_OK
            } else {
                NV_ERR_STATE
            }
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `VramHeap::remove()`: remove the range that starts at `phys`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_remove(heap: *mut NvGspMemHeap, phys: u64) -> i32 {
    if !is_heap(heap) {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.heap
        .with_mut(|h| {
            if h.remove(phys) {
                NV_OK
            } else {
                NV_ERR_NOT_FOUND
            }
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `VramHeap::fit()`: lowest 2 MiB-aligned free start in `[start, end)`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_fit(
    heap: *const NvGspMemHeap,
    start: u64,
    end: u64,
    bytes: u64,
    align: u64,
    out_phys: *mut u64,
) -> i32 {
    if !is_heap(heap) || out_phys.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if align == 0 || (align & (align - 1)) != 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.heap
        .with(|h| match h.fit(start, end, bytes, align) {
            Some(phys) => {
                // SAFETY: non-null caller output.
                unsafe { *out_phys = phys };
                NV_OK
            }
            None => NV_ERR_NO_SPACE,
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `VramHeap::ranges()` copied into the caller's array.
///
/// Returns the total range count (which may exceed `cap`); `*out_count`
/// receives the number written.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_dump(
    heap: *const NvGspMemHeap,
    out: *mut NvSpan,
    cap: u32,
    out_count: *mut u32,
) -> i32 {
    if !is_heap(heap) || out_count.is_null() || (cap != 0 && out.is_null()) {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.heap
        .with(|h| {
            let ranges = h.ranges();
            let written = ranges.len().min(cap as usize);
            for (i, range) in ranges.iter().take(written).enumerate() {
                // SAFETY: `out` has `cap` writable entries and `i < cap`.
                unsafe {
                    out.add(i).write(NvSpan {
                        addr: range.phys,
                        bytes: range.bytes,
                    });
                }
            }
            // SAFETY: non-null caller output.
            unsafe { *out_count = written as u32 };
            ranges.len() as i32
        })
        .unwrap_or(NV_ERR_STATE)
}

// ---------------------------------------------------------------------------
// Quotas and heap geometry
// ---------------------------------------------------------------------------

/// `plan_alloc()`: argument limits, 2 MiB rounding, per-client quotas and the
/// domain-2 CPU-window requirement.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_plan_alloc(
    requested: u64,
    domain: u32,
    usage: *const NvGspMemUsage,
    cpu_window_end: u64,
    out: *mut NvGspMemAllocPlan,
) -> i32 {
    if usage.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    require_out!(out, NvGspMemAllocPlan);
    // SAFETY: non-null caller input of a frozen value type.
    let usage = unsafe { &*usage };
    let usage = ClientUsage {
        object_count: usage.object_count,
        vram_bytes: usage.vram_bytes,
        sys_bytes: usage.sys_bytes,
        wired_bytes: usage.wired_bytes,
    };
    match plan_alloc(requested, domain, &usage, cpu_window_end) {
        Ok(plan) => {
            // SAFETY: size checked above; `out` is writable.
            unsafe {
                out.write(NvGspMemAllocPlan {
                    hdr: hdr_for::<NvGspMemAllocPlan>(NV_CRATE_GSP_MEM),
                    aligned_bytes: plan.aligned_bytes,
                    chunks: plan.chunks,
                    domain: match plan.domain {
                        nvgsp_mem::StoredDomain::Vram => 0,
                        nvgsp_mem::StoredDomain::Sys => 1,
                    },
                    cpu: plan.cpu as u32,
                    reserved: 0,
                });
            }
            NV_OK
        }
        Err(nvgsp_mem::AllocError::BadArgument) => NV_ERR_BAD_ARGUMENT,
        Err(nvgsp_mem::AllocError::NoResources) => NV_ERR_NO_MEMORY,
        Err(nvgsp_mem::AllocError::Unsupported) => NV_ERR_UNSUPPORTED,
    }
}

/// `plan_user_mem()`: domain-3 wired pages, 4 KiB aligned.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_plan_user_mem(bytes: u64, usage: *const NvGspMemUsage) -> i32 {
    if usage.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null caller input of a frozen value type.
    let usage = unsafe { &*usage };
    let usage = ClientUsage {
        object_count: usage.object_count,
        vram_bytes: usage.vram_bytes,
        sys_bytes: usage.sys_bytes,
        wired_bytes: usage.wired_bytes,
    };
    match plan_user_mem(bytes, &usage) {
        Ok(()) => NV_OK,
        Err(nvgsp_mem::AllocError::BadArgument) => NV_ERR_BAD_ARGUMENT,
        Err(nvgsp_mem::AllocError::NoResources) => NV_ERR_NO_MEMORY,
        Err(nvgsp_mem::AllocError::Unsupported) => NV_ERR_UNSUPPORTED,
    }
}

/// `heap_end()`: `((fb_free_limit + 1) & ~0x1fffff) - 64 MiB`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_end(fb_free_limit: u64, out_end: *mut u64) -> i32 {
    if out_end.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match heap_end(fb_free_limit) {
        Some(end) => {
            // SAFETY: non-null caller output.
            unsafe { *out_end = end };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `heap_bytes()`: `heap_end - 1 GiB`, zero when not positive.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_bytes(fb_free_limit: u64, out_bytes: *mut u64) -> i32 {
    if out_bytes.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null caller output.
    unsafe { *out_bytes = heap_bytes(fb_free_limit) };
    NV_OK
}

/// `vram_cpu_window_end()`: 0 when BAR1 is not live or does not reach 1 GiB.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_window_end(
    bar1_live: i32,
    bar1_bytes: u64,
    fb_free_limit: u64,
    out_end: *mut u64,
) -> i32 {
    if out_end.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null caller output.
    unsafe { *out_end = vram_cpu_window_end(bar1_live != 0, bar1_bytes, fb_free_limit) };
    NV_OK
}

/// `placement_order()`: `(start, end)` pairs, at most two.
///
/// Returns the total pair count; `*out_count` receives the number written
/// (<= `cap`). The crate's `Vec` is not used.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_placement_order(
    cpu: i32,
    window: u64,
    heap_end_arg: u64,
    out: *mut NvGspMemPair,
    cap: u32,
    out_count: *mut u32,
) -> i32 {
    if out_count.is_null() || (cap != 0 && out.is_null()) {
        return NV_ERR_BAD_ARGUMENT;
    }
    let mut pairs = [(0u64, 0u64); 2];
    let mut total = 0usize;
    if cpu != 0 {
        if window > HEAP_BASE {
            pairs[total] = (HEAP_BASE, window);
            total += 1;
        }
    } else {
        if window > 0 {
            pairs[total] = (window, heap_end_arg);
            total += 1;
        }
        pairs[total] = (HEAP_BASE, heap_end_arg);
        total += 1;
    }
    let written = total.min(cap as usize);
    for (i, (start, end)) in pairs.iter().take(written).enumerate() {
        // SAFETY: `out` has `cap` writable entries and `i < cap`.
        unsafe {
            out.add(i).write(NvGspMemPair {
                start: *start,
                end: *end,
            });
        }
    }
    // SAFETY: non-null caller output.
    unsafe { *out_count = written as u32 };
    total as i32
}

/// `handle_for_slot()`: `slot + 1`, `NV_ERR_RANGE` at/above `kMaxMem`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_handle_for_slot(slot: u32, out_handle: *mut u32) -> i32 {
    if out_handle.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match nvgsp_mem::handle_for_slot(slot as usize) {
        Some(handle) => {
            // SAFETY: non-null caller output.
            unsafe { *out_handle = handle };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `first_free_slot()`: first `occupied[i] == 0`.
///
/// Built directly on the byte array; the crate takes `&[bool]`, and reusing
/// arbitrary `u8` as `bool` would be undefined behaviour.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_first_free_slot(
    occupied: *const u8,
    count: u32,
    out_slot: *mut u32,
) -> i32 {
    if out_slot.is_null() || (count != 0 && occupied.is_null()) {
        return NV_ERR_BAD_ARGUMENT;
    }
    for i in 0..count as usize {
        // SAFETY: `occupied` has `count` readable entries.
        if unsafe { *occupied.add(i) } == 0 {
            // SAFETY: non-null caller output.
            unsafe { *out_slot = i as u32 };
            return NV_OK;
        }
    }
    NV_ERR_FULL
}

// ---------------------------------------------------------------------------
// Eviction clock and owner-use table
// ---------------------------------------------------------------------------

/// `EvictionClock::new()`. One static instance.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_clock_create(out: *mut *mut NvGspMemClock) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.clock.create(EvictionClock::new());
    // SAFETY: non-null caller output.
    unsafe { *out = clock_handle() };
    NV_OK
}

/// Drop the clock handle. Idempotent.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_clock_destroy(clock: *mut NvGspMemClock) -> i32 {
    if !is_clock(clock) {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.clock.destroy();
    NV_OK
}

/// `EvictionClock::tick()`: increments and returns the new value.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_clock_tick(clock: *mut NvGspMemClock, out_now: *mut u64) -> i32 {
    if !is_clock(clock) || out_now.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.clock
        .with_mut(|c| {
            let now = c.tick();
            // SAFETY: non-null caller output.
            unsafe { *out_now = now };
            NV_OK
        })
        .unwrap_or(NV_ERR_STATE)
}

/// `OwnerUseTable::new()`. One static instance.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_owners_create(out: *mut *mut NvGspMemOwners) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.owners.create(OwnerUseTable::new());
    // SAFETY: non-null caller output.
    unsafe { *out = owners_handle() };
    NV_OK
}

/// Drop the owner-use table. Idempotent.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_owners_destroy(owners: *mut NvGspMemOwners) -> i32 {
    if !is_owners(owners) {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.owners.destroy();
    NV_OK
}

/// `OwnerUseTable::note_use()` with the static clock.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_owner_note(
    owners: *mut NvGspMemOwners,
    owner: u64,
    clock: *mut NvGspMemClock,
) -> i32 {
    if !is_owners(owners) || !is_clock(clock) {
        return NV_ERR_BAD_ARGUMENT;
    }
    let (Some(table), Some(clock)) = (
        MEM.owners.with_mut(|t| t as *mut OwnerUseTable),
        MEM.clock.with_mut(|c| c as *mut EvictionClock),
    ) else {
        return NV_ERR_STATE;
    };
    // SAFETY: both handles are live and no borrow escapes this call; the
    // table and the clock are distinct statics (module contract).
    unsafe {
        (*table).note_use(OwnerId(owner), &mut *clock);
    }
    NV_OK
}

/// `OwnerUseTable::stamp()`: 0 when the owner was never noted.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_owner_stamp(
    owners: *const NvGspMemOwners,
    owner: u64,
    out_stamp: *mut u64,
) -> i32 {
    if !is_owners(owners) || out_stamp.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    MEM.owners
        .with(|table| {
            // SAFETY: non-null caller output.
            unsafe { *out_stamp = table.stamp(OwnerId(owner)) };
            NV_OK
        })
        .unwrap_or(NV_ERR_STATE)
}

// ---------------------------------------------------------------------------
// Eviction policy over `nv_gsp_mem_object[]`
// ---------------------------------------------------------------------------

unsafe fn object_at(objects: *const NvGspMemObject, index: usize) -> &'static NvGspMemObject {
    // SAFETY: caller guarantees `count` entries; `index < count`.
    unsafe { &*objects.add(index) }
}

/// Mirrors `VramObject::is_evictable` on the C struct.
fn object_is_evictable(object: &NvGspMemObject, slot: usize, present_handle: u32) -> bool {
    object.owner != 0
        && object.client != 0
        && object.domain == DOMAIN_VRAM
        && object.cpu == 0
        && object.presented == 0
        && object.saved_chunks == SAVED_NONE
        && present_handle != slot as u32 + 1
}

/// Mirrors `nvgsp_mem::select_victim` over the C array.
unsafe fn victim_index(
    objects: *const NvGspMemObject,
    count: u32,
    present_handle: u32,
    requester: u64,
    table: &OwnerUseTable,
) -> Option<usize> {
    let mut best: Option<usize> = None;
    let mut best_owner_stamp = 0u64;
    let mut best_mine = true;
    for i in 0..count as usize {
        // SAFETY: `i < count`, and every entry was header-checked by the caller.
        let object = unsafe { object_at(objects, i) };
        if !object_is_evictable(object, i, present_handle) {
            continue;
        }
        let mine = object.owner == requester;
        let owner_stamp = table.stamp(OwnerId(object.owner));
        if let Some(best_index) = best {
            if mine != best_mine {
                if mine {
                    continue;
                }
            } else {
                let better = if owner_stamp != best_owner_stamp {
                    owner_stamp < best_owner_stamp
                } else {
                    // SAFETY: `best_index < count`.
                    object.stamp < unsafe { object_at(objects, best_index) }.stamp
                };
                if !better {
                    continue;
                }
            }
        }
        best = Some(i);
        best_owner_stamp = owner_stamp;
        best_mine = mine;
    }
    best
}

/// `select_victim()`: slot index on success, `NV_ERR_NOT_FOUND` otherwise.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_select_victim(
    objects: *const NvGspMemObject,
    count: u32,
    present_handle: u32,
    requester: u64,
    owners: *const NvGspMemOwners,
    out_slot: *mut u32,
) -> i32 {
    if !is_owners(owners) || out_slot.is_null() || (count != 0 && objects.is_null()) {
        return NV_ERR_BAD_ARGUMENT;
    }
    if count > MAX_OBJECTS {
        return NV_ERR_RANGE;
    }
    for i in 0..count as usize {
        // SAFETY: `i < count`.
        if !unsafe { out_covers::<NvGspMemObject>(&(*objects.add(i)).hdr) } {
            return NV_ERR_ABI;
        }
    }
    let Some(slot) = MEM
        .owners
        .with(|table| {
            // SAFETY: entries validated above.
            unsafe { victim_index(objects, count, present_handle, requester, table) }
        })
        .flatten()
    else {
        return NV_ERR_NOT_FOUND;
    };
    // SAFETY: non-null caller output.
    unsafe { *out_slot = slot as u32 };
    slot as i32
}

/// `evict_one()`: selects a victim, calls the shim's move callback and clears
/// `client` on failure.
///
/// Returns `NV_ERR_NOT_FOUND` with `*out_result = 0` when there is no
/// candidate, `NV_OK` with `*out_result` 1 (evicted) or 2 (failed) otherwise.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_evict_one(
    objects: *mut NvGspMemObject,
    count: u32,
    present_handle: u32,
    requester: u64,
    owners: *const NvGspMemOwners,
    evict: Option<NvGspMemEvictFn>,
    ctx: *mut core::ffi::c_void,
    out_result: *mut u32,
    out_slot: *mut u32,
) -> i32 {
    if !is_owners(owners) || out_result.is_null() || out_slot.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if count != 0 && objects.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if count > MAX_OBJECTS {
        return NV_ERR_RANGE;
    }
    let Some(evict) = evict else {
        return NV_ERR_BAD_ARGUMENT;
    };
    for i in 0..count as usize {
        // SAFETY: `i < count`.
        if !unsafe { out_covers::<NvGspMemObject>(&(*objects.add(i)).hdr) } {
            return NV_ERR_ABI;
        }
    }
    let selected = MEM
        .owners
        .with(|table| {
            // SAFETY: entries validated above.
            unsafe { victim_index(objects, count, present_handle, requester, table) }
        })
        .flatten();
    let Some(slot) = selected else {
        // SAFETY: non-null caller outputs.
        unsafe { *out_result = 0 };
        return NV_ERR_NOT_FOUND;
    };
    // SAFETY: slot < count; the callback performs only the hardware move.
    let moved = evict(ctx, slot as u32) != 0;
    if !moved {
        // SAFETY: `slot < count`; never pick this object again.
        unsafe { (*objects.add(slot)).client = 0 };
    }
    // SAFETY: non-null caller outputs.
    unsafe {
        *out_slot = slot as u32;
        *out_result = if moved { 1 } else { 2 };
    }
    NV_OK
}

// ---------------------------------------------------------------------------
// S3 save / restore bookkeeping
// ---------------------------------------------------------------------------

/// `plan_save()`: selection order and 4 GiB cap, written into the caller's
/// array. Returns the total number selected (may exceed `cap`).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_plan_save(
    objects: *const NvGspMemObject,
    count: u32,
    client_only: i32,
    cap_bytes: u64,
    out: *mut NvGspMemSaved,
    cap: u32,
    out_plan: *mut NvGspMemSavePlan,
) -> i32 {
    if (count != 0 && objects.is_null()) || out_plan.is_null() || (cap != 0 && out.is_null()) {
        return NV_ERR_BAD_ARGUMENT;
    }
    if count > MAX_OBJECTS {
        return NV_ERR_RANGE;
    }
    require_out!(out_plan, NvGspMemSavePlan);

    let client_only = client_only != 0;
    let mut total = 0u64;
    let mut needed = 0u32;
    for i in 0..count as usize {
        // SAFETY: `i < count`.
        let object = unsafe { object_at(objects, i) };
        if !unsafe { out_covers::<NvGspMemObject>(&object.hdr) } {
            return NV_ERR_ABI;
        }
        let taken = object.owner != 0
            && object.domain == DOMAIN_VRAM
            && (!client_only || object.client != 0);
        if !taken {
            continue;
        }
        if evict_chunks(object.bytes).is_none() {
            return NV_ERR_BAD_ARGUMENT;
        }
        total = match total.checked_add(object.bytes) {
            Some(total) => total,
            None => return NV_ERR_NO_SPACE,
        };
        needed += 1;
    }
    if total > cap_bytes {
        return NV_ERR_NO_SPACE;
    }
    let mut written = 0u32;
    if cap != 0 {
        for i in 0..count as usize {
            // SAFETY: `i < count`.
            let object = unsafe { object_at(objects, i) };
            let taken = object.owner != 0
                && object.domain == DOMAIN_VRAM
                && (!client_only || object.client != 0);
            if !taken {
                continue;
            }
            if written == cap {
                break;
            }
            // SAFETY: `evict_chunks` succeeded in the first pass; `written < cap`.
            let chunks = unsafe { evict_chunks(object.bytes).unwrap_unchecked() };
            unsafe {
                out.add(written as usize).write(NvGspMemSaved {
                    index: i as u32,
                    chunks,
                });
            }
            written += 1;
        }
    }
    // SAFETY: size checked by `require_out!`.
    unsafe {
        out_plan.write(NvGspMemSavePlan {
            hdr: hdr_for::<NvGspMemSavePlan>(NV_CRATE_GSP_MEM),
            count: written,
            reserved: 0,
            total_bytes: total,
        });
    }
    needed as i32
}

/// `clear_saved()`: drop every S3 copy record.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_clear_saved(objects: *mut NvGspMemObject, count: u32) -> i32 {
    if count != 0 && objects.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if count > MAX_OBJECTS {
        return NV_ERR_RANGE;
    }
    for i in 0..count as usize {
        // SAFETY: `i < count`.
        let object = unsafe { &mut *objects.add(i) };
        if !unsafe { out_covers::<NvGspMemObject>(&object.hdr) } {
            return NV_ERR_ABI;
        }
        object.saved_chunks = SAVED_NONE;
    }
    NV_OK
}

/// `plan_restore()`: counts live domain-0 objects with and without a matching
/// S3 copy. `NV_ERR_NOT_READY` when any live object has no usable copy.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_plan_restore(
    objects: *const NvGspMemObject,
    count: u32,
    out_skipped: *mut u32,
    out_ready: *mut u32,
) -> i32 {
    if count != 0 && objects.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if count > MAX_OBJECTS {
        return NV_ERR_RANGE;
    }
    let mut ready = 0u32;
    let mut skipped = 0u32;
    for i in 0..count as usize {
        // SAFETY: `i < count`.
        let object = unsafe { object_at(objects, i) };
        if !unsafe { out_covers::<NvGspMemObject>(&object.hdr) } {
            return NV_ERR_ABI;
        }
        if object.owner == 0 || object.domain != DOMAIN_VRAM {
            continue;
        }
        let have_copy = object.saved_chunks != SAVED_NONE
            && evict_chunks(object.bytes) == Some(object.saved_chunks);
        if have_copy {
            ready += 1;
        } else {
            skipped += 1;
        }
    }
    if !out_skipped.is_null() {
        // SAFETY: non-null caller output.
        unsafe { *out_skipped = skipped };
    }
    if !out_ready.is_null() {
        // SAFETY: non-null caller output.
        unsafe { *out_ready = ready };
    }
    if skipped == 0 {
        NV_OK
    } else {
        NV_ERR_NOT_READY
    }
}

// ---------------------------------------------------------------------------
// Diagnostic VRAM reservation
// ---------------------------------------------------------------------------

/// `diagnostic_vram_size_615()`: 2 MiB-rounded reservation size.
///
/// The crate returns `Option`; the exact rejection reason is not distinguished
/// except for the 40-slot table, which maps to `NV_ERR_FULL`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_diagnostic_size(
    requested: u64,
    used: u64,
    slots: u32,
    out_bytes: *mut u64,
) -> i32 {
    if out_bytes.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if slots >= nvgsp_mem::DIAGNOSTIC_VRAM_SLOTS_615 {
        return NV_ERR_FULL;
    }
    match diagnostic_vram_size_615(requested, used, slots) {
        Some(bytes) => {
            // SAFETY: non-null caller output.
            unsafe { *out_bytes = bytes };
            NV_OK
        }
        None => NV_ERR_NO_SPACE,
    }
}

/// `diagnostic_vram_bounds_615()`: widest usable free-FB window.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_diagnostic_bounds(
    config: *const NvGspMemStaticConfig,
    out_start: *mut u64,
    out_end: *mut u64,
) -> i32 {
    if config.is_null() || out_start.is_null() || out_end.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null const input; the header is read before any field.
    let source = unsafe { &*config };
    if !unsafe { out_covers::<NvGspMemStaticConfig>(&source.hdr) } {
        return NV_ERR_ABI;
    }
    let mut static_config = GmcStaticConfig {
        fb_bytes: source.fb_bytes,
        region_count: source.region_count,
        ..GmcStaticConfig::default()
    };
    for (dst, src) in static_config.regions.iter_mut().zip(source.regions.iter()) {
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
    match diagnostic_vram_bounds_615(&static_config) {
        Some((start, end)) => {
            // SAFETY: non-null caller outputs.
            unsafe {
                *out_start = start;
                *out_end = end;
            }
            NV_OK
        }
        None => NV_ERR_NO_SPACE,
    }
}

// Keep the alignment constant referenced: the C header documents 2 MiB, and
// the crate's value is what `plan_alloc` rounds to.
const _: () = assert!(ALLOC_ALIGNMENT == 0x20_0000);

#[cfg(test)]
mod tests;
