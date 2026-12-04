//! Container half of the compiler's `nvExtractLinkedAir` lookup.
//!
//! The predicate stands in for `air_read` plus the inner-function `strcmp`:
//! it is what decides whether a module defines the requested name.

mod common;

use std::cell::Cell;

use common::{build, graphics_specs, write_u64};
use nvmtl_air::format::{BITCODE_MAGIC, BITCODE_WRAPPER_MAGIC, FUNCTION_LIST_OFFSET_FIELD};
use nvmtl_air::{Metallib, find_linked_module};

const REAL_GFX: &[u8] = include_bytes!("data/gfx.metallib");

/// Cheap stand-in for the real inner-function scan: the name string occurs in
/// the module's bitcode when the module defines it.
fn module_mentions(module: &[u8], name: &str) -> bool {
    let needle = name.as_bytes();
    needle.len() <= module.len() && module.windows(needle.len()).any(|window| window == needle)
}

#[test]
fn finds_the_module_accepted_by_the_predicate() {
    let data = build(&graphics_specs());
    let lib = Metallib::parse(&data).unwrap();
    // Modules are seeded 100..104 and the seed is byte 4; f_s0 is index 3.
    let found = find_linked_module(&data, "f_s0", |module| module[4] == 103);
    assert_eq!(found, Some(lib.functions()[3].module()));
}

#[test]
fn predicate_is_called_in_entry_order_until_it_matches() {
    let data = build(&graphics_specs());
    let calls = Cell::new(0);
    let found = find_linked_module(&data, "f_s0", |module| {
        calls.set(calls.get() + 1);
        module[4] == 101
    });
    assert!(found.is_some());
    assert_eq!(calls.get(), 2);
}

#[test]
fn absent_name_does_not_even_parse() {
    let data = build(&graphics_specs());
    let calls = Cell::new(0);
    let found = find_linked_module(&data, "prefixPrimary_f", |_| {
        calls.set(calls.get() + 1);
        true
    });
    assert_eq!(found, None);
    assert_eq!(calls.get(), 0, "the memmem fast reject must run first");
}

#[test]
fn predicate_can_reject_every_module() {
    let data = build(&graphics_specs());
    assert_eq!(find_linked_module(&data, "f_s1", |_| false), None);
}

#[test]
fn empty_name_returns_none() {
    let data = build(&graphics_specs());
    assert_eq!(find_linked_module(&data, "", |_| true), None);
}

#[test]
fn unparsable_container_returns_none_even_when_the_name_is_present() {
    let mut data = build(&graphics_specs());
    assert!(data.windows(5).any(|window| window == b"f_s0\0"));
    write_u64(&mut data, FUNCTION_LIST_OFFSET_FIELD, u64::MAX);
    assert_eq!(find_linked_module(&data, "f_s0", |_| true), None);
}

#[test]
fn real_fixture_linked_lookup_finds_visible_names() {
    let lib = Metallib::parse(REAL_GFX).expect("real gfx fixture");
    for (index, name) in ["v_main", "v_pull", "v_depth", "f_main", "f_flat"]
        .iter()
        .enumerate()
    {
        let found = find_linked_module(REAL_GFX, name, |module| module_mentions(module, name))
            .unwrap_or_else(|| panic!("{name} module"));
        assert_eq!(found, lib.functions()[index].module());
        assert!(found.starts_with(&BITCODE_WRAPPER_MAGIC));
        assert!(module_mentions(found, name));
    }
    assert_eq!(
        find_linked_module(REAL_GFX, "prefixPrimary_f", |module| module
            .starts_with(&BITCODE_MAGIC)),
        None
    );
}
