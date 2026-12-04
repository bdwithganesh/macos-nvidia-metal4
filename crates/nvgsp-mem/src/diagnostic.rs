//! Diagnostic VRAM reservation rules.
//!
//! Port of `NVGspCore/NVGspDiagnosticVram615.hpp` (0.180.125 - 0.180.193).
//! The reservation is a bounded, 2 MiB-aligned slice of free framebuffer used
//! by the native 615 diagnostic tree; `diagnostic_vram_bounds_615` picks the
//! largest usable GMC free-FB region after the low 1 GiB exclusion and the
//! 64 MiB top margin.

/// 2 MiB alignment of the diagnostic reservation.
pub const DIAGNOSTIC_VRAM_ALIGNMENT_615: u64 = 2 << 20;
/// Largest single reservation (client + 72 MiB tree in 0.180.193).
pub const DIAGNOSTIC_VRAM_MAX_REQUEST_615: u64 = 128 << 20;
/// Total budget across all diagnostic reservations.
pub const DIAGNOSTIC_VRAM_BUDGET_615: u64 = 1280 << 20;
/// Reservation slots (`kDiagnosticVramSlots615`).
pub const DIAGNOSTIC_VRAM_SLOTS_615: u32 = 40;

/// Low 1 GiB of framebuffer is never handed to the diagnostic allocator.
pub const DIAGNOSTIC_LOW_EXCLUSION_615: u64 = 1 << 30;
/// Top margin kept free above the diagnostic window.
pub const DIAGNOSTIC_TOP_MARGIN_615: u64 = 64 << 20;

/// The `seen` bits required by `diagnosticVramBounds615`: base (1), limit (2),
/// reserved (4), flags (16), tag (32). Bit 8 (performance) is not required;
/// 55 == 0b110111.
pub const DIAGNOSTIC_REGION_SEEN_REQUIRED_615: u32 = 55;

/// One `GmcFbRegion` (`NVGspGmcConfig.hpp:8-11`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GmcFbRegion {
    pub base: u64,
    pub limit: u64,
    pub reserved: u64,
    pub performance: u32,
    pub flags: u32,
    pub tag: u32,
    pub seen: u32,
}

/// Subset of `GmcStaticConfig` (`NVGspGmcConfig.hpp:12-18`) that the bounds
/// rule reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GmcStaticConfig {
    pub fb_bytes: u64,
    pub region_count: u32,
    pub regions: [GmcFbRegion; 16],
}

/// Round `requested` up to the reservation alignment and check the 615 size
/// rules. Returns the rounded size, or `None` when the request must be
/// rejected.
///
/// Rejects: zero, non-4 KiB, above 128 MiB, all 40 slots used, used above the
/// budget, or a rounded size that no longer fits the remaining budget.
pub fn diagnostic_vram_size_615(requested: u64, used: u64, slots: u32) -> Option<u64> {
    if requested == 0
        || (requested & 4095) != 0
        || requested > DIAGNOSTIC_VRAM_MAX_REQUEST_615
        || slots >= DIAGNOSTIC_VRAM_SLOTS_615
        || used > DIAGNOSTIC_VRAM_BUDGET_615
    {
        return None;
    }
    let bytes =
        (requested + (DIAGNOSTIC_VRAM_ALIGNMENT_615 - 1)) & !(DIAGNOSTIC_VRAM_ALIGNMENT_615 - 1);
    if bytes > DIAGNOSTIC_VRAM_BUDGET_615 - used {
        return None;
    }
    Some(bytes)
}

/// Pick the diagnostic window `[start, end)` from the GMC free-FB regions.
///
/// A region qualifies when base/limit/reserved/flags/tag were all seen, it is
/// tag 0, unreserved, `flags & ~3 == 0`, `base <= limit < fb_bytes`, and after
/// clamping the base to >= 1 GiB, rounding both ends to 2 MiB and removing the
/// 64 MiB top margin the window is non-empty. The widest window wins; ties keep
/// the first region.
pub fn diagnostic_vram_bounds_615(config: &GmcStaticConfig) -> Option<(u64, u64)> {
    if config.fb_bytes == 0 || config.region_count == 0 || config.region_count > 16 {
        return None;
    }
    let mut found = false;
    let mut best_start = 0u64;
    let mut best_end = 0u64;
    for i in 0..config.region_count as usize {
        let r = &config.regions[i];
        if (r.seen & DIAGNOSTIC_REGION_SEEN_REQUIRED_615) != DIAGNOSTIC_REGION_SEEN_REQUIRED_615
            || r.tag != 0
            || r.reserved != 0
            || (r.flags & !3) != 0
            || r.base > r.limit
            || r.limit >= config.fb_bytes
            || r.limit == u64::MAX
        {
            continue;
        }
        let mut lo = r.base.max(DIAGNOSTIC_LOW_EXCLUSION_615);
        if lo > u64::MAX - (DIAGNOSTIC_VRAM_ALIGNMENT_615 - 1) {
            continue;
        }
        lo = (lo + (DIAGNOSTIC_VRAM_ALIGNMENT_615 - 1)) & !(DIAGNOSTIC_VRAM_ALIGNMENT_615 - 1);
        let mut hi = (r.limit + 1) & !(DIAGNOSTIC_VRAM_ALIGNMENT_615 - 1);
        if hi < DIAGNOSTIC_TOP_MARGIN_615 {
            continue;
        }
        hi -= DIAGNOSTIC_TOP_MARGIN_615;
        if lo >= hi {
            continue;
        }
        if !found || hi - lo > best_end - best_start {
            best_start = lo;
            best_end = hi;
            found = true;
        }
    }
    if found {
        Some((best_start, best_end))
    } else {
        None
    }
}
