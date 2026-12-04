//! Golden tests for the 615 diagnostic VRAM size/bounds rules.

use nvgsp_mem::diagnostic::{
    DIAGNOSTIC_VRAM_ALIGNMENT_615, DIAGNOSTIC_VRAM_BUDGET_615, DIAGNOSTIC_VRAM_MAX_REQUEST_615,
    GmcFbRegion, GmcStaticConfig, diagnostic_vram_bounds_615, diagnostic_vram_size_615,
};
use nvgsp_mem::{GmcFbRegion as ReexportedRegion, GmcStaticConfig as ReexportedConfig};

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

fn region(base: u64, limit: u64) -> GmcFbRegion {
    GmcFbRegion {
        base,
        limit,
        reserved: 0,
        performance: 0,
        flags: 0,
        tag: 0,
        seen: 55,
    }
}

fn config(fb_bytes: u64, regions: &[GmcFbRegion]) -> GmcStaticConfig {
    let mut c = GmcStaticConfig {
        fb_bytes,
        region_count: regions.len() as u32,
        regions: [GmcFbRegion::default(); 16],
    };
    c.regions[..regions.len()].copy_from_slice(regions);
    c
}

#[test]
fn reexports_are_the_same_types() {
    let r: ReexportedRegion = region(0, 0);
    let c: ReexportedConfig = config(1, &[r]);
    assert_eq!(c.region_count, 1);
}

#[test]
fn size_rules_golden() {
    // 4 KiB request rounds to the 2 MiB minimum.
    assert_eq!(diagnostic_vram_size_615(4096, 0, 0), Some(2 * MIB));
    assert_eq!(diagnostic_vram_size_615(1, 0, 0), None);
    assert_eq!(diagnostic_vram_size_615(0, 0, 0), None);
    // Rounding boundary (requests are 4 KiB multiples).
    assert_eq!(
        diagnostic_vram_size_615(2 * MIB - 4096, 0, 0),
        Some(2 * MIB)
    );
    assert_eq!(diagnostic_vram_size_615(2 * MIB, 0, 0), Some(2 * MIB));
    assert_eq!(
        diagnostic_vram_size_615(2 * MIB + 4096, 0, 0),
        Some(4 * MIB)
    );
    // Per-call maximum.
    assert_eq!(
        diagnostic_vram_size_615(DIAGNOSTIC_VRAM_MAX_REQUEST_615, 0, 0),
        Some(DIAGNOSTIC_VRAM_MAX_REQUEST_615)
    );
    assert_eq!(
        diagnostic_vram_size_615(DIAGNOSTIC_VRAM_MAX_REQUEST_615 + 4096, 0, 0),
        None
    );
    // Slot limit: 39 is the last usable index.
    assert!(diagnostic_vram_size_615(4096, 0, 39).is_some());
    assert_eq!(diagnostic_vram_size_615(4096, 0, 40), None);
    // Budget.
    assert_eq!(
        diagnostic_vram_size_615(2 * MIB, DIAGNOSTIC_VRAM_BUDGET_615 - 2 * MIB, 0),
        Some(2 * MIB)
    );
    assert_eq!(
        diagnostic_vram_size_615(2 * MIB, DIAGNOSTIC_VRAM_BUDGET_615 - 2 * MIB + 1, 0),
        None
    );
    assert_eq!(
        diagnostic_vram_size_615(4096, DIAGNOSTIC_VRAM_BUDGET_615, 0),
        None
    );
    assert_eq!(
        diagnostic_vram_size_615(4096, DIAGNOSTIC_VRAM_BUDGET_615 + 1, 0),
        None
    );
    assert_eq!(DIAGNOSTIC_VRAM_ALIGNMENT_615, 2 * MIB);
}

#[test]
fn bounds_full_range_golden() {
    let c = config(16 * GIB, &[region(0, 16 * GIB - 1)]);
    // low 1 GiB excluded, top 64 MiB reserved, both ends 2 MiB aligned.
    assert_eq!(
        diagnostic_vram_bounds_615(&c),
        Some((GIB, 16 * GIB - 64 * MIB))
    );
    assert_eq!(
        diagnostic_vram_bounds_615(&c),
        Some((0x4000_0000, 0x3_FC00_0000))
    );
}

#[test]
fn bounds_widest_region_wins() {
    // Region 0 is shorter even though it starts lower; region 1 is wider.
    let c = config(
        32 * GIB,
        &[region(0, 4 * GIB - 1), region(GIB, 16 * GIB - 1)],
    );
    assert_eq!(
        diagnostic_vram_bounds_615(&c),
        Some((GIB, 16 * GIB - 64 * MIB))
    );
}

#[test]
fn bounds_equal_span_keeps_first_region() {
    let c = config(
        32 * GIB,
        &[region(0, 8 * GIB - 1), region(2 * GIB, 9 * GIB - 1)],
    );
    // Both windows are 7 GiB - 64 MiB wide; `>` (not `>=`) keeps region 0.
    assert_eq!(
        diagnostic_vram_bounds_615(&c),
        Some((GIB, 8 * GIB - 64 * MIB))
    );
}

#[test]
fn bounds_rejects_unusable_regions() {
    let fb = 16 * GIB;
    let valid = region(0, fb - 1);
    assert_eq!(diagnostic_vram_bounds_615(&config(0, &[valid])), None);
    assert_eq!(diagnostic_vram_bounds_615(&config(fb, &[])), None);

    let mut bad = valid;
    bad.reserved = 1;
    assert_eq!(diagnostic_vram_bounds_615(&config(fb, &[bad])), None);

    let mut bad = valid;
    bad.tag = 1;
    assert_eq!(diagnostic_vram_bounds_615(&config(fb, &[bad])), None);

    let mut bad = valid;
    bad.flags = 4;
    assert_eq!(diagnostic_vram_bounds_615(&config(fb, &[bad])), None);

    let mut bad = valid;
    bad.seen = 54; // missing the tag bit
    assert_eq!(diagnostic_vram_bounds_615(&config(fb, &[bad])), None);

    let mut bad = valid;
    bad.base = 0x2000;
    bad.limit = 0x1000;
    assert_eq!(diagnostic_vram_bounds_615(&config(fb, &[bad])), None);

    // limit >= fb_bytes is rejected, so a region ending at the FB top needs
    // limit <= fb - 1.
    let c = config(fb, &[region(0, fb)]);
    assert_eq!(diagnostic_vram_bounds_615(&c), None);
}

#[test]
fn bounds_low_clamp_and_top_margin_can_empty_a_region() {
    // Entire region below 1 GiB.
    let c = config(16 * GIB, &[region(0, GIB - 1)]);
    assert_eq!(diagnostic_vram_bounds_615(&c), None);
    // Region ends at exactly 64 MiB: the margin consumes it.
    let c = config(16 * GIB, &[region(0, 64 * MIB - 1)]);
    assert_eq!(diagnostic_vram_bounds_615(&c), None);
    // 64 MiB + one 2 MiB alignment step survives, but note the low clamp keeps
    // the window empty; use a region whose limit is high enough.
    let c = config(16 * GIB, &[region(0, 64 * MIB + 2 * MIB - 1)]);
    assert_eq!(diagnostic_vram_bounds_615(&c), None); // lo >= hi after clamp
    // A region starting just under 1 GiB gets its base rounded up.
    let c = config(16 * GIB, &[region(GIB - 4096, 4 * GIB - 1)]);
    assert_eq!(
        diagnostic_vram_bounds_615(&c),
        Some((GIB, 4 * GIB - 64 * MIB))
    );
}

#[test]
fn bounds_only_scans_region_count() {
    let fb = 16 * GIB;
    let mut c = config(fb, &[region(0, fb - 1)]);
    c.region_count = 1;
    assert!(diagnostic_vram_bounds_615(&c).is_some());
    // A stale region past region_count is ignored.
    c.regions[1] = region(0, 2 * GIB);
    assert_eq!(diagnostic_vram_bounds_615(&c), Some((GIB, fb - 64 * MIB)));
    c.region_count = 17;
    assert_eq!(diagnostic_vram_bounds_615(&c), None);
}
