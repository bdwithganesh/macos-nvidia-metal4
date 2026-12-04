//! MMIO abstraction and an in-memory mock register file.
//!
//! Only the stamp sink writes through this trait in the policy itself; the
//! fence probe in [`crate::fence`] is the ring-lookup/read abstraction because
//! the kernel re-resolves the ring every round (`grRingFor`/`ceRing`) instead
//! of reusing a pointer across a sleep.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

/// 32-bit register access, the only width these rings use for fences, stamps,
/// USERD PUT/GET and the GPFIFO entries.
pub trait Mmio {
    /// Read one dword. `None` means the read failed (PRAMIN/BAR1 window gone,
    /// PTE not mapped, ring torn down).
    fn read32(&mut self, addr: u64) -> Option<u32>;

    /// Write one dword. `false` means the write was lost/failed.
    fn write32(&mut self, addr: u64, value: u32) -> bool;
}

/// In-memory register file with failure injection and a write log.
#[derive(Clone, Debug, Default)]
pub struct MockMmio {
    regs: BTreeMap<u64, u32>,
    /// Reads fail once this many reads have succeeded.
    pub read_fail_after: Option<u64>,
    /// Writes fail once this many writes have succeeded.
    pub write_fail_after: Option<u64>,
    reads: u64,
    writes: u64,
    /// Successful writes in order, for golden checks.
    pub write_log: Vec<(u64, u32)>,
}

impl MockMmio {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, addr: u64, value: u32) {
        self.regs.insert(addr, value);
    }

    #[must_use]
    pub fn get(&self, addr: u64) -> Option<u32> {
        self.regs.get(&addr).copied()
    }

    #[must_use]
    pub fn read_count(&self) -> u64 {
        self.reads
    }

    #[must_use]
    pub fn write_count(&self) -> u64 {
        self.writes
    }
}

impl Mmio for MockMmio {
    fn read32(&mut self, addr: u64) -> Option<u32> {
        if self
            .read_fail_after
            .is_some_and(|limit| self.reads >= limit)
        {
            return None;
        }
        self.reads += 1;
        self.regs.get(&addr).copied()
    }

    fn write32(&mut self, addr: u64, value: u32) -> bool {
        if self
            .write_fail_after
            .is_some_and(|limit| self.writes >= limit)
        {
            return false;
        }
        self.writes += 1;
        self.regs.insert(addr, value);
        self.write_log.push((addr, value));
        true
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;

    use super::*;

    #[test]
    fn mock_register_file_roundtrip_and_log() {
        let mut mmio = MockMmio::new();
        mmio.set(0x1000, 7);
        assert_eq!(mmio.read32(0x1000), Some(7));
        assert!(mmio.write32(0x1004, 9));
        assert_eq!(mmio.get(0x1004), Some(9));
        assert_eq!(mmio.write_log, vec![(0x1004, 9)]);
        assert_eq!(mmio.read_count(), 1);
    }

    #[test]
    fn mock_failure_injection() {
        let mut mmio = MockMmio::new();
        mmio.set(1, 1);
        mmio.read_fail_after = Some(1);
        assert_eq!(mmio.read32(1), Some(1));
        assert_eq!(mmio.read32(1), None);
        mmio.write_fail_after = Some(0);
        assert!(!mmio.write32(2, 2));
        assert_eq!(mmio.get(2), None);
    }
}
