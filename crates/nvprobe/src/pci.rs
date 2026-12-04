//! PCI config-space and device-memory access behind traits.
//!
//! Two distinct access paths exist in the source and they fail differently:
//!
//! * Config space (`IOPCIDevice::configRead8/16/32`) has no bounds check in the
//!   probe. Reading an offset the device does not implement returns all ones,
//!   which is exactly what [`ConfigSpace`] does, so a capability walk over a
//!   short synthetic image degrades the same way the kext would.
//! * A mapped BAR (`IOMemoryMap`) is bounds-checked by `readBar0`, and a short
//!   map leaves the register absent. [`read_bar32`] reproduces that predicate
//!   byte for byte, including the order of the two comparisons.

/// Legacy PCI config space size. The probe kexts only ever touch the first
/// 256 bytes (the capability list lives there), so this is the default.
pub const PCI_CONFIG_SPACE_SIZE: u16 = 256;

pub const PCI_VENDOR_ID: u16 = 0x00;
pub const PCI_DEVICE_ID: u16 = 0x02;
pub const PCI_COMMAND: u16 = 0x04;
pub const PCI_STATUS: u16 = 0x06;
pub const PCI_REVISION_ID: u16 = 0x08;
pub const PCI_BASE_ADDRESS_0: u16 = 0x10;
pub const PCI_CAPABILITY_POINTER: u16 = 0x34;

/// `kIOPCIConfigCommand` bit 2: bus-master enable.
pub const PCI_COMMAND_BUS_MASTER: u16 = 0x0004;
/// `kIOPCIStatusCapabilities` bit 4: the capability list pointer is valid.
pub const PCI_STATUS_CAPABILITIES: u16 = 0x0010;

/// A read-only view of PCI configuration space.
///
/// Offset is a `u16` because the source uses `UInt8 cap` arithmetic
/// (`cap + 12`) and only legacy offsets appear. Reads past the implemented
/// space return the PCI-mandated all-ones value.
pub trait PciConfig {
    fn read8(&self, offset: u16) -> u8;
    fn read16(&self, offset: u16) -> u16;
    fn read32(&self, offset: u16) -> u32;

    /// Number of implemented config bytes; used by tests and by the shim to
    /// reject an out-of-range access explicitly.
    fn size(&self) -> u16 {
        PCI_CONFIG_SPACE_SIZE
    }
}

/// A byte image of PCI config space, used by tests and by the userspace probe
/// shim. Unwritten bytes read as `0xff`, like an absent function.
#[derive(Clone, Debug)]
pub struct ConfigSpace {
    bytes: Vec<u8>,
}

impl ConfigSpace {
    /// New image of `size` bytes, every byte `0xff`.
    pub fn new(size: usize) -> Self {
        assert!(size <= usize::from(u16::MAX), "config space too large");
        Self {
            bytes: vec![0xff; size],
        }
    }

    /// Image initialised to zero, which is what a test wants to build up from.
    pub fn zeroed(size: usize) -> Self {
        assert!(size <= usize::from(u16::MAX), "config space too large");
        Self {
            bytes: vec![0; size],
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        assert!(
            bytes.len() <= usize::from(u16::MAX),
            "config space too large"
        );
        Self {
            bytes: bytes.to_vec(),
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn write(&mut self, offset: u16, value: &[u8]) {
        let start = usize::from(offset);
        let end = start + value.len();
        assert!(end <= self.bytes.len(), "write past config space");
        self.bytes[start..end].copy_from_slice(value);
    }

    pub fn set_u8(&mut self, offset: u16, value: u8) {
        self.write(offset, &[value]);
    }

    pub fn set_u16(&mut self, offset: u16, value: u16) {
        self.write(offset, &value.to_le_bytes());
    }

    pub fn set_u32(&mut self, offset: u16, value: u32) {
        self.write(offset, &value.to_le_bytes());
    }

    /// Convenience for a PCI function header.
    pub fn set_ids(&mut self, vendor: u16, device: u16) {
        self.set_u16(PCI_VENDOR_ID, vendor);
        self.set_u16(PCI_DEVICE_ID, device);
    }

    fn load(&self, offset: u16, len: usize) -> u64 {
        let mut out = 0u64;
        for i in 0..len {
            let byte = usize::from(offset) + i;
            let value = self.bytes.get(byte).copied().unwrap_or(0xff);
            out |= u64::from(value) << (8 * i);
        }
        out
    }
}

impl PciConfig for ConfigSpace {
    fn read8(&self, offset: u16) -> u8 {
        self.load(offset, 1) as u8
    }

    fn read16(&self, offset: u16) -> u16 {
        self.load(offset, 2) as u16
    }

    fn read32(&self, offset: u16) -> u32 {
        self.load(offset, 4) as u32
    }

    fn size(&self) -> u16 {
        self.bytes.len() as u16
    }
}

/// A mapped device-memory window: what `IOMemoryMap` exposes to `readBar0`.
pub trait BarMap {
    /// `IOMemoryMap::getLength()`.
    fn len(&self) -> u64;

    /// Raw 32-bit load, little-endian, without the probe's bounds policy.
    /// Returns `None` when the backing store cannot serve the word.
    fn load32(&self, offset: u64) -> Option<u32>;

    /// A zero-length mapping can never serve a register.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// `readBar0` from `NVFBProbe.cpp`, verbatim:
///
/// ```text
/// if (!map || !value || offset > map->getLength() ||
///     map->getLength() - offset < sizeof(UInt32)) return false;
/// ```
///
/// The `offset > len` test runs before the subtraction, so a bogus offset
/// cannot wrap; both comparisons are reproduced here in the same order.
pub fn read_bar32<M: BarMap + ?Sized>(map: &M, offset: u64) -> Option<u32> {
    let len = map.len();
    if offset > len || len - offset < 4 {
        return None;
    }
    map.load32(offset)
}

/// A concrete BAR image. Bytes are zero unless written by the test.
#[derive(Clone, Debug)]
pub struct MemoryBar {
    bytes: Vec<u8>,
}

impl MemoryBar {
    pub fn new(len: usize) -> Self {
        Self {
            bytes: vec![0; len],
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.to_vec(),
        }
    }

    pub fn set_u32(&mut self, offset: u64, value: u32) {
        let start = offset as usize;
        let end = start + 4;
        assert!(end <= self.bytes.len(), "write past BAR");
        self.bytes[start..end].copy_from_slice(&value.to_le_bytes());
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl BarMap for MemoryBar {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn load32(&self, offset: u64) -> Option<u32> {
        let start = offset as usize;
        let bytes = self.bytes.get(start..start.checked_add(4)?)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }
}

/// One of the six BAR registers as programmed and as IOKit mapped it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarInfo {
    pub index: u8,
    pub register: u8,
    pub physical: u64,
    pub length: u64,
}

impl BarInfo {
    /// `phys <= base < phys + len`, the test used to mark the console BAR.
    ///
    /// A window whose end overflows the address space is treated as extending
    /// to the top instead of wrapping to a small value. Real BARs never
    /// overflow, so this only keeps a hostile synthetic descriptor sane.
    pub fn holds(&self, base: u64) -> bool {
        if base < self.physical {
            return false;
        }
        match self.physical.checked_add(self.length) {
            Some(end) => base < end,
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_reads_absent_bytes_as_ones() {
        let cfg = ConfigSpace::new(64);
        assert_eq!(cfg.read32(0), 0xffff_ffff);
        assert_eq!(cfg.read32(0x40), 0xffff_ffff);
        let mut cfg = ConfigSpace::zeroed(64);
        cfg.set_ids(0x10de, 0x2704);
        assert_eq!(cfg.read32(0), 0x2704_10de);
        assert_eq!(cfg.size(), 64);
    }

    #[test]
    fn bar_bounds_predicate_matches_source() {
        let bar = MemoryBar::new(0x1000);
        assert_eq!(read_bar32(&bar, 0), Some(0));
        assert_eq!(read_bar32(&bar, 0x0ffc), Some(0));
        // offset == len is rejected by `len - offset < 4`.
        assert_eq!(read_bar32(&bar, 0x1000), None);
        assert_eq!(read_bar32(&bar, 0x0ffd), None);
        assert_eq!(read_bar32(&bar, u64::MAX), None);
        let empty = MemoryBar::new(0);
        assert_eq!(read_bar32(&empty, 0), None);
    }

    #[test]
    fn bar_window_containment() {
        let bar = BarInfo {
            index: 1,
            register: 0x14,
            physical: 0x1890000000,
            length: 0x1000_0000,
        };
        assert!(bar.holds(0x1890000000));
        assert!(bar.holds(0x18900FFFFF));
        assert!(!bar.holds(0x18A0000000));
        assert!(!bar.holds(0x188FFFFFFF));
        let wrapping = BarInfo {
            index: 0,
            register: 0x10,
            physical: u64::MAX - 1,
            length: 0x10,
        };
        assert!(wrapping.holds(u64::MAX));
    }
}
