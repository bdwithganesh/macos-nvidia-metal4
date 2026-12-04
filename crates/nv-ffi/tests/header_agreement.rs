//! Header/Rust agreement.
//!
//! 1. Scans the three headers for `NV_API` declarations (a plain text scan,
//!    no C compiler) and compares the name set with `nv_ffi::inventory`.
//! 2. Checks `nv_*_function_count()` against the declaration count.
//! 3. Compares the inventory's implemented entries with the generated
//!    symbol-address table in `tests/support`, so a declaration that lost its
//!    export fails here, and an extra undocumented export fails too.
//!
//! The one deliberately missing export is listed by name and reason; the test
//! fails if that list changes, so it cannot silently grow.

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use nv_ffi::common::NvAbi;
use nv_ffi::inventory::{
    CAVEAT_TOTAL, DECLARED_TOTAL, EXPORTED_TOTAL, EntryStatus, GSP_CONTROL_DECLARED,
    GSP_FW_DECLARED, Header, INVENTORY, MISSING, MTL_CAPS_DECLARED, for_header,
};
use nv_ffi::mtl_caps::{
    NvMtlCapsCapabilities, NvMtlCapsFamilies, NvMtlCapsFlags, NvMtlCapsReceipts,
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
    for header in [Header::GspFw, Header::GspControl, Header::MtlCaps] {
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
    let fw = declared(Header::GspFw);
    let control = declared(Header::GspControl);
    let caps = declared(Header::MtlCaps);
    assert_eq!(fw.len(), GSP_FW_DECLARED);
    assert_eq!(control.len(), GSP_CONTROL_DECLARED);
    assert_eq!(caps.len(), MTL_CAPS_DECLARED);
    assert_eq!(
        fw.len() + control.len() + caps.len(),
        DECLARED_TOTAL,
        "header declaration total"
    );

    // Call the counts through the C ABI, not the Rust path.
    // SAFETY: these entries take no pointers.
    let (fw_count, control_count, caps_count) = unsafe {
        (
            support::ffi::nv_gsp_fw_function_count(),
            support::ffi::nv_gsp_control_function_count(),
            support::ffi::nv_mtl_caps_function_count(),
        )
    };
    assert_eq!(fw_count, fw.len() as i32);
    assert_eq!(control_count, control.len() as i32);
    assert_eq!(caps_count, caps.len() as i32);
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
    assert_eq!(MISSING, &["nv_gsp_fw_fwsec_patch_frts"]);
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
        core::mem::size_of::<nv_ffi::gsp_fw::NvGspFwPackageHeader>(),
        32
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi::gsp_fw::NvGspFwPackageEntry>(),
        32
    );
    assert_eq!(core::mem::size_of::<nv_ffi::gsp_fw::NvGspFwFwsecDesc>(), 44);
    assert_eq!(core::mem::size_of::<nv_ffi::gsp_fw::NvGspFwWprMeta>(), 256);
    assert_eq!(
        core::mem::size_of::<nv_ffi::gsp_fw::NvGspFwBootUcodeDesc>(),
        84
    );
    assert_eq!(core::mem::size_of::<nv_ffi::gsp_fw::NvGspFwGmcHeader>(), 40);
    assert_eq!(
        core::mem::size_of::<nv_ffi::gsp_control::NvGspControlHeader>(),
        40
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi::gsp_control::NvGspControlAuxParams>(),
        56
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi::gsp_control::NvGspControlAuxReply>(),
        48
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi::gsp_control::NvGspControlElement>(),
        40
    );
    assert_eq!(
        core::mem::size_of::<nv_ffi::gsp_control::NvGspControlMsgqV2>(),
        48
    );
    assert_eq!(core::mem::size_of::<NvMtlCapsFlags>(), 44);
    assert_eq!(core::mem::size_of::<NvMtlCapsReceipts>(), 24);
    assert_eq!(core::mem::size_of::<NvMtlCapsFamilies>(), 24);
    assert_eq!(core::mem::size_of::<NvMtlCapsCapabilities>(), 176);
}
