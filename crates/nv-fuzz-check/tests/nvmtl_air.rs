//! Target: `nvmtl-air` — `.metallib` container, universal slices, function
//! table, bitcode wrapper and linked-module lookup.
//!
//! The fixture is the project-owned real `tests/data/gfx.metallib` (16 KiB),
//! read from the crate's test directory at run time.

use nv_fuzz_check as fz;
use nvmtl_air::bitcode::{is_bitcode, unwrap_bitcode};
use nvmtl_air::device::{is_cacheable_air, is_cacheable_metallib, is_function_bitcode};
use nvmtl_air::lookup::find_linked_module;
use nvmtl_air::metallib::Metallib;

fn hammer_air(data: &[u8]) {
    if let Ok(lib) = Metallib::parse(data) {
        for function in lib.functions() {
            let _ = function.name();
            let _ = function.function_type();
            let _ = function.type_kind();
            let _ = function.hash();
            let _ = function.module_offset();
            let _ = function.module_size();
            let mut module = function.module();
            // Unwrap modules nested in the container as well.
            if let Ok(inner) = unwrap_bitcode(module) {
                module = inner;
            }
            let _ = module.len();
        }
    }
    let _ = is_bitcode(data);
    let _ = is_cacheable_metallib(data);
    let _ = is_cacheable_air(data);
    let _ = is_function_bitcode(data);
    let _ = unwrap_bitcode(data);
    // The lookup's own `memmem` fast reject and parse path.
    let _ = find_linked_module(data, "main", |module| module.len() % 2 == 0);
    let _ = find_linked_module(data, "", |_| true);
}

/// Plain `MTLB` header with extreme section offsets/lengths.
fn plain_case(rng: &mut fz::Rng) -> Vec<u8> {
    let len = 0x58 + rng.below(512);
    let mut out = vec![0u8; len];
    out[..4].copy_from_slice(b"MTLB");
    fz::poke_u64(
        &mut out,
        0x18,
        match rng.below(5) {
            0 => u64::MAX,
            1 => len as u64 + 1,
            2 => rng.next_u64(),
            3 => 0x58,
            _ => rng.below(len) as u64,
        },
    );
    fz::poke_u64(
        &mut out,
        0x20,
        match rng.below(4) {
            0 => u64::MAX,
            1 => rng.next_u64(),
            2 => rng.below(4096) as u64,
            _ => 0,
        },
    );
    fz::poke_u64(
        &mut out,
        0x48,
        match rng.below(4) {
            0 => u64::MAX,
            1 => len as u64,
            2 => rng.below(len) as u64,
            _ => 0,
        },
    );
    fz::poke_u64(
        &mut out,
        0x50,
        match rng.below(4) {
            0 => u64::MAX,
            1 => rng.next_u64(),
            2 => rng.below(4096) as u64,
            _ => 0,
        },
    );
    rng.fill(&mut out[0x58..]);
    // Put a large function count at the list offset when it is in range.
    let list = u64::from_le_bytes(out[0x18..0x20].try_into().unwrap()) as usize;
    if let Some(near) = list.checked_add(4) {
        if near <= out.len() {
            fz::poke_u32(
                &mut out,
                list,
                match rng.below(4) {
                    0 => u32::MAX,
                    1 => 1 << 20,
                    2 => rng.below(1 << 24) as u32,
                    _ => rng.below(64) as u32,
                },
            );
        }
    }
    out
}

/// `0xcafebabe` universal header. Includes a self-referential slice that must
/// hit the depth guard instead of recursing forever.
fn universal_case(rng: &mut fz::Rng) -> Vec<u8> {
    let arches = rng.below(6);
    let len = 8 + arches * 20 + rng.below(128);
    let mut out = vec![0u8; len];
    out[..4].copy_from_slice(&[0xca, 0xfe, 0xba, 0xbe]);
    let claimed = match rng.below(4) {
        0 => u32::MAX,
        1 => 4096,
        2 => arches as u32,
        _ => rng.next_u32(),
    };
    fz::poke_u32(&mut out, 4, claimed);
    for index in 0..arches {
        let at = 8 + index * 20;
        let offset = match rng.below(5) {
            0 => 0usize, // self-referential: depth guard must stop this
            1 => 8usize,
            2 => at,
            3 => rng.below(len),
            _ => len + 1,
        };
        let size = match rng.below(4) {
            0 => 0u32,
            1 => u32::MAX,
            2 => (len - offset.min(len)) as u32,
            _ => rng.below(len) as u32,
        };
        fz::poke_u32(&mut out, at + 8, offset as u32);
        fz::poke_u32(&mut out, at + 12, size);
        rng.fill(&mut out[at..at + 8]);
        rng.fill(&mut out[at + 16..at + 20]);
    }
    out
}

#[test]
fn fuzz_nvmtl_air() {
    let valid = fz::fixture("nvmtl-air/tests/data/gfx.metallib");
    assert!(
        Metallib::parse(&valid).is_ok(),
        "project fixture must parse"
    );

    let mut run = fz::TargetRun::new("nvmtl_air");
    let config = fz::Config::from_env();

    for cut in 0..=valid.len() {
        let input = &valid[..cut];
        run.check("truncate", None, input, "gfx.metallib prefix", || {
            hammer_air(input);
        });
    }
    for bit in 0..valid.len() * 8 {
        let input = fz::bit_flip(&valid, bit);
        run.check("bitflip", None, &input, "gfx.metallib bit", || {
            hammer_air(&input);
        });
    }

    for iteration in config.iterations() {
        let mut rng = fz::case_rng(config.seed, iteration);
        match iteration % 4 {
            0 => {
                let input = fz::mutate(&mut rng, &valid);
                run.check("mutate", Some(iteration), &input, "gfx.metallib", || {
                    hammer_air(&input);
                });
            }
            1 => {
                let input = fz::random_bytes_skewed(&mut rng, 32768);
                run.check("random", Some(iteration), &input, "raw bytes", || {
                    hammer_air(&input);
                });
            }
            2 => {
                let input = plain_case(&mut rng);
                run.check(
                    "oversized",
                    Some(iteration),
                    &input,
                    "MTLB section lengths",
                    || {
                        hammer_air(&input);
                    },
                );
            }
            _ => {
                let input = universal_case(&mut rng);
                run.check(
                    "oversized",
                    Some(iteration),
                    &input,
                    "universal arch table",
                    || {
                        hammer_air(&input);
                    },
                );
            }
        }
    }

    run.finish();
}
