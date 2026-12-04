//! The taxonomy contract: unique kinds, stable names, telemetry keys and the
//! `Other` escape hatch.

use std::collections::HashSet;

use nvhwd::{FallbackKind as K, NAMED_KIND_COUNT};

#[test]
fn named_kinds_are_unique() {
    assert_eq!(K::NAMED.len(), NAMED_KIND_COUNT);
    let unique: HashSet<K> = K::NAMED.iter().copied().collect();
    assert_eq!(unique.len(), K::NAMED.len());
    assert!(!K::NAMED.iter().any(|kind| kind.index().is_none()));
}

#[test]
fn telemetry_keys_are_unique_and_prefixed() {
    let mut keys = HashSet::new();
    for kind in K::NAMED {
        let key = kind.telemetry_key().expect("named kind has a key");
        assert!(key.starts_with("NVHWD-fallback-"), "{key}");
        assert!(keys.insert(key), "duplicate key {key}");
        assert_eq!(key, format!("NVHWD-fallback-{}", kind.name()));
    }
}

#[test]
fn index_roundtrip_for_named_kinds() {
    for (expected, kind) in K::NAMED.iter().enumerate() {
        assert_eq!(kind.index(), Some(expected), "{kind}");
    }
}

#[test]
fn other_kind_has_no_slot_or_key() {
    let unknown = K::Other("sw-raster-on-cpu");
    assert_eq!(unknown.index(), None);
    assert_eq!(unknown.telemetry_key(), None);
    assert_eq!(unknown.name(), "sw-raster-on-cpu");
    assert_eq!(unknown.to_string(), "sw-raster-on-cpu");
}

#[test]
fn names_are_stable_lowercase_tokens() {
    for kind in K::NAMED {
        let name = kind.name();
        assert!(
            name.chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
            "{name} is not a lowercase token"
        );
        assert!(!name.starts_with('-') && !name.ends_with('-'), "{name}");
    }
}
