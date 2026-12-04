//! Advertised-set truth table and invariants.
//!
//! The expected sets are written out literally so the test would fail if the
//! policy changed, not just if it stopped agreeing with itself.

use nvmtl_caps::{
    ADVERTISABLE_FAMILIES, AdvertisedFamilies, Capabilities, DEFAULT_FEATURE_PROFILE, DeviceTraits,
    GpuFamily, NvramReceipts, PARAVIRT_FEATURE_PROFILE, PerProcessFlags, ReceiptState, decide,
    decide_per_process,
};

const RECEIPT_STATES: [ReceiptState; 3] =
    [ReceiptState::Absent, ReceiptState::Off, ReceiptState::On];

fn baseline() -> Vec<GpuFamily> {
    vec![
        GpuFamily::Mac1,
        GpuFamily::Mac2,
        GpuFamily::Common1,
        GpuFamily::Common2,
        GpuFamily::Common3,
    ]
}

fn baseline_metal3() -> Vec<GpuFamily> {
    let mut families = baseline();
    families.push(GpuFamily::Metal3);
    families
}

fn baseline_metal4() -> Vec<GpuFamily> {
    let mut families = baseline();
    families.push(GpuFamily::Metal4);
    families
}

fn all_gated() -> Vec<GpuFamily> {
    let mut families = baseline();
    families.push(GpuFamily::Metal3);
    families.push(GpuFamily::Metal4);
    families
}

fn flags(metal3: bool, metal4: bool, metal4_family: bool) -> PerProcessFlags {
    PerProcessFlags {
        metal3,
        metal4,
        metal4_family,
        ..PerProcessFlags::default()
    }
}

#[test]
fn no_flags_no_receipts_advertise_the_baseline_only() {
    let advertised = decide(true, &PerProcessFlags::default(), &NvramReceipts::NONE);
    assert_eq!(advertised.to_vec(), baseline());
    assert_eq!(advertised.to_string(), "Mac1 Mac2 Common1 Common2 Common3");
    assert_eq!(advertised.len(), 5);
}

#[test]
fn full_flag_table_without_receipts() {
    // bit 0 = NVMTL_METAL3, bit 1 = NVMTL_METAL4, bit 2 = NVMTL_METAL4_FAMILY
    let table = [
        (0b000, baseline()),
        (0b001, baseline_metal3()),
        (0b010, baseline()),
        (0b011, baseline_metal3()),
        (0b100, baseline()),
        (0b101, baseline_metal3()),
        (0b110, baseline_metal4()),
        (0b111, all_gated()),
    ];
    for (bits, expected) in table {
        let flags = flags(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        let advertised = decide(true, &flags, &NvramReceipts::NONE);
        assert_eq!(
            advertised.to_vec(),
            expected,
            "flags {bits:03b} advertised {advertised}"
        );
    }
}

#[test]
fn metal4_needs_the_object_graph_and_the_family_bit() {
    let objects_only = flags(false, true, false);
    let family_only = flags(false, false, true);
    let both = flags(false, true, true);
    assert!(!decide(true, &objects_only, &NvramReceipts::NONE).contains(GpuFamily::Metal4));
    assert!(!decide(true, &family_only, &NvramReceipts::NONE).contains(GpuFamily::Metal4));
    assert!(decide(true, &both, &NvramReceipts::NONE).contains(GpuFamily::Metal4));
}

#[test]
fn metal3_only_follows_the_metal3_flag() {
    for metal4 in [false, true] {
        for metal4_family in [false, true] {
            let flags = flags(false, metal4, metal4_family);
            assert!(
                !decide(true, &flags, &NvramReceipts::NONE).contains(GpuFamily::Metal3),
                "Metal4 bits must not leak into Metal3 (metal4={metal4}, family={metal4_family})"
            );
        }
    }
}

#[test]
fn absent_device_advertises_nothing_even_with_every_gate_open() {
    let advertised = decide(false, &PerProcessFlags::ALL_OPT_INS, &NvramReceipts::ALL_ON);
    assert!(advertised.is_empty());
    assert_eq!(advertised.to_vec(), Vec::new());
    assert!(!advertised.contains(GpuFamily::Mac2));
}

#[test]
fn paravirt_profile_refuses_baseline_but_the_metal_gates_still_apply() {
    let paravirt = |metal3, metal4, metal4_family| PerProcessFlags {
        metal3,
        metal4,
        metal4_family,
        feature_profile: PARAVIRT_FEATURE_PROFILE,
        ..PerProcessFlags::default()
    };

    assert!(decide(true, &paravirt(false, false, false), &NvramReceipts::NONE).is_empty());
    assert_eq!(
        decide(true, &paravirt(true, false, false), &NvramReceipts::NONE).to_vec(),
        vec![GpuFamily::Metal3]
    );
    assert_eq!(
        decide(true, &paravirt(false, true, true), &NvramReceipts::NONE).to_vec(),
        vec![GpuFamily::Metal4]
    );
    assert_eq!(
        decide(true, &paravirt(true, true, true), &NvramReceipts::NONE).to_vec(),
        vec![GpuFamily::Metal3, GpuFamily::Metal4]
    );
}

#[test]
fn a_receipt_that_is_not_exactly_one_enables_nothing() {
    for metal3 in RECEIPT_STATES {
        for metal4 in RECEIPT_STATES {
            if metal3.is_on() || metal4.is_on() {
                continue;
            }
            let receipts = NvramReceipts { metal3, metal4 };
            let advertised = decide(true, &PerProcessFlags::default(), &receipts);
            assert_eq!(
                advertised.to_vec(),
                baseline(),
                "receipts {metal3:?}/{metal4:?} must not add a family"
            );
        }
    }
}

#[test]
fn metal3_receipt_is_an_opt_in_channel_in_the_shipping_c_policy() {
    // NVMTL4.m:107-108: nvmtl-metal3=1 ORs into metal3OptIn, so a fresh process
    // with no environment variables advertises Metal 3.
    let receipts = NvramReceipts {
        metal3: ReceiptState::On,
        metal4: ReceiptState::Absent,
    };
    assert_eq!(
        decide(true, &PerProcessFlags::default(), &receipts).to_vec(),
        baseline_metal3()
    );
}

#[test]
fn metal4_receipt_is_an_opt_in_channel_in_the_shipping_c_policy() {
    // NVMTL4.m:110-112: nvmtl-metal4=1 feeds BOTH metal4OptIn and metal4Family.
    // This is the shipping behaviour and it contradicts the porting brief;
    // see docs/PORT-nvmtl-caps.md §5.1.
    let receipts = NvramReceipts {
        metal3: ReceiptState::Absent,
        metal4: ReceiptState::On,
    };
    assert_eq!(
        decide(true, &PerProcessFlags::default(), &receipts).to_vec(),
        baseline_metal4()
    );
    // A per-process NVMTL_METAL4=1 with no receipt still stays off.
    assert!(
        !decide(true, &flags(false, true, false), &NvramReceipts::NONE).contains(GpuFamily::Metal4)
    );
}

#[test]
fn per_process_decision_has_no_receipt_channel() {
    // The strict entry point does not take receipts, so the only way to
    // advertise Metal3/Metal4 is the per-process flag pair itself.
    for bits in 0u8..8 {
        let flags = flags(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        let advertised = decide_per_process(true, &flags);
        assert_eq!(
            advertised.contains(GpuFamily::Metal3),
            bits & 1 != 0,
            "Metal3 must follow the process flag only (bits {bits:03b})"
        );
        assert_eq!(
            advertised.contains(GpuFamily::Metal4),
            bits & 6 == 6,
            "Metal4 must need both process flags (bits {bits:03b})"
        );
        assert_eq!(
            advertised,
            decide(true, &flags, &NvramReceipts::NONE),
            "per-process and empty-receipt decisions must agree (bits {bits:03b})"
        );
    }
}

#[test]
fn apple_families_are_never_advertised_for_any_input() {
    for bits in 0u8..8 {
        for profile in [DEFAULT_FEATURE_PROFILE, PARAVIRT_FEATURE_PROFILE, 0] {
            for metal3 in RECEIPT_STATES {
                for metal4 in RECEIPT_STATES {
                    let flags = PerProcessFlags {
                        metal3: bits & 1 != 0,
                        metal4: bits & 2 != 0,
                        metal4_family: bits & 4 != 0,
                        feature_profile: profile,
                        ..PerProcessFlags::default()
                    };
                    let receipts = NvramReceipts { metal3, metal4 };
                    let advertised = decide(true, &flags, &receipts);
                    for raw in 1001u32..=1009 {
                        assert!(
                            !advertised.supports_family_raw(raw),
                            "raw {raw} advertised for bits {bits:03b}, profile {profile:#x}"
                        );
                    }
                    assert!(!advertised.contains(GpuFamily::Apple1));
                    assert!(!advertised.contains(GpuFamily::Apple9));
                    assert!(advertised.iter().all(|family| !family.is_apple()));
                    assert!(
                        advertised
                            .iter()
                            .all(|family| ADVERTISABLE_FAMILIES.contains(&family))
                    );
                }
            }
        }
    }
}

#[test]
fn advertised_set_is_monotonic_in_the_flags() {
    let subset = |small: AdvertisedFamilies, large: AdvertisedFamilies| {
        small.iter().all(|family| large.contains(family))
    };
    for receipts in [NvramReceipts::NONE, NvramReceipts::ALL_ON] {
        for bits in 0u8..8 {
            let base = flags(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let base_set = decide(true, &base, &receipts);
            for more in 0u8..8 {
                if bits & more != bits {
                    continue;
                }
                let open = flags(more & 1 != 0, more & 2 != 0, more & 4 != 0);
                let open_set = decide(true, &open, &receipts);
                assert!(
                    subset(base_set, open_set),
                    "opening gates {bits:03b} -> {more:03b} removed a family"
                );
            }
        }
    }
}

#[test]
fn capabilities_never_disagree_with_the_decision() {
    for bits in 0u8..8 {
        for metal4 in RECEIPT_STATES {
            let flags = flags(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let receipts = NvramReceipts {
                metal3: ReceiptState::On,
                metal4,
            };
            let advertised = decide(true, &flags, &receipts);
            let capabilities =
                Capabilities::resolve(true, &flags, &receipts, DeviceTraits::NATIVE_615);
            assert_eq!(capabilities.families(), advertised);
            for family in nvmtl_caps::ALL_FAMILIES {
                assert_eq!(
                    capabilities.supports_family(family),
                    advertised.contains(family),
                    "{family} disagrees between Capabilities and decide"
                );
            }
            for raw in 1001u32..=1009 {
                assert!(!capabilities.supports_family_raw(raw));
            }
        }
    }
}

#[test]
fn no_device_means_no_capabilities() {
    let capabilities = Capabilities::resolve(
        false,
        &PerProcessFlags::ALL_OPT_INS,
        &NvramReceipts::ALL_ON,
        DeviceTraits::NATIVE_615,
    );
    assert_eq!(capabilities, Capabilities::absent());
    assert!(capabilities.families().is_empty());
    assert!(!capabilities.metal4_objects);
    assert!(!capabilities.binary_archives);
    assert!(!capabilities.tessellation);
}
