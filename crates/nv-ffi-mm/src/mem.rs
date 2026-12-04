//! `shims/include/nv_gsp_mem.h` over `crates/nvgsp-mem`.
//!
//! 30 declarations, 30 exports.  Every export validates its pointers, mirrors
//! the header struct, and maps the crate's typed errors onto `nv_status`.  The
//! mapping is recorded in `docs/PORT-nv-ffi-mm.md` §5.
//!
//! # Handle ownership
//!
//! `nv_gsp_mem_heap`, `nv_gsp_mem_clock` and `nv_gsp_mem_owners` are `Box`ed
//! Rust values created by the header's `_create` call and freed by the matching
//! `_destroy` call.  NULL is never a valid handle.  Destroying twice is a C
//! contract violation the wrapper cannot detect (the pointer is just an
//! address); every other misuse — NULL, a handle from another ABI, an object
//! count above `kMaxMem` — returns an error.
//!
//! # Arrays
//!
//! `nv_gsp_mem_object[]` is converted to `VramObject` in a `Vec` bounded by
//! [`nvgsp_mem::MAX_OBJECTS`] (65534), then written back field by field.  The
//! conversion copies the caller's `hdr` verbatim; only the fields the crate
//! owns are written back, so the caller's `hdr.size` is never clobbered.

use core::ffi::c_void;
use core::mem::size_of;

use nvgsp_mem::{
    AllocError, ClientUsage, DIAGNOSTIC_VRAM_BUDGET_615, DIAGNOSTIC_VRAM_MAX_REQUEST_615,
    DIAGNOSTIC_VRAM_SLOTS_615, EvictOne, EvictionClock, GmcFbRegion, GmcStaticConfig, MemoryDomain,
    OwnerId, OwnerUseTable, SavedObject, VramHeap, VramObject, clear_saved,
    diagnostic_vram_bounds_615, diagnostic_vram_size_615, evict_one, first_free_slot,
    handle_for_slot, heap_bytes, heap_end, placement_order, plan_alloc, plan_restore, plan_save,
    plan_user_mem, select_victim, vram_cpu_window_end,
};

use crate::common::{
    NV_CRATE_GSP_MEM, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_FULL, NV_ERR_NO_SPACE,
    NV_ERR_NOT_FOUND, NV_ERR_RANGE, NV_ERR_UNSUPPORTED, NV_OK, NvAbi, NvSpan, checked_object_count,
    hdr_for, output_fits,
};

/// `NV_GSP_MEM_HEAP_CAP`: the free-range capacity this ABI fixes.
pub const NV_GSP_MEM_HEAP_CAP: usize = 512;
/// `NV_GSP_MEM_ALIGNMENT` (2 MiB).
pub const NV_GSP_MEM_ALIGNMENT: u64 = 0x20_0000;
/// `NV_GSP_MEM_MAX_OBJECTS`.
pub const NV_GSP_MEM_MAX_OBJECTS: u32 = 65534;
/// `nv_gsp_mem_object.saved_chunks` "none" marker.
pub const NV_GSP_MEM_SAVED_NONE: u32 = u32::MAX;

/// `nv_gsp_mem_domain` values from the header.
pub const NV_GSP_MEM_DOMAIN_VRAM: u32 = 0;
/// `nv_gsp_mem_domain` values from the header.
pub const NV_GSP_MEM_DOMAIN_SYS: u32 = 1;
/// `nv_gsp_mem_domain` values from the header.
pub const NV_GSP_MEM_DOMAIN_WIRED: u32 = 2;

// ---------------------------------------------------------------------------
// Struct mirrors
// ---------------------------------------------------------------------------

/// `nv_gsp_mem_object`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspMemObject {
    /// Caller-initialised header (`hdr.size` = `sizeof(nv_gsp_mem_object)`).
    pub hdr: NvAbi,
    /// Owner identity, 0 = none.
    pub owner: u64,
    /// Size in bytes.
    pub bytes: u64,
    /// `nv_gsp_mem_domain`.
    pub domain: u32,
    /// Allocated through the user `memAlloc` path.
    pub client: u32,
    /// Domain 2: inside the BAR1 window.
    pub cpu: u32,
    /// Currently presented / scanned out.
    pub presented: u32,
    /// S3 copy chunks, `0xFFFFFFFF` = none.
    pub saved_chunks: u32,
    /// Reserved, 0.
    pub reserved: u32,
    /// Last alloc/bind.
    pub stamp: u64,
}

/// `nv_gsp_mem_usage`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspMemUsage {
    /// Live object count.
    pub object_count: u32,
    /// Reserved, 0.
    pub reserved: u32,
    /// Domains 0 + 2.
    pub vram_bytes: u64,
    /// Domain 1.
    pub sys_bytes: u64,
    /// Domain 3.
    pub wired_bytes: u64,
}

/// `nv_gsp_mem_alloc_plan`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspMemAllocPlan {
    /// ABI header (filled by the callee).
    pub hdr: NvAbi,
    /// 2 MiB-rounded size.
    pub aligned_bytes: u64,
    /// `aligned_bytes >> 21`.
    pub chunks: u32,
    /// Stored domain: 0 = VRAM, 1 = SYS (domain 2 is VRAM + `cpu`).
    pub domain: u32,
    /// The object must sit inside the BAR1 window.
    pub cpu: u32,
    /// Reserved, 0.
    pub reserved: u32,
}

/// `nv_gsp_mem_saved`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspMemSaved {
    /// Slot index in the caller's object array.
    pub index: u32,
    /// 2 MiB chunks to copy.
    pub chunks: u32,
}

/// `nv_gsp_mem_save_plan`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspMemSavePlan {
    /// ABI header (filled by the callee).
    pub hdr: NvAbi,
    /// Entries written to the caller's array.
    pub count: u32,
    /// Reserved, 0.
    pub reserved: u32,
    /// Total bytes of the selected objects.
    pub total_bytes: u64,
}

/// `nv_gsp_mem_fb_region`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspMemFbRegion {
    /// Region base.
    pub base: u64,
    /// Region limit.
    pub limit: u64,
    /// Reserved bytes.
    pub reserved: u64,
    /// Performance class.
    pub performance: u32,
    /// Region flags.
    pub flags: u32,
    /// Region tag.
    pub tag: u32,
    /// Field-presence bits.
    pub seen: u32,
}

/// `nv_gsp_mem_static_config`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvGspMemStaticConfig {
    /// Caller-initialised header.
    pub hdr: NvAbi,
    /// Framebuffer size.
    pub fb_bytes: u64,
    /// Number of valid `regions` entries (0..=16).
    pub region_count: u32,
    /// Reserved, 0.
    pub reserved: u32,
    /// GMC free-FB regions.
    pub regions: [NvGspMemFbRegion; 16],
}

impl Default for NvGspMemStaticConfig {
    fn default() -> Self {
        Self {
            hdr: NvAbi::default(),
            fb_bytes: 0,
            region_count: 0,
            reserved: 0,
            regions: [NvGspMemFbRegion::default(); 16],
        }
    }
}

/// `nv_gsp_mem_pair`: a `[start, end)` placement candidate.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspMemPair {
    /// Inclusive start.
    pub start: u64,
    /// Exclusive end.
    pub end: u64,
}

/// `nv_gsp_mem_evict_fn`: the caller's hardware move; non-zero = success.
pub type NvGspMemEvictFn = unsafe extern "C" fn(*mut c_void, u32) -> i32;

// ---------------------------------------------------------------------------
// Opaque handles
// ---------------------------------------------------------------------------

/// `nv_gsp_mem_heap`: a `VramHeap<NV_GSP_MEM_HEAP_CAP>`.
pub struct NvGspMemHeap {
    heap: VramHeap<NV_GSP_MEM_HEAP_CAP>,
}

/// `nv_gsp_mem_clock`: the monotonic eviction clock.
pub struct NvGspMemClock {
    clock: EvictionClock,
}

/// `nv_gsp_mem_owners`: the 32-slot owner-recency table.
pub struct NvGspMemOwners {
    table: OwnerUseTable,
}

// ---------------------------------------------------------------------------
// Conversions
// ---------------------------------------------------------------------------

fn alloc_error(error: AllocError) -> i32 {
    match error {
        AllocError::BadArgument => NV_ERR_BAD_ARGUMENT,
        AllocError::NoResources => NV_ERR_NO_SPACE,
        AllocError::Unsupported => NV_ERR_UNSUPPORTED,
    }
}

fn object_from_c(object: &NvGspMemObject) -> Result<VramObject, i32> {
    if !output_fits(&object.hdr, size_of::<NvGspMemObject>()) {
        return Err(NV_ERR_ABI);
    }
    let domain = match object.domain {
        NV_GSP_MEM_DOMAIN_VRAM => MemoryDomain::Vram,
        NV_GSP_MEM_DOMAIN_SYS => MemoryDomain::Sys,
        NV_GSP_MEM_DOMAIN_WIRED => MemoryDomain::Wired,
        _ => return Err(NV_ERR_BAD_ARGUMENT),
    };
    Ok(VramObject {
        owner: if object.owner == 0 {
            None
        } else {
            Some(OwnerId(object.owner))
        },
        bytes: object.bytes,
        domain,
        client: object.client != 0,
        cpu: object.cpu != 0,
        presented: object.presented != 0,
        saved_chunks: if object.saved_chunks == NV_GSP_MEM_SAVED_NONE {
            None
        } else {
            Some(object.saved_chunks)
        },
        stamp: object.stamp,
    })
}

fn objects_from_c(objects: &[NvGspMemObject]) -> Result<Vec<VramObject>, i32> {
    let mut converted = Vec::with_capacity(objects.len());
    for object in objects {
        converted.push(object_from_c(object)?);
    }
    Ok(converted)
}

/// # Safety
///
/// `objects` must be null or point to `count` writable `nv_gsp_mem_object`
/// values that stay valid for the call (`nv_common.h` rule 5).
unsafe fn objects_mut<'a>(
    objects: *mut NvGspMemObject,
    count: u32,
) -> Result<&'a mut [NvGspMemObject], i32> {
    let count = checked_object_count(count)?;
    if count == 0 {
        return Ok(&mut []);
    }
    if objects.is_null() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: the caller guarantees `count` writable elements; `count` was
    // bounded above and cannot overflow `isize::MAX`.
    Ok(unsafe { core::slice::from_raw_parts_mut(objects, count) })
}

/// # Safety
///
/// `objects` must be null or point to `count` readable `nv_gsp_mem_object`
/// values that stay valid for the call.
unsafe fn objects_ref<'a>(
    objects: *const NvGspMemObject,
    count: u32,
) -> Result<&'a [NvGspMemObject], i32> {
    let count = checked_object_count(count)?;
    if count == 0 {
        return Ok(&[]);
    }
    if objects.is_null() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: the caller guarantees `count` readable elements.
    Ok(unsafe { core::slice::from_raw_parts(objects, count) })
}

// ---------------------------------------------------------------------------
// Version / count
// ---------------------------------------------------------------------------

/// `nv_gsp_mem_abi_info`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_abi_info(out: *mut NvAbi) -> i32 {
    crate::common::abi_info(out, NV_CRATE_GSP_MEM)
}

/// Number of functions declared in `nv_gsp_mem.h` (30).
///
/// Like `nv_common.h`'s other `_function_count` entries this counts the header
/// declarations, not the exports (which are also 30 here).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_function_count() -> i32 {
    30
}

// ---------------------------------------------------------------------------
// VramHeap
// ---------------------------------------------------------------------------

/// `nv_gsp_mem_heap_create`: `VramHeap::new()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_create(out: *mut *mut NvGspMemHeap) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let heap = Box::new(NvGspMemHeap {
        heap: VramHeap::new(),
    });
    // SAFETY: `out` is non-null and writable; exactly one pointer is stored.
    unsafe { *out = Box::into_raw(heap) };
    NV_OK
}

/// `nv_gsp_mem_heap_destroy`: drops the heap and its range array.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_destroy(heap: *mut NvGspMemHeap) -> i32 {
    if heap.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the handle came from `nv_gsp_mem_heap_create` and the C contract
    // says it is destroyed exactly once.
    unsafe { drop(Box::from_raw(heap)) };
    NV_OK
}

/// `nv_gsp_mem_heap_insert`: `insert()` plus an explicit capacity check.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_insert(heap: *mut NvGspMemHeap, phys: u64, bytes: u64) -> i32 {
    if heap.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if bytes == 0 || phys.checked_add(bytes).is_none() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null handle owned by the caller for this call.
    let heap = unsafe { &mut *heap };
    if heap.heap.count() == heap.heap.capacity() {
        return NV_ERR_FULL;
    }
    if !heap.heap.insert(phys, bytes) {
        // The only remaining rejection is an overlap with a live range.
        return NV_ERR_BAD_ARGUMENT;
    }
    NV_OK
}

/// `nv_gsp_mem_heap_remove`: `remove()` keyed by the range start address.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_remove(heap: *mut NvGspMemHeap, phys: u64) -> i32 {
    if heap.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null handle owned by the caller for this call.
    let heap = unsafe { &mut *heap };
    if heap.heap.remove(phys) {
        NV_OK
    } else {
        NV_ERR_NOT_FOUND
    }
}

/// `nv_gsp_mem_heap_fit`: lowest aligned free address in `[start, end)`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_fit(
    heap: *const NvGspMemHeap,
    start: u64,
    end: u64,
    bytes: u64,
    align: u64,
    out_phys: *mut u64,
) -> i32 {
    if heap.is_null() || out_phys.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // Reject the arguments `VramHeap::fit` treats as "no fit" so the caller can
    // tell a bad request from a full heap.
    if bytes == 0 || start >= end || bytes > end - start || align == 0 || (align & (align - 1)) != 0
    {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null handle shared for the call; `out_phys` is non-null.
    let (heap, out_phys) = unsafe { (&*heap, &mut *out_phys) };
    match heap.heap.fit(start, end, bytes, align) {
        Some(found) => {
            *out_phys = found;
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}

/// `nv_gsp_mem_heap_dump`: copies up to `cap` free ranges and reports the total.
///
/// Truncation is not an error: `out_count` always receives the number of live
/// ranges, so a caller that passed a small `cap` can size the real array and
/// call again.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_dump(
    heap: *const NvGspMemHeap,
    out: *mut NvSpan,
    cap: u32,
    out_count: *mut u32,
) -> i32 {
    if heap.is_null() || out_count.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if out.is_null() && cap != 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null handle shared for the call; `out_count` is writable.
    let (heap, out_count) = unsafe { (&*heap, &mut *out_count) };
    let ranges = heap.heap.ranges();
    let copied = core::cmp::min(cap as usize, ranges.len());
    if copied != 0 {
        // SAFETY: `out` is non-null and the caller guarantees `cap` writable
        // `nv_span` values; `copied <= cap`.
        let dst = unsafe { core::slice::from_raw_parts_mut(out, copied) };
        for (slot, range) in dst.iter_mut().zip(ranges.iter()) {
            *slot = NvSpan {
                addr: range.phys,
                bytes: range.bytes,
            };
        }
    }
    *out_count = ranges.len() as u32;
    NV_OK
}

// ---------------------------------------------------------------------------
// Quotas and placement
// ---------------------------------------------------------------------------

/// `nv_gsp_mem_plan_alloc`: `plan_alloc()` with the header's stored-domain view.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_plan_alloc(
    requested: u64,
    domain: u32,
    usage: *const NvGspMemUsage,
    cpu_window_end: u64,
    out: *mut NvGspMemAllocPlan,
) -> i32 {
    if usage.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both pointers are non-null; `usage` is a const input of the
    // header's fixed layout and `out` is writable.
    let (usage, out) = unsafe { (&*usage, &mut *out) };
    if !output_fits(&out.hdr, size_of::<NvGspMemAllocPlan>()) {
        return NV_ERR_ABI;
    }
    let usage = ClientUsage {
        object_count: usage.object_count,
        vram_bytes: usage.vram_bytes,
        sys_bytes: usage.sys_bytes,
        wired_bytes: usage.wired_bytes,
    };
    match plan_alloc(requested, domain, &usage, cpu_window_end) {
        Ok(plan) => {
            *out = NvGspMemAllocPlan {
                hdr: hdr_for::<NvGspMemAllocPlan>(NV_CRATE_GSP_MEM),
                aligned_bytes: plan.aligned_bytes,
                chunks: plan.chunks,
                domain: match plan.domain {
                    nvgsp_mem::StoredDomain::Vram => NV_GSP_MEM_DOMAIN_VRAM,
                    nvgsp_mem::StoredDomain::Sys => NV_GSP_MEM_DOMAIN_SYS,
                },
                cpu: u32::from(plan.cpu),
                reserved: 0,
            };
            NV_OK
        }
        Err(error) => alloc_error(error),
    }
}

/// `nv_gsp_mem_plan_user_mem`: the `userMemBind` quota gate for domain 3.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_plan_user_mem(bytes: u64, usage: *const NvGspMemUsage) -> i32 {
    if usage.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null const input of the header's fixed layout.
    let usage = unsafe { &*usage };
    let usage = ClientUsage {
        object_count: usage.object_count,
        vram_bytes: usage.vram_bytes,
        sys_bytes: usage.sys_bytes,
        wired_bytes: usage.wired_bytes,
    };
    match plan_user_mem(bytes, &usage) {
        Ok(()) => NV_OK,
        Err(error) => alloc_error(error),
    }
}

/// `nv_gsp_mem_heap_end`: `((fbFreeLimit + 1) & ~0x1fffff) - 64 MiB`, or
/// `NV_ERR_RANGE` for the two inputs where the C arithmetic would wrap.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_end(fb_free_limit: u64, out_end: *mut u64) -> i32 {
    if out_end.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_end` is non-null and writable.
    let out_end = unsafe { &mut *out_end };
    match heap_end(fb_free_limit) {
        Some(end) => {
            *out_end = end;
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `nv_gsp_mem_heap_bytes`: `end - 1 GiB`, zero when that is not positive.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_heap_bytes(fb_free_limit: u64, out_bytes: *mut u64) -> i32 {
    if out_bytes.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_bytes` is non-null and writable.
    unsafe { *out_bytes = heap_bytes(fb_free_limit) };
    NV_OK
}

/// `nv_gsp_mem_window_end`: `vramCpuWindowEnd()`; `bar1_live` is 0/1.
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
    // SAFETY: `out_end` is non-null and writable.
    unsafe {
        *out_end = vram_cpu_window_end(bar1_live != 0, bar1_bytes, fb_free_limit);
    }
    NV_OK
}

/// `nv_gsp_mem_placement_order`: copies the `(start, end)` candidates.
///
/// `out_count` always receives the candidate count, so `cap == 0` is the
/// size-query form.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_placement_order(
    cpu: i32,
    window: u64,
    heap_end: u64,
    out: *mut NvGspMemPair,
    cap: u32,
    out_count: *mut u32,
) -> i32 {
    if out_count.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if out.is_null() && cap != 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    let windows = placement_order(cpu != 0, window, heap_end);
    let copied = core::cmp::min(cap as usize, windows.len());
    if copied != 0 {
        // SAFETY: `out` is non-null and the caller guarantees `cap` writable
        // `nv_gsp_mem_pair` values; `copied <= cap`.
        let dst = unsafe { core::slice::from_raw_parts_mut(out, copied) };
        for (slot, window) in dst.iter_mut().zip(windows.iter()) {
            *slot = NvGspMemPair {
                start: window.0,
                end: window.1,
            };
        }
    }
    // SAFETY: `out_count` was checked non-null.
    unsafe { *out_count = windows.len() as u32 };
    NV_OK
}

/// `nv_gsp_mem_handle_for_slot`: `slot + 1`, rejected at `kMaxMem`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_handle_for_slot(slot: u32, out_handle: *mut u32) -> i32 {
    if out_handle.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_handle` is non-null and writable.
    let out_handle = unsafe { &mut *out_handle };
    match handle_for_slot(slot as usize) {
        Some(handle) => {
            *out_handle = handle;
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `nv_gsp_mem_first_free_slot`: first zero byte in the caller's slot table.
///
/// The table is the kext's `GpuMem[]` occupancy array; `count` above
/// `kMaxMem` cannot name a real handle and returns `NV_ERR_RANGE`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_first_free_slot(
    occupied: *const u8,
    count: u32,
    out_slot: *mut u32,
) -> i32 {
    if out_slot.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let len = match checked_object_count(count) {
        Ok(len) => len,
        Err(status) => return status,
    };
    if len != 0 && occupied.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_slot` is non-null and writable.
    let out_slot = unsafe { &mut *out_slot };
    if len == 0 {
        return NV_ERR_NOT_FOUND;
    }
    // SAFETY: `occupied` is non-null and the caller guarantees `count`
    // readable bytes.
    let bytes = unsafe { core::slice::from_raw_parts(occupied, len) };
    let table: Vec<bool> = bytes.iter().map(|&used| used != 0).collect();
    match first_free_slot(&table) {
        Some(slot) => {
            *out_slot = slot as u32;
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}

// ---------------------------------------------------------------------------
// Clock and owner table
// ---------------------------------------------------------------------------

/// `nv_gsp_mem_clock_create`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_clock_create(out: *mut *mut NvGspMemClock) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let clock = Box::new(NvGspMemClock {
        clock: EvictionClock::new(),
    });
    // SAFETY: `out` is non-null and writable.
    unsafe { *out = Box::into_raw(clock) };
    NV_OK
}

/// `nv_gsp_mem_clock_destroy`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_clock_destroy(clock: *mut NvGspMemClock) -> i32 {
    if clock.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the handle came from `nv_gsp_mem_clock_create` and is destroyed
    // exactly once.
    unsafe { drop(Box::from_raw(clock)) };
    NV_OK
}

/// `nv_gsp_mem_clock_tick`: `++useClock_`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_clock_tick(clock: *mut NvGspMemClock, out_now: *mut u64) -> i32 {
    if clock.is_null() || out_now.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both handles are non-null and distinct; `out_now` is writable.
    let (clock, out_now) = unsafe { (&mut *clock, &mut *out_now) };
    *out_now = clock.clock.tick();
    NV_OK
}

/// `nv_gsp_mem_owners_create`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_owners_create(out: *mut *mut NvGspMemOwners) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let owners = Box::new(NvGspMemOwners {
        table: OwnerUseTable::new(),
    });
    // SAFETY: `out` is non-null and writable.
    unsafe { *out = Box::into_raw(owners) };
    NV_OK
}

/// `nv_gsp_mem_owners_destroy`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_owners_destroy(owners: *mut NvGspMemOwners) -> i32 {
    if owners.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the handle came from `nv_gsp_mem_owners_create` and is destroyed
    // exactly once.
    unsafe { drop(Box::from_raw(owners)) };
    NV_OK
}

/// `nv_gsp_mem_owner_note`: `noteUseLocked`.  Owner 0 is the crate's
/// "no owner" sentinel and is a successful no-op, not an error.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_owner_note(
    owners: *mut NvGspMemOwners,
    owner: u64,
    clock: *mut NvGspMemClock,
) -> i32 {
    if owners.is_null() || clock.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both handles are non-null and the C contract makes them distinct
    // objects (`_create` returned each pointer once).
    let (owners, clock) = unsafe { (&mut *owners, &mut *clock) };
    owners.table.note_use(OwnerId(owner), &mut clock.clock);
    NV_OK
}

/// `nv_gsp_mem_owner_stamp`: `ownerStampLocked`; 0 for a never-noted owner.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_owner_stamp(
    owners: *const NvGspMemOwners,
    owner: u64,
    out_stamp: *mut u64,
) -> i32 {
    if owners.is_null() || out_stamp.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null shared handle and writable output.
    let (owners, out_stamp) = unsafe { (&*owners, &mut *out_stamp) };
    *out_stamp = owners.table.stamp(OwnerId(owner));
    NV_OK
}

// ---------------------------------------------------------------------------
// Eviction policy
// ---------------------------------------------------------------------------

/// `nv_gsp_mem_select_victim`: the `evictOneLocked` victim search.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_select_victim(
    objects: *const NvGspMemObject,
    count: u32,
    present_handle: u32,
    requester: u64,
    owners: *const NvGspMemOwners,
    out_slot: *mut u32,
) -> i32 {
    if owners.is_null() || out_slot.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `objects` is validated by `objects_ref`; `owners` and `out_slot`
    // are non-null.
    let objects = match unsafe { objects_ref(objects, count) } {
        Ok(objects) => objects,
        Err(status) => return status,
    };
    // SAFETY: `owners` is a non-null const handle.
    let owners = unsafe { &*owners };
    let converted = match objects_from_c(objects) {
        Ok(converted) => converted,
        Err(status) => return status,
    };
    match select_victim(
        &converted,
        present_handle,
        OwnerId(requester),
        &owners.table,
    ) {
        Some(slot) => {
            // SAFETY: `out_slot` was checked non-null.
            unsafe { *out_slot = slot as u32 };
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}

/// `nv_gsp_mem_evict_one`: one policy pass; the callback performs the move.
///
/// `out_result` is 0 = no candidate, 1 = evicted, 2 = the callback failed.  On
/// failure the crate clears `client` for that slot, exactly like
/// `evictOneLocked`, and the change is written back to the caller's array.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn nv_gsp_mem_evict_one(
    objects: *mut NvGspMemObject,
    count: u32,
    present_handle: u32,
    requester: u64,
    owners: *const NvGspMemOwners,
    evict: Option<NvGspMemEvictFn>,
    ctx: *mut c_void,
    out_result: *mut u32,
    out_slot: *mut u32,
) -> i32 {
    if owners.is_null() || out_result.is_null() || out_slot.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let evict = match evict {
        Some(evict) => evict,
        None => return NV_ERR_BAD_ARGUMENT,
    };
    // SAFETY: `objects` is validated by `objects_mut`; `owners` is non-null.
    let objects = match unsafe { objects_mut(objects, count) } {
        Ok(objects) => objects,
        Err(status) => return status,
    };
    // SAFETY: `owners` is a non-null const handle.
    let owners = unsafe { &*owners };
    let mut converted = match objects_from_c(objects) {
        Ok(converted) => converted,
        Err(status) => return status,
    };
    let mut hardware = |slot: usize| -> bool {
        // SAFETY: `evict` was checked non-null and `ctx` is the caller's own
        // opaque pointer, which the header says the callback understands.
        unsafe { evict(ctx, slot as u32) != 0 }
    };
    let outcome = evict_one(
        &mut converted,
        present_handle,
        OwnerId(requester),
        &owners.table,
        &mut hardware,
    );
    // Only `client` can change; the caller's headers and every other field are
    // preserved.
    for (dst, src) in objects.iter_mut().zip(converted.iter()) {
        dst.client = u32::from(src.client);
    }
    // SAFETY: both outputs were checked non-null.
    unsafe {
        match outcome {
            EvictOne::NoCandidate => {
                *out_result = 0;
            }
            EvictOne::Evicted(slot) => {
                *out_result = 1;
                *out_slot = slot as u32;
            }
            EvictOne::Failed(slot) => {
                *out_result = 2;
                *out_slot = slot as u32;
            }
        }
    }
    NV_OK
}

// ---------------------------------------------------------------------------
// S3 save / restore
// ---------------------------------------------------------------------------

/// `nv_gsp_mem_plan_save`: fills the caller's `nv_gsp_mem_saved[]`.
///
/// When `cap` is smaller than the plan the array is filled up to `cap`,
/// `out_plan` is still filled (`count` = entries written, `total_bytes` = the
/// full plan), and `NV_ERR_NO_SPACE` says the plan did not fit.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn nv_gsp_mem_plan_save(
    objects: *const NvGspMemObject,
    count: u32,
    client_only: i32,
    cap_bytes: u64,
    out: *mut NvGspMemSaved,
    cap: u32,
    out_plan: *mut NvGspMemSavePlan,
) -> i32 {
    if out_plan.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if out.is_null() && cap != 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated const array; `out_plan` is non-null.
    let objects = match unsafe { objects_ref(objects, count) } {
        Ok(objects) => objects,
        Err(status) => return status,
    };
    // SAFETY: `out_plan` is non-null and writable.
    let out_plan = unsafe { &mut *out_plan };
    if !output_fits(&out_plan.hdr, size_of::<NvGspMemSavePlan>()) {
        return NV_ERR_ABI;
    }
    let converted = match objects_from_c(objects) {
        Ok(converted) => converted,
        Err(status) => return status,
    };
    let plan = match plan_save(&converted, client_only != 0, cap_bytes) {
        Ok(plan) => plan,
        Err(nvgsp_mem::SavePlanError::CapExceeded) => return NV_ERR_NO_SPACE,
        Err(nvgsp_mem::SavePlanError::InvalidObject) => return NV_ERR_BAD_ARGUMENT,
    };
    let copied = core::cmp::min(cap as usize, plan.objects.len());
    if copied != 0 {
        // SAFETY: `out` is non-null and the caller guarantees `cap` writable
        // `nv_gsp_mem_saved` values; `copied <= cap`.
        let dst = unsafe { core::slice::from_raw_parts_mut(out, copied) };
        for (slot, saved) in dst.iter_mut().zip(plan.objects.iter()) {
            *slot = saved_to_c(saved);
        }
    }
    *out_plan = NvGspMemSavePlan {
        hdr: hdr_for::<NvGspMemSavePlan>(NV_CRATE_GSP_MEM),
        count: copied as u32,
        reserved: 0,
        total_bytes: plan.total_bytes,
    };
    if copied < plan.objects.len() {
        return NV_ERR_NO_SPACE;
    }
    NV_OK
}

fn saved_to_c(saved: &SavedObject) -> NvGspMemSaved {
    NvGspMemSaved {
        index: saved.index as u32,
        chunks: saved.chunks,
    }
}

/// `nv_gsp_mem_clear_saved`: drops every S3 copy record.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_clear_saved(objects: *mut NvGspMemObject, count: u32) -> i32 {
    // SAFETY: validated mutable array.
    let objects = match unsafe { objects_mut(objects, count) } {
        Ok(objects) => objects,
        Err(status) => return status,
    };
    let mut converted = match objects_from_c(objects) {
        Ok(converted) => converted,
        Err(status) => return status,
    };
    clear_saved(&mut converted);
    for (dst, src) in objects.iter_mut().zip(converted.iter()) {
        dst.saved_chunks = src
            .saved_chunks
            .map_or(NV_GSP_MEM_SAVED_NONE, |chunks| chunks);
    }
    NV_OK
}

/// `nv_gsp_mem_plan_restore`: S3 and post-reset readiness in one call.
///
/// `*out_ready` is the S3 answer (1 only when every live domain-0 object has a
/// copy of the exact chunk count); `*out_skipped` is the post-reset count of
/// objects without such a copy.  Both are reported for the same snapshot, so a
/// caller that needs the all-or-nothing rule reads `out_ready` and one that
/// tolerates holes reads `out_skipped`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_plan_restore(
    objects: *const NvGspMemObject,
    count: u32,
    out_skipped: *mut u32,
    out_ready: *mut u32,
) -> i32 {
    if out_skipped.is_null() || out_ready.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated const array; both outputs are non-null and writable.
    let objects = match unsafe { objects_ref(objects, count) } {
        Ok(objects) => objects,
        Err(status) => return status,
    };
    let converted = match objects_from_c(objects) {
        Ok(converted) => converted,
        Err(status) => return status,
    };
    let mut skipped = 0u32;
    let ready = plan_restore(&converted, None);
    // The counting path always returns true; its job is `skipped`.
    let _counted = plan_restore(&converted, Some(&mut skipped));
    // SAFETY: both outputs were checked non-null.
    unsafe {
        *out_skipped = skipped;
        *out_ready = u32::from(ready);
    }
    NV_OK
}

// ---------------------------------------------------------------------------
// Diagnostics
// ---------------------------------------------------------------------------

/// `nv_gsp_mem_diagnostic_size`: the 615 reservation size rules.
///
/// Distinguishes the argument rejections (`NV_ERR_BAD_ARGUMENT`) from the budget
/// rejections (`NV_ERR_NO_SPACE`) using the crate's published constants.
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
    if requested == 0
        || (requested & 4095) != 0
        || requested > DIAGNOSTIC_VRAM_MAX_REQUEST_615
        || slots >= DIAGNOSTIC_VRAM_SLOTS_615
    {
        return NV_ERR_BAD_ARGUMENT;
    }
    if used > DIAGNOSTIC_VRAM_BUDGET_615 {
        return NV_ERR_NO_SPACE;
    }
    match diagnostic_vram_size_615(requested, used, slots) {
        Some(bytes) => {
            // SAFETY: `out_bytes` is non-null and writable.
            unsafe { *out_bytes = bytes };
            NV_OK
        }
        None => NV_ERR_NO_SPACE,
    }
}

/// `nv_gsp_mem_diagnostic_bounds`: the widest qualifying GMC free-FB window.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_mem_diagnostic_bounds(
    config: *const NvGspMemStaticConfig,
    out_start: *mut u64,
    out_end: *mut u64,
) -> i32 {
    if config.is_null() || out_start.is_null() || out_end.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: three non-null pointers; `config` is a const input of the
    // header's fixed layout and the outputs are writable.
    let (config, out_start, out_end) = unsafe { (&*config, &mut *out_start, &mut *out_end) };
    if !crate::common::input_covers::<NvGspMemStaticConfig>(&config.hdr) {
        return NV_ERR_ABI;
    }
    if config.region_count > 16 {
        return NV_ERR_BAD_ARGUMENT;
    }
    let mut regions = [GmcFbRegion::default(); 16];
    for (dst, src) in regions.iter_mut().zip(config.regions.iter()) {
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
    let static_config = GmcStaticConfig {
        fb_bytes: config.fb_bytes,
        region_count: config.region_count,
        regions,
    };
    match diagnostic_vram_bounds_615(&static_config) {
        Some((start, end)) => {
            *out_start = start;
            *out_end = end;
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}
