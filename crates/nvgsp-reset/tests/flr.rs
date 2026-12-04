//! PCIe FLR / parent-bus reset decision and success predicates.

use nvgsp_reset::flr::{
    BusResetSkip, FlrSkip, ResetMechanism, bar0_ok, bus_reset_preconditions, bus_reset_succeeded,
    flr_preconditions, flr_requested, flr_succeeded, hardware_reset_succeeded, mechanism,
};
use nvgsp_reset::hw::HardwareReset;

#[test]
fn nvgsp_flr_mode_table() {
    assert_eq!(mechanism(0), ResetMechanism::SoftUnload);
    assert_eq!(mechanism(b'0'), ResetMechanism::SoftUnload);
    assert_eq!(mechanism(b'1'), ResetMechanism::FunctionLevel);
    assert_eq!(mechanism(b'2'), ResetMechanism::ParentBus);
    for other in [b'3', b'x', b' ', 0xff] {
        assert_eq!(mechanism(other), ResetMechanism::SoftUnload, "{other}");
    }
    assert!(!flr_requested(0));
    assert!(!flr_requested(b'0'));
    assert!(flr_requested(b'1'));
    assert!(flr_requested(b'2'));

    // A hardware reset never runs the forced GSP unload.
    assert!(ResetMechanism::SoftUnload.runs_soft_unload());
    assert!(!ResetMechanism::FunctionLevel.runs_soft_unload());
    assert!(!ResetMechanism::ParentBus.runs_soft_unload());
    assert!(!ResetMechanism::SoftUnload.is_bus_reset());
    assert!(!ResetMechanism::FunctionLevel.is_bus_reset());
    assert!(ResetMechanism::ParentBus.is_bus_reset());
}

#[test]
fn flr_precondition_order() {
    assert_eq!(
        flr_preconditions(false, true, 0x10),
        Err(FlrSkip::NoPciDevice)
    );
    // No PCIe capability wins over "not FLR capable" because it is checked
    // first only after `flrCapable_`; the C++ order is pci, capable, offset.
    assert_eq!(
        flr_preconditions(true, false, 0),
        Err(FlrSkip::NotFlrCapable)
    );
    assert_eq!(
        flr_preconditions(true, true, 0),
        Err(FlrSkip::NoPcieCapability)
    );
    assert_eq!(flr_preconditions(true, true, 0x40), Ok(()));
}

#[test]
fn bus_reset_precondition_order() {
    assert_eq!(
        bus_reset_preconditions(false, true, true),
        Err(BusResetSkip::NoPciDevice)
    );
    assert_eq!(
        bus_reset_preconditions(true, false, false),
        Err(BusResetSkip::NoUpstreamBridge)
    );
    assert_eq!(
        bus_reset_preconditions(true, true, false),
        Err(BusResetSkip::BridgeControlInvalid)
    );
    assert_eq!(bus_reset_preconditions(true, true, true), Ok(()));
}

#[test]
fn bar0_and_identity_predicates() {
    assert!(!bar0_ok(0, 0), "an unassigned BAR0 is not a success");
    assert!(!bar0_ok(0x1234_0000, 0xffff_ffff));
    assert!(!bar0_ok(0x1234_0000, 0));
    assert!(bar0_ok(0x1234_0000, 0x1234_0000));

    assert!(flr_succeeded(true, 0x10de, true, true));
    assert!(!flr_succeeded(false, 0x10de, true, true));
    assert!(!flr_succeeded(true, 0x8086, true, true));
    assert!(!flr_succeeded(true, 0x10de, false, true));
    assert!(!flr_succeeded(true, 0x10de, true, false));

    assert!(bus_reset_succeeded(0x10de, true, true));
    assert!(!bus_reset_succeeded(0x10de, true, false));
    assert!(!bus_reset_succeeded(0x10de, false, true));
    assert!(!bus_reset_succeeded(0x1234, true, true));
}

#[test]
fn a_reset_that_never_ran_is_not_a_success() {
    let not_applied = HardwareReset {
        applied: false,
        done: true,
        vendor_ok: true,
        bar_ok: true,
    };
    assert!(!not_applied.succeeded());
    assert!(!hardware_reset_succeeded(&not_applied));

    let complete = HardwareReset {
        applied: true,
        done: true,
        vendor_ok: true,
        bar_ok: true,
    };
    assert!(complete.succeeded());
    assert!(hardware_reset_succeeded(&complete));

    // One missing predicate is enough.
    for broken in [
        HardwareReset {
            done: false,
            ..complete
        },
        HardwareReset {
            vendor_ok: false,
            ..complete
        },
        HardwareReset {
            bar_ok: false,
            ..complete
        },
    ] {
        assert!(!broken.succeeded(), "{broken:?}");
    }
}
