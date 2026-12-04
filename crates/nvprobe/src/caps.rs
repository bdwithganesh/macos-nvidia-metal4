//! PCI capability-list walk.
//!
//! `IOPCIDevice::findPCICapability(id, &cap)` is what `NVMSIProbe` calls; the
//! walk itself lives in IOPCIFamily::ApplePCISlot. It is ported here because
//! every diagnostic depends on it finding (or not finding) the MSI capability
//! at the right offset, and because a malformed chain must not spin.
//!
//! Rules taken from the PCI Local Bus Specification, rev. 3:
//!
//! * The list is valid only when status bit 4 (`kIOPCIStatusCapabilities`) is
//!   set; otherwise the pointer at 0x34 is not a pointer.
//! * Offset 0 in the pointer register means "no capabilities".
//! * A capability offset is 4-byte aligned and at least 0x40; the low two bits
//!   are reserved.
//! * Walking more than 48 entries means the chain is lying.
//! * Revisiting an offset is a loop, not a long chain.

use crate::pci::{PCI_CAPABILITY_POINTER, PCI_STATUS, PCI_STATUS_CAPABILITIES, PciConfig};

pub const PCI_CAP_ID_PM: u8 = 0x01;
pub const PCI_CAP_ID_MSI: u8 = 0x05;
pub const PCI_CAP_ID_VENDOR: u8 = 0x09;
pub const PCI_CAP_ID_MSIX: u8 = 0x11;

/// Lowest legal capability offset: the 16-byte header plus the 48-byte
/// allocation for the six BARs ends at 0x40.
pub const PCI_CAP_FIRST_OFFSET: u8 = 0x40;
/// Maximum number of capabilities a conforming device advertises.
pub const MAX_CAPABILITIES: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CapabilityEntry {
    /// Offset of the capability ID byte.
    pub offset: u8,
    pub id: u8,
    /// Next-pointer byte at `offset + 1`; 0 terminates the list.
    pub next: u8,
}

/// Why the walk stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkEnd {
    /// Reached a next-pointer of 0.
    EndOfList,
    /// Status bit 4 is clear: the 0x34 byte is not a capability pointer.
    NoCapabilityList,
    /// A pointer is unaligned, below 0x40, or past a short config image.
    BadPointer { from: u8, value: u8 },
    /// The chain revisited `at`.
    Loop { at: u8 },
    /// More than [`MAX_CAPABILITIES`] entries.
    Limit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapabilityWalk {
    pub entries: Vec<CapabilityEntry>,
    pub end: WalkEnd,
}

impl CapabilityWalk {
    /// Offset of the first capability with `id`, if the walk visited one.
    pub fn find(&self, id: u8) -> Option<u8> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| entry.offset)
    }

    pub fn ids(&self) -> impl Iterator<Item = u8> + '_ {
        self.entries.iter().map(|entry| entry.id)
    }
}

fn valid_pointer(pointer: u8) -> bool {
    pointer >= PCI_CAP_FIRST_OFFSET && pointer & 0x03 == 0
}

/// Walk the whole chain from 0x34, recording every entry.
pub fn walk_capabilities<C: PciConfig + ?Sized>(config: &C) -> CapabilityWalk {
    let mut entries = Vec::new();
    if config.read16(PCI_STATUS) & PCI_STATUS_CAPABILITIES == 0 {
        return CapabilityWalk {
            entries,
            end: WalkEnd::NoCapabilityList,
        };
    }
    let mut pointer = config.read8(PCI_CAPABILITY_POINTER);
    if pointer == 0 {
        return CapabilityWalk {
            entries,
            end: WalkEnd::EndOfList,
        };
    }
    if !valid_pointer(pointer) {
        return CapabilityWalk {
            entries,
            end: WalkEnd::BadPointer {
                from: PCI_CAPABILITY_POINTER as u8,
                value: pointer,
            },
        };
    }

    let mut visited = [false; 256];
    loop {
        if entries.len() >= MAX_CAPABILITIES {
            return CapabilityWalk {
                entries,
                end: WalkEnd::Limit,
            };
        }
        if visited[usize::from(pointer)] {
            return CapabilityWalk {
                entries,
                end: WalkEnd::Loop { at: pointer },
            };
        }
        visited[usize::from(pointer)] = true;

        let offset = u16::from(pointer);
        let id = config.read8(offset);
        let next = config.read8(offset + 1);
        entries.push(CapabilityEntry {
            offset: pointer,
            id,
            next,
        });

        if next == 0 {
            return CapabilityWalk {
                entries,
                end: WalkEnd::EndOfList,
            };
        }
        if !valid_pointer(next) {
            return CapabilityWalk {
                entries,
                end: WalkEnd::BadPointer {
                    from: pointer,
                    value: next,
                },
            };
        }
        pointer = next;
    }
}

/// `findPCICapability(id, &cap)`: the offset of the first match.
pub fn find_capability<C: PciConfig + ?Sized>(config: &C, id: u8) -> Option<u8> {
    walk_capabilities(config).find(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pci::ConfigSpace;

    fn with_list() -> ConfigSpace {
        let mut cfg = ConfigSpace::zeroed(256);
        cfg.set_u16(PCI_STATUS, PCI_STATUS_CAPABILITIES);
        cfg
    }

    fn cap(cfg: &mut ConfigSpace, offset: u8, id: u8, next: u8) {
        cfg.set_u8(u16::from(offset), id);
        cfg.set_u8(u16::from(offset) + 1, next);
    }

    #[test]
    fn msi_at_0x50() {
        let mut cfg = with_list();
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0x50);
        cap(&mut cfg, 0x50, PCI_CAP_ID_MSI, 0);
        let walk = walk_capabilities(&cfg);
        assert_eq!(
            walk.entries,
            vec![CapabilityEntry {
                offset: 0x50,
                id: 0x05,
                next: 0
            }]
        );
        assert_eq!(walk.end, WalkEnd::EndOfList);
        assert_eq!(walk.find(PCI_CAP_ID_MSI), Some(0x50));
        assert_eq!(walk.find(PCI_CAP_ID_MSIX), None);
    }

    #[test]
    fn msix_chain_skips_msi() {
        let mut cfg = with_list();
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0x60);
        cap(&mut cfg, 0x60, PCI_CAP_ID_MSIX, 0);
        let walk = walk_capabilities(&cfg);
        assert_eq!(walk.ids().collect::<Vec<_>>(), vec![0x11]);
        assert_eq!(walk.find(PCI_CAP_ID_MSIX), Some(0x60));
        assert_eq!(walk.find(PCI_CAP_ID_MSI), None);
    }

    #[test]
    fn two_capabilities_in_order() {
        let mut cfg = with_list();
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0x40);
        cap(&mut cfg, 0x40, PCI_CAP_ID_PM, 0x50);
        cap(&mut cfg, 0x50, PCI_CAP_ID_MSI, 0x70);
        cap(&mut cfg, 0x70, PCI_CAP_ID_VENDOR, 0);
        let walk = walk_capabilities(&cfg);
        assert_eq!(walk.ids().collect::<Vec<_>>(), vec![0x01, 0x05, 0x09]);
        assert_eq!(walk.find(PCI_CAP_ID_MSI), Some(0x50));
        assert_eq!(walk.end, WalkEnd::EndOfList);
    }

    #[test]
    fn no_status_bit_means_no_list() {
        let mut cfg = ConfigSpace::zeroed(256);
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0x50);
        cap(&mut cfg, 0x50, PCI_CAP_ID_MSI, 0);
        let walk = walk_capabilities(&cfg);
        assert!(walk.entries.is_empty());
        assert_eq!(walk.end, WalkEnd::NoCapabilityList);
        assert_eq!(find_capability(&cfg, PCI_CAP_ID_MSI), None);
    }

    #[test]
    fn null_pointer_is_end_of_list() {
        let mut cfg = with_list();
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0);
        let walk = walk_capabilities(&cfg);
        assert!(walk.entries.is_empty());
        assert_eq!(walk.end, WalkEnd::EndOfList);
    }

    #[test]
    fn pointer_below_header_is_rejected() {
        let mut cfg = with_list();
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0x10);
        let walk = walk_capabilities(&cfg);
        assert_eq!(
            walk.end,
            WalkEnd::BadPointer {
                from: 0x34,
                value: 0x10
            }
        );
        assert!(walk.entries.is_empty());
    }

    #[test]
    fn unaligned_pointer_is_rejected() {
        let mut cfg = with_list();
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0x51);
        assert_eq!(
            walk_capabilities(&cfg).end,
            WalkEnd::BadPointer {
                from: 0x34,
                value: 0x51
            }
        );
    }

    #[test]
    fn next_pointer_loop_is_detected() {
        let mut cfg = with_list();
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0x50);
        cap(&mut cfg, 0x50, PCI_CAP_ID_PM, 0x60);
        cap(&mut cfg, 0x60, PCI_CAP_ID_MSI, 0x50);
        let walk = walk_capabilities(&cfg);
        assert_eq!(walk.ids().collect::<Vec<_>>(), vec![0x01, 0x05]);
        assert_eq!(walk.end, WalkEnd::Loop { at: 0x50 });
        assert_eq!(walk.find(PCI_CAP_ID_MSI), Some(0x60));
    }

    #[test]
    fn self_loop_is_detected() {
        let mut cfg = with_list();
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0x50);
        cap(&mut cfg, 0x50, PCI_CAP_ID_MSI, 0x50);
        let walk = walk_capabilities(&cfg);
        assert_eq!(walk.entries.len(), 1);
        assert_eq!(walk.end, WalkEnd::Loop { at: 0x50 });
    }

    #[test]
    fn zero_next_after_malformed_next_is_still_recorded() {
        // 0x50 points at 0x4e (unaligned): the entry at 0x50 is visited and
        // then the walk stops, which is what makes the diagnosis possible.
        let mut cfg = with_list();
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0x50);
        cap(&mut cfg, 0x50, PCI_CAP_ID_MSI, 0x4e);
        let walk = walk_capabilities(&cfg);
        assert_eq!(walk.entries.len(), 1);
        assert_eq!(
            walk.end,
            WalkEnd::BadPointer {
                from: 0x50,
                value: 0x4e
            }
        );
    }

    #[test]
    fn chain_limit_stops_a_lying_list() {
        // 0x40 ..= 0xfc is 48 entries, and the last one points back at 0x40.
        // The loop guard would also catch it, but the entry cap must win first
        // so a long chain cannot allocate without bound.
        let mut cfg = with_list();
        cfg.set_u8(PCI_CAPABILITY_POINTER, 0x40);
        for i in 0..MAX_CAPABILITIES {
            let offset = u8::try_from(0x40 + i * 4).unwrap();
            let next = if i + 1 == MAX_CAPABILITIES {
                0x40
            } else {
                u8::try_from(0x40 + (i + 1) * 4).unwrap()
            };
            cfg.set_u8(u16::from(offset), PCI_CAP_ID_VENDOR);
            cfg.set_u8(u16::from(offset) + 1, next);
        }
        let walk = walk_capabilities(&cfg);
        assert_eq!(walk.entries.len(), MAX_CAPABILITIES);
        assert_eq!(walk.end, WalkEnd::Limit);
    }

    #[test]
    fn short_config_image_reads_as_all_ones_and_fails_safe() {
        let mut cfg = ConfigSpace::from_bytes(&[0xff; 64]);
        cfg.set_u16(PCI_STATUS, PCI_STATUS_CAPABILITIES);
        // 0x34 reads 0xff from the image: unaligned/out of range.
        let walk = walk_capabilities(&cfg);
        assert!(walk.entries.is_empty());
        assert_eq!(
            walk.end,
            WalkEnd::BadPointer {
                from: 0x34,
                value: 0xff
            }
        );
    }
}
