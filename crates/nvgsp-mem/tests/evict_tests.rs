//! Chunk math and S3 save/restore planning tests.

use nvgsp_mem::{
    EVICT_BATCH_COPIES, EVICT_CHUNK_BYTES, EVICT_SAVE_CAP_BYTES, MemoryDomain, OwnerId,
    SavePlanError, VramObject, clear_saved, evict_chunks, object_chunks, plan_restore, plan_save,
};

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

fn obj(owner: u64, domain: MemoryDomain, bytes: u64) -> VramObject {
    VramObject {
        owner: Some(OwnerId(owner)),
        bytes,
        domain,
        client: true,
        ..VramObject::default()
    }
}

#[test]
fn chunk_math_golden() {
    assert_eq!(EVICT_CHUNK_BYTES, 2 * MIB);
    assert_eq!(EVICT_BATCH_COPIES, 64);
    assert_eq!(EVICT_SAVE_CAP_BYTES, 4 * GIB);
    assert_eq!(evict_chunks(0), None);
    assert_eq!(evict_chunks(1), Some(1));
    assert_eq!(evict_chunks(2 * MIB), Some(1));
    assert_eq!(evict_chunks(2 * MIB + 1), Some(2));
    assert_eq!(evict_chunks(4 * MIB), Some(2));
    // Largest byte count whose rounding cannot overflow.
    let max = u64::MAX - (EVICT_CHUNK_BYTES - 1);
    assert_eq!(evict_chunks(max), None); // chunks would exceed u32::MAX
    assert_eq!(evict_chunks(max + 1), None);
    // Exactly u32::MAX chunks is representable.
    let max_chunks_bytes = u64::from(u32::MAX) * EVICT_CHUNK_BYTES;
    assert_eq!(evict_chunks(max_chunks_bytes), Some(u32::MAX));
    assert_eq!(evict_chunks(max_chunks_bytes + 1), None);
}

#[test]
fn object_chunk_count_truncates_like_the_ce_path() {
    assert_eq!(object_chunks(0), 0);
    assert_eq!(object_chunks(2 * MIB - 1), 0);
    assert_eq!(object_chunks(2 * MIB), 1);
    assert_eq!(object_chunks(4 * MIB - 1), 1);
    assert_eq!(object_chunks(4 * MIB), 2);
    assert_eq!(object_chunks(4 * GIB), 2048);
}

#[test]
fn save_plan_selects_vram_and_checks_cap() {
    let objects = vec![
        obj(1, MemoryDomain::Vram, 2 * MIB),
        obj(1, MemoryDomain::Vram, 4 * MIB),
        obj(1, MemoryDomain::Sys, 8 * MIB),
        obj(1, MemoryDomain::Wired, 2 * MIB),
        VramObject {
            owner: None,
            ..VramObject::default()
        },
        VramObject {
            client: false,
            ..obj(2, MemoryDomain::Vram, 2 * MIB)
        },
        VramObject {
            cpu: true,
            ..obj(2, MemoryDomain::Vram, 2 * MIB)
        },
    ];
    let plan = plan_save(&objects, false, EVICT_SAVE_CAP_BYTES).unwrap();
    // Every domain-0 object is saved, including kext objects and CPU-window
    // VRAM; system/wired/free slots are skipped.
    assert_eq!(plan.total_bytes, 10 * MIB);
    assert_eq!(
        plan.objects,
        vec![
            nvgsp_mem::SavedObject {
                index: 0,
                chunks: 1
            },
            nvgsp_mem::SavedObject {
                index: 1,
                chunks: 2
            },
            nvgsp_mem::SavedObject {
                index: 5,
                chunks: 1
            },
            nvgsp_mem::SavedObject {
                index: 6,
                chunks: 1
            },
        ]
    );

    // clientOnly (the reset path) keeps client objects only.
    let plan = plan_save(&objects, true, EVICT_SAVE_CAP_BYTES).unwrap();
    assert_eq!(plan.total_bytes, 8 * MIB);
    assert_eq!(plan.objects.len(), 3);
    assert!(plan.objects.iter().all(|o| o.index != 5));
}

#[test]
fn save_plan_cap_boundary_and_invalid_objects() {
    let two_gib = vec![
        obj(1, MemoryDomain::Vram, 2 * GIB),
        obj(1, MemoryDomain::Vram, 2 * GIB),
    ];
    let plan = plan_save(&two_gib, false, 4 * GIB).unwrap();
    assert_eq!(plan.total_bytes, 4 * GIB);
    assert_eq!(plan.objects[0].chunks, 1024);

    let mut over = two_gib.clone();
    over.push(obj(1, MemoryDomain::Vram, 2 * MIB));
    assert_eq!(
        plan_save(&over, false, 4 * GIB),
        Err(SavePlanError::CapExceeded)
    );
    assert_eq!(
        plan_save(&two_gib, false, 4 * GIB - 1),
        Err(SavePlanError::CapExceeded)
    );

    let zero = vec![obj(1, MemoryDomain::Vram, 0)];
    assert_eq!(
        plan_save(&zero, false, 4 * GIB),
        Err(SavePlanError::InvalidObject)
    );

    // Nothing to save is a successful empty plan.
    let plan = plan_save(&[], false, 4 * GIB).unwrap();
    assert_eq!(plan.total_bytes, 0);
    assert!(plan.objects.is_empty());
}

#[test]
fn restore_requires_exact_chunk_counts() {
    let mut objects = vec![
        VramObject {
            saved_chunks: Some(1),
            ..obj(1, MemoryDomain::Vram, 2 * MIB)
        },
        VramObject {
            saved_chunks: Some(2),
            ..obj(1, MemoryDomain::Vram, 4 * MIB)
        },
        // system memory is not restored from the VRAM copy
        obj(1, MemoryDomain::Sys, 8 * MIB),
        VramObject::default(),
    ];
    assert!(plan_restore(&objects, None));
    let mut skipped = 0u32;
    assert!(plan_restore(&objects, Some(&mut skipped)));
    assert_eq!(skipped, 0);

    // Missing copy: S3 fails, reset skips the object that was allocated while
    // the GPU came back.
    objects.push(obj(2, MemoryDomain::Vram, 8 * MIB));
    assert!(!plan_restore(&objects, None));
    let mut skipped = 0u32;
    assert!(plan_restore(&objects, Some(&mut skipped)));
    assert_eq!(skipped, 1);

    // Wrong chunk count is also a miss.
    objects.push(VramObject {
        saved_chunks: Some(1),
        ..obj(2, MemoryDomain::Vram, 4 * MIB)
    });
    let mut skipped = 0u32;
    assert!(plan_restore(&objects, Some(&mut skipped)));
    assert_eq!(skipped, 2);
    assert!(!plan_restore(&objects, None));

    // A zero-length VRAM object can never be ready.
    objects.clear();
    objects.push(obj(1, MemoryDomain::Vram, 0));
    assert!(!plan_restore(&objects, None));
}

#[test]
fn clear_saved_drops_all_copies() {
    let mut objects = vec![
        VramObject {
            saved_chunks: Some(1),
            ..obj(1, MemoryDomain::Vram, 2 * MIB)
        },
        VramObject {
            saved_chunks: Some(2),
            ..obj(2, MemoryDomain::Vram, 4 * MIB)
        },
    ];
    clear_saved(&mut objects);
    assert!(objects.iter().all(|o| o.saved_chunks.is_none()));
    assert!(!plan_restore(&objects, None));
}
