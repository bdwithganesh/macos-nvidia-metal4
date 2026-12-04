//! Target: `nvgsp-userclient` — selector table, privilege/generation gates,
//! argument validation, clientMemoryForType classification/mapping and the
//! staged-package front end.

use nv_fuzz_check as fz;
use nvgsp_userclient::call::{Call, Scalars, StructInput, StructOutput};
use nvgsp_userclient::gate::{ClientState, Decision, Privilege};
use nvgsp_userclient::memory::{
    MemoryEnv, UserObject, classify as classify_memory_type, map as map_memory_type,
};
use nvgsp_userclient::package::{PACKAGE_MAGIC, PACKAGE_VERSION, StageEnv, parse, stage};
use nvgsp_userclient::table::{SELECTOR_COUNT, TABLE, lookup as lookup_selector};
use nvgsp_userclient::{MAX_SCALARS, validate_arguments};

fn random_client(rng: &mut fz::Rng) -> ClientState {
    let mut state = if rng.next_bool() {
        ClientState::administrator()
    } else {
        ClientState::default()
    };
    state.privilege = if rng.next_bool() {
        Privilege::Administrator
    } else {
        Privilege::Normal
    };
    state.driver_present = rng.below(8) != 0;
    state.package_mapped = rng.next_bool();
    state.generation_at_open = rng.next_u32();
    state.driver_generation = rng.next_u32();
    state.reset_busy = rng.below(8) == 0;
    state.own_channel_auto = rng.next_bool();
    state.own_channel_tries = rng.next_u8();
    state
}

fn random_memory_env(rng: &mut fz::Rng) -> MemoryEnv {
    MemoryEnv {
        driver_present: rng.below(8) != 0,
        admin: rng.next_bool(),
        user_object: if rng.next_bool() {
            Some(UserObject {
                cpu_visible_vram: rng.next_bool(),
            })
        } else {
            None
        },
        native_caller_buffer: rng.next_bool(),
        native_allocs: rng.next_u64(),
        shared_window: rng.next_bool(),
        package_alloc_ok: rng.next_bool(),
    }
}

fn random_call(rng: &mut fz::Rng, selector: u32) -> Call {
    let scalar_count = rng.below(MAX_SCALARS + 1);
    let mut values = [0u64; MAX_SCALARS];
    for value in values.iter_mut().take(scalar_count) {
        *value = match rng.below(4) {
            0 => 0,
            1 => u64::MAX,
            2 => rng.next_u32() as u64,
            _ => rng.next_u64(),
        };
    }
    let scalars = Scalars::from_slice(&values[..scalar_count]).expect("<= 16 scalars");

    let struct_in = match rng.below(7) {
        0 => StructInput::absent(),
        1 => StructInput::inline(rng.next_u32()),
        2 => StructInput::inline_without_pointer(rng.next_u32()),
        3 => StructInput::descriptor(rng.next_u64()),
        4 => StructInput::inline(0),
        5 => StructInput::inline(4),
        _ => StructInput::descriptor(rng.below(512) as u64),
    };
    let struct_out = match rng.below(4) {
        0 => StructOutput::absent(),
        1 => StructOutput::sized(rng.next_u32()),
        2 => StructOutput::without_pointer(rng.next_u32()),
        _ => StructOutput::sized(rng.below(4096) as u32),
    };
    let mut head = [0u8; 8];
    rng.fill(&mut head);

    Call {
        selector,
        scalars_in: scalars,
        scalar_out_count: if rng.next_bool() {
            rng.next_u32()
        } else {
            rng.below(8) as u32
        },
        scalar_out_present: rng.next_bool(),
        struct_in,
        struct_out,
        struct_in_head: if rng.next_bool() { Some(head) } else { None },
    }
}

/// Package header/entry-shaped bytes that reach the entry loop.
fn package_case(rng: &mut fz::Rng) -> Vec<u8> {
    let version = if rng.next_bool() { 1 } else { PACKAGE_VERSION };
    let count = if version == 1 { 5 } else { 6 };
    let len = 192 + rng.below(512);
    let mut out = vec![0u8; len];
    out[..8].copy_from_slice(&PACKAGE_MAGIC);
    fz::poke_u32(&mut out, 8, version);
    fz::poke_u32(
        &mut out,
        12,
        if rng.below(8) == 0 {
            rng.next_u32()
        } else {
            count
        },
    );
    fz::poke_u64(
        &mut out,
        16,
        if rng.below(8) == 0 {
            rng.next_u64()
        } else {
            len as u64
        },
    );
    fz::poke_u64(
        &mut out,
        24,
        if rng.below(8) == 0 { rng.next_u64() } else { 0 },
    );
    let mut previous_end = 192u64;
    for index in 0..count as usize {
        let base = 32 + index * 32;
        fz::poke_u32(&mut out, base, 1 + index as u32);
        fz::poke_u32(
            &mut out,
            base + 4,
            if rng.below(12) == 0 {
                rng.next_u32()
            } else {
                0
            },
        );
        let offset = match rng.below(5) {
            0 => previous_end,
            1 => previous_end.saturating_add(rng.below(64) as u64),
            2 => previous_end.saturating_add((rng.below(8) as u64) * 8),
            3 => rng.next_u64(),
            _ => 0,
        };
        fz::poke_u64(&mut out, base + 8, offset);
        let size = match rng.below(5) {
            0 => 1,
            1 => rng.next_u64(),
            2 => 4096,
            3 => 0,
            _ => (len as u64).saturating_sub(offset),
        };
        fz::poke_u64(&mut out, base + 16, size);
        fz::poke_u64(
            &mut out,
            base + 24,
            if rng.below(16) == 0 {
                rng.next_u64()
            } else {
                0
            },
        );
        previous_end = offset.saturating_add(size);
    }
    out
}

fn hammer_userclient(rng: &mut fz::Rng) {
    let state = random_client(rng);

    // Selector sweep, including out-of-range selectors.
    for selector in 0..(SELECTOR_COUNT as u32 + 8) {
        let entry = lookup_selector(selector);
        let _ = entry;
        let call = random_call(rng, selector);
        let decision = state.evaluate(&call);
        if let Decision::Allowed(allowed) = decision {
            let _ = allowed.plan.copies_structure_in;
            let _ = allowed.plan.writes_structure_out;
            let _ = allowed.plan.words;
            let _ = allowed.plan.timeout_clamp_us;
        }
        if let Some(entry) = entry {
            let _ = entry.scalar_input.accepts(call.scalars_in.len());
            let _ = entry.structure_input.accepts(call.struct_in.len() as u32);
            let _ = entry.scalar_output.accepts(call.scalar_out_count);
            let _ = entry.structure_output.accepts(call.struct_out.len());
            let _ = entry.handler();
            let _ = validate_arguments(&entry, &state, &call);
        }
    }
    for entry in TABLE {
        let _ = entry.handler();
    }

    // clientMemoryForType.
    let env = random_memory_env(rng);
    let type_word = match rng.below(8) {
        0 => rng.next_u32(),
        1 => 0x1000 | (rng.next_u32() & 0xfff),
        2 => 0x4000_0000 | (rng.next_u32() & 0x0fff),
        3 => 0x8061_5000,
        4 => 0x8061_5001 + (rng.below(64) as u32),
        5 => 0,
        6 => 1,
        _ => u32::MAX,
    };
    let _ = classify_memory_type(type_word);
    let _ = map_memory_type(type_word, &env);

    // Package parse/stage front end.
    let bytes = package_case(rng);
    let parsed_true = parse(&bytes, true);
    let parsed_false = parse(&bytes, false);
    let _ = nvgsp_userclient::package::stage(
        bytes.len() as u64,
        parsed_true,
        &StageEnv {
            pci_present: rng.next_bool(),
            already_staged: rng.next_bool(),
            registers_ok: rng.next_bool(),
            fb_size_mb: rng.next_u32(),
            booter_staged: rng.next_bool(),
            gsp_staged: rng.next_bool(),
            init_staged: rng.next_bool(),
        },
    );
    let _ = stage(
        bytes.len() as u64,
        parsed_false,
        &StageEnv {
            pci_present: env.driver_present,
            already_staged: !env.package_alloc_ok,
            registers_ok: env.shared_window,
            fb_size_mb: env.native_allocs as u32,
            booter_staged: env.native_caller_buffer,
            gsp_staged: env.admin,
            init_staged: env.user_object.is_some(),
        },
    );
}

#[test]
fn fuzz_nvgsp_userclient() {
    // Table invariants that the fuzzer relies on.
    assert!(lookup_selector(0).is_some());
    assert_eq!(TABLE.len(), SELECTOR_COUNT);

    let mut run = fz::TargetRun::new("nvgsp_userclient");
    let config = fz::Config::from_env();

    // Every selector with every scalar count is cheap enough to enumerate:
    // 51 selectors x 17 counts x 2 privilege levels.
    for selector in 0..SELECTOR_COUNT as u32 {
        for count in 0..=MAX_SCALARS {
            let values = vec![0u64; count];
            for privilege in [Privilege::Normal, Privilege::Administrator] {
                let mut state = ClientState::administrator();
                state.privilege = privilege;
                let call = Call {
                    selector,
                    scalars_in: Scalars::from_slice(&values).unwrap(),
                    scalar_out_count: count as u32,
                    scalar_out_present: true,
                    struct_in: StructInput::inline((count * 8) as u32),
                    struct_out: StructOutput::sized((count * 4) as u32),
                    struct_in_head: Some([count as u8; 8]),
                };
                let note = format!("selector={selector} scalars={count} {privilege:?}");
                run.check("oversized", None, &[], &note, || {
                    if let Some(entry) = lookup_selector(selector) {
                        let _ = validate_arguments(&entry, &state, &call);
                    }
                    let _ = state.evaluate(&call);
                });
            }
        }
    }

    for iteration in config.iterations() {
        let mut rng = fz::case_rng(config.seed, iteration);
        let selector = match rng.below(4) {
            0 => rng.below(SELECTOR_COUNT) as u32,
            1 => rng.next_u32(),
            2 => SELECTOR_COUNT as u32 + rng.below(16) as u32,
            _ => 0,
        };
        let call = random_call(&mut rng, selector);
        let mut bytes = vec![0u8; 24];
        bytes[..4].copy_from_slice(&selector.to_le_bytes());
        bytes[4..12].copy_from_slice(&call.struct_in.len().to_le_bytes());
        bytes[12..16].copy_from_slice(&call.struct_out.len().to_le_bytes());
        bytes[16..20].copy_from_slice(&call.scalar_out_count.to_le_bytes());
        bytes[20..24].copy_from_slice(&(call.scalars_in.len() as u32).to_le_bytes());
        run.check("random", Some(iteration), &bytes, "call fields", || {
            let state = random_client(&mut rng);
            let _ = state.evaluate(&call);
            if let Some(entry) = lookup_selector(selector) {
                let _ = validate_arguments(&entry, &state, &call);
            }
            let _ = classify_memory_type(rng.next_u32());
            let _ = map_memory_type(rng.next_u32(), &random_memory_env(&mut rng));
        });
        if iteration % 5 == 0 {
            let note = format!("selectors+memory+package iteration={iteration}");
            run.check("oversized", None, &bytes[..4], &note, || {
                hammer_userclient(&mut rng);
            });
        }
    }

    // The package path is heavier; drive it from the mutation corpus.
    let valid_header = {
        let mut bytes = vec![0u8; 192];
        bytes[..8].copy_from_slice(&PACKAGE_MAGIC);
        fz::poke_u32(&mut bytes, 8, PACKAGE_VERSION);
        fz::poke_u32(&mut bytes, 12, 6);
        fz::poke_u64(&mut bytes, 16, 192);
        bytes
    };
    for cut in 0..=valid_header.len() {
        let input = &valid_header[..cut];
        run.check("truncate", None, input, "package header prefix", || {
            let _ = parse(input, true);
            let _ = parse(input, false);
            let _ = stage(input.len() as u64, parse(input, true), &StageEnv::default());
        });
    }
    for bit in 0..valid_header.len() * 8 {
        let input = fz::bit_flip(&valid_header, bit);
        run.check("bitflip", None, &input, "package header bit", || {
            let _ = parse(&input, true);
            let _ = parse(&input, false);
            let _ = stage(
                input.len() as u64,
                parse(&input, true),
                &StageEnv::default(),
            );
        });
    }

    for iteration in 0..config.iters.min(2_000) {
        let mut rng = fz::case_rng(config.seed ^ 0x5041_434b, iteration);
        let input = fz::mutate(&mut rng, &valid_header);
        run.check("mutate", None, &input, "package header", || {
            let _ = parse(&input, true);
            let _ = parse(&input, false);
            let _ = stage(
                input.len() as u64,
                parse(&input, true),
                &StageEnv::default(),
            );
        });
    }

    run.finish();
}
