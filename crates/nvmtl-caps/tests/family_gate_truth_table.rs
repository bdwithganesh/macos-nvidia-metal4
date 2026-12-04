//! `nvMTLFamilyAllowed()` truth table.
//!
//! The first test is a line-for-line port of the expectations in
//! `C:\hw\src\tests\test_nvmtl_family_gate.py:37-53`, which compiles
//! `NVMTLFamilyGate.h` with the host C compiler. The rest fills the gaps that
//! harness leaves: every gate combination, the raw-value form, and unknown
//! values.

use nvmtl_caps::{FamilyGates, GpuFamily, family_allowed, family_allowed_raw};

fn baseline_is_allowed(gates: FamilyGates) -> bool {
    nvmtl_caps::BASELINE_FAMILIES
        .iter()
        .all(|family| gates.allowed(*family))
}

#[test]
fn matches_the_python_family_gate_harness() {
    let none = FamilyGates::new(false, false, false);
    let m3 = FamilyGates::new(true, false, false);
    let m4proc = FamilyGates::new(false, true, false);
    let m4full = FamilyGates::new(false, true, true);
    let m4receipt_only = FamilyGates::new(false, false, true);

    assert!(
        family_allowed(GpuFamily::Mac2, Some(&none)),
        "Mac2 baseline"
    );
    assert!(
        family_allowed(GpuFamily::Common1, Some(&none)),
        "Common1 baseline"
    );
    assert!(
        family_allowed(GpuFamily::Common2, Some(&none)),
        "Common2 baseline"
    );
    assert!(
        family_allowed(GpuFamily::Common3, Some(&none)),
        "Common3 baseline"
    );
    assert!(
        family_allowed(GpuFamily::Mac1, Some(&none)),
        "Mac1 baseline (subset of Mac2)"
    );
    assert!(
        !family_allowed(GpuFamily::Apple9, Some(&none)),
        "Apple9 never"
    );
    assert!(
        !family_allowed(GpuFamily::Metal3, Some(&none)),
        "Metal3 off by default"
    );
    assert!(
        family_allowed(GpuFamily::Metal3, Some(&m3)),
        "Metal3 env opt-in"
    );
    assert!(
        !family_allowed(GpuFamily::Metal3, Some(&m4full)),
        "Metal3 ignores Metal4 bits"
    );
    assert!(
        !family_allowed(GpuFamily::Metal4, Some(&m4proc)),
        "Metal4 process-only stays off"
    );
    assert!(
        family_allowed(GpuFamily::Metal4, Some(&m4full)),
        "Metal4 receipt enables"
    );
    assert!(
        !family_allowed(GpuFamily::Metal4, Some(&m4receipt_only)),
        "Metal4 receipt without objects stays off"
    );
    assert!(
        family_allowed(GpuFamily::Mac2, None),
        "null gates still allow Mac2"
    );
    assert!(
        !family_allowed(GpuFamily::Metal3, None),
        "null gates reject Metal3"
    );
    assert!(
        nvmtl_caps::family_name(5002).starts_with('M'),
        "name Metal4"
    );
    assert_eq!(nvmtl_caps::family_name(42), "unknown", "name unknown");
}

#[test]
fn every_gate_combination_matches_the_policy() {
    for bits in 0u8..8 {
        let gates = FamilyGates::new(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        assert!(
            baseline_is_allowed(gates),
            "baseline must never depend on gates (bits {bits:03b})"
        );
        assert_eq!(
            gates.allowed(GpuFamily::Metal3),
            bits & 1 != 0,
            "Metal3 must follow only metal3OptIn (bits {bits:03b})"
        );
        assert_eq!(
            gates.allowed(GpuFamily::Metal4),
            bits & 6 == 6,
            "Metal4 needs objects AND family (bits {bits:03b})"
        );
        for family in [GpuFamily::Apple1, GpuFamily::Apple9] {
            assert!(
                !gates.allowed(family),
                "{family} must be refused (bits {bits:03b})"
            );
        }
    }
}

#[test]
fn raw_form_matches_the_enum_form_and_refuses_unknown_values() {
    for bits in 0u8..8 {
        let gates = FamilyGates::new(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
        for family in nvmtl_caps::ALL_FAMILIES {
            assert_eq!(
                family_allowed_raw(family.raw(), Some(&gates)),
                family_allowed(family, Some(&gates))
            );
        }
        for raw in [
            0u32, 42, 1000, 1002, 1007, 1010, 2000, 3000, 4001, 5000, 5003, 6000,
        ] {
            assert!(
                !family_allowed_raw(raw, Some(&gates)),
                "raw {raw} must be refused (bits {bits:03b})"
            );
        }
    }
    assert!(family_allowed_raw(2001, None));
    assert!(!family_allowed_raw(5001, None));
}

#[test]
fn constants_alias_the_documented_combinations() {
    assert_eq!(FamilyGates::NONE, FamilyGates::new(false, false, false));
    assert_eq!(
        FamilyGates::METAL3_OPT_IN,
        FamilyGates::new(true, false, false)
    );
    assert_eq!(
        FamilyGates::METAL4_OBJECTS_ONLY,
        FamilyGates::new(false, true, false)
    );
    assert_eq!(
        FamilyGates::METAL4_FULL,
        FamilyGates::new(false, true, true)
    );
    assert!(FamilyGates::METAL4_FULL.objects_enabled());
    assert!(!FamilyGates::METAL3_OPT_IN.objects_enabled());
}
