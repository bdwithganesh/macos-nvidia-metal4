//! Per-call limits, per-client quotas, handle space and VRAM placement.
//!
//! Port of `NVGspControl::memAlloc` / `memAllocLocked` (`NVGspControl.cpp:
//! 3515-3634, 3656-3750`), `userMemBind`'s quota gate (`4258-4290`),
//! `vramCpuWindowEnd` (`1816-1824`), `memInfo`'s heap size (`3496-3512`) and
//! the constants in `NVGspControl.hpp:786-795`.

use alloc::vec::Vec;

use crate::policy::{MemoryDomain, OwnerId, VramObject};

/// `kMaxAllocBytes`: hard per-call limit for every `memAlloc` request.
pub const MAX_ALLOC_BYTES: u64 = 4 << 30;
/// `kMaxSysAllocBytes`: hard per-call limit for domain 1.
pub const MAX_SYS_ALLOC_BYTES: u64 = 2 << 30;
/// `kMaxWiredBytesPerClient`: wired system memory per client.
pub const MAX_WIRED_BYTES_PER_CLIENT: u64 = 4 << 30;
/// `kMaxVramBytesPerClient`: domains 0 + 2 per client.
pub const MAX_VRAM_BYTES_PER_CLIENT: u64 = 12 << 30;
/// `kMaxObjectsPerClient`.
pub const MAX_OBJECTS_PER_CLIENT: u32 = 16384;
/// `kMaxMem`: the shared handle table. Handle 0xFFFF is reserved for raw
/// arena owner tags, so the largest handle is 65534.
pub const MAX_OBJECTS: u32 = 65534;
/// `kArenaRawOwner`: handle/owner tag 0xFFFF never names an object.
pub const RESERVED_RAW_OWNER: u16 = 0xffff;
/// Allocation granularity (2 MiB).
pub const ALLOC_ALIGNMENT: u64 = 2 << 20;
/// `kHeapBase`: the user VRAM heap starts at 1 GiB.
pub const HEAP_BASE: u64 = 1 << 30;
/// `kHeapTopMargin`: 64 MiB kept free at the top of the heap.
pub const HEAP_TOP_MARGIN: u64 = 64 << 20;
/// `userMemBind` caps one wired range at 1 GiB.
pub const USER_MEM_MAX_BYTES: u64 = 1 << 30;
/// `userMemBind` requires 4 KiB alignment.
pub const USER_MEM_ALIGNMENT: u64 = 0x1000;

// The reserved tag must stay outside the handle range (0.180.12).
const _: () = assert!(MAX_OBJECTS < RESERVED_RAW_OWNER as u32);

/// Where an accepted allocation lands: domain 2 is stored as VRAM plus the
/// `cpu` flag, exactly like `memAllocLocked`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoredDomain {
    Vram,
    Sys,
}

/// Result of [`plan_alloc`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocPlan {
    /// 2 MiB-rounded size (stored in `GpuMem::bytes`).
    pub aligned_bytes: u64,
    /// `aligned_bytes >> 21`.
    pub chunks: u32,
    pub domain: StoredDomain,
    /// Domain 2: the object must sit inside the BAR1 CPU window.
    pub cpu: bool,
}

/// Rejection reason. Mirrors the two `IOReturn`s the C++ path returns:
/// `kIOReturnBadArgument` and `kIOReturnNoResources`, plus
/// `kIOReturnUnsupported` for domain 2 without a CPU window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocError {
    BadArgument,
    NoResources,
    Unsupported,
}

/// Aggregated per-client usage, the input of the quota comparisons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClientUsage {
    pub object_count: u32,
    /// Domains 0 + 2.
    pub vram_bytes: u64,
    /// Domain 1.
    pub sys_bytes: u64,
    /// Domain 3.
    pub wired_bytes: u64,
}

impl ClientUsage {
    /// `clientObjectBytesLocked` / `clientObjectCountLocked` over a slot table.
    pub fn from_objects(objects: &[VramObject], owner: OwnerId) -> Self {
        let mut usage = Self::default();
        for m in objects {
            if m.owner != Some(owner) {
                continue;
            }
            usage.object_count += 1;
            match m.domain {
                MemoryDomain::Vram => usage.vram_bytes = usage.vram_bytes.wrapping_add(m.bytes),
                MemoryDomain::Sys => usage.sys_bytes = usage.sys_bytes.wrapping_add(m.bytes),
                MemoryDomain::Wired => usage.wired_bytes = usage.wired_bytes.wrapping_add(m.bytes),
            }
        }
        usage
    }
}

/// Apply the `memAlloc` pre-checks and quotas, then the `memAllocLocked`
/// domain-2 window requirement.
///
/// The order matches the C++: argument limits, 2 MiB rounding, the domain 1
/// pre-allocation bound, then the per-client quota gate, then the CPU window.
pub fn plan_alloc(
    requested: u64,
    domain: u32,
    usage: &ClientUsage,
    cpu_window_end: u64,
) -> Result<AllocPlan, AllocError> {
    if requested == 0
        || domain > 2
        || requested > MAX_ALLOC_BYTES
        || requested > u64::MAX - (ALLOC_ALIGNMENT - 1)
        || (domain == 1 && requested > MAX_SYS_ALLOC_BYTES)
    {
        return Err(AllocError::BadArgument);
    }
    let aligned = (requested + (ALLOC_ALIGNMENT - 1)) & !(ALLOC_ALIGNMENT - 1);
    let chunks64 = aligned >> 21;
    if chunks64 == 0 || chunks64 > u32::MAX as u64 {
        return Err(AllocError::BadArgument);
    }
    if domain == 1 && chunks64 > (MAX_SYS_ALLOC_BYTES >> 21) {
        return Err(AllocError::BadArgument);
    }
    // 0.180.12 per-client quotas; alignedBytes is the rounded request.
    if usage.object_count >= MAX_OBJECTS_PER_CLIENT {
        return Err(AllocError::NoResources);
    }
    if domain == 1 {
        if usage.sys_bytes > MAX_WIRED_BYTES_PER_CLIENT.saturating_sub(aligned) {
            return Err(AllocError::NoResources);
        }
    } else if usage.vram_bytes > MAX_VRAM_BYTES_PER_CLIENT.saturating_sub(aligned) {
        return Err(AllocError::NoResources);
    }
    let cpu = domain == 2;
    if cpu && cpu_window_end == 0 {
        return Err(AllocError::Unsupported);
    }
    Ok(AllocPlan {
        aligned_bytes: aligned,
        chunks: chunks64 as u32,
        domain: if domain == 1 {
            StoredDomain::Sys
        } else {
            StoredDomain::Vram
        },
        cpu,
    })
}

/// `userMemBind`'s quota gate (domain 3, wired user pages).
///
/// `bytes` is already 4 KiB aligned and the uaddr/va checks happened in the
/// caller; this covers the 1 GiB cap, the 16384-object cap and the 4 GiB
/// wired-per-client cap. Note the C++ uses the raw `bytes` here, not a
/// 2 MiB-rounded value.
pub fn plan_user_mem(bytes: u64, usage: &ClientUsage) -> Result<(), AllocError> {
    if bytes == 0 || (bytes & (USER_MEM_ALIGNMENT - 1)) != 0 || bytes > USER_MEM_MAX_BYTES {
        return Err(AllocError::BadArgument);
    }
    if usage.object_count >= MAX_OBJECTS_PER_CLIENT {
        return Err(AllocError::NoResources);
    }
    if usage.wired_bytes > MAX_WIRED_BYTES_PER_CLIENT.saturating_sub(bytes) {
        return Err(AllocError::NoResources);
    }
    Ok(())
}

/// `memAllocLocked`'s `((fbFreeLimit_ + 1) & ~0x1fffff) - 64 MiB`.
///
/// Returns `None` for inputs where the C++ unsigned arithmetic would wrap
/// (zero or `u64::MAX` framebuffer limit); the kext only calls this after GMC
/// initialisation, so those inputs are precondition violations.
pub fn heap_end(fb_free_limit: u64) -> Option<u64> {
    let top = fb_free_limit.checked_add(1)? & !(ALLOC_ALIGNMENT - 1);
    top.checked_sub(HEAP_TOP_MARGIN)
}

/// `memInfo`'s heap byte count: `end - 1 GiB`, zero when that is not positive.
pub fn heap_bytes(fb_free_limit: u64) -> u64 {
    match heap_end(fb_free_limit) {
        Some(end) if end > HEAP_BASE => end - HEAP_BASE,
        _ => 0,
    }
}

/// `vramCpuWindowEnd`: end of the CPU-visible part of the heap, or 0 when BAR1
/// is not live or does not reach past 1 GiB.
pub fn vram_cpu_window_end(bar1_live: bool, bar1_bytes: u64, fb_free_limit: u64) -> u64 {
    if !bar1_live {
        return 0;
    }
    let Some(end) = heap_end(fb_free_limit) else {
        return 0;
    };
    let end = bar1_bytes.min(end) & !(ALLOC_ALIGNMENT - 1);
    if end > HEAP_BASE { end } else { 0 }
}

/// Placement order for a VRAM (`domain 0` / `domain 2`) allocation.
///
/// Plain VRAM is tried above the CPU window first so the window stays free for
/// objects that need CPU access (`memAllocLocked`, 0.123.0); CPU-visible
/// objects must land inside the window.
pub fn placement_order(cpu: bool, window: u64, heap_end: u64) -> Vec<(u64, u64)> {
    let mut windows = Vec::with_capacity(2);
    if cpu {
        if window > HEAP_BASE {
            windows.push((HEAP_BASE, window));
        }
    } else {
        if window > 0 {
            windows.push((window, heap_end));
        }
        windows.push((HEAP_BASE, heap_end));
    }
    windows
}

/// Slot -> handle (`slot + 1`). Slots at or above `kMaxMem` do not exist, so
/// the reserved 0xFFFF tag is never handed out.
pub fn handle_for_slot(slot: usize) -> Option<u32> {
    if slot < MAX_OBJECTS as usize {
        Some(slot as u32 + 1)
    } else {
        None
    }
}

/// `memAllocLocked`'s lowest free slot scan. `occupied` is the slot table;
/// the returned index is the first `false`.
pub fn first_free_slot(occupied: &[bool]) -> Option<usize> {
    occupied.iter().position(|&used| !used)
}
