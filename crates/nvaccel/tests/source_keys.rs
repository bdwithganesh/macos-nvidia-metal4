//! Completeness of the property table against the C++ source.
//!
//! `props::KEYS` is hand-written, so this test re-derives the key set from
//! `NVAccelerator.cpp` mechanically: it scans for the string literal that follows
//! each call that takes a property/NVRAM/service name, and asserts that every
//! string found is a row of `props::KEYS`.
//!
//! The file lives outside this repository (`C:\hw\src\drivers\...`). When it is
//! absent the test skips instead of failing, and says so; the hand-extracted
//! `props::SOURCE_KEYS` list is checked unconditionally by the unit tests.

use std::collections::BTreeSet;
use std::path::Path;

use nvaccel::props::{self, Disposition, KeyKind, PropType};

const SOURCE: &str =
    r"C:\hw\src\drivers\nvidia-metal-drivers-macos\NVAccelerator\NVAccelerator.cpp";

/// Call prefixes followed by a literal the source uses as a name.
const CALLS: &[&str] = &[
    "setProperty(\"",
    "getProperty(\"",
    "copyProperty(\"",
    "removeProperty(\"",
    "callPlatformFunction(\"",
    "serviceMatching(\"",
    "metaCast(\"",
    "isEqualTo(\"",
    "publishResource(\"",
    "fromPath(\"",
    "getObject(\"",
    "setObject(\"",
    "withCString(\"",
    "allocClassWithName(\"",
    "withCStringNoCopy(\"",
    // The launcher's personality keys are read through a dictionary, not a call.
    "OSSymbol::withCString(\"",
];

fn scan_keys(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for call in CALLS {
        let mut from = 0;
        while let Some(at) = text[from..].find(call) {
            let start = from + at + call.len();
            let rest = &text[start..];
            let Some(end) = rest.find('"') else { break };
            let candidate = &rest[..end];
            // Log format strings and paths are not keys; names are ASCII
            // identifiers with '-', '_', '.', '%' or ',' in them.
            if !candidate.is_empty()
                && candidate.len() < 64
                && candidate
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.%,/ ".contains(&b))
            {
                found.insert(candidate.to_string());
            }
            from = start;
        }
    }
    found
}

#[test]
fn every_key_in_the_source_has_a_row() {
    if !Path::new(SOURCE).exists() {
        eprintln!("skipped: {SOURCE} is not present on this machine");
        return;
    }
    let text = std::fs::read_to_string(SOURCE).expect("read NVAccelerator.cpp");
    let found = scan_keys(&text);
    assert!(
        found.len() > 80,
        "the scanner found only {} keys; the prefix list is wrong",
        found.len()
    );

    let rows: BTreeSet<&str> = props::KEYS.iter().map(|d| d.key).collect();
    let mut missing: Vec<&str> = found
        .iter()
        .map(String::as_str)
        .filter(|k| !rows.contains(k))
        .collect();
    missing.sort_unstable();
    assert!(
        missing.is_empty(),
        "keys used by NVAccelerator.cpp with no row in props::KEYS: {missing:?}"
    );

    // And the hand-written list really is what the file contains.
    let listed: BTreeSet<&str> = props::SOURCE_KEYS.iter().copied().collect();
    let mut unlisted: Vec<&str> = found
        .iter()
        .map(String::as_str)
        .filter(|k| !listed.contains(k))
        .collect();
    unlisted.sort_unstable();
    assert!(
        unlisted.is_empty(),
        "keys in the file missing from props::SOURCE_KEYS: {unlisted:?}"
    );
}

#[test]
fn every_key_is_ported_or_explicitly_deferred() {
    let mut published = 0;
    let mut consumed = 0;
    let mut deferred = 0;
    for def in props::KEYS {
        match def.disposition {
            Disposition::Published => {
                published += 1;
                // Published values must be properties, not platform calls or
                // service names.
                assert_eq!(
                    def.kind,
                    KeyKind::Property,
                    "{} is published but is not a property",
                    def.key
                );
                assert_ne!(def.ty, PropType::Func);
                assert_ne!(def.ty, PropType::Opaque);
            }
            Disposition::Consumed => consumed += 1,
            Disposition::Deferred(why) => {
                deferred += 1;
                assert!(!why.is_empty());
            }
        }
    }
    assert!(published >= 30, "only {published} published keys");
    assert!(consumed > 0);
    assert!(deferred > 0);

    // The flip statistics are the block this crate really emits; every key that
    // `statsPublish` writes must be Published, not Deferred.
    for key in [
        props::FLIP_SUBMITS,
        props::FLIP_COPIES,
        props::FLIP_SKIPPED,
        props::FLIP_RENDER_WAITS,
        props::FLIP_ASYNC,
        props::FLIP_CE,
        props::FLIP_CE_FAILS,
        props::FLIP_CE_RETRY_AT,
        props::FLIP_CE_LAST_ERR,
        props::FLIP_APBUS,
        props::FLIP_FB_ROWBYTES,
        props::FLIP_FB_WIDTHBYTES,
        props::FLIP_FB_HEIGHT,
        props::FLIP_EMPTY,
        props::GAMMA_SETS,
        props::GAMMA_FAILS,
        props::GAMMA_LAST,
        props::COLOR_OTHER,
        props::FLIP_SUBMIT_AVG_NS,
        props::FLIP_SUBMIT_MAX_NS,
        props::FLIP_INTERVAL_AVG_NS,
        props::FLIP_INTERVAL_MAX_NS,
        props::FLIP_LATE20,
        props::FLIP_LATE33,
        props::FLIP_LATENCY_AVG_NS,
        props::FLIP_LATENCY_MAX_NS,
        props::FLIP_VBL_WAITS,
        props::FLIP_VBL_TIMEOUTS,
        props::FLIP_INTERVALS,
        props::FLIP_LATENCIES,
    ] {
        let def = props::lookup(key).unwrap_or_else(|| panic!("no row for {key}"));
        assert_eq!(
            def.disposition,
            Disposition::Published,
            "{key} must be published by this crate"
        );
    }
}

#[test]
fn scanner_excludes_log_format_strings() {
    // A guard against the scanner silently accepting everything: a formatted log
    // line must not look like a key.
    let text = r#"IOLog("NVAccelerator: start: provider %s", p->getName());"#;
    let found = scan_keys(text);
    assert!(!found.contains("NVAccelerator: start: provider %s"));
}
