//! Header/Rust agreement for the three media headers.
//!
//! 1. Scans the headers for `NV_API` declarations (a plain text scan, no C
//!    compiler) and compares the name set with `nv_ffi_media::inventory`.
//! 2. Checks `nv_*_function_count()` against the declaration count.
//! 3. Compares the inventory's implemented entries with the generated
//!    symbol-address table in `tests/support`.
//!
//! The one deliberately missing export is listed by name and reason; the test
//! fails if that list changes, so it cannot silently grow.

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use nv_ffi_media::common::NvAbi;
use nv_ffi_media::inventory::{
    CAVEAT_TOTAL, DECLARED_TOTAL, EXPORTED_TOTAL, EntryStatus, GSP_DISPLAY_DECLARED,
    GSP_VIDEO_DECLARED, Header, INVENTORY, MISSING, MTL_AIR_DECLARED, for_header,
};

fn include_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shims/include")
}

fn read_header(header: Header) -> String {
    let path = include_dir().join(header.file());
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

/// Extracts the `nv_*` name from every `NV_API` declaration line.
fn declared(header: Header) -> Vec<String> {
    let text = read_header(header);
    let mut names = Vec::new();
    for line in text.lines() {
        let line = line.trim_start();
        let Some(rest) = line.strip_prefix("NV_API") else {
            continue;
        };
        let Some(start) = rest.find("nv_") else {
            panic!("NV_API line without an nv_ name: {line}");
        };
        let name: String = rest[start..]
            .chars()
            .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
            .collect();
        assert!(
            name.len() > 3,
            "short nv_ name extracted from declaration: {line}"
        );
        names.push(name);
    }
    names
}

#[test]
fn every_header_declaration_is_in_the_inventory() {
    for header in [Header::GspDisplay, Header::GspVideo, Header::MtlAir] {
        let declared = declared(header);
        let declared_refs: BTreeSet<&str> = declared.iter().map(String::as_str).collect();
        let inventoried: BTreeSet<&str> = for_header(header).map(|entry| entry.name).collect();
        assert_eq!(
            declared_refs,
            inventoried,
            "{}: header declarations and inventory disagree",
            header.file()
        );
        assert_eq!(
            declared.len(),
            for_header(header).count(),
            "{}: duplicate declaration in the header scan",
            header.file()
        );
    }
}

#[test]
fn inventory_has_no_duplicate_names() {
    let mut seen = BTreeSet::new();
    for entry in INVENTORY {
        assert!(
            seen.insert(entry.name),
            "duplicate inventory entry: {}",
            entry.name
        );
        match entry.status {
            EntryStatus::Missing => assert!(
                !entry.note.is_empty(),
                "{} is missing but has no reason",
                entry.name
            ),
            EntryStatus::Implemented => assert!(
                entry.note.is_empty(),
                "{} is implemented and should not carry a note",
                entry.name
            ),
            EntryStatus::ImplementedWithCaveat => assert!(
                !entry.note.is_empty(),
                "{} has a caveat but no note",
                entry.name
            ),
        }
    }
    assert_eq!(INVENTORY.len(), DECLARED_TOTAL);
}

#[test]
fn function_counts_match_the_headers() {
    let display = declared(Header::GspDisplay);
    let video = declared(Header::GspVideo);
    let air = declared(Header::MtlAir);
    assert_eq!(display.len(), GSP_DISPLAY_DECLARED);
    assert_eq!(video.len(), GSP_VIDEO_DECLARED);
    assert_eq!(air.len(), MTL_AIR_DECLARED);
    assert_eq!(
        display.len() + video.len() + air.len(),
        DECLARED_TOTAL,
        "header declaration total"
    );

    // SAFETY: these entries take no pointers.
    let (display_count, video_count, air_count) = unsafe {
        (
            support::ffi::nv_gsp_display_function_count(),
            support::ffi::nv_gsp_video_function_count(),
            support::ffi::nv_mtl_air_function_count(),
        )
    };
    assert_eq!(display_count, display.len() as i32);
    assert_eq!(video_count, video.len() as i32);
    assert_eq!(air_count, air.len() as i32);
}

#[test]
fn every_implemented_entry_is_exported() {
    let exported: BTreeSet<&str> = support::exported_symbols()
        .into_iter()
        .map(|(name, _address)| name)
        .collect();
    let implemented: BTreeSet<&str> = INVENTORY
        .iter()
        .filter(|entry| entry.status != EntryStatus::Missing)
        .map(|entry| entry.name)
        .collect();
    let missing: BTreeSet<&str> = INVENTORY
        .iter()
        .filter(|entry| entry.status == EntryStatus::Missing)
        .map(|entry| entry.name)
        .collect();

    assert_eq!(
        exported, implemented,
        "exported symbols and implemented inventory entries disagree"
    );
    for name in &implemented {
        assert!(
            !missing.contains(name),
            "{name} is both implemented and missing"
        );
    }
    assert_eq!(exported.len(), EXPORTED_TOTAL);
    assert_eq!(implemented.len(), EXPORTED_TOTAL);
}

#[test]
fn every_export_has_a_nonzero_address() {
    for (name, address) in support::exported_symbols() {
        assert_ne!(address, 0, "{name} resolved to a null address");
    }
}

#[test]
fn missing_list_is_exact() {
    let from_inventory: Vec<&str> = INVENTORY
        .iter()
        .filter(|entry| entry.status == EntryStatus::Missing)
        .map(|entry| entry.name)
        .collect();
    assert_eq!(from_inventory, MISSING);
    assert_eq!(MISSING, &["nv_gsp_video_sem_release"]);
}

#[test]
fn caveat_count_matches_the_inventory() {
    let caveats = INVENTORY
        .iter()
        .filter(|entry| entry.status == EntryStatus::ImplementedWithCaveat)
        .count();
    assert_eq!(caveats, CAVEAT_TOTAL);
}

#[test]
fn fixed_size_abi_images_match_the_c_header() {
    // Sizes stated in the headers or implied by their field lists. If one of
    // these changes, the C header and this wrapper have diverged.
    assert_eq!(core::mem::size_of::<NvAbi>(), 16);
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::display::NvGspDisplayTiming>(),
        32
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::display::NvGspDisplayEdid>(),
        1080
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::display::NvGspDisplayHeadMode>(),
        76
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::display::NvGspDisplayVpll>(),
        48
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::display::NvGspDisplayAuxParams>(),
        56
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::display::NvGspDisplayEdidStep>(),
        8
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::video::NvGspVideoAddrs>(),
        192
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::video::NvGspVideoNvencAddrs>(),
        96
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::video::NvGspVideoEngine>(),
        48
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::video::NvGspVideoPush>(),
        32
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi_media::air::NvMtlAirFunction>(),
        344
    );
    assert_eq!(core::mem::size_of::<nv_ffi_media::air::NvMtlAirKind>(), 32);
}
