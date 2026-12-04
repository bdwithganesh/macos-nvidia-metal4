//! Journaled owner remap and the residency translation it consumes.
//!
//! Port of `NVGspResidency.hpp` (0.127.0 - 0.158.0) and the journal application
//! used by `NVGspControl::evictObjectLocked` (`NVGspControl.cpp:4119-4143`).
//! No hardware here: the caller drains the engines, applies the journal, then
//! flushes the TLB and keeps both backings alive until the flush succeeds.

use crate::arena::PageTableBackend;
use crate::geometry::{RESIDENCY_ADDRESS_END, RESIDENCY_CHUNK_BYTES};

/// One page-table write in a planned remap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArenaRemapEntry {
    pub address: u64,
    pub before: u64,
    pub after: u64,
}

/// `ArenaRemapResult`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArenaRemapResult {
    Success,
    /// A `before` value no longer matches; nothing was written.
    Stale,
    /// A write failed and every attempted entry was restored.
    RolledBack,
    /// A write failed and a rollback write also failed; both backings must stay
    /// alive and the object needs recovery.
    RollbackFailed,
}

/// `planOwnerRemap`'s translation object: maps an old physical page to its new
/// physical page.
pub trait Translation {
    fn translate(&self, old_phys: u64, page_bytes: u64, new_phys: &mut u64) -> bool;
}

/// Either contiguous memory or a list of distinct aligned 2 MiB chunks
/// (`ResidencyBacking`). The owner keeps the list unchanged for the whole
/// transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidencyBacking<'a> {
    pub base: u64,
    pub bytes: u64,
    /// `None` = one contiguous range at `base`; `Some` = 2 MiB chunks.
    pub chunks: Option<&'a [u64]>,
}

impl<'a> ResidencyBacking<'a> {
    pub fn contiguous(base: u64, bytes: u64) -> Self {
        Self {
            base,
            bytes,
            chunks: None,
        }
    }

    pub fn chunked(bytes: u64, chunks: &'a [u64]) -> Self {
        Self {
            base: 0,
            bytes,
            chunks: Some(chunks),
        }
    }

    pub fn valid(&self) -> bool {
        if self.bytes == 0 || (self.bytes & (RESIDENCY_CHUNK_BYTES - 1)) != 0 {
            return false;
        }
        match self.chunks {
            None => {
                (self.base & (RESIDENCY_CHUNK_BYTES - 1)) == 0
                    && self.base < RESIDENCY_ADDRESS_END
                    && self.bytes <= RESIDENCY_ADDRESS_END - self.base
            }
            Some(chunks) => {
                if self.bytes / RESIDENCY_CHUNK_BYTES != chunks.len() as u64 {
                    return false;
                }
                for (i, &chunk) in chunks.iter().enumerate() {
                    if (chunk & (RESIDENCY_CHUNK_BYTES - 1)) != 0
                        || chunk > RESIDENCY_ADDRESS_END - RESIDENCY_CHUNK_BYTES
                    {
                        return false;
                    }
                    if chunks[..i].contains(&chunk) {
                        return false;
                    }
                }
                true
            }
        }
    }

    /// Physical address + page size -> byte offset within the backing.
    pub fn offset(&self, phys: u64, page_bytes: u64, out: &mut u64) -> bool {
        if page_bytes == 0 || page_bytes > RESIDENCY_CHUNK_BYTES {
            return false;
        }
        match self.chunks {
            None => {
                if phys < self.base || phys - self.base >= self.bytes {
                    return false;
                }
                let offset = phys - self.base;
                if page_bytes > self.bytes - offset {
                    return false;
                }
                *out = offset;
                true
            }
            Some(chunks) => {
                for (i, &chunk) in chunks.iter().enumerate() {
                    if phys < chunk || phys - chunk >= RESIDENCY_CHUNK_BYTES {
                        continue;
                    }
                    let in_chunk = phys - chunk;
                    if page_bytes > RESIDENCY_CHUNK_BYTES - in_chunk {
                        return false;
                    }
                    *out = i as u64 * RESIDENCY_CHUNK_BYTES + in_chunk;
                    return true;
                }
                false
            }
        }
    }

    /// Byte offset -> physical address for a page of `page_bytes`.
    pub fn address(&self, offset: u64, page_bytes: u64, out: &mut u64) -> bool {
        if page_bytes == 0 || offset >= self.bytes || page_bytes > self.bytes - offset {
            return false;
        }
        match self.chunks {
            None => {
                *out = self.base + offset;
                true
            }
            Some(chunks) => {
                let index = offset / RESIDENCY_CHUNK_BYTES;
                let in_chunk = offset % RESIDENCY_CHUNK_BYTES;
                if index >= chunks.len() as u64 || page_bytes > RESIDENCY_CHUNK_BYTES - in_chunk {
                    return false;
                }
                *out = chunks[index as usize] + in_chunk;
                true
            }
        }
    }
}

/// `ResidencyTranslation`: same byte length, old backing -> new backing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidencyTranslation<'a> {
    pub from: ResidencyBacking<'a>,
    pub to: ResidencyBacking<'a>,
}

impl ResidencyTranslation<'_> {
    pub fn valid(&self) -> bool {
        self.from.bytes == self.to.bytes && self.from.valid() && self.to.valid()
    }
}

impl Translation for ResidencyTranslation<'_> {
    fn translate(&self, old_phys: u64, page_bytes: u64, new_phys: &mut u64) -> bool {
        let mut offset = 0u64;
        self.from.offset(old_phys, page_bytes, &mut offset)
            && self.to.address(offset, page_bytes, new_phys)
    }
}

/// `applyArenaRemap`: validate every `before`, then write. On a failed write,
/// restore every attempted entry (including the failed one, because the write
/// may have reached hardware); return `RolledBack` only when every restore
/// write succeeded. The caller must flush the TLB afterwards in all cases.
pub fn apply_arena_remap<B: PageTableBackend>(
    b: &mut B,
    entries: &[ArenaRemapEntry],
) -> ArenaRemapResult {
    for entry in entries {
        let mut value = 0u64;
        if !b.read64(entry.address, &mut value) || value != entry.before {
            return ArenaRemapResult::Stale;
        }
    }
    for i in 0..entries.len() {
        if b.write64(entries[i].address, entries[i].after) {
            continue;
        }
        let mut restored = true;
        for j in (0..=i).rev() {
            restored = b.write64(entries[j].address, entries[j].before) && restored;
        }
        return if restored {
            ArenaRemapResult::RolledBack
        } else {
            ArenaRemapResult::RollbackFailed
        };
    }
    ArenaRemapResult::Success
}
