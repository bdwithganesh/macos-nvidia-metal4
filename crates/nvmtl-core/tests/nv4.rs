//! Metal 4 argument-table capacity, address/range math, counters and the
//! software archive manifest.

use nvmtl_core::nv4::*;

#[test]
fn argument_table_capacity() {
    let mut t = ArgumentTable::default();
    assert!(t.set_address(30, 0x1000, 16).is_ok());
    assert_eq!(t.address(30), Some((0x1000, 16)));
    assert_eq!(
        t.set_address(31, 0x1000, 16),
        Err(ArgTableError::BufferIndex(31))
    );
    assert!(t.set_texture(127, 0xAA).is_ok());
    assert_eq!(t.texture_id(127), 0xAA);
    assert_eq!(t.set_texture(128, 1), Err(ArgTableError::TextureIndex(128)));
    assert!(t.set_sampler(15, 0xBB).is_ok());
    assert_eq!(t.sampler_id(15), 0xBB);
    assert_eq!(t.set_sampler(16, 1), Err(ArgTableError::SamplerIndex(16)));
    assert!(t.set_resource(30, 0xCC).is_ok());
    assert_eq!(t.resource_id(30), 0xCC);
    assert_eq!(t.set_resource(31, 1), Err(ArgTableError::BufferIndex(31)));

    // Out-of-range getters answer zero, like the C.
    assert_eq!(t.texture_id(128), 0);
    assert_eq!(t.sampler_id(16), 0);
    assert_eq!(t.resource_id(31), 0);
    assert_eq!(t.attribute_stride(31), 0);
    assert_eq!(t.address(31), None);
}

#[test]
fn argument_table_address_rules() {
    let mut t = ArgumentTable::default();
    assert_eq!(
        t.set_address(0, 0x1000, 0x1_0000_0000).unwrap(),
        AddressOutcome::LengthClamped {
            from: 0x1_0000_0000,
            to: 0xFFFF_FFFF
        }
    );
    assert_eq!(t.len[0], 0xFFFF_FFFF);

    // A plain address clears a previous attribute stride.
    t.set_address_stride(1, 0x2000, 64).unwrap();
    assert_eq!(t.attribute_stride(1), 64);
    assert_eq!(t.len[1], 0);
    t.set_address(1, 0x3000, 32).unwrap();
    assert_eq!(t.attribute_stride(1), 0);
    assert_eq!(t.len[1], 32);

    // An attribute binding clears a previous length.
    t.set_address(2, 0x4000, 128).unwrap();
    t.set_address_stride(2, 0x5000, 16).unwrap();
    assert_eq!(t.len[2], 0);
    assert_eq!(t.addr[2], 0x5000);

    // Zero means "not bound" for the readback.
    t.set_address(3, 0, 0).unwrap();
    assert_eq!(t.address(3), None);
}

#[test]
fn apply_plan_matches_the_c() {
    assert_eq!(APPLY_PLAN.addresses, 31);
    assert_eq!(APPLY_PLAN.resources, 31);
    assert_eq!(APPLY_PLAN.textures, 128);
    assert_eq!(APPLY_PLAN.samplers, 16);
}

#[test]
fn address_resolution() {
    assert_eq!(resolve_address(0x1000, 0x100, 0x1000, 0), Some(0));
    assert_eq!(resolve_address(0x1000, 0x100, 0x1080, 0x80), Some(0x80));
    assert_eq!(resolve_address(0x1000, 0x100, 0x1080, 0x81), None);
    // Interior address at the very end is rejected even for length 0.
    assert_eq!(resolve_address(0x1000, 0x100, 0x1100, 0), None);
    assert_eq!(resolve_address(0x1000, 0x100, 0x10FF, 0), Some(0xFF));
    assert_eq!(resolve_address(0x1000, 0x100, 0x0FFF, 0), None);
    assert_eq!(resolve_address(0x1000, 0x100, 0, 0), None);
}

#[test]
fn indirect_argument_sizes() {
    assert_eq!(IndirectKind::DispatchThreadgroups.bytes(), 12);
    assert_eq!(IndirectKind::CommandRange.bytes(), 8);
    assert_eq!(IndirectKind::IndexedDraw.bytes(), 20);
    assert_eq!(IndirectKind::Draw.bytes(), 16);
    assert_eq!(
        resolve_indirect(0x1000, 16, 0x1000, IndirectKind::DispatchThreadgroups),
        Some(0)
    );
    // 12 bytes needed but only 8 remain.
    assert_eq!(
        resolve_indirect(0x1000, 12, 0x1004, IndirectKind::DispatchThreadgroups),
        None
    );
    assert_eq!(
        resolve_indirect(0x1000, 12, 0x1004, IndirectKind::CommandRange),
        Some(4)
    );
}

#[test]
fn counter_records_and_ranges() {
    assert_eq!(COUNTER_RECORD_BYTES, 8);
    assert!(counter_heap_range_ok(0, 1, 1));
    assert!(counter_heap_range_ok(0, 2, 2));
    assert!(!counter_heap_range_ok(0, 0, 2));
    assert!(!counter_heap_range_ok(1, 2, 2));
    assert!(!counter_heap_range_ok(2, 1, 2));
    assert!(!counter_heap_range_ok(3, 1, 2));

    assert!(counter_sample_range_ok(2, 0, 2));
    assert!(!counter_sample_range_ok(3, 0, 2));
    assert!(counter_sample_range_ok(0, 2, 2));

    assert!(counter_index_ok(0, 1));
    assert!(!counter_index_ok(1, 1));
    assert_eq!(counter_copy_len(32, 16), 16);
    assert_eq!(counter_copy_len(16, 32), 16);
}

#[test]
fn counter_destination_math() {
    // bufferRange.length == UINT64_MAX: the rest of the buffer.
    assert_eq!(
        counter_destination(0x1000, 0x100, 0x1080, BUFFER_RANGE_TO_END, 32),
        Some((0x80, 32))
    );
    // An explicit shorter range clamps the copy.
    assert_eq!(
        counter_destination(0x1000, 0x100, 0x1080, 16, 32),
        Some((0x80, 16))
    );
    // An explicit longer range uses the buffer room.
    assert_eq!(
        counter_destination(0x1000, 0x100, 0x1080, 0x1000, 32),
        Some((0x80, 32))
    );
    // off == length leaves no room.
    assert_eq!(
        counter_destination(0x1000, 0x100, 0x1100, BUFFER_RANGE_TO_END, 8),
        None
    );
    assert_eq!(
        counter_destination(0x1000, 0x100, 0x0FFF, BUFFER_RANGE_TO_END, 8),
        None
    );
    assert_eq!(
        counter_destination(0x1000, 0x100, 0x1000, BUFFER_RANGE_TO_END, 0),
        None
    );
}

#[test]
fn metal4_error_rows() {
    assert_eq!(Mtl4Error::Disabled.domain(), "NVMTL4ErrorDomain");
    assert_eq!(Mtl4Error::Disabled.code(), 1);
    assert_eq!(
        Mtl4Error::Disabled.to_string(),
        "Metal 4 is disabled; set NVMTL_METAL4=1 for this process or nvram nvmtl-metal4=1 after mtl4_conformance.sh passes"
    );
    assert_eq!(Mtl4Error::Unsupported("mesh").code(), 2);
    assert_eq!(
        Mtl4Error::Unsupported("mesh").to_string(),
        "Metal 4 mesh is not implemented by NVMTLDriver"
    );
    assert_eq!(Mtl4Error::BadDescriptor("archive URL").code(), 4);
    assert_eq!(
        Mtl4Error::BadDescriptor("archive URL").to_string(),
        "Metal 4 archive URL descriptor is invalid or incomplete"
    );
}

#[test]
fn archive_manifest_identity() {
    assert!(archive_manifest_ok("NVMTLArchive", 1));
    assert!(!archive_manifest_ok("NVMTLArchive", 2));
    assert!(!archive_manifest_ok("nvmtlarchive", 1));
    assert_eq!(ARCHIVE_KEYS, ["magic", "version", "device", "records"]);
    assert_eq!(ARCHIVE_KIND_FUNCTION, "function");
    assert_eq!(ARCHIVE_KIND_PIPELINE, "pipeline");
}

#[test]
fn archive_record_key_shapes() {
    let d = ArchiveDescriptor::default();
    assert_eq!(archive_descriptor_key("", &d), "pipeline");
    assert_eq!(archive_descriptor_key("compute", &d), "compute");

    let d = ArchiveDescriptor {
        compute: Some("k"),
        vertex: Some("v"),
        fragment: Some("f"),
        tile: Some("t"),
        object: Some("o"),
        mesh: Some("m"),
        raster_sample_count: Some(8),
        depth_format: Some(252),
        stencil_format: Some(253),
        color_formats: &[(0, 70), (7, 71), (8, 999)],
    };
    assert_eq!(
        archive_descriptor_key("render", &d),
        "render|c:k|v:v|f:f|t:t|o:o|m:m|rs:8|d:252|st:253|c0:70|c7:71"
    );

    let d = ArchiveDescriptor {
        compute: Some(""),
        ..ArchiveDescriptor::default()
    };
    assert_eq!(archive_descriptor_key("compute", &d), "compute|c:");
}

#[test]
fn archive_error_rows() {
    assert_eq!(ArchiveError::Unreadable.domain(), "MTLBinaryArchiveDomain");
    assert_eq!(
        (
            ArchiveError::Unreadable.code(),
            ArchiveError::Invalid.code()
        ),
        (1, 1)
    );
    assert_eq!(ArchiveError::UnsupportedFormat.code(), 1);
    assert_eq!(ArchiveError::Descriptor.code(), 3);
    assert_eq!(ArchiveError::Encode.code(), 4);
    assert_eq!(
        ArchiveError::UnsupportedFormat.to_string(),
        "unsupported binary archive format"
    );
    assert_eq!(
        ArchiveError::Descriptor.to_string(),
        "pipeline descriptor has no function"
    );
    assert_eq!(
        ArchiveError::Encode.to_string(),
        "cannot encode binary archive"
    );
}
