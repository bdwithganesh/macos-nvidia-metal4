//! Real project fixtures and C-oracle goldens.
//!
//! `gfx.metallib` and `air_kernels.metallib` are project-owned assets built
//! from `tools/nvaccel/air/*.metal`; provenance and SHA-256 are in
//! `tests/data/README.md`. Each golden file is the verbatim output of the
//! shipped C `air_read` with a deterministic dumper (source in
//! `docs/PORT-nvmtl-airir.md`), so this compares every parsed field, not a
//! summary.

mod common;

use common::{dump_module, metallib_modules};
use nvmtl_airir::{Metadata, Module, bitstream::unwrap_bitcode};

const GFX: &[u8] = include_bytes!("data/gfx.metallib");
const KERNELS: &[u8] = include_bytes!("data/air_kernels.metallib");
const SYNTH: &[u8] = include_bytes!("data/synthetic_all_ops.air");

fn golden(name: &str) -> String {
    let path = format!(
        "{}/tests/data/golden/{name}.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

#[test]
fn every_real_module_matches_the_c_golden() {
    let mut count = 0;
    for data in [GFX, KERNELS] {
        for entry in metallib_modules(data) {
            let module = Module::parse(entry.bytes)
                .unwrap_or_else(|error| panic!("{}: {error}", entry.name));
            assert_eq!(
                dump_module(&module),
                golden(&entry.name),
                "golden mismatch for {}",
                entry.name
            );
            count += 1;
        }
    }
    assert_eq!(count, 19, "5 graphics + 14 compute modules");
}

#[test]
fn synthetic_all_ops_matches_the_c_golden() {
    let module = Module::parse(SYNTH).expect("synthetic all-ops module");
    assert_eq!(dump_module(&module), golden("synthetic_all_ops"));
}

#[test]
fn truncated_prefixes_of_a_real_module_are_rejected() {
    let modules = metallib_modules(GFX);
    let entry = modules.first().expect("gfx module");
    assert_eq!(entry.name, "v_main");
    for length in 0..entry.bytes.len() {
        assert!(
            Module::parse(&entry.bytes[..length]).is_err(),
            "prefix {length} of {} parsed",
            entry.bytes.len()
        );
    }
    Module::parse(entry.bytes).expect("full wrapper module");

    // The inner BC image exercises the block reader itself. Dropping the final
    // word removes END_BLOCK; the last three bytes are 32-bit padding that the
    // C top-level loop tolerates.
    let inner = unwrap_bitcode(entry.bytes).expect("wrapper header");
    for length in 0..inner.len() {
        let result = Module::parse(&inner[..length]);
        if length + 4 <= inner.len() {
            assert!(
                result.is_err(),
                "inner prefix {length} of {} parsed",
                inner.len()
            );
        }
    }
    Module::parse(inner).expect("full inner module");
}

#[test]
fn graphics_argument_metadata_is_reachable() {
    let modules = metallib_modules(GFX);
    let entry = modules.first().expect("gfx module");
    let module = Module::parse(entry.bytes).expect("v_main");

    let vertex = module.named_metadata("air.vertex").expect("air.vertex");
    let node = usize::try_from(vertex.ops[0]).expect("metadata id");
    assert!(matches!(module.metadata[node], Metadata::Node(_)));

    let strings: Vec<&str> = module
        .metadata
        .iter()
        .filter_map(|metadata| match metadata {
            Metadata::String(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    for wanted in [
        "air.arg_name",
        "air.arg_type_name",
        "air.position",
        "air.vertex_output",
        "float4",
    ] {
        assert!(
            strings.contains(&wanted),
            "missing metadata string {wanted}"
        );
    }

    // air.version is a node of three VALUE entries: major 2, minor 5, patch
    // written as null because i32 0 is encoded as CST_CODE_NULL.
    let version = module.named_metadata("air.version").expect("air.version");
    let version_node = usize::try_from(version.ops[0]).expect("version id");
    let Metadata::Node(operands) = &module.metadata[version_node] else {
        panic!("air.version is not a node");
    };
    assert_eq!(operands.len(), 3);
    assert_eq!(module.metadata_int(operands[0]), Some(2));
    assert_eq!(module.metadata_int(operands[1]), Some(5));
    assert_eq!(module.metadata_int(operands[2]), Some(0));
}

#[test]
fn compute_kernel_metadata_and_signature_are_reachable() {
    let modules = metallib_modules(KERNELS);
    let entry = modules
        .iter()
        .find(|entry| entry.name == "k_vadd")
        .expect("k_vadd module");
    let module = Module::parse(entry.bytes).expect("k_vadd");

    let kernel = module.named_metadata("air.kernel").expect("air.kernel");
    assert_eq!(kernel.ops.len(), 1);
    assert!(module.named_metadata("llvm.module.flags").is_some());
    assert_eq!(module.functions[0].name, "k_vadd");
    assert_eq!(module.functions[0].nargs, 4);
    let signature = &module.types[module.functions[0].ty as usize];
    assert_eq!(signature.members.len(), 4);
    assert!(module.metadata_string(0).is_some());
}
