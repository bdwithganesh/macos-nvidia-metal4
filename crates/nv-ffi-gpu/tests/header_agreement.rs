//! Header/Rust agreement.
//!
//! Scans `shims/include/nv_accel.h` and `nv_display.h` (plain text, no C
//! compiler) and compares the declaration set with `nv_ffi_gpu::inventory`;
//! checks the C `function_count` exports; compares the inventory with the
//! symbol table in `tests/support`; and asserts the ABI images whose layout the
//! headers imply.
//!
//! Nothing here proves a C compiler ever saw these symbols or that macOS links
//! the archive; `docs/PORT-nv-ffi-gpu.md` says so explicitly.

mod support;

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use nv_ffi_gpu::accel::*;
use nv_ffi_gpu::common::NvAbi;
use nv_ffi_gpu::display::*;
use nv_ffi_gpu::inventory::{
    ACCEL_DECLARED, CAVEAT_TOTAL, DECLARED_TOTAL, DISPLAY_DECLARED, EXPORTED_TOTAL, EntryStatus,
    Header, INVENTORY, MISSING, for_header,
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
    for header in [Header::Accel, Header::Display] {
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
    let accel = declared(Header::Accel);
    let display = declared(Header::Display);
    assert_eq!(accel.len(), ACCEL_DECLARED);
    assert_eq!(display.len(), DISPLAY_DECLARED);
    assert_eq!(
        accel.len() + display.len(),
        DECLARED_TOTAL,
        "header declaration total"
    );

    // Call the counts through the C ABI, not the Rust path.
    // SAFETY: these entries take no pointers.
    let (accel_count, display_count) = unsafe {
        (
            support::ffi::nv_accel_function_count(),
            support::ffi::nv_display_function_count(),
        )
    };
    assert_eq!(accel_count, accel.len() as i32);
    assert_eq!(display_count, display.len() as i32);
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
    assert!(
        MISSING.is_empty(),
        "all 74 declarations are exported in this pass"
    );
}

#[test]
fn caveat_count_matches_the_inventory() {
    let caveats = INVENTORY
        .iter()
        .filter(|entry| entry.status == EntryStatus::ImplementedWithCaveat)
        .count();
    assert_eq!(caveats, CAVEAT_TOTAL);
    assert_eq!(caveats + MISSING.len() + count_plain(), DECLARED_TOTAL);
}

fn count_plain() -> usize {
    INVENTORY
        .iter()
        .filter(|entry| entry.status == EntryStatus::Implemented)
        .count()
}

#[test]
fn the_unused_head_config_is_not_a_function_parameter() {
    // `nv_display_head_config` exists in the header but no declaration takes it;
    // the wrapper therefore cannot receive fRefresh/fDefaultMode. If a future
    // header starts passing it, this test fails and the crate must grow the
    // inputs instead of silently keeping the 60 Hz / EDID-derived defaults.
    for header in [Header::Accel, Header::Display] {
        let text = read_header(header);
        for line in text.lines() {
            if line.trim_start().starts_with("NV_API") {
                assert!(
                    !line.contains("nv_display_head_config"),
                    "a declaration now takes nv_display_head_config: {line}"
                );
            }
        }
    }
}

#[test]
fn fixed_size_abi_images_match_the_c_header() {
    // nv_common.h.
    assert_eq!(core::mem::size_of::<NvAbi>(), 16);
    assert_eq!(core::mem::size_of::<nv_ffi_gpu::NvBuf>(), 16);
    assert_eq!(core::mem::size_of::<nv_ffi_gpu::NvCbuf>(), 16);

    // nv_accel.h.
    assert_eq!(core::mem::size_of::<NvAccelProperty>(), 40);
    assert_eq!(core::mem::size_of::<NvAccelStampRegion>(), 24);
    assert_eq!(core::mem::size_of::<NvAccelRingProgress>(), 16);
    assert_eq!(core::mem::size_of::<NvAccelVblankClient>(), 16);
    assert_eq!(core::mem::size_of::<NvAccelStampClient>(), 16);
    assert_eq!(core::mem::size_of::<NvAccelFlipCopy>(), 48);
    assert_eq!(core::mem::size_of::<NvAccelPort>(), 136);
    assert_eq!(core::mem::size_of::<NvAccelStartInputs>(), 72);
    assert_eq!(core::mem::size_of::<NvAccelStartResult>(), 24);
    assert_eq!(core::mem::size_of::<NvAccelObservation>(), 32);
    assert_eq!(core::mem::size_of::<NvAccelAction>(), 40);
    assert_eq!(core::mem::size_of::<NvAccelGpuIds>(), 4);
    assert_eq!(core::mem::size_of::<NvAccelFramebuffers>(), 32);
    assert_eq!(core::mem::size_of::<NvAccelPipe711>(), 16);
    assert_eq!(core::mem::size_of::<NvAccelPendingFlip>(), 48);
    assert_eq!(core::mem::size_of::<NvAccelQueueResult>(), 72);
    assert_eq!(core::mem::size_of::<NvAccelPresenterStats>(), 184);
    assert_eq!(core::mem::size_of::<NvAccelObserveReport>(), 32);
    assert_eq!(core::mem::size_of::<NvAccelRetireReport>(), 44);
    assert_eq!(core::mem::size_of::<NvAccelWatchdogResult>(), 28);

    // nv_display.h.
    assert_eq!(core::mem::size_of::<NvDisplayTiming>(), 32);
    assert_eq!(core::mem::size_of::<NvDisplayModeInfo>(), 44);
    assert_eq!(core::mem::size_of::<NvDisplayTimingInfo>(), 96);
    assert_eq!(core::mem::size_of::<NvDisplayPixelInfo>(), 28);
    assert_eq!(core::mem::size_of::<NvDisplayEdid>(), 1080);
    assert_eq!(core::mem::size_of::<NvDisplaySetMode>(), 68);
    assert_eq!(core::mem::size_of::<NvDisplayBoot>(), 16);
    assert_eq!(core::mem::size_of::<NvDisplayHeadConfig>(), 56);
    assert_eq!(core::mem::size_of::<NvDisplayOsTiming>(), 60);
    assert_eq!(core::mem::size_of::<NvDisplayProbeFacts>(), 120);
    assert_eq!(core::mem::size_of::<NvDisplayDecision>(), 136);
    assert_eq!(core::mem::size_of::<NvDisplayLinkSample>(), 32);
    assert_eq!(core::mem::size_of::<NvDisplayHotplugEffects>(), 32);
    assert_eq!(core::mem::size_of::<NvDisplayGammaStatus>(), 24);
    assert_eq!(core::mem::size_of::<NvDisplayGammaTable>(), 6168);
    assert_eq!(core::mem::size_of::<NvDisplayGsp>(), 96);
    assert_eq!(core::mem::size_of::<NvDisplayGammaStore>(), 24);
}
