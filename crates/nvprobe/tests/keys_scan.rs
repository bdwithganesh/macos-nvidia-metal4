//! The published key table must equal the C++ string literals.
//!
//! Two layers keep this honest:
//!
//! 1. A committed fixture (generated from the sources, comment-aware) is
//!    compared with [`keys::SOURCE_LITERALS`] and with the per-category
//!    tables. This runs everywhere, including hosts without the source export.
//! 2. When the source export is present, the fixture is regenerated from the
//!    live `.cpp` files and compared again, so the fixture cannot silently
//!    drift from a changed source.
//!
//! The extractor is a small state machine, not a regex: it skips `//` and
//! `/* */` comments and keeps escape sequences as written, which is what the
//! fixture stores.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use nvprobe::keys::{
    BOOT_ARGUMENTS, EXTERNAL_PROPERTY_NAMES, LOG_LITERALS, OTHER_LITERALS, PROPERTY_KEYS,
    SOURCE_LITERALS, is_source_literal, property_width,
};
use nvprobe::nvram::{ALL_VARIABLES, STALE_VARIABLES};
use nvprobe::props::Width;

const NVFB_FIXTURE: &str = include_str!("fixtures/nvfbprobe_literals.txt");
const NVMSI_FIXTURE: &str = include_str!("fixtures/nvmsiprobe_literals.txt");

fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

fn fixture() -> Vec<String> {
    let mut all: BTreeSet<String> = BTreeSet::new();
    for line in NVFB_FIXTURE.lines().chain(NVMSI_FIXTURE.lines()) {
        all.insert(line.to_string());
    }
    all.into_iter().collect()
}

/// Comment-aware string-literal extraction, mirroring the generator.
fn extract_literals(source: &str) -> Vec<String> {
    let bytes = source.as_bytes();
    let mut out = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index..].starts_with(b"//") {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
        } else if bytes[index..].starts_with(b"/*") {
            index += 2;
            while index + 1 < bytes.len() && !bytes[index..].starts_with(b"*/") {
                index += 1;
            }
            index = (index + 2).min(bytes.len());
        } else if bytes[index] == b'"' {
            index += 1;
            let start = index;
            while index < bytes.len() && bytes[index] != b'"' {
                if bytes[index] == b'\\' {
                    index += 1;
                }
                index += 1;
            }
            out.push(source[start..index.min(bytes.len())].to_string());
            index += 1;
        } else {
            index += 1;
        }
    }
    out.sort();
    out.dedup();
    out
}

fn source_root() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("NVPROBE_SOURCES") {
        let path = PathBuf::from(explicit);
        if path.join("NVFBProbe/NVFBProbe.cpp").is_file() {
            return Some(path);
        }
    }
    let candidates = [
        PathBuf::from(r"C:\hw\src\drivers\nvidia-metal-drivers-macos"),
        PathBuf::from("/src/drivers/nvidia-metal-drivers-macos"),
    ];
    candidates
        .into_iter()
        .find(|path| path.join("NVFBProbe/NVFBProbe.cpp").is_file())
}

fn read_source(root: &Path, relative: &str) -> String {
    fs::read_to_string(root.join(relative))
        .unwrap_or_else(|error| panic!("cannot read {relative}: {error}"))
}

#[test]
fn fixture_equals_the_registry() {
    let fixture = fixture();
    let registry: Vec<String> = SOURCE_LITERALS.iter().map(|s| (*s).to_string()).collect();
    assert_eq!(
        fixture, registry,
        "tests/fixtures/*.txt and keys::SOURCE_LITERALS disagree"
    );
}

#[test]
fn fixture_lists_are_sorted() {
    for (name, list) in [
        ("nvfbprobe", lines(NVFB_FIXTURE)),
        ("nvmsiprobe", lines(NVMSI_FIXTURE)),
    ] {
        let mut sorted = list.clone();
        sorted.sort_unstable();
        assert_eq!(list, sorted, "{name} fixture is not sorted");
    }
}

#[test]
fn every_source_literal_is_classified_exactly_once() {
    let mut classified: Vec<&str> = Vec::new();
    classified.extend(PROPERTY_KEYS.iter().map(|entry| entry.key));
    classified.extend(LOG_LITERALS.iter().copied());
    classified.extend(BOOT_ARGUMENTS.iter().copied());
    classified.extend(EXTERNAL_PROPERTY_NAMES.iter().copied());
    classified.extend(OTHER_LITERALS.iter().copied());
    classified.sort_unstable();

    let mut expected: Vec<&str> = SOURCE_LITERALS.to_vec();
    expected.sort_unstable();
    assert_eq!(classified, expected);
    for pair in classified.windows(2) {
        assert_ne!(pair[0], pair[1], "{} is classified twice", pair[0]);
    }
}

#[test]
fn every_property_key_literal_has_a_width() {
    for literal in SOURCE_LITERALS {
        if !(literal.starts_with("NVFBProbe-") || literal.starts_with("NVMSIProbe-")) {
            continue;
        }
        assert!(
            PROPERTY_KEYS.iter().any(|entry| entry.key == *literal),
            "{literal} is a source key but not in PROPERTY_KEYS"
        );
        assert!(
            property_width(literal).is_some(),
            "{literal} has no registered width"
        );
    }
}

#[test]
fn no_invented_keys() {
    for entry in PROPERTY_KEYS {
        assert!(
            is_source_literal(entry.key),
            "{} is in PROPERTY_KEYS but not in the sources",
            entry.key
        );
        assert!(
            entry.key.starts_with("NVFBProbe-") || entry.key.starts_with("NVMSIProbe-"),
            "{} is not in the probe namespace",
            entry.key
        );
    }
}

#[test]
fn property_widths_match_the_source_size_argument() {
    // Spot checks across each width class, read from the setProperty calls.
    let cases = [
        ("NVMSIProbe-cap", Width::U8),
        ("NVMSIProbe-ctrl", Width::U16),
        ("NVMSIProbe-vendor-device", Width::U32),
        ("NVMSIProbe-spec%u", Width::U64),
        ("NVFBProbe-GSP-package-bytes", Width::U64),
        ("NVFBProbe-GSP-mailbox0", Width::U32),
        ("NVFBProbe-GSP-reset-attempted", Width::Bool),
        ("NVFBProbe-VBIOS", Width::Bytes(0x10_0000)),
        ("NVFBProbe-DMA-first-bus", Width::U64),
    ];
    for (key, width) in cases {
        assert_eq!(property_width(key), Some(width), "{key}");
    }
    assert_eq!(property_width("NVFBProbe-nope"), None);
}

#[test]
fn boot_arguments_are_the_nvgsp_set() {
    let mut sorted = BOOT_ARGUMENTS.to_vec();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        vec!["nvgspfwsec", "nvgspreset", "nvgspresource", "nvgspstage"]
    );
    for argument in BOOT_ARGUMENTS {
        assert!(is_source_literal(argument), "{argument}");
    }
}

#[test]
fn specifier_template_matches_the_snprintf_literal() {
    assert_eq!(nvprobe::SPECIFIER_KEY_TEMPLATE, "NVMSIProbe-spec%u");
    assert!(is_source_literal(nvprobe::SPECIFIER_KEY_TEMPLATE));
}

#[test]
fn committed_fixture_matches_the_live_sources() {
    let Some(root) = source_root() else {
        eprintln!(
            "skipped: NVFBProbe sources not found; set NVPROBE_SOURCES to the \
             drivers/nvidia-metal-drivers-macos directory to enable this check"
        );
        return;
    };

    let nvfb = extract_literals(&read_source(&root, "NVFBProbe/NVFBProbe.cpp"));
    let nvmsi = extract_literals(&read_source(&root, "NVMSIProbe/NVMSIProbe.cpp"));
    assert_eq!(
        nvfb,
        lines(NVFB_FIXTURE),
        "NVFBProbe.cpp changed; regenerate tests/fixtures/nvfbprobe_literals.txt"
    );
    assert_eq!(
        nvmsi,
        lines(NVMSI_FIXTURE),
        "NVMSIProbe.cpp changed; regenerate tests/fixtures/nvmsiprobe_literals.txt"
    );

    // The union must still be the registry, so a new literal cannot slip in
    // through a file the fixture already covers.
    let mut union: Vec<String> = nvfb.into_iter().chain(nvmsi).collect();
    union.sort();
    union.dedup();
    let registry: Vec<String> = SOURCE_LITERALS.iter().map(|s| (*s).to_string()).collect();
    assert_eq!(union, registry);
}

#[test]
fn nvram_variables_still_exist_in_nvframebuffer() {
    let Some(root) = source_root() else {
        eprintln!("skipped: source export not found");
        return;
    };
    let path = root.join("NVFramebuffer/NVFramebuffer.cpp");
    if !path.is_file() {
        eprintln!("skipped: {} not found", path.display());
        return;
    }
    let source = fs::read_to_string(&path).expect("read NVFramebuffer.cpp");
    for variable in ALL_VARIABLES.iter().chain(STALE_VARIABLES.iter()) {
        assert!(
            source.contains(&format!("\"{variable}\"")),
            "{variable} no longer appears in NVFramebuffer.cpp"
        );
    }
    // The two arrays the gating policy replicates.
    assert_eq!(ALL_VARIABLES.len(), 13);
    assert_eq!(STALE_VARIABLES.len(), 8);
    assert!(source.contains("PE_parse_boot_argn(\"nvfb-nvram\""));
    assert!(source.contains("if (!fNvram)"));
}

#[test]
fn log_literals_are_format_strings() {
    for literal in LOG_LITERALS {
        if !literal.contains('%') {
            // Fixed lines such as "no platform expert" carry no conversion.
            assert!(literal.ends_with("\\n"), "{literal} is incomplete");
            continue;
        }
        if literal.starts_with("NVFBProbe: ") || literal.starts_with("NVMSIProbe ") {
            // A complete line ends with the newline escape; a literal split
            // across two source lines ends with a space.
            assert!(
                literal.ends_with("\\n") || literal.ends_with(' '),
                "{literal} is neither a complete line nor a continuation"
            );
        }
    }
}
