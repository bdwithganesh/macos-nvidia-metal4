//! Header/Rust agreement.
//!
//! 1. Scans the three headers for `NV_API` declarations (a plain text scan, no
//!    C compiler) and compares the name set with `nv_ffi_mm::inventory`.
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

use nv_ffi_mm::common::NvAbi;
use nv_ffi_mm::fifo::{
    NvGspFifoFenceOutcome, NvGspFifoGpEntry, NvGspFifoHostBatch, NvGspFifoHostPlan,
    NvGspFifoSegment, NvGspFifoSegmentBatch, NvGspFifoSegmentPlan, NvGspFifoStamp,
    NvGspFifoStampIo, NvGspFifoStampReport, NvGspFifoWaitIo,
};
use nv_ffi_mm::inventory::{
    CAVEAT_TOTAL, DECLARED_TOTAL, EXPORTED_TOTAL, EntryStatus, GSP_FIFO_DECLARED, GSP_MEM_DECLARED,
    GSP_VA_DECLARED, Header, INVENTORY, MISSING, for_header,
};
use nv_ffi_mm::mem::{
    NvGspMemAllocPlan, NvGspMemFbRegion, NvGspMemObject, NvGspMemPair, NvGspMemSavePlan,
    NvGspMemSaved, NvGspMemStaticConfig, NvGspMemUsage,
};
use nv_ffi_mm::va::{
    NvGspVaBackend, NvGspVaBacking, NvGspVaRemapEntry, NvGspVaTranslation, NvGspVaWindowPlan,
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
    for header in [Header::GspMem, Header::GspVa, Header::GspFifo] {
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
        assert_eq!(
            declared.len(),
            header.declared(),
            "{}: declared count constant",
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
    let mem = declared(Header::GspMem);
    let va = declared(Header::GspVa);
    let fifo = declared(Header::GspFifo);
    assert_eq!(mem.len(), GSP_MEM_DECLARED);
    assert_eq!(va.len(), GSP_VA_DECLARED);
    assert_eq!(fifo.len(), GSP_FIFO_DECLARED);
    assert_eq!(mem.len() + va.len() + fifo.len(), DECLARED_TOTAL);

    // Call the counts through the C ABI, not the Rust path.
    // SAFETY: these entries take no pointers.
    let (mem_count, va_count, fifo_count) = unsafe {
        (
            support::ffi::nv_gsp_mem_function_count(),
            support::ffi::nv_gsp_va_function_count(),
            support::ffi::nv_gsp_fifo_function_count(),
        )
    };
    assert_eq!(mem_count, mem.len() as i32);
    assert_eq!(va_count, va.len() as i32);
    assert_eq!(fifo_count, fifo.len() as i32);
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
    assert_eq!(MISSING, &["nv_gsp_va_owns_range"]);
}

#[test]
fn caveat_count_matches_the_inventory() {
    let caveats = INVENTORY
        .iter()
        .filter(|entry| entry.status == EntryStatus::ImplementedWithCaveat)
        .count();
    assert_eq!(caveats, CAVEAT_TOTAL);
    assert_eq!(caveats, 1);
}

#[test]
fn fixed_size_abi_images_match_the_c_header() {
    // Sizes implied by the header field lists (`nv_common.h` rule 1). If one of
    // these changes, the C header and this wrapper have diverged.
    assert_eq!(core::mem::size_of::<NvAbi>(), 16);
    assert_eq!(core::mem::size_of::<nv_ffi_mm::common::NvSpan>(), 16);

    assert_eq!(core::mem::size_of::<NvGspMemObject>(), 64);
    assert_eq!(core::mem::size_of::<NvGspMemUsage>(), 32);
    assert_eq!(core::mem::size_of::<NvGspMemAllocPlan>(), 40);
    assert_eq!(core::mem::size_of::<NvGspMemSaved>(), 8);
    assert_eq!(core::mem::size_of::<NvGspMemSavePlan>(), 32);
    assert_eq!(core::mem::size_of::<NvGspMemFbRegion>(), 40);
    assert_eq!(core::mem::size_of::<NvGspMemStaticConfig>(), 672);
    assert_eq!(core::mem::size_of::<NvGspMemPair>(), 16);

    assert_eq!(core::mem::size_of::<NvGspVaBackend>(), 48);
    assert_eq!(core::mem::size_of::<NvGspVaRemapEntry>(), 24);
    assert_eq!(core::mem::size_of::<NvGspVaBacking>(), 32);
    assert_eq!(core::mem::size_of::<NvGspVaTranslation>(), 64);
    assert_eq!(core::mem::size_of::<NvGspVaWindowPlan>(), 64);

    assert_eq!(core::mem::size_of::<NvGspFifoHostPlan>(), 32);
    assert_eq!(core::mem::size_of::<NvGspFifoSegmentPlan>(), 24);
    assert_eq!(core::mem::size_of::<NvGspFifoSegment>(), 16);
    assert_eq!(core::mem::size_of::<NvGspFifoGpEntry>(), 48);
    assert_eq!(core::mem::size_of::<NvGspFifoHostBatch>(), 80);
    assert_eq!(core::mem::size_of::<NvGspFifoSegmentBatch>(), 1160);
    assert_eq!(core::mem::size_of::<NvGspFifoFenceOutcome>(), 80);
    assert_eq!(core::mem::size_of::<NvGspFifoWaitIo>(), 40);
    assert_eq!(core::mem::size_of::<NvGspFifoStamp>(), 24);
    assert_eq!(core::mem::size_of::<NvGspFifoStampReport>(), 32);
    assert_eq!(core::mem::size_of::<NvGspFifoStampIo>(), 24);
}
