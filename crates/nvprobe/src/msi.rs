//! MSI / MSI-X capability decoding and the `NVMSIProbe` report.
//!
//! # What the source reports
//!
//! `NVMSIProbe::start` calls `findPCICapability(0x05, &cap)` and then reads a
//! fixed set of offsets. When the capability is absent (`cap == 0`) every
//! value except `command` and the id word is reported as zero:
//!
//! | Property | Width | Source |
//! |---|---:|---|
//! | `NVMSIProbe-vendor-device` | 32 | `configRead32(0) >> 16` |
//! | `NVMSIProbe-cap` | 8 | capability offset, 0 when absent |
//! | `NVMSIProbe-ctrl` | 16 | `cap + 2` |
//! | `NVMSIProbe-addr-lo` | 32 | `cap + 4` |
//! | `NVMSIProbe-addr-hi` | 32 | `cap + 8` |
//! | `NVMSIProbe-data` | 16 | `cap + 12` |
//! | `NVMSIProbe-command` | 16 | `0x04` |
//! | `NVMSIProbe-spec-count` | 32 | `IOInterruptSpecifiers` count |
//! | `NVMSIProbe-spec%u` | 64 | first 8 bytes of specifier `i`, up to 4 |
//!
//! Two quirks are preserved deliberately, because changing them would change
//! what the running probe publishes:
//!
//! * `NVMSIProbe-vendor-device` is the high half of the id dword, i.e. the
//!   *device* id only. For `10de:2704` it publishes `0x2704`.
//! * The offsets are fixed. For a 32-bit MSI capability the spec puts the
//!   message data at `+8` and a per-vector mask at `+12`, so `addr-hi` and
//!   `data` carry those fields instead of what their names suggest. The
//!   report keeps the raw reads and [`MsiProbeSnapshot::layout`] exposes the
//!   correction for anyone reading the values.
//!
//! [`MsiControl`] and [`MsixControl`] decode the bits the probe itself only
//! prints through `ctrl`; they exist so a caller can tell "enabled with 2
//! vectors" from "disabled", which the raw word does not make obvious.

use crate::caps::PCI_CAP_ID_MSI;
use crate::pci::PciConfig;
use crate::props::PropertyBag;

/// Number of `NVMSIProbe-spec%u` entries the source publishes.
pub const MAX_PUBLISHED_SPECIFIERS: usize = 4;

/// `snprintf(key, sizeof key, "NVMSIProbe-spec%u", i)`.
pub const SPECIFIER_KEY_TEMPLATE: &str = "NVMSIProbe-spec%u";

/// MSI message control bits (PCI MSI, 3.2.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MsiControl {
    pub raw: u16,
    pub enable: bool,
    /// Bits 1-3: number of messages the function *can* request, as `log2`.
    pub multi_message_capable: u8,
    /// Bits 4-6: number of messages the function *is* requesting, as `log2`.
    pub multi_message_enable: u8,
    /// Bit 7: 64-bit message address.
    pub is_64bit: bool,
    /// Bit 8: per-vector masking.
    pub per_vector_masking: bool,
    /// Bit 9: extended message data (reserved in MSI rev 3).
    pub extended_message_data: bool,
    /// Bit 10: MSI pending.
    pub pending: bool,
}

impl MsiControl {
    pub fn from_bits(raw: u16) -> Self {
        Self {
            raw,
            enable: raw & 0x0001 != 0,
            multi_message_capable: ((raw >> 1) & 0x07) as u8,
            multi_message_enable: ((raw >> 4) & 0x07) as u8,
            is_64bit: raw & 0x0080 != 0,
            per_vector_masking: raw & 0x0100 != 0,
            extended_message_data: raw & 0x0200 != 0,
            pending: raw & 0x0400 != 0,
        }
    }

    /// Vectors the function can request: `1 << mmc`.
    pub fn vectors_capable(&self) -> u16 {
        1u16 << self.multi_message_capable
    }

    /// Vectors the function is requesting: `1 << mme`.
    pub fn vectors_requested(&self) -> u16 {
        1u16 << self.multi_message_enable
    }

    /// The spec forbids `mme > mmc`; a device that publishes it is broken.
    pub fn mme_exceeds_mmc(&self) -> bool {
        self.multi_message_enable > self.multi_message_capable
    }

    /// MSI defines at most 32 vectors, so `mmc > 5` is out of spec.
    pub fn mmc_out_of_range(&self) -> bool {
        self.multi_message_capable > 5
    }

    /// Offset of the message data word from the capability header.
    pub fn data_offset(&self) -> u16 {
        if self.is_64bit { 12 } else { 8 }
    }

    /// Offset of the per-vector mask word, present only with bit 8 set.
    pub fn mask_offset(&self) -> Option<u16> {
        self.per_vector_masking.then(|| self.data_offset() + 2)
    }
}

/// MSI-X message control bits (PCI MSI-X, 6.2.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MsixControl {
    pub raw: u16,
    pub enable: bool,
    /// Bit 14: all vectors masked regardless of the table.
    pub function_mask: bool,
    /// Bits 0-10 + 1: number of table entries.
    pub table_size: u16,
}

impl MsixControl {
    /// Largest table the 11-bit size field can describe.
    pub const MAX_TABLE_SIZE: u16 = 0x0800;

    pub fn from_bits(raw: u16) -> Self {
        Self {
            raw,
            enable: raw & 0x8000 != 0,
            function_mask: raw & 0x4000 != 0,
            table_size: (raw & 0x07ff) + 1,
        }
    }
}

/// BIR and offset packed into a table or PBA register (MSI-X 6.2.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BirOffset {
    pub bir: u8,
    pub offset: u32,
}

pub fn decode_bir_offset(raw: u32) -> BirOffset {
    BirOffset {
        bir: (raw & 0x07) as u8,
        offset: raw & !0x07,
    }
}

/// One 16-byte MSI-X table entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MsixTableEntry {
    pub address: u64,
    pub data: u32,
    pub vector_control: u32,
}

impl MsixTableEntry {
    pub fn from_bytes(bytes: &[u8; 16]) -> Self {
        let mut low = [0u8; 4];
        let mut high = [0u8; 4];
        let mut data = [0u8; 4];
        let mut control = [0u8; 4];
        low.copy_from_slice(&bytes[0..4]);
        high.copy_from_slice(&bytes[4..8]);
        data.copy_from_slice(&bytes[8..12]);
        control.copy_from_slice(&bytes[12..16]);
        Self {
            address: u64::from(u32::from_le_bytes(low))
                | (u64::from(u32::from_le_bytes(high)) << 32),
            data: u32::from_le_bytes(data),
            vector_control: u32::from_le_bytes(control),
        }
    }

    /// Bit 0 of the vector control word.
    pub fn masked(&self) -> bool {
        self.vector_control & 0x1 != 0
    }
}

/// Effective per-vector mask word for an MSI capability.
///
/// The mask register holds 32 bits, one per vector, but only as many bits as
/// the function requests are meaningful; reserved bits read as 1 and must be
/// ignored. With `mme == 7` the function asks for 128 vectors, more than the
/// mask word can describe, so the whole word is returned.
pub fn msi_masked_vectors(control: MsiControl, mask_word: u32) -> u32 {
    let vectors = control.vectors_requested();
    if vectors >= 32 {
        return mask_word;
    }
    let meaningful = (1u32 << vectors) - 1;
    mask_word & meaningful
}

/// A masked MSI-X vector is masked by its table entry *or* by the function
/// mask bit.
pub fn msix_vector_masked(entry: MsixTableEntry, function_mask: bool) -> bool {
    entry.masked() || function_mask
}

/// The exact values `NVMSIProbe::start` reads and publishes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MsiProbeSnapshot {
    pub cap_offset: u8,
    pub control: u16,
    pub address_lo: u32,
    pub address_hi: u32,
    pub data: u16,
    pub command: u16,
    /// `configRead32(0) >> 16`; the device id for a normal function.
    pub vendor_device: u32,
    /// The `IOInterruptSpecifiers` array as bytes per element. `None` means
    /// the property was absent; `Some(vec![])` is an empty array, which the
    /// source still reports through `spec-count`.
    pub specifiers: Option<Vec<Vec<u8>>>,
}

impl MsiProbeSnapshot {
    pub fn read<C: PciConfig + ?Sized>(config: &C, specifiers: Option<&[Vec<u8>]>) -> Self {
        let cap_offset = crate::caps::find_capability(config, PCI_CAP_ID_MSI).unwrap_or(0);
        // The ternary in the source: when the capability is absent, no offset
        // read happens at all and the value is zero, not whatever lives at
        // offset 2/4/8/12 of the header.
        let (control, address_lo, address_hi, data) = if cap_offset != 0 {
            let base = u16::from(cap_offset);
            (
                config.read16(base + 2),
                config.read32(base + 4),
                config.read32(base + 8),
                config.read16(base + 12),
            )
        } else {
            (0, 0, 0, 0)
        };
        Self {
            cap_offset,
            control,
            address_lo,
            address_hi,
            data,
            command: config.read16(crate::pci::PCI_COMMAND),
            vendor_device: config.read32(0) >> 16,
            specifiers: specifiers.map(<[Vec<u8>]>::to_vec),
        }
    }

    /// `ctrl` decoded, plus the offset correction for a 32-bit capability.
    pub fn layout(&self) -> Option<MsiControl> {
        (self.cap_offset != 0).then(|| MsiControl::from_bits(self.control))
    }

    /// Whether the fixed reads in the source land on the spec-defined fields.
    /// False for a 32-bit capability, where `address_hi`/`data` are not those
    /// fields.
    pub fn offsets_match_spec(&self) -> bool {
        self.layout().is_none_or(|control| control.is_64bit)
    }

    /// Publish the report the same way the kext does, in source order.
    pub fn properties(&self) -> PropertyBag {
        let mut bag = PropertyBag::new();
        bag.set_u32("NVMSIProbe-vendor-device", self.vendor_device);
        bag.set_u8("NVMSIProbe-cap", self.cap_offset);
        bag.set_u16("NVMSIProbe-ctrl", self.control);
        bag.set_u32("NVMSIProbe-addr-lo", self.address_lo);
        bag.set_u32("NVMSIProbe-addr-hi", self.address_hi);
        bag.set_u16("NVMSIProbe-data", self.data);
        bag.set_u16("NVMSIProbe-command", self.command);
        if let Some(specifiers) = &self.specifiers {
            bag.set_u32(
                "NVMSIProbe-spec-count",
                u32::try_from(specifiers.len()).unwrap_or(u32::MAX),
            );
            for (index, specifier) in specifiers.iter().take(MAX_PUBLISHED_SPECIFIERS).enumerate() {
                bag.set_u64(
                    &format!("NVMSIProbe-spec{index}"),
                    decode_specifier(specifier),
                );
            }
        }
        bag
    }

    /// `IOLog("NVMSIProbe %s: cap=0x%x ctrl=0x%x addr=%08x%08x data=0x%x cmd=0x%x\n", ...)`.
    pub fn log_line(&self, service_name: &str) -> String {
        format!(
            "NVMSIProbe {service_name}: cap=0x{:x} ctrl=0x{:x} addr={:08x}{:08x} data=0x{:x} cmd=0x{:x}\n",
            self.cap_offset,
            self.control,
            self.address_hi,
            self.address_lo,
            self.data,
            self.command
        )
    }
}

/// `(UInt64(p[1]) << 32) | p[0]` over the first two words; a shorter element
/// publishes zero, exactly like the `d->getLength() >= 8` guard.
pub fn decode_specifier(bytes: &[u8]) -> u64 {
    if bytes.len() < 8 {
        return 0;
    }
    let mut word = [0u8; 8];
    word.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(word)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pci::ConfigSpace;

    fn config_with_msi(control: u16, lo: u32, hi: u32, data: u16) -> ConfigSpace {
        let mut cfg = ConfigSpace::zeroed(256);
        cfg.set_ids(0x10de, 0x2704);
        cfg.set_u16(crate::pci::PCI_STATUS, crate::pci::PCI_STATUS_CAPABILITIES);
        cfg.set_u8(0x34, 0x50);
        cfg.set_u8(0x50, PCI_CAP_ID_MSI);
        cfg.set_u8(0x51, 0);
        cfg.set_u16(0x52, control);
        cfg.set_u32(0x54, lo);
        cfg.set_u32(0x58, hi);
        cfg.set_u16(0x5c, data);
        cfg.set_u16(crate::pci::PCI_COMMAND, 0x0003);
        cfg
    }

    #[test]
    fn absent_capability_publishes_zeroes_except_id_and_command() {
        let mut cfg = ConfigSpace::zeroed(256);
        cfg.set_ids(0x10de, 0x2704);
        cfg.set_u16(crate::pci::PCI_COMMAND, 0x0006);
        // Junk where a capability would live if it existed. `cap` is 0, so the
        // ternary must not read these offsets.
        cfg.set_u16(0x0c, 0xbeef);
        cfg.set_u32(0x10, 0xdead_beef);
        let snapshot = MsiProbeSnapshot::read(&cfg, None);
        assert_eq!(snapshot.cap_offset, 0);
        assert_eq!(snapshot.control, 0);
        assert_eq!(snapshot.address_lo, 0);
        assert_eq!(snapshot.address_hi, 0);
        assert_eq!(snapshot.data, 0);
        assert_eq!(snapshot.command, 0x0006);
        assert_eq!(snapshot.vendor_device, 0x2704);
        let bag = snapshot.properties();
        assert_eq!(bag.get_u32("NVMSIProbe-cap"), Some(0));
        assert!(!bag.contains("NVMSIProbe-spec-count"));
    }

    #[test]
    fn msi_at_0x50_reports_the_source_offsets() {
        let cfg = config_with_msi(0x0083, 0xfee0_0000, 0x0000_0000, 0x4021);
        let snapshot = MsiProbeSnapshot::read(&cfg, None);
        assert_eq!(snapshot.cap_offset, 0x50);
        assert_eq!(snapshot.control, 0x0083);
        assert_eq!(snapshot.address_lo, 0xfee0_0000);
        assert_eq!(snapshot.address_hi, 0x0000_0000);
        assert_eq!(snapshot.data, 0x4021);
        assert_eq!(
            snapshot.log_line("pci8086,1234"),
            "NVMSIProbe pci8086,1234: cap=0x50 ctrl=0x83 addr=00000000fee00000 data=0x4021 cmd=0x3\n"
        );
        let bag = snapshot.properties();
        assert_eq!(bag.get_u32("NVMSIProbe-vendor-device"), Some(0x2704));
        assert_eq!(bag.get_u32("NVMSIProbe-cap"), Some(0x50));
        assert_eq!(bag.get_u16("NVMSIProbe-ctrl"), Some(0x0083));
        assert_eq!(bag.get_u32("NVMSIProbe-addr-lo"), Some(0xfee0_0000));
        assert_eq!(bag.get_u32("NVMSIProbe-addr-hi"), Some(0));
        assert_eq!(bag.get_u16("NVMSIProbe-data"), Some(0x4021));
        assert_eq!(bag.get_u16("NVMSIProbe-command"), Some(3));
        let control = snapshot.layout().unwrap();
        assert!(control.enable);
        assert_eq!(control.multi_message_capable, 1);
        assert_eq!(control.multi_message_enable, 0);
        assert!(control.is_64bit);
        assert!(!control.per_vector_masking);
        assert_eq!(control.vectors_capable(), 2);
        assert_eq!(control.vectors_requested(), 1);
        assert!(!control.mme_exceeds_mmc());
        assert!(snapshot.offsets_match_spec());
    }

    #[test]
    fn specifiers_are_published_up_to_four() {
        let cfg = config_with_msi(0x0001, 0, 0, 0);
        let specs = vec![
            vec![0x11, 0, 0, 0, 0x22, 0, 0, 0],
            vec![0x33, 0, 0, 0, 0x44, 0, 0, 0],
            vec![0x55, 0, 0, 0, 0x66, 0, 0, 0],
            vec![0x77, 0, 0, 0, 0x88, 0, 0, 0],
            vec![0x99, 0, 0, 0, 0xaa, 0, 0, 0],
        ];
        let snapshot = MsiProbeSnapshot::read(&cfg, Some(&specs));
        let bag = snapshot.properties();
        assert_eq!(bag.get_u32("NVMSIProbe-spec-count"), Some(5));
        assert_eq!(bag.get_u64("NVMSIProbe-spec0"), Some(0x0000_0022_0000_0011));
        assert_eq!(bag.get_u64("NVMSIProbe-spec3"), Some(0x0000_0088_0000_0077));
        assert!(!bag.contains("NVMSIProbe-spec4"));
    }

    #[test]
    fn short_specifier_publishes_zero() {
        let cfg = config_with_msi(0x0001, 0, 0, 0);
        let specs = vec![vec![0u8; 4], vec![0u8; 8]];
        let snapshot = MsiProbeSnapshot::read(&cfg, Some(&specs));
        let bag = snapshot.properties();
        assert_eq!(bag.get_u32("NVMSIProbe-spec-count"), Some(2));
        assert_eq!(bag.get_u64("NVMSIProbe-spec0"), Some(0));
        assert_eq!(bag.get_u32("NVMSIProbe-spec1").unwrap_or(0), 0);
        assert_eq!(
            bag.get("NVMSIProbe-spec1"),
            Some(&crate::props::PropValue::U64(0))
        );
    }

    #[test]
    fn msi_control_decode() {
        let disabled = MsiControl::from_bits(0);
        assert!(!disabled.enable);
        assert_eq!(disabled.vectors_requested(), 1);
        assert_eq!(disabled.data_offset(), 8);
        assert_eq!(disabled.mask_offset(), None);

        let masked = MsiControl::from_bits(0x0100);
        assert!(masked.per_vector_masking);
        assert_eq!(masked.mask_offset(), Some(10));

        let wide = MsiControl::from_bits(0x0083);
        assert!(wide.is_64bit);
        assert_eq!(wide.data_offset(), 12);
        assert_eq!(wide.mask_offset(), None);

        let bad = MsiControl::from_bits(0x0070);
        assert_eq!(bad.multi_message_enable, 7);
        assert_eq!(bad.multi_message_capable, 0);
        assert!(bad.mme_exceeds_mmc());
        assert!(!bad.mmc_out_of_range());
        assert!(MsiControl::from_bits(0x000e).mmc_out_of_range());
        assert!(MsiControl::from_bits(0x0400).pending);
        assert!(MsiControl::from_bits(0x0200).extended_message_data);
    }

    #[test]
    fn msi_mask_word_is_clipped_to_requested_vectors() {
        let two = MsiControl::from_bits(0x0003); // mme = 0 -> one vector
        assert_eq!(msi_masked_vectors(two, 0xffff_ffff), 0x0000_0001);
        let four = MsiControl::from_bits(0x0023); // mme = 2 -> four vectors
        assert_eq!(msi_masked_vectors(four, 0xffff_ffff), 0x0000_000f);
        let many = MsiControl::from_bits(0x0073); // mme = 7 -> 128 vectors
        assert_eq!(msi_masked_vectors(many, 0xffff_ffff), 0xffff_ffff);
    }

    #[test]
    fn msix_control_and_table_entry() {
        let control = MsixControl::from_bits(0x800f);
        assert!(control.enable);
        assert!(!control.function_mask);
        assert_eq!(control.table_size, 16);
        assert_eq!(MsixControl::from_bits(0).table_size, 1);
        assert_eq!(
            MsixControl::from_bits(0x07ff).table_size,
            MsixControl::MAX_TABLE_SIZE
        );
        assert!(MsixControl::from_bits(0x4000).function_mask);

        let mut bytes = [0u8; 16];
        bytes[0..4].copy_from_slice(&0xfee0_0000u32.to_le_bytes());
        bytes[4..8].copy_from_slice(&0x0000_0001u32.to_le_bytes());
        bytes[8..12].copy_from_slice(&0x0041u32.to_le_bytes());
        bytes[12..16].copy_from_slice(&1u32.to_le_bytes());
        let entry = MsixTableEntry::from_bytes(&bytes);
        assert_eq!(entry.address, 0x0000_0001_fee0_0000);
        assert_eq!(entry.data, 0x0041);
        assert!(entry.masked());
        assert!(msix_vector_masked(entry, false));
        let unmasked = MsixTableEntry {
            vector_control: 0,
            ..entry
        };
        assert!(!msix_vector_masked(unmasked, false));
        assert!(msix_vector_masked(unmasked, true));
    }

    #[test]
    fn bir_offset_split() {
        let table = decode_bir_offset(0x0000_f008);
        assert_eq!(table.bir, 0);
        assert_eq!(table.offset, 0x0000_f008);
        let pba = decode_bir_offset(0x0000_000b);
        assert_eq!(pba.bir, 3);
        assert_eq!(pba.offset, 8);
    }

    #[test]
    fn thirty_two_bit_capability_misaligns_the_fixed_reads() {
        // 32-bit MSI: +8 is message data, +12 is the mask word. The snapshot
        // still publishes them under the addr-hi/data names.
        let cfg = config_with_msi(0x0100, 0xfee0_0000, 0x0000_4021, 0xffff);
        let snapshot = MsiProbeSnapshot::read(&cfg, None);
        assert!(!snapshot.offsets_match_spec());
        assert_eq!(snapshot.address_hi, 0x0000_4021);
        assert_eq!(snapshot.data, 0xffff);
        let control = snapshot.layout().unwrap();
        assert_eq!(control.data_offset(), 8);
        assert_eq!(control.mask_offset(), Some(10));
    }
}
