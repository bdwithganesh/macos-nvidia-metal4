//! Eviction policy tests: 32-slot owner LRU, victim ordering and the failed
//! eviction set-aside.

use nvgsp_mem::{
    EvictOne, EvictionClock, MemoryDomain, OWNER_USE_SLOTS, OwnerId, OwnerUseTable, VramObject,
    evict_one, select_victim,
};

fn obj(owner: u64, stamp: u64) -> VramObject {
    VramObject {
        owner: Some(OwnerId(owner)),
        bytes: 2 << 20,
        domain: MemoryDomain::Vram,
        client: true,
        stamp,
        ..VramObject::default()
    }
}

#[test]
fn owner_lru_recycles_oldest_slot_golden() {
    let mut clock = EvictionClock::new();
    let mut owners = OwnerUseTable::new();
    for owner in 1..=OWNER_USE_SLOTS as u64 {
        owners.note_use(OwnerId(owner), &mut clock);
    }
    assert_eq!(owners.stamp(OwnerId(1)), 1);
    assert_eq!(owners.stamp(OwnerId(32)), 32);
    assert_eq!(owners.stamp(OwnerId(33)), 0);

    // Slot 0 holds the oldest stamp and is recycled for owner 33.
    owners.note_use(OwnerId(33), &mut clock);
    assert_eq!(owners.stamp(OwnerId(1)), 0);
    assert_eq!(owners.stamp(OwnerId(33)), 33);
    assert_eq!(owners.stamp(OwnerId(2)), 2);

    // Refreshing an existing owner moves only its stamp.
    owners.note_use(OwnerId(5), &mut clock);
    assert_eq!(owners.stamp(OwnerId(5)), 34);
    assert_eq!(owners.stamp(OwnerId(6)), 6);
    assert_eq!(owners.stamp(OwnerId(33)), 33);

    // OwnerId(0) is not a client and never enters the table.
    owners.note_use(OwnerId::NONE, &mut clock);
    assert_eq!(owners.stamp(OwnerId::NONE), 0);
    assert_eq!(clock.now(), 34);
}

#[test]
fn victim_prefers_other_owners_then_lru_then_object_stamp() {
    let mut clock = EvictionClock::new();
    let mut owners = OwnerUseTable::new();
    let a = OwnerId(0xA);
    let b = OwnerId(0xB);
    let requester = OwnerId(0x30);
    owners.note_use(a, &mut clock); // stamp 1
    owners.note_use(b, &mut clock); // stamp 2
    owners.note_use(requester, &mut clock); // stamp 3

    let objects = [
        obj(0xB, 1),  // slot 0: B, older object
        obj(0xA, 4),  // slot 1: A
        obj(0x30, 0), // slot 2: requester, oldest object but own
        obj(0xA, 3),  // slot 3: A, older than slot 1
    ];
    assert_eq!(select_victim(&objects, 0, requester, &owners), Some(3));
    assert_eq!(select_victim(&objects, 0, requester, &owners), Some(3));

    // Once A's objects are gone, B is next even though its object stamp is the
    // lowest of all remaining.
    let mut objects = objects;
    objects[3].client = false;
    objects[1].client = false;
    assert_eq!(select_victim(&objects, 0, requester, &owners), Some(0));
    objects[0].client = false;
    assert_eq!(select_victim(&objects, 0, requester, &owners), Some(2));
}

#[test]
fn victim_own_objects_go_last_regardless_of_stamps() {
    let mut clock = EvictionClock::new();
    let mut owners = OwnerUseTable::new();
    let requester = OwnerId(9);
    owners.note_use(OwnerId(1), &mut clock); // stamp 1
    owners.note_use(requester, &mut clock); // stamp 2

    let objects = [
        obj(9, 0),    // own, oldest object stamp
        obj(1, 1000), // other owner, newest object stamp
    ];
    assert_eq!(select_victim(&objects, 0, requester, &owners), Some(1));
}

#[test]
fn victim_tie_breaks_golden() {
    // Owners never noted: both have owner stamp 0, so the lower object stamp
    // wins.
    let owners = OwnerUseTable::new();
    let objects = [obj(3, 7), obj(4, 5)];
    assert_eq!(select_victim(&objects, 0, OwnerId(9), &owners), Some(1));

    // Equal object stamps: the first slot stays the best (`>=` skip).
    let objects = [obj(3, 5), obj(4, 5)];
    assert_eq!(select_victim(&objects, 0, OwnerId(9), &owners), Some(0));

    // Lower owner stamp beats a lower object stamp of another owner.
    let mut clock = EvictionClock::new();
    let mut owners = OwnerUseTable::new();
    owners.note_use(OwnerId(1), &mut clock); // stamp 1
    owners.note_use(OwnerId(2), &mut clock); // stamp 2
    let objects = [obj(2, 1), obj(1, 99)];
    assert_eq!(select_victim(&objects, 0, OwnerId(9), &owners), Some(1));
}

#[test]
fn victim_excludes_non_candidates() {
    let owners = OwnerUseTable::new();
    let requester = OwnerId(9);
    let mut objects = vec![VramObject::default(); 9];
    let good = obj(1, 0);
    // owner None
    objects[0] = VramObject { ..good };
    objects[0].owner = None;
    // not a client object
    objects[1] = VramObject {
        client: false,
        ..good
    };
    // system memory
    objects[2] = VramObject {
        domain: MemoryDomain::Sys,
        ..good
    };
    // wired user pages
    objects[3] = VramObject {
        domain: MemoryDomain::Wired,
        ..good
    };
    // CPU-mapped (domain 2) VRAM
    objects[4] = VramObject { cpu: true, ..good };
    // presented / scan-out
    objects[5] = VramObject {
        presented: true,
        ..good
    };
    // S3 copy exists
    objects[6] = VramObject {
        saved_chunks: Some(1),
        ..good
    };
    // currently presented handle (slot 7 -> handle 8)
    objects[7] = VramObject { ..good };
    // valid
    objects[8] = good;
    assert_eq!(select_victim(&objects, 8, requester, &owners), Some(8));

    // With only excluded entries there is no victim.
    objects[8].client = false;
    assert_eq!(select_victim(&objects, 8, requester, &owners), None);
    assert_eq!(select_victim(&[], 0, requester, &owners), None);
}

#[test]
fn victim_skips_an_owner_less_slot_that_otherwise_looks_evictable() {
    // The old victim loop read `m.owner.expect("candidate has an owner")`
    // after `is_evictable` had already accepted the slot. An owner-less slot
    // that satisfies every other eviction rule is the input that aborted; it
    // must be skipped, leaving the next slot selectable.
    let mut clock = EvictionClock::new();
    let mut owners = OwnerUseTable::new();
    let requester = OwnerId(9);
    owners.note_use(OwnerId(1), &mut clock);
    owners.note_use(requester, &mut clock);

    let mut orphan = obj(1, 0);
    orphan.owner = None;
    let objects = [orphan, obj(1, 7)];

    // The orphan is not a candidate at all ...
    assert!(!objects[0].is_evictable(0, 0));
    // ... so the victim is the second slot, never a panic on slot 0.
    assert_eq!(select_victim(&objects, 0, requester, &owners), Some(1));
    assert_eq!(
        select_victim(&objects[..1], 0, requester, &owners),
        None,
        "an owner-less slot alone yields no candidate"
    );

    let mut objects = objects;
    assert_eq!(
        evict_one(&mut objects, 0, requester, &owners, |_| true),
        EvictOne::Evicted(1)
    );
}

#[test]
fn failed_eviction_is_set_aside_and_retried() {
    let owners = OwnerUseTable::new();
    let requester = OwnerId(9);
    let mut objects = [obj(1, 1), obj(2, 2)];
    let mut attempts = Vec::new();
    let result = evict_one(&mut objects, 0, requester, &owners, |slot| {
        attempts.push(slot);
        false
    });
    assert_eq!(result, EvictOne::Failed(0));
    assert_eq!(attempts, vec![0]);
    assert!(
        !objects[0].client,
        "failed victim must never be picked again"
    );

    let result = evict_one(&mut objects, 0, requester, &owners, |slot| {
        attempts.push(slot);
        true
    });
    assert_eq!(result, EvictOne::Evicted(1));
    assert_eq!(attempts, vec![0, 1]);

    objects[1].client = false;
    let result = evict_one(&mut objects, 0, requester, &owners, |_| true);
    assert_eq!(result, EvictOne::NoCandidate);
}
