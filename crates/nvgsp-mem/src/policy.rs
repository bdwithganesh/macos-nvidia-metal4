//! VRAM oversubscription policy: per-owner LRU, object tie-break, victim
//! selection and the failed-eviction set-aside.
//!
//! Port of `NVGspControl::noteUseLocked`, `ownerStampLocked`, `evictOneLocked`
//! (`NVGspControl.cpp:4043-4087`) plus the `GpuMem` policy fields
//! (`NVGspControl.hpp:761-772, 875-882`). The actual move (drain, CE copy,
//! arena PTE remap, TLB flush) is hardware and stays out of this crate; tests
//! drive `evict_one` with a closure.

/// Opaque client owner identity. The kext uses a task/user-client pointer;
/// `OwnerId(0)` is reserved for "no owner" and is never entered in the LRU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OwnerId(pub u64);

impl OwnerId {
    pub const NONE: OwnerId = OwnerId(0);

    pub fn is_none(self) -> bool {
        self.0 == 0
    }
}

/// Memory-object domain as stored in `GpuMem::domain`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryDomain {
    /// Domain 0: VRAM.
    Vram,
    /// Domain 1: 2 MiB contiguous system-memory chunks.
    Sys,
    /// Domain 3: wired user pages (0.134.0).
    Wired,
}

impl MemoryDomain {
    pub fn is_vram(self) -> bool {
        matches!(self, MemoryDomain::Vram)
    }
}

/// Number of owner slots in `kOwnerUse` (`NVGspControl.hpp:878`).
pub const OWNER_USE_SLOTS: usize = 32;

/// One `OwnerUse` entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OwnerUse {
    pub owner: Option<OwnerId>,
    pub stamp: u64,
}

/// Monotonic use clock. The kext uses one `useClock_` for both owner and
/// object stamps, so the two compare in the same order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EvictionClock {
    next: u64,
}

impl EvictionClock {
    pub fn new() -> Self {
        Self { next: 0 }
    }

    /// `++useClock_` (wrapping like the C++ `UInt64`).
    pub fn tick(&mut self) -> u64 {
        self.next = self.next.wrapping_add(1);
        self.next
    }

    pub fn now(&self) -> u64 {
        self.next
    }
}

/// Fixed 32-slot owner recency table (`ownerUse_`).
#[derive(Clone, Copy, Debug)]
pub struct OwnerUseTable {
    slots: [OwnerUse; OWNER_USE_SLOTS],
}

impl Default for OwnerUseTable {
    fn default() -> Self {
        Self::new()
    }
}

impl OwnerUseTable {
    pub fn new() -> Self {
        Self {
            slots: [OwnerUse::default(); OWNER_USE_SLOTS],
        }
    }

    pub fn slots(&self) -> &[OwnerUse; OWNER_USE_SLOTS] {
        &self.slots
    }

    /// `noteUseLocked`: refresh `owner`'s slot or recycle the slot with the
    /// oldest stamp, then stamp it with the next clock value.
    pub fn note_use(&mut self, owner: OwnerId, clock: &mut EvictionClock) {
        if owner.is_none() {
            return;
        }
        let mut slot = OWNER_USE_SLOTS;
        let mut oldest = 0usize;
        for (i, entry) in self.slots.iter().enumerate() {
            if entry.owner == Some(owner) {
                slot = i;
                break;
            }
            if entry.stamp < self.slots[oldest].stamp {
                oldest = i;
            }
        }
        if slot == OWNER_USE_SLOTS {
            slot = oldest;
            self.slots[slot].owner = Some(owner);
        }
        self.slots[slot].stamp = clock.tick();
    }

    /// `ownerStampLocked`: 0 when the owner was never noted.
    pub fn stamp(&self, owner: OwnerId) -> u64 {
        self.slots
            .iter()
            .find(|entry| entry.owner == Some(owner))
            .map(|entry| entry.stamp)
            .unwrap_or(0)
    }
}

/// Policy view of one `GpuMem` slot. Fields not used by eviction are omitted;
/// `bytes`, `saved_chunks` and `domain` are also used by the save/restore
/// planner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VramObject {
    pub owner: Option<OwnerId>,
    pub bytes: u64,
    pub domain: MemoryDomain,
    /// `GpuMem::client`: allocated through the user `memAlloc` path (the
    /// kext's own arena tables / LPT chunks are not eviction candidates).
    pub client: bool,
    /// Domain 2: VRAM inside the BAR1 window; can never be moved.
    pub cpu: bool,
    /// Currently presented / scanned out.
    pub presented: bool,
    /// S3 copy exists (`GpuMem::saved` non-null).
    pub saved_chunks: Option<u32>,
    /// Last alloc/bind (LRU tie-break within an owner).
    pub stamp: u64,
}

impl Default for VramObject {
    fn default() -> Self {
        Self {
            owner: None,
            bytes: 0,
            domain: MemoryDomain::Vram,
            client: false,
            cpu: false,
            presented: false,
            saved_chunks: None,
            stamp: 0,
        }
    }
}

impl VramObject {
    /// Whether `evictOneLocked` may choose this slot. `present_handle` is the
    /// kext's `presentHandle_` (handle == slot + 1, 0 = none).
    ///
    /// A slot with no owner (or `OwnerId::NONE`) is never a candidate.
    /// [`select_victim`] re-derives the owner from the same predicate, so that
    /// rule and the owner-stamp lookup cannot drift apart.
    pub fn is_evictable(&self, slot: usize, present_handle: u32) -> bool {
        self.owner.is_some_and(|o| !o.is_none())
            && self.client
            && self.domain.is_vram()
            && !self.cpu
            && !self.presented
            && self.saved_chunks.is_none()
            && present_handle != slot as u32 + 1
    }
}

/// Record a successful allocation: `mem_[handle].client = true` and
/// `stamp = ++useClock_` (`NVGspControl.cpp:3580-3583`).
pub fn note_allocated(object: &mut VramObject, clock: &mut EvictionClock) {
    object.client = true;
    object.stamp = clock.tick();
}

/// `evictOneLocked` victim search.
///
/// Ordering, exactly as the C++ loop:
/// 1. the requester's own objects are considered only after every other
///    owner's candidate;
/// 2. lower owner stamp (least recently active client) wins;
/// 3. equal owner stamp: lower object stamp wins, and an equal object stamp
///    does not replace the current best.
pub fn select_victim(
    objects: &[VramObject],
    present_handle: u32,
    requester: OwnerId,
    owners: &OwnerUseTable,
) -> Option<usize> {
    let mut best: Option<usize> = None;
    let mut best_owner_stamp = 0u64;
    let mut best_mine = true;
    for (i, m) in objects.iter().enumerate() {
        if !m.is_evictable(i, present_handle) {
            continue;
        }
        // `is_evictable` already requires a real owner. Binding it here makes
        // that the single derivation: the old `m.owner.expect("candidate has
        // an owner")` relied on the two checks staying in sync, and aborted the
        // kext under VRAM pressure the day they did not.
        let Some(owner) = m.owner.filter(|o| !o.is_none()) else {
            continue;
        };
        let mine = owner == requester;
        let owner_stamp = owners.stamp(owner);
        if let Some(best_index) = best {
            if mine != best_mine {
                if mine {
                    continue;
                }
            } else {
                let better = if owner_stamp != best_owner_stamp {
                    owner_stamp < best_owner_stamp
                } else {
                    m.stamp < objects[best_index].stamp
                };
                if !better {
                    continue;
                }
            }
        }
        best = Some(i);
        best_owner_stamp = owner_stamp;
        best_mine = mine;
    }
    best
}

/// Result of one `evictOneLocked` attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvictOne {
    /// No evictable object at all; the caller's allocation must fail.
    NoCandidate,
    /// `evict` returned true for this slot.
    Evicted(usize),
    /// `evict` failed; the slot was cleared of `client` so it is never picked
    /// again (`mem_[best].client = false`), and the caller should retry.
    Failed(usize),
}

/// One `evictOneLocked` pass. `evict` performs the hardware move for a slot;
/// this function only owns the policy and the set-aside rule.
pub fn evict_one<F>(
    objects: &mut [VramObject],
    present_handle: u32,
    requester: OwnerId,
    owners: &OwnerUseTable,
    mut evict: F,
) -> EvictOne
where
    F: FnMut(usize) -> bool,
{
    let Some(best) = select_victim(objects, present_handle, requester, owners) else {
        return EvictOne::NoCandidate;
    };
    if evict(best) {
        return EvictOne::Evicted(best);
    }
    objects[best].client = false; // never pick it again
    EvictOne::Failed(best)
}
