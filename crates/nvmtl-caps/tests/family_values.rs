//! Raw `MTLGPUFamily` values, names and classification.
//!
//! Expectations copied from `NVMTLFamilyGate.h:26-36` (values) and
//! `NVMTLFamilyGate.h:70-84` (names).

use nvmtl_caps::{
    ADVERTISABLE_FAMILIES, ALL_FAMILIES, APPLE_FIRST_RAW, APPLE_LAST_RAW, BASELINE_FAMILIES,
    GpuFamily, family_name, is_apple_raw,
};

#[test]
fn raw_values_match_the_c_header() {
    assert_eq!(GpuFamily::Apple1.raw(), 1001);
    assert_eq!(GpuFamily::Apple9.raw(), 1009);
    assert_eq!(GpuFamily::Mac1.raw(), 2001);
    assert_eq!(GpuFamily::Mac2.raw(), 2002);
    assert_eq!(GpuFamily::Common1.raw(), 3001);
    assert_eq!(GpuFamily::Common2.raw(), 3002);
    assert_eq!(GpuFamily::Common3.raw(), 3003);
    assert_eq!(GpuFamily::Metal3.raw(), 5001);
    assert_eq!(GpuFamily::Metal4.raw(), 5002);
    assert_eq!((APPLE_FIRST_RAW, APPLE_LAST_RAW), (1001, 1009));
}

#[test]
fn from_raw_round_trips_named_families_and_refuses_the_rest() {
    for family in ALL_FAMILIES {
        assert_eq!(GpuFamily::from_raw(family.raw()), Some(family));
    }
    for raw in [
        0u32,
        42,
        1000,
        1002,
        1007,
        1010,
        2000,
        2003,
        3000,
        3004,
        4001,
        5000,
        5003,
        6000,
        u32::MAX,
    ] {
        assert_eq!(
            GpuFamily::from_raw(raw),
            None,
            "raw {raw} must not map to a named family"
        );
    }
}

#[test]
fn names_match_nv_mtl_family_name() {
    assert_eq!(family_name(1001), "Apple1");
    assert_eq!(family_name(1009), "Apple9");
    assert_eq!(family_name(2001), "Mac1");
    assert_eq!(family_name(2002), "Mac2");
    assert_eq!(family_name(3001), "Common1");
    assert_eq!(family_name(3002), "Common2");
    assert_eq!(family_name(3003), "Common3");
    assert_eq!(family_name(5001), "Metal3");
    assert_eq!(family_name(5002), "Metal4");
    assert_eq!(family_name(42), "unknown");
    // Apple2..Apple8 are never named by the driver.
    assert_eq!(family_name(1007), "unknown");
    for family in ALL_FAMILIES {
        assert_eq!(family.name(), family_name(family.raw()));
    }
}

#[test]
fn baseline_is_mac1_mac2_and_common1_to_3() {
    assert_eq!(BASELINE_FAMILIES.len(), 5);
    for family in BASELINE_FAMILIES {
        assert!(family.is_baseline(), "{family} must be baseline");
        assert!(!family.is_apple());
    }
    for family in [GpuFamily::Apple1, GpuFamily::Apple9] {
        assert!(!family.is_baseline());
        assert!(family.is_apple());
    }
    for family in [GpuFamily::Metal3, GpuFamily::Metal4] {
        assert!(!family.is_baseline(), "{family} is opt-in, not baseline");
        assert!(family.is_metal());
        assert!(!family.is_apple());
    }
}

#[test]
fn apple_families_are_refused_by_classification() {
    for raw in APPLE_FIRST_RAW..=APPLE_LAST_RAW {
        assert!(is_apple_raw(raw), "raw {raw} is an Apple family");
        let named_is_baseline = GpuFamily::from_raw(raw).is_some_and(|f| f.is_baseline());
        assert!(!named_is_baseline, "raw {raw} must not be baseline");
    }
    assert!(!is_apple_raw(1000));
    assert!(!is_apple_raw(1010));
    assert!(!is_apple_raw(2001));
    assert_eq!(APPLE_LAST_RAW - APPLE_FIRST_RAW + 1, 9);
}

#[test]
fn advertisable_families_exclude_every_apple_family() {
    assert_eq!(ADVERTISABLE_FAMILIES.len(), 7);
    assert_eq!(ALL_FAMILIES.len(), 9);
    for family in ADVERTISABLE_FAMILIES {
        assert!(family.advertised_index().is_some());
        assert!(!family.is_apple());
    }
    assert_eq!(GpuFamily::Apple1.advertised_index(), None);
    assert_eq!(GpuFamily::Apple9.advertised_index(), None);
    // The advertisable order is the raw-value order the driver logs.
    let raw: Vec<u32> = ADVERTISABLE_FAMILIES.iter().map(|f| f.raw()).collect();
    assert_eq!(raw, vec![2001, 2002, 3001, 3002, 3003, 5001, 5002]);
}
