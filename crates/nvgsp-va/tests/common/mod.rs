//! In-memory page-table backend plus deterministic PRNG for the VA tests.
#![allow(dead_code)]

use std::collections::BTreeMap;

use nvgsp_va::PageTableBackend;

/// Sparse 64-bit word store standing in for VRAM, with write-failure injection.
pub struct Store {
    words: BTreeMap<u64, u64>,
    next_chunk: u64,
    pub allocs: u32,
    pub writes: usize,
    /// Fail exactly this write ordinal (1-based).
    pub fail_write_at: Option<usize>,
    /// Fail every write at or after this ordinal (rollback failure tests).
    pub fail_writes_from: Option<usize>,
}

impl Default for Store {
    fn default() -> Self {
        Self::new()
    }
}

impl Store {
    pub fn new() -> Self {
        Self {
            words: BTreeMap::new(),
            next_chunk: 0x8000_0000,
            allocs: 0,
            writes: 0,
            fail_write_at: None,
            fail_writes_from: None,
        }
    }

    pub fn with_chunk_base(base: u64) -> Self {
        Self {
            next_chunk: base,
            ..Self::new()
        }
    }

    pub fn word(&self, addr: u64) -> u64 {
        self.words.get(&addr).copied().unwrap_or(0)
    }

    pub fn set_word(&mut self, addr: u64, value: u64) {
        self.words.insert(addr, value);
    }

    pub fn snapshot(&self) -> BTreeMap<u64, u64> {
        self.words.clone()
    }

    pub fn restore(&mut self, snapshot: &BTreeMap<u64, u64>) {
        self.words = snapshot.clone();
    }

    pub fn words(&self) -> &BTreeMap<u64, u64> {
        &self.words
    }
}

impl PageTableBackend for Store {
    fn read64(&mut self, addr: u64, out: &mut u64) -> bool {
        *out = self.word(addr);
        true
    }

    fn write64(&mut self, addr: u64, value: u64) -> bool {
        self.writes += 1;
        let ordinal = self.writes;
        if self.fail_write_at == Some(ordinal) {
            return false;
        }
        if self.fail_writes_from.is_some_and(|from| ordinal >= from) {
            return false;
        }
        self.words.insert(addr, value);
        true
    }

    fn zero(&mut self, addr: u64, bytes: u64) -> bool {
        let mut off = 0;
        while off < bytes {
            self.words.insert(addr + off, 0);
            off += 8;
        }
        true
    }

    fn fill16(&mut self, addr: u64, bytes: u64, q0: u64, q1: u64) -> bool {
        let mut off = 0;
        while off < bytes {
            self.words.insert(addr + off, q0);
            self.words.insert(addr + off + 8, q1);
            off += 16;
        }
        true
    }

    fn alloc_chunk(&mut self, phys: &mut u64) -> bool {
        *phys = self.next_chunk;
        self.next_chunk += 0x20_0000;
        self.allocs += 1;
        true
    }
}

/// SplitMix64, deterministic across runs.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        assert!(n > 0);
        self.next_u64() % n
    }
}
