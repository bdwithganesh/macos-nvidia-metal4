//! The "every 4 KiB page belongs to one of the caller's objects" predicate.
//!
//! Port of `NVGspControl::arenaOwnsRangeLocked` (`NVGspControl.cpp:3198-3219`,
//! 0.180.12). The kext reads its `GpuMem` table for the owner of each tag; here
//! that lookup is a closure so the predicate stays pure.

use crate::arena::ArenaMap;
use crate::geometry::{ARENA_BASE, ARENA_END, MAX_OBJECT_TAGS, RAW_OWNER};

/// 4 KiB page granularity used by the per-page check.
pub const SMALL_PAGE_BYTES: u64 = 0x1000;

/// True only when every 4 KiB page of `[va, va + bytes)` is mapped in the
/// arena by an ordinary memory object owned by `owner`. Rejects unmapped
/// pages, raw admin binds (tag 0xFFFF), tags above the object table and pages
/// owned by another client.
///
/// `object_owner` maps an object tag to its owner; returning `None` means the
/// tag names no live object.
pub fn arena_owns_range<F>(
    map: &ArenaMap,
    owner: u64,
    va: u64,
    bytes: u64,
    mut object_owner: F,
) -> bool
where
    F: FnMut(u16) -> Option<u64>,
{
    if owner == 0
        || bytes == 0
        || !(ARENA_BASE..ARENA_END).contains(&va)
        || bytes > ARENA_END - va
        || va > u64::MAX - bytes
    {
        return false;
    }
    let first = va & !(SMALL_PAGE_BYTES - 1);
    let last = (va + bytes - 1) & !(SMALL_PAGE_BYTES - 1);
    let mut a = first;
    loop {
        let tag = map.owner_at(a);
        if tag == 0 || tag == RAW_OWNER || tag > MAX_OBJECT_TAGS {
            return false;
        }
        match object_owner(tag) {
            Some(object_owner) if object_owner == owner => {}
            _ => return false,
        }
        if a == last {
            break;
        }
        a += SMALL_PAGE_BYTES;
    }
    true
}
