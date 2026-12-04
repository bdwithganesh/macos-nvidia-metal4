//! Per-client GPU VA arena page tables.
//!
//! Port of `nvgsp::ArenaMap<B>` in `NVGspCore/NVGspArenaMap.hpp` (0.114.0 -
//! 0.180.12), restricted to the 2 MiB / 64 KiB paths that this lane owns:
//!
//! * a region is one 2 MiB PTE in a dual PD0 entry, or an LPT of 32 64 KiB
//!   PTEs (PD0 qword 0 = `pdeVram(lpt)`, qword 1 stays 0);
//! * a partly covered 2 MiB region is split into an LPT that preserves the
//!   existing translation;
//! * ownership is a `u16` object handle per region / LPT entry, with
//!   [`RAW_OWNER`] reserved for raw physical binds;
//! * `plan_owner_remap` builds the journal used when an object moves to
//!   system memory, and never writes through the backend.
//!
//! The 4 KiB SPT path (`bindPages`, `ensureSpt`, `maybeFreeSpt`) is the wired
//! user-page path and is not ported; see the port document's unresolved list.

use alloc::boxed::Box;
use alloc::vec;

use crate::geometry::{
    ARENA_BASE, ARENA_END, ARENA_PAGE_BYTES, ARENA_PAGES, ARENA_TABLES_BYTES, BIG_PAGE_BYTES,
    LPT_BYTES, LPT_CHUNKS, LPT_ENTRIES, LPT_INVALID, LPT_PER_CHUNK, MAX_OBJECT_TAGS, PTE_ADDR_MASK,
    RAW_OWNER, RESIDENCY_ADDRESS_END, SPARSE, entry_index,
};
use crate::geometry::{pd0_address, pde_vram, pte_address, range_ok, region_of, region_va};
use crate::remap::{ArenaRemapEntry, Translation};

/// Backend B of the C++ template: 8-byte VRAM access, bulk zero/fill and one
/// 2 MiB LPT chunk allocator. The kext implements it with PRAMIN; tests use an
/// in-memory word store.
pub trait PageTableBackend {
    fn read64(&mut self, addr: u64, out: &mut u64) -> bool;
    fn write64(&mut self, addr: u64, value: u64) -> bool;
    /// Zero `bytes` at `addr`; `bytes` is a multiple of 8.
    fn zero(&mut self, addr: u64, bytes: u64) -> bool;
    /// Write `{q0, q1}` repeated over `bytes`; `bytes` is a multiple of 16.
    fn fill16(&mut self, addr: u64, bytes: u64, q0: u64, q1: u64) -> bool;
    /// Allocate one 2 MiB VRAM chunk for LPTs and return its physical address.
    fn alloc_chunk(&mut self, phys: &mut u64) -> bool;
}

/// One client arena: 64 PD0 tables plus the 2 MiB LPT chunks.
pub struct ArenaMap {
    tables: u64,
    sparse: bool,
    page: Box<[u16]>,
    lpt: Box<[u16]>,
    chunk: [u64; LPT_CHUNKS],
    owners: [Option<Box<[u16]>>; LPT_CHUNKS],
    used: Box<[u32]>,
    lpt_count: u32,
}

impl Default for ArenaMap {
    fn default() -> Self {
        Self::new()
    }
}

impl ArenaMap {
    pub fn new() -> Self {
        Self {
            tables: 0,
            sparse: false,
            page: vec![0u16; ARENA_PAGES as usize].into_boxed_slice(),
            lpt: vec![0u16; ARENA_PAGES as usize].into_boxed_slice(),
            chunk: [0; LPT_CHUNKS],
            owners: core::array::from_fn(|_| None),
            used: vec![0u32; (ARENA_PAGES / 32) as usize].into_boxed_slice(),
            lpt_count: 0,
        }
    }

    /// Physical address of the 64 PD0 tables.
    pub fn tables(&self) -> u64 {
        self.tables
    }

    /// Unmapped regions are sparse (VOL, no fault) rather than faulting.
    pub fn sparse(&self) -> bool {
        self.sparse
    }

    /// Set before [`init`](Self::init); mirrors `ArenaMap::sparse`.
    pub fn set_sparse(&mut self, sparse: bool) {
        self.sparse = sparse;
    }

    pub fn lpt_count(&self) -> u32 {
        self.lpt_count
    }

    /// Number of set bits in the LPT-slot bitmap (test/diagnostic invariant).
    pub fn lpt_slots_used(&self) -> u32 {
        self.used.iter().map(|w| w.count_ones()).sum()
    }

    /// LPT slot (0-based) backing `region`, when it is in LPT mode.
    pub fn lpt_slot(&self, region: u32) -> Option<u32> {
        let slot = *self.lpt.get(region as usize)?;
        if slot == 0 {
            None
        } else {
            Some(u32::from(slot - 1))
        }
    }

    pub fn own_pd0_address(&self, region: u32) -> Option<u64> {
        pd0_address(self.tables, region)
    }

    /// Physical address of an allocated LPT chunk (diagnostics/tests).
    pub fn chunk_phys(&self, chunk: usize) -> Option<u64> {
        self.chunk.get(chunk).copied().filter(|&phys| phys != 0)
    }

    /// Empty PD0 qword 0 (`emptyPd0`).
    pub fn empty_pd0(&self) -> u64 {
        if self.sparse { SPARSE } else { 0 }
    }

    /// Empty LPT entry (`emptyLpt`).
    pub fn empty_lpt(&self) -> u64 {
        if self.sparse { SPARSE } else { LPT_INVALID }
    }

    /// Fresh tables for a new client or a rebuilt VAS (`init`).
    pub fn init<B: PageTableBackend>(&mut self, b: &mut B, tables_phys: u64) -> bool {
        self.release();
        self.tables = tables_phys;
        if !b.zero(self.tables, ARENA_TABLES_BYTES) {
            return false;
        }
        // every dual entry {big sparse, no small table}, in bulk
        !self.sparse || b.fill16(self.tables, ARENA_TABLES_BYTES, SPARSE, 0)
    }

    /// Drop the owner arrays and every software mapping (`release`). The
    /// backend frees no memory here because the Rust owner arrays are boxed;
    /// the kext's `freeOwners` counterpart is a `Drop`.
    pub fn release(&mut self) {
        self.owners.fill(None);
        self.chunk.fill(0);
        self.page.fill(0);
        self.lpt.fill(0);
        self.used.fill(0);
        self.lpt_count = 0;
    }

    /// Map `[va, va + bytes)` to `phys` (contiguous, 64 KiB aligned) with the
    /// owner tag `owner`. Whole aligned 2 MiB regions of an unmapped region get
    /// one 2 MiB PTE; anything else uses an LPT, splitting an existing 2 MiB
    /// mapping first. A client may rebind over its own previous mapping.
    pub fn bind<B: PageTableBackend>(
        &mut self,
        b: &mut B,
        va: u64,
        bytes: u64,
        phys: u64,
        flags: u64,
        owner: u16,
    ) -> bool {
        if !range_ok(va, bytes)
            || (phys & (BIG_PAGE_BYTES - 1)) != 0
            || owner == 0
            || phys == 0
            || phys >= RESIDENCY_ADDRESS_END
            || bytes > RESIDENCY_ADDRESS_END - phys
        {
            return false;
        }
        let f = (flags & !PTE_ADDR_MASK) | 1;
        let end = va + bytes;
        let mut a = va;
        while a < end {
            let Some(r) = self.region(a) else {
                return false;
            };
            let rs = region_va(r);
            let re = rs + ARENA_PAGE_BYTES;
            let e = re.min(end);
            let p = phys + (a - va);
            if self.lpt[r as usize] == 0 && a == rs && e == re && (p & (ARENA_PAGE_BYTES - 1)) == 0
            {
                if !self.write_pd0(b, r, (p >> 4) | f) {
                    return false;
                }
                self.page[r as usize] = owner;
            } else {
                if !self.ensure_lpt(b, r) {
                    return false;
                }
                let Some(lpt) = self.lpt_addr(r) else {
                    return false;
                };
                let mut q = a;
                while q < e {
                    let i = entry_index(q);
                    let value = ((p + (q - a)) >> 4) | f;
                    if !b.write64(lpt + u64::from(i) * 8, value) {
                        return false;
                    }
                    if !self.set_owner(r, i, owner) {
                        return false;
                    }
                    q += BIG_PAGE_BYTES;
                }
            }
            a = e;
        }
        true
    }

    /// Unmap `[va, va + bytes)` (64 KiB aligned) whatever maps it.
    pub fn unbind<B: PageTableBackend>(&mut self, b: &mut B, va: u64, bytes: u64) -> bool {
        if !range_ok(va, bytes) {
            return false;
        }
        let end = va + bytes;
        let mut a = va;
        while a < end {
            let Some(r) = self.region(a) else {
                return false;
            };
            let rs = region_va(r);
            let re = rs + ARENA_PAGE_BYTES;
            let e = re.min(end);
            if self.lpt[r as usize] == 0 && a == rs && e == re {
                if self.page[r as usize] != 0 && !self.write_pd0(b, r, self.empty_pd0()) {
                    return false;
                }
                self.page[r as usize] = 0;
            } else if self.lpt[r as usize] != 0 || self.page[r as usize] != 0 {
                if !self.ensure_lpt(b, r) {
                    return false;
                }
                let Some(lpt) = self.lpt_addr(r) else {
                    return false;
                };
                let mut q = a;
                while q < e {
                    let i = entry_index(q);
                    if !b.write64(lpt + u64::from(i) * 8, self.empty_lpt()) {
                        return false;
                    }
                    if !self.set_owner(r, i, 0) {
                        return false;
                    }
                    q += BIG_PAGE_BYTES;
                }
                if !self.maybe_free_lpt(b, r) {
                    return false;
                }
            }
            a = e;
        }
        true
    }

    /// Unmap everything owned by `owner`; `any` reports whether anything was
    /// unmapped. The caller flushes the TLB when `any` is true.
    pub fn unbind_owner<B: PageTableBackend>(
        &mut self,
        b: &mut B,
        owner: u16,
        any: &mut bool,
    ) -> bool {
        *any = false;
        if owner == 0 {
            return true;
        }
        let mut ok = true;
        for r in 0..ARENA_PAGES {
            if self.lpt[r as usize] != 0 {
                let Some(lpt) = self.lpt_addr(r) else {
                    return false;
                };
                let mut hit = false;
                for i in 0..LPT_ENTRIES {
                    let Some(tag) = self.owner_of(r, i) else {
                        // LPT mode with an unreadable owner array is a broken
                        // arena, not a "no match": fail the call so the caller
                        // reports `NV_ERR_IO` instead of leaving stale PTEs.
                        return false;
                    };
                    if tag != owner {
                        continue;
                    }
                    ok = b.write64(lpt + u64::from(i) * 8, self.empty_lpt()) && ok;
                    ok = self.set_owner(r, i, 0) && ok;
                    hit = true;
                }
                if hit {
                    *any = true;
                    ok = self.maybe_free_lpt(b, r) && ok;
                }
            } else if self.page[r as usize] == owner {
                ok = self.write_pd0(b, r, self.empty_pd0()) && ok;
                self.page[r as usize] = 0;
                *any = true;
            }
        }
        ok
    }

    /// Owner tag mapping `va` (0 = unmapped). Not meaningful for a VA outside
    /// the arena.
    pub fn owner_at(&self, va: u64) -> u16 {
        self.owner_at_how(va).0
    }

    /// Owner tag and page kind: 0 = unmapped, 1 = 2 MiB PTE, 2 = 64 KiB LPT
    /// entry. (The C++ also has 3 = 4 KiB SPT entry on the unported path.)
    ///
    /// A region whose slot bitmap says LPT mode but whose owner array is
    /// missing (only reachable after the array was dropped without clearing
    /// `lpt`) reports `(0, 2)`: the page kind stays truthful and the tag is the
    /// unmapped sentinel, instead of aborting the kext.
    pub fn owner_at_how(&self, va: u64) -> (u16, u8) {
        let Some(r) = region_of(va) else {
            return (0, 0);
        };
        let ri = r as usize;
        if self.lpt[ri] != 0 {
            return match self.owner_of(r, entry_index(va)) {
                Some(owner) => (owner, 2),
                None => (0, 2),
            };
        }
        let page = self.page[ri];
        (page, if page != 0 { 1 } else { 0 })
    }

    /// Build the remap journal without touching live PTEs: every PTE of
    /// `owner` is translated through `translation` and rewritten with
    /// `memory_flags` (only VOL/APERTURE bits, 0 or 0xC). With `journal = None`
    /// only the entry count is produced; the caller allocates exactly that
    /// many entries and calls again. Holes, other owners and unmapped pages
    /// are untouched. Apply the journal with [`crate::apply_arena_remap`].
    pub fn plan_owner_remap<B: PageTableBackend, T: Translation>(
        &self,
        b: &mut B,
        owner: u16,
        translation: &T,
        memory_flags: u64,
        journal: Option<&mut [ArenaRemapEntry]>,
        count: &mut u32,
    ) -> bool {
        *count = 0;
        if owner == 0 || owner == RAW_OWNER || owner > MAX_OBJECT_TAGS || (memory_flags & !0xE) != 0
        {
            return false;
        }
        let mut journal = journal;
        let mut n = 0u32;
        for r in 0..ARENA_PAGES {
            if self.lpt[r as usize] != 0 {
                let Some((lpt, owners)) = self.lpt_view(r) else {
                    // The slot bitmap says LPT mode but the slot record or its
                    // owner array is gone: report the backend-style failure with
                    // the entries produced so far instead of indexing past the
                    // chunk arrays.
                    *count = n;
                    return false;
                };
                for (i, &tag) in owners.iter().enumerate() {
                    if tag != owner {
                        continue;
                    }
                    let address = lpt + i as u64 * 8;
                    if !add_remap(
                        b,
                        translation,
                        memory_flags,
                        &mut journal,
                        &mut n,
                        address,
                        BIG_PAGE_BYTES,
                    ) {
                        *count = n;
                        return false;
                    }
                }
            } else if self.page[r as usize] == owner {
                let Some(address) = self.pd0_addr(r) else {
                    *count = n;
                    return false;
                };
                if !add_remap(
                    b,
                    translation,
                    memory_flags,
                    &mut journal,
                    &mut n,
                    address,
                    ARENA_PAGE_BYTES,
                ) {
                    *count = n;
                    return false;
                }
            }
        }
        *count = n;
        true
    }

    /// 2 MiB region index containing `va`, or `None` outside the arena.
    ///
    /// The result is always `< ARENA_PAGES`, which is what makes the direct
    /// `page`/`lpt`/`used` indexes in this module total. `bind` and `unbind`
    /// already prove the range with [`range_ok`], so the `None` arm is not
    /// reachable from them; it exists so a future caller cannot turn a bad VA
    /// into a subtraction-overflow abort (release builds check overflow).
    fn region(&self, va: u64) -> Option<u32> {
        let offset = va.checked_sub(ARENA_BASE)?;
        if offset >= ARENA_END - ARENA_BASE {
            return None;
        }
        Some((offset / ARENA_PAGE_BYTES) as u32)
    }

    /// Physical address of region `r`'s dual PD0 entry (`None` outside the
    /// arena). [`pd0_address`] already returns `Option`; this is the checked
    /// path the old `expect("region index is inside the arena")` bypassed.
    fn pd0_addr(&self, r: u32) -> Option<u64> {
        pd0_address(self.tables, r)
    }

    /// Where region `r`'s LPT lives inside the chunk arrays.
    ///
    /// `None` when `r` is out of range, its slot is not allocated (`lpt[r] ==
    /// 0`), or the stored slot value points past [`LPT_CHUNKS`]. The last case
    /// is unreachable through this API — `ensure_lpt` only hands out slots
    /// below [`ARENA_PAGES`] and `ARENA_PAGES == LPT_CHUNKS * LPT_PER_CHUNK` —
    /// but it is checked so a corrupted slot word cannot index out of bounds.
    fn lpt_location(&self, r: u32) -> Option<LptLocation> {
        let lpt = *self.lpt.get(r as usize)?;
        if lpt == 0 {
            return None;
        }
        let slot = u32::from(lpt - 1);
        let chunk = (slot / LPT_PER_CHUNK) as usize;
        if chunk >= LPT_CHUNKS {
            return None;
        }
        let within = slot % LPT_PER_CHUNK;
        Some(LptLocation {
            slot,
            chunk,
            byte_offset: u64::from(within) * LPT_BYTES,
            entry: (within * LPT_ENTRIES) as usize,
        })
    }

    /// Physical address of region `r`'s LPT and the 32 owner entries for that
    /// LPT. `None` when the region has no usable LPT slot or when an allocated
    /// chunk's software owner array is missing.
    fn lpt_view(&self, r: u32) -> Option<(u64, &[u16])> {
        let location = self.lpt_location(r)?;
        let chunk = *self.chunk.get(location.chunk)?;
        let owners = self.owners.get(location.chunk)?.as_deref()?;
        let entries = owners.get(location.entry..location.entry + LPT_ENTRIES as usize)?;
        Some((chunk + location.byte_offset, entries))
    }

    /// Physical address of region `r`'s LPT, `None` on a broken LPT slot.
    fn lpt_addr(&self, r: u32) -> Option<u64> {
        let location = self.lpt_location(r)?;
        Some(*self.chunk.get(location.chunk)? + location.byte_offset)
    }

    /// Owner tag of LPT entry `i` in region `r` (0 = unmapped). `None` when the
    /// region has no LPT, its slot value is corrupt, or its owner array is
    /// missing — the three states the old `expect` aborted on.
    fn owner_of(&self, r: u32, i: u32) -> Option<u16> {
        let location = self.lpt_location(r)?;
        let owners = self.owners.get(location.chunk)?.as_deref()?;
        owners.get(location.entry + i as usize).copied()
    }

    /// Set the owner tag of LPT entry `i` in region `r`. Returns `false` (the
    /// caller's backend-failure result) instead of panicking when the LPT slot
    /// or the chunk's owner array is missing.
    fn set_owner(&mut self, r: u32, i: u32, owner: u16) -> bool {
        let Some(location) = self.lpt_location(r) else {
            return false;
        };
        let Some(owners) = self
            .owners
            .get_mut(location.chunk)
            .and_then(|s| s.as_deref_mut())
        else {
            return false;
        };
        let Some(slot) = owners.get_mut(location.entry + i as usize) else {
            return false;
        };
        *slot = owner;
        true
    }

    /// `writePd0`: qword 0 then the small-page half cleared.
    fn write_pd0<B: PageTableBackend>(&self, b: &mut B, r: u32, q0: u64) -> bool {
        let Some(addr) = self.pd0_addr(r) else {
            return false;
        };
        b.write64(addr, q0) && b.write64(addr + 8, 0)
    }

    /// Give region `r` an LPT, preserving a 2 MiB mapping as 32 big pages.
    fn ensure_lpt<B: PageTableBackend>(&mut self, b: &mut B, r: u32) -> bool {
        if self.lpt[r as usize] != 0 {
            return true;
        }
        let mut slot = 0u32;
        while slot < ARENA_PAGES && (self.used[(slot / 32) as usize] & (1u32 << (slot % 32))) != 0 {
            slot += 1;
        }
        if slot == ARENA_PAGES {
            return false;
        }
        let c = (slot / LPT_PER_CHUNK) as usize;
        if self.chunk[c] == 0 {
            let mut phys = 0u64;
            if !b.alloc_chunk(&mut phys) {
                return false;
            }
            self.chunk[c] = phys;
            self.owners[c] =
                Some(vec![0u16; (LPT_PER_CHUNK * LPT_ENTRIES) as usize].into_boxed_slice());
        }
        // The slot scan bounds `slot < ARENA_PAGES` and
        // `ARENA_PAGES == LPT_CHUNKS * LPT_PER_CHUNK`, so `c` is in range for
        // `chunk` and `owners`. The owner slice is still fetched fallibly
        // because an allocated chunk normally has one, and a missing array
        // must fail the bind instead of aborting the kext.
        let mut old = 0u64;
        if self.page[r as usize] != 0 {
            let Some(pd0) = self.pd0_addr(r) else {
                return false;
            };
            if !b.read64(pd0, &mut old) {
                return false;
            }
        }
        let owner = self.page[r as usize];
        let split = owner != 0 && (old & 1) != 0;
        let base = pte_address(old);
        let flags = old & !PTE_ADDR_MASK;
        let addr = self.chunk[c] + u64::from(slot % LPT_PER_CHUNK) * LPT_BYTES;
        let empty = self.empty_lpt();
        let Some(owners) = self.owners.get_mut(c).and_then(|o| o.as_deref_mut()) else {
            return false;
        };
        let slot_base = ((slot % LPT_PER_CHUNK) * LPT_ENTRIES) as usize;
        let Some(entries) = owners.get_mut(slot_base..slot_base + LPT_ENTRIES as usize) else {
            return false;
        };
        for (i, entry) in entries.iter_mut().enumerate() {
            let value = if split {
                ((base + i as u64 * BIG_PAGE_BYTES) >> 4) | flags
            } else {
                empty
            };
            if !b.write64(addr + i as u64 * 8, value) {
                return false;
            }
            *entry = if split { owner } else { 0 };
        }
        self.used[(slot / 32) as usize] |= 1u32 << (slot % 32);
        self.lpt[r as usize] = (slot + 1) as u16;
        self.page[r as usize] = 0;
        self.lpt_count += 1;
        self.write_pd0(b, r, pde_vram(addr))
    }

    /// Region `r`'s LPT has no mapping left: back to an empty 2 MiB region.
    ///
    /// Returns `false` when the region's LPT slot or owner array is missing:
    /// the old `expect` aborted the kext on that state.
    fn maybe_free_lpt<B: PageTableBackend>(&mut self, b: &mut B, r: u32) -> bool {
        let Some(location) = self.lpt_location(r) else {
            return false;
        };
        let Some(owners) = self.owners.get(location.chunk).and_then(|o| o.as_deref()) else {
            return false;
        };
        let Some(entries) = owners.get(location.entry..location.entry + LPT_ENTRIES as usize)
        else {
            return false;
        };
        let empty = entries.iter().all(|&tag| tag == 0);
        if !empty {
            return true;
        }
        if !self.write_pd0(b, r, self.empty_pd0()) {
            return false;
        }
        self.used[(location.slot / 32) as usize] &= !(1u32 << (location.slot % 32));
        self.lpt[r as usize] = 0;
        // Saturating: `lpt_count` mirrors `lpt_slots_used()` for every state
        // this API can produce, but a hand-corrupted `lpt` entry with no
        // matching count must not underflow-abort the kext (release builds
        // check overflow).
        self.lpt_count = self.lpt_count.saturating_sub(1);
        true
    }
}

/// Where one region's LPT lives in the chunk arrays.
#[derive(Clone, Copy, Debug)]
struct LptLocation {
    /// LPT slot number (`lpt[r] - 1`), used to clear the slot bitmap.
    slot: u32,
    /// Index into `chunk` / `owners`.
    chunk: usize,
    /// Byte offset of the LPT inside its 2 MiB chunk.
    byte_offset: u64,
    /// Index of the LPT's first owner entry inside the chunk's owner array.
    entry: usize,
}

/// One journal entry step (`planOwnerRemap`'s `add` lambda).
#[allow(clippy::too_many_arguments)]
fn add_remap<B: PageTableBackend, T: Translation>(
    b: &mut B,
    translation: &T,
    memory_flags: u64,
    journal: &mut Option<&mut [ArenaRemapEntry]>,
    count: &mut u32,
    address: u64,
    page_bytes: u64,
) -> bool {
    let mut old = 0u64;
    if !b.read64(address, &mut old) || (old & 1) == 0 {
        return false;
    }
    let mut phys = 0u64;
    if !translation.translate(pte_address(old), page_bytes, &mut phys)
        || (phys & (page_bytes - 1)) != 0
        || phys >= RESIDENCY_ADDRESS_END
        || page_bytes > RESIDENCY_ADDRESS_END - phys
    {
        return false;
    }
    if let Some(entries) = journal.as_mut() {
        let index = *count as usize;
        if index >= entries.len() {
            return false;
        }
        entries[index] = ArenaRemapEntry {
            address,
            before: old,
            after: (phys >> 4) | (old & !(PTE_ADDR_MASK | 0xE)) | memory_flags,
        };
    }
    *count += 1;
    true
}

#[cfg(test)]
mod tests {
    //! Regression tests for the checked page-table/owner paths. The six
    //! `expect`s these replace were only reachable through a corrupt arena
    //! (`lpt` slot pointing at a chunk that has no software owner array, or an
    //! out-of-arena region index), so the tests build that state directly.

    use super::*;
    use crate::remap::ResidencyBacking;

    /// Backend that accepts every access and reads zero (no VRAM needed).
    struct Null;

    impl PageTableBackend for Null {
        fn read64(&mut self, _addr: u64, out: &mut u64) -> bool {
            *out = 0;
            true
        }

        fn write64(&mut self, _addr: u64, _value: u64) -> bool {
            true
        }

        fn zero(&mut self, _addr: u64, _bytes: u64) -> bool {
            true
        }

        fn fill16(&mut self, _addr: u64, _bytes: u64, _q0: u64, _q1: u64) -> bool {
            true
        }

        fn alloc_chunk(&mut self, phys: &mut u64) -> bool {
            *phys = 0x20_0000;
            true
        }
    }

    /// One 64 KiB bind, i.e. an LPT in chunk 0 with 32 owner entries.
    fn arena_with_one_lpt() -> (ArenaMap, Null) {
        let mut backend = Null;
        let mut arena = ArenaMap::new();
        assert!(arena.init(&mut backend, 0x1000));
        assert!(arena.bind(&mut backend, ARENA_BASE, BIG_PAGE_BYTES, 0x20_0000, 0, 7));
        assert_eq!(arena.lpt_slot(0), Some(0));
        assert_eq!(arena.owner_of(0, 0), Some(7));
        (arena, backend)
    }

    /// `pd0_addr` (was `expect("region index is inside the arena")`).
    #[test]
    fn pd0_address_is_checked_at_both_ends_of_the_region_index() {
        let arena = ArenaMap::new();
        assert_eq!(arena.pd0_addr(0), pd0_address(0, 0));
        assert_eq!(
            arena.pd0_addr(ARENA_PAGES - 1),
            pd0_address(0, ARENA_PAGES - 1)
        );
        assert_eq!(arena.pd0_addr(ARENA_PAGES), None);
        assert_eq!(arena.pd0_addr(u32::MAX), None);
    }

    /// `region` (was a bare subtraction that overflowed on `va < ARENA_BASE`).
    #[test]
    fn region_index_is_checked_against_the_arena_bounds() {
        let arena = ArenaMap::new();
        assert_eq!(arena.region(ARENA_BASE), Some(0));
        assert_eq!(arena.region(ARENA_END - 1), Some(ARENA_PAGES - 1));
        assert_eq!(arena.region(ARENA_BASE - 1), None);
        assert_eq!(arena.region(ARENA_END), None);
        assert_eq!(arena.region(0), None);
    }

    /// `plan_owner_remap`, `owner_of`, `set_owner` and `maybe_free_lpt` all
    /// reached `owners[c].expect("allocated LPT chunk")`. The state below (an
    /// allocated slot whose owner array is gone) is what aborted the kext.
    #[test]
    fn lpt_owner_paths_report_a_failure_when_the_owner_array_is_gone() {
        let (mut arena, mut backend) = arena_with_one_lpt();
        arena.owners[0] = None;

        assert_eq!(arena.owner_of(0, 0), None);
        assert!(!arena.set_owner(0, 0, 9));
        // `owner_at_how` keeps the page kind and reports the unmapped tag.
        assert_eq!(arena.owner_at_how(ARENA_BASE), (0, 2));
        assert_eq!(arena.owner_at(ARENA_BASE), 0);

        let from = ResidencyBacking::contiguous(0x20_0000, BIG_PAGE_BYTES);
        let to = ResidencyBacking::contiguous(0x40_0000, BIG_PAGE_BYTES);
        let translation = crate::remap::ResidencyTranslation { from, to };
        let mut count = u32::MAX;
        assert!(!arena.plan_owner_remap(&mut backend, 7, &translation, 0, None, &mut count));
        assert_eq!(count, 0, "no journal entry is produced for a broken LPT");

        assert!(!arena.maybe_free_lpt(&mut backend, 0));
        assert_eq!(arena.lpt_count(), 1, "the broken slot is not freed");
    }

    /// A slot value that points past `LPT_CHUNKS` (corrupt `lpt` word) must not
    /// index `owners[chunk]` out of bounds.
    #[test]
    fn lpt_slot_values_past_the_chunk_count_are_rejected() {
        let (mut arena, _backend) = arena_with_one_lpt();
        // slot 8193 is chunk 1, which was never allocated.
        arena.lpt[0] = (LPT_PER_CHUNK + 1) as u16 + 1;
        assert_eq!(arena.lpt_location(0).map(|l| l.chunk), Some(1));
        assert_eq!(arena.owner_of(0, 0), None);
        assert!(!arena.set_owner(0, 0, 1));

        // slot 0xffff -> chunk 7, outside `LPT_CHUNKS`.
        arena.lpt[0] = u16::MAX;
        assert!(arena.lpt_location(0).is_none());
        assert_eq!(arena.owner_of(0, 0), None);
        assert!(!arena.set_owner(0, 0, 1));
        assert_eq!(arena.lpt_addr(0), None);
    }

    /// `ensure_lpt` reached `owners[c].as_mut().expect("allocated LPT chunk")`
    /// when a chunk stayed allocated while its owner array was dropped.
    #[test]
    fn ensure_lpt_refuses_a_chunk_whose_owner_array_is_gone() {
        let (mut arena, mut backend) = arena_with_one_lpt();
        // Free the software slot bookkeeping only: chunk 0 and its used bit
        // stay, so the next ensure_lpt reuses chunk 0.
        arena.lpt[0] = 0;
        arena.page[0] = 0;
        arena.owners[0] = None;

        assert!(!arena.ensure_lpt(&mut backend, 0));
        assert_eq!(arena.lpt_slot(0), None, "no slot is handed out on failure");
        assert_eq!(arena.lpt_count(), 1);
    }
}
