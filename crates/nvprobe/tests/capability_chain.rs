//! Capability-chain walk on synthetic config spaces.
//!
//! The walk is what decides whether `NVMSIProbe` sees an MSI capability at
//! all, so the cases that matter are the ones a real device can present:
//! MSI at 0x50, MSI-X instead, no list, a loop, and a next pointer that is
//! not a pointer.

use nvprobe::caps::{
    MAX_CAPABILITIES, PCI_CAP_ID_MSI, PCI_CAP_ID_MSIX, PCI_CAP_ID_PM, PCI_CAP_ID_VENDOR, WalkEnd,
    find_capability, walk_capabilities,
};
use nvprobe::msi::MsiProbeSnapshot;
use nvprobe::pci::{ConfigSpace, PCI_STATUS_CAPABILITIES};

fn config_with_list() -> ConfigSpace {
    let mut config = ConfigSpace::zeroed(256);
    config.set_ids(0x10de, 0x2704);
    config.set_u16(0x06, PCI_STATUS_CAPABILITIES);
    config
}

fn add_capability(config: &mut ConfigSpace, offset: u8, id: u8, next: u8) {
    config.set_u8(u16::from(offset), id);
    config.set_u8(u16::from(offset) + 1, next);
    // MSI control word, so a found capability also decodes.
    config.set_u16(u16::from(offset) + 2, 0x0083);
}

#[test]
fn msi_at_0x50_is_found_and_decoded() {
    let mut config = config_with_list();
    config.set_u8(0x34, 0x50);
    add_capability(&mut config, 0x50, PCI_CAP_ID_MSI, 0);

    let walk = walk_capabilities(&config);
    assert_eq!(walk.end, WalkEnd::EndOfList);
    assert_eq!(walk.entries.len(), 1);
    assert_eq!(walk.entries[0].offset, 0x50);
    assert_eq!(walk.entries[0].id, PCI_CAP_ID_MSI);
    assert_eq!(find_capability(&config, PCI_CAP_ID_MSI), Some(0x50));

    let snapshot = MsiProbeSnapshot::read(&config, None);
    assert_eq!(snapshot.cap_offset, 0x50);
    assert_eq!(snapshot.control, 0x0083);
}

#[test]
fn msix_installed_means_no_msi_capability() {
    let mut config = config_with_list();
    config.set_u8(0x34, 0x60);
    add_capability(&mut config, 0x60, PCI_CAP_ID_MSIX, 0);

    let walk = walk_capabilities(&config);
    assert_eq!(walk.ids().collect::<Vec<_>>(), vec![PCI_CAP_ID_MSIX]);
    assert_eq!(find_capability(&config, PCI_CAP_ID_MSIX), Some(0x60));
    assert_eq!(find_capability(&config, PCI_CAP_ID_MSI), None);
    // The report must publish the zeroed form, not read at offset 0.
    let snapshot = MsiProbeSnapshot::read(&config, None);
    assert_eq!(snapshot.cap_offset, 0);
    assert_eq!(snapshot.control, 0);
}

#[test]
fn no_capability_list_bit() {
    let mut config = ConfigSpace::zeroed(256);
    config.set_ids(0x10de, 0x2704);
    config.set_u8(0x34, 0x50);
    add_capability(&mut config, 0x50, PCI_CAP_ID_MSI, 0);

    let walk = walk_capabilities(&config);
    assert!(walk.entries.is_empty());
    assert_eq!(walk.end, WalkEnd::NoCapabilityList);
    assert_eq!(find_capability(&config, PCI_CAP_ID_MSI), None);
}

#[test]
fn missing_msi_when_only_pm_is_advertised() {
    let mut config = config_with_list();
    config.set_u8(0x34, 0x40);
    add_capability(&mut config, 0x40, PCI_CAP_ID_PM, 0);
    let walk = walk_capabilities(&config);
    assert_eq!(walk.find(PCI_CAP_ID_MSI), None);
    assert_eq!(walk.end, WalkEnd::EndOfList);
}

#[test]
fn two_node_loop_terminates_and_still_reports_msi() {
    let mut config = config_with_list();
    config.set_u8(0x34, 0x50);
    add_capability(&mut config, 0x50, PCI_CAP_ID_PM, 0x60);
    add_capability(&mut config, 0x60, PCI_CAP_ID_MSI, 0x50);

    let walk = walk_capabilities(&config);
    assert_eq!(walk.entries.len(), 2);
    assert_eq!(walk.end, WalkEnd::Loop { at: 0x50 });
    assert_eq!(find_capability(&config, PCI_CAP_ID_MSI), Some(0x60));
}

#[test]
fn self_referencing_capability_terminates() {
    let mut config = config_with_list();
    config.set_u8(0x34, 0x50);
    add_capability(&mut config, 0x50, PCI_CAP_ID_MSI, 0x50);
    let walk = walk_capabilities(&config);
    assert_eq!(walk.entries.len(), 1);
    assert_eq!(walk.end, WalkEnd::Loop { at: 0x50 });
    assert_eq!(find_capability(&config, PCI_CAP_ID_MSI), Some(0x50));
}

#[test]
fn next_pointer_below_the_header_is_rejected() {
    let mut config = config_with_list();
    config.set_u8(0x34, 0x50);
    add_capability(&mut config, 0x50, PCI_CAP_ID_MSI, 0x10);
    let walk = walk_capabilities(&config);
    assert_eq!(
        walk.end,
        WalkEnd::BadPointer {
            from: 0x50,
            value: 0x10
        }
    );
    // The entry that pointed at the bad address is still recorded.
    assert_eq!(walk.entries.len(), 1);
}

#[test]
fn unaligned_next_pointer_is_rejected() {
    let mut config = config_with_list();
    config.set_u8(0x34, 0x50);
    add_capability(&mut config, 0x50, PCI_CAP_ID_MSI, 0x4e);
    assert_eq!(
        walk_capabilities(&config).end,
        WalkEnd::BadPointer {
            from: 0x50,
            value: 0x4e
        }
    );
}

#[test]
fn entry_cap_wins_over_a_cycle() {
    let mut config = config_with_list();
    config.set_u8(0x34, 0x40);
    for index in 0..MAX_CAPABILITIES {
        let offset = u8::try_from(0x40 + index * 4).unwrap();
        let next = if index + 1 == MAX_CAPABILITIES {
            0x40
        } else {
            u8::try_from(0x40 + (index + 1) * 4).unwrap()
        };
        add_capability(&mut config, offset, PCI_CAP_ID_VENDOR, next);
    }
    let walk = walk_capabilities(&config);
    assert_eq!(walk.entries.len(), MAX_CAPABILITIES);
    assert_eq!(walk.end, WalkEnd::Limit);
}

#[test]
fn full_chain_pm_msi_msix() {
    let mut config = config_with_list();
    config.set_u8(0x34, 0x40);
    add_capability(&mut config, 0x40, PCI_CAP_ID_PM, 0x50);
    add_capability(&mut config, 0x50, PCI_CAP_ID_MSI, 0x90);
    add_capability(&mut config, 0x90, PCI_CAP_ID_MSIX, 0);

    let walk = walk_capabilities(&config);
    assert_eq!(
        walk.ids().collect::<Vec<_>>(),
        vec![PCI_CAP_ID_PM, PCI_CAP_ID_MSI, PCI_CAP_ID_MSIX]
    );
    assert_eq!(walk.find(PCI_CAP_ID_MSI), Some(0x50));
    assert_eq!(walk.find(PCI_CAP_ID_MSIX), Some(0x90));
    assert_eq!(walk.end, WalkEnd::EndOfList);
}

#[test]
fn first_match_wins_when_the_id_repeats() {
    let mut config = config_with_list();
    config.set_u8(0x34, 0x50);
    add_capability(&mut config, 0x50, PCI_CAP_ID_MSI, 0x70);
    add_capability(&mut config, 0x70, PCI_CAP_ID_MSI, 0);
    assert_eq!(find_capability(&config, PCI_CAP_ID_MSI), Some(0x50));
}

#[test]
fn short_config_image_cannot_walk_past_its_end() {
    // 64 bytes: 0x34 is beyond the image and reads as 0xff, which is neither
    // aligned nor inside the space.
    let mut config = ConfigSpace::from_bytes(&[0xff; 64]);
    config.set_u16(0x06, PCI_STATUS_CAPABILITIES);
    let walk = walk_capabilities(&config);
    assert!(walk.entries.is_empty());
    assert_eq!(
        walk.end,
        WalkEnd::BadPointer {
            from: 0x34,
            value: 0xff
        }
    );
}
