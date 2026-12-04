//! The `NVMSIProbe-*` report: keys, widths, order and the log line.

use nvprobe::msi::{MAX_PUBLISHED_SPECIFIERS, MsiProbeSnapshot};
use nvprobe::pci::{ConfigSpace, PCI_STATUS_CAPABILITIES};
use nvprobe::props::Width;

fn config_with_msi(control: u16) -> ConfigSpace {
    let mut config = ConfigSpace::zeroed(256);
    config.set_ids(0x10de, 0x2704);
    config.set_u16(0x06, PCI_STATUS_CAPABILITIES);
    config.set_u8(0x34, 0x50);
    config.set_u8(0x50, 0x05);
    config.set_u8(0x51, 0);
    config.set_u16(0x52, control);
    config.set_u32(0x54, 0xfee0_0000);
    config.set_u32(0x58, 0x0000_0000);
    config.set_u16(0x5c, 0x4021);
    config.set_u16(0x04, 0x0003);
    config
}

#[test]
fn reported_keys_and_widths_are_exact() {
    let snapshot = MsiProbeSnapshot::read(&config_with_msi(0x0083), None);
    let bag = snapshot.properties();

    let keys: Vec<&str> = bag.keys().collect();
    assert_eq!(
        keys,
        vec![
            "NVMSIProbe-vendor-device",
            "NVMSIProbe-cap",
            "NVMSIProbe-ctrl",
            "NVMSIProbe-addr-lo",
            "NVMSIProbe-addr-hi",
            "NVMSIProbe-data",
            "NVMSIProbe-command",
        ],
        "source order with no specifier array"
    );

    let widths = [
        ("NVMSIProbe-vendor-device", Width::U32),
        ("NVMSIProbe-cap", Width::U8),
        ("NVMSIProbe-ctrl", Width::U16),
        ("NVMSIProbe-addr-lo", Width::U32),
        ("NVMSIProbe-addr-hi", Width::U32),
        ("NVMSIProbe-data", Width::U16),
        ("NVMSIProbe-command", Width::U16),
    ];
    for (key, width) in widths {
        let value = bag.get(key).unwrap_or_else(|| panic!("{key} missing"));
        assert_eq!(value.width(), width, "{key}");
        assert_eq!(
            nvprobe::keys::property_width(key),
            Some(width),
            "{key} disagrees with the registry"
        );
    }

    assert_eq!(bag.get_u32("NVMSIProbe-vendor-device"), Some(0x2704));
    assert_eq!(bag.get_u8("NVMSIProbe-cap"), Some(0x50));
    assert_eq!(bag.get_u16("NVMSIProbe-ctrl"), Some(0x0083));
    assert_eq!(bag.get_u32("NVMSIProbe-addr-lo"), Some(0xfee0_0000));
    assert_eq!(bag.get_u32("NVMSIProbe-addr-hi"), Some(0));
    assert_eq!(bag.get_u16("NVMSIProbe-data"), Some(0x4021));
    assert_eq!(bag.get_u16("NVMSIProbe-command"), Some(3));
}

#[test]
fn specifier_array_adds_count_and_indexed_keys() {
    let specs = vec![
        vec![0x01, 0, 0, 0, 0x02, 0, 0, 0],
        vec![0x03, 0, 0, 0, 0x04, 0, 0, 0],
    ];
    let bag = MsiProbeSnapshot::read(&config_with_msi(0x0003), Some(&specs)).properties();
    let keys: Vec<&str> = bag.keys().collect();
    assert_eq!(
        keys,
        vec![
            "NVMSIProbe-vendor-device",
            "NVMSIProbe-cap",
            "NVMSIProbe-ctrl",
            "NVMSIProbe-addr-lo",
            "NVMSIProbe-addr-hi",
            "NVMSIProbe-data",
            "NVMSIProbe-command",
            "NVMSIProbe-spec-count",
            "NVMSIProbe-spec0",
            "NVMSIProbe-spec1",
        ]
    );
    assert_eq!(bag.get_u32("NVMSIProbe-spec-count"), Some(2));
    assert_eq!(bag.get_u64("NVMSIProbe-spec0"), Some(0x0000_0002_0000_0001));
    assert_eq!(bag.get("NVMSIProbe-spec0").unwrap().width(), Width::U64);
    assert_eq!(
        nvprobe::keys::property_width("NVMSIProbe-spec1"),
        Some(Width::U64)
    );
}

#[test]
fn empty_specifier_array_still_reports_a_count() {
    let bag = MsiProbeSnapshot::read(&config_with_msi(0x0003), Some(&[])).properties();
    assert_eq!(bag.get_u32("NVMSIProbe-spec-count"), Some(0));
    assert!(!bag.contains("NVMSIProbe-spec0"));
}

#[test]
fn specifiers_are_capped_at_four_keys() {
    let specs: Vec<Vec<u8>> = (0..8).map(|index| vec![index as u8; 8]).collect();
    let bag = MsiProbeSnapshot::read(&config_with_msi(0x0003), Some(&specs)).properties();
    assert_eq!(bag.get_u32("NVMSIProbe-spec-count"), Some(8));
    for index in 0..MAX_PUBLISHED_SPECIFIERS {
        assert!(
            bag.contains(&format!("NVMSIProbe-spec{index}")),
            "spec{index}"
        );
    }
    assert!(!bag.contains("NVMSIProbe-spec4"));
}

#[test]
fn log_line_matches_the_source_format() {
    let snapshot = MsiProbeSnapshot::read(&config_with_msi(0x0083), None);
    assert_eq!(
        snapshot.log_line("pci10de,2704"),
        "NVMSIProbe pci10de,2704: cap=0x50 ctrl=0x83 addr=00000000fee00000 data=0x4021 cmd=0x3\n"
    );
}

#[test]
fn absent_capability_still_publishes_the_fixed_keys() {
    let mut config = ConfigSpace::zeroed(256);
    config.set_ids(0x10de, 0x2704);
    config.set_u16(0x04, 0x0007);
    let snapshot = MsiProbeSnapshot::read(&config, None);
    let bag = snapshot.properties();
    assert_eq!(bag.len(), 7);
    assert_eq!(bag.get_u8("NVMSIProbe-cap"), Some(0));
    assert_eq!(bag.get_u16("NVMSIProbe-ctrl"), Some(0));
    assert_eq!(bag.get_u16("NVMSIProbe-command"), Some(7));
    assert_eq!(
        snapshot.log_line("gpu"),
        "NVMSIProbe gpu: cap=0x0 ctrl=0x0 addr=0000000000000000 data=0x0 cmd=0x7\n"
    );
}
