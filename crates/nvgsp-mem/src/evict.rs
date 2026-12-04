//! 2 MiB chunk math and the S3 save/restore policy.
//!
//! Port of the arithmetic and bookkeeping in `NVGspCore/NVGspEvict.hpp`
//! (0.127.0) and `NVGspControl::saveVramLocked` / `restoreVramLocked`
//! (`NVGspControl.cpp:3947-4041`). The copy-engine method stream
//! (`buildEvictBatch`, `buildPhysFill`) and every descriptor allocation are
//! hardware/IOKit steps and are not part of this crate.

use alloc::vec::Vec;

use crate::policy::VramObject;

/// One save/restore chunk (`kEvictChunkBytes`).
pub const EVICT_CHUNK_BYTES: u64 = 0x20_0000;
/// Copies per copy-engine submission (`kEvictBatchCopies`).
pub const EVICT_BATCH_COPIES: u32 = 64;
/// Wired sysmem cap taken at sleep (`kSaveCap` in `saveVramLocked`).
pub const EVICT_SAVE_CAP_BYTES: u64 = 4 << 30;

/// `evictChunks(bytes)`: number of 2 MiB chunks needed for `bytes`, or `None`
/// for zero, a length whose rounding would overflow, or more than `u32::MAX`
/// chunks.
pub fn evict_chunks(bytes: u64) -> Option<u32> {
    if bytes == 0 || bytes > u64::MAX - (EVICT_CHUNK_BYTES - 1) {
        return None;
    }
    let n = bytes.div_ceil(EVICT_CHUNK_BYTES);
    if n > u32::MAX as u64 {
        return None;
    }
    Some(n as u32)
}

/// `evictObjectLocked`'s `n = (UInt32)(m.bytes >> 21)`: whole 2 MiB chunks of
/// an object. Kept separate from [`evict_chunks`] because the object move
/// requires a non-zero, already-aligned size.
pub fn object_chunks(bytes: u64) -> u32 {
    (bytes >> 21) as u32
}

/// One object selected for the S3 copy: slot index and chunk count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedObject {
    pub index: usize,
    pub chunks: u32,
}

/// Plan produced by [`plan_save`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavePlan {
    pub objects: Vec<SavedObject>,
    pub total_bytes: u64,
}

/// Why a save plan cannot run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavePlanError {
    /// More than the wired sysmem cap would be pinned.
    CapExceeded,
    /// An object has a size that cannot be chunked (zero or wrapping).
    InvalidObject,
}

/// `saveVramLocked` selection and cap check.
///
/// Taken objects: `owner && domain == 0 && (!client_only || client)`; the
/// per-object copy length is `evictChunks(bytes)`. The total is checked
/// against `cap_bytes` before any copy is issued.
pub fn plan_save(
    objects: &[VramObject],
    client_only: bool,
    cap_bytes: u64,
) -> Result<SavePlan, SavePlanError> {
    let mut selected = Vec::new();
    let mut total = 0u64;
    for (index, m) in objects.iter().enumerate() {
        let taken = m.owner.is_some_and(|o| !o.is_none())
            && m.domain.is_vram()
            && (!client_only || m.client);
        if !taken {
            continue;
        }
        let chunks = evict_chunks(m.bytes).ok_or(SavePlanError::InvalidObject)?;
        total = total
            .checked_add(m.bytes)
            .ok_or(SavePlanError::CapExceeded)?;
        selected.push(SavedObject { index, chunks });
    }
    if total > cap_bytes {
        return Err(SavePlanError::CapExceeded);
    }
    Ok(SavePlan {
        objects: selected,
        total_bytes: total,
    })
}

/// `freeSavedVramLocked`: drop every S3 copy record.
pub fn clear_saved(objects: &mut [VramObject]) {
    for m in objects {
        m.saved_chunks = None;
    }
}

/// `restoreVramLocked` readiness check.
///
/// Every live domain-0 object must have a copy with exactly `evictChunks(bytes)`
/// chunks. With `skipped = Some(_)` (the post-reset path, 0.176.2) an object
/// without a copy is counted and skipped; without it (the S3 path) the whole
/// restore is all-or-nothing and fails.
pub fn plan_restore(objects: &[VramObject], mut skipped: Option<&mut u32>) -> bool {
    for m in objects {
        if !m.owner.is_some_and(|o| !o.is_none()) || !m.domain.is_vram() {
            continue;
        }
        let chunks = evict_chunks(m.bytes);
        let ready = matches!((chunks, m.saved_chunks), (Some(c), Some(saved)) if c == saved);
        if ready {
            continue;
        }
        match skipped.as_mut() {
            Some(count) => **count += 1,
            None => return false,
        }
    }
    true
}
