//! Per-handler argument rules: sizes, counts, boundary values and the
//! reject-before-copy property.

mod common;

use common::{admin_state, normal_state};
use nvgsp_userclient::call::StructInput;
use nvgsp_userclient::rules::{
    COMMIT_MIN_BYTES, CORE_MAX_BYTES, EXEC_MAX_BYTES, EXEC_MAX_SEGMENTS, FENCE_MAX_TIMEOUT_US,
    GSPLOG_MAX_BYTES, NATIVE_COMPUTE_RESULT_BYTES, NATIVE_DISPATCH_MAX_BYTES,
    NATIVE_DISPATCH_MIN_BYTES, NATIVE_DISPLAY_MAX_IN, NATIVE_DISPLAY_MAX_OUT,
    NATIVE_DISPLAY_MIN_IN, NATIVE_DISPLAY_MIN_OUT, PEEK_MAX_WORDS, SUBMIT_ASYNC_MAX_BYTES,
    SUBMIT_MAX_BYTES, VRAM_MAX_WORDS,
};
use nvgsp_userclient::{
    Call, ClientState, Effect, IoReturn, Plan, Rule, TABLE, validate_arguments,
};

fn evaluate(call: &Call) -> nvgsp_userclient::Decision {
    admin_state().evaluate(call)
}

fn allow(call: Call) -> Plan {
    let decision = evaluate(&call);
    assert!(
        decision.is_allowed(),
        "unexpected denial: {:?}",
        decision.denied()
    );
    decision.allowed().unwrap().plan
}

fn deny_rule(call: Call, rule: Rule) -> IoReturn {
    let denied = evaluate(&call).denied().unwrap();
    assert_eq!(denied.rule, rule, "call {call:?}");
    denied.code
}

fn deny_bad(call: Call, rule: Rule) {
    assert_eq!(deny_rule(call, rule), IoReturn::BadArgument);
}

// ---------------------------------------------------------------- commit ----

#[test]
fn commit_length_bounds() {
    let state = admin_state();
    for length in [0u64, 31] {
        let denied = state
            .evaluate(&Call::new(0).scalars(&[length]).unwrap())
            .denied()
            .unwrap();
        assert_eq!(denied.rule, Rule::PackageLength, "length {length}");
        assert_eq!(denied.code, IoReturn::BadArgument);
    }
    for length in [COMMIT_MIN_BYTES, 4096, 128u64 << 20] {
        assert!(
            state
                .evaluate(&Call::new(0).scalars(&[length]).unwrap())
                .is_allowed(),
            "length {length} must be accepted"
        );
    }
    let denied = state
        .evaluate(&Call::new(0).scalars(&[(128u64 << 20) + 1]).unwrap())
        .denied()
        .unwrap();
    assert_eq!(denied.rule, Rule::PackageLength);
}

#[test]
fn commit_requires_a_mapped_package() {
    let state = ClientState {
        package_mapped: false,
        ..admin_state()
    };
    let denied = state
        .evaluate(&Call::new(0).scalars(&[4096]).unwrap())
        .denied()
        .unwrap();
    assert_eq!(denied.rule, Rule::PackageNotMapped);
    assert_eq!(denied.code, IoReturn::BadArgument);
}

// ---------------------------------------------------------------- submit ----

#[test]
fn submit_size_boundaries() {
    deny_bad(
        Call::new(5).struct_in(StructInput::inline(0)).scalar_out(1),
        Rule::StructureInputTooSmall,
    );
    deny_bad(
        Call::new(5).struct_in(StructInput::inline(5)).scalar_out(1),
        Rule::StructureInputMisaligned,
    );
    deny_bad(
        Call::new(5)
            .struct_in(StructInput::inline((SUBMIT_MAX_BYTES + 4) as u32))
            .scalar_out(1),
        Rule::StructureInputTooLarge,
    );
    deny_bad(
        Call::new(5)
            .struct_in(StructInput::inline_without_pointer(4))
            .scalar_out(1),
        Rule::StructureInputMissing,
    );

    let plan = allow(Call::new(5).struct_in(StructInput::inline(4)).scalar_out(1));
    assert_eq!(plan.copies_structure_in, Some(4));
    assert_eq!(plan.words, Some(1));

    let plan = allow(
        Call::new(5)
            .struct_in(StructInput::inline(SUBMIT_MAX_BYTES as u32))
            .scalar_out(1),
    );
    assert_eq!(plan.copies_structure_in, Some(SUBMIT_MAX_BYTES as u32));
    assert_eq!(plan.words, Some(0x1_0000));
}

#[test]
fn submit_uses_descriptor_length_when_present() {
    let plan = allow(
        Call::new(5)
            .struct_in(StructInput::descriptor(8))
            .scalar_out(1),
    );
    assert_eq!(plan.copies_structure_in, Some(8));
    deny_bad(
        Call::new(5)
            .struct_in(StructInput::descriptor(0))
            .scalar_out(1),
        Rule::StructureInputTooSmall,
    );
}

#[test]
fn submit_routes_gr_and_ce() {
    let gr = allow(Call::new(5).struct_in(StructInput::inline(4)).scalar_out(1));
    let ce = allow(Call::new(6).struct_in(StructInput::inline(4)).scalar_out(1));
    assert_eq!(gr.effect, Effect::SubmitGr);
    assert_eq!(ce.effect, Effect::SubmitCe);
    assert_eq!(gr.writes_scalar_out, 1);
}

// ------------------------------------------------------------ peek/poke ----

#[test]
fn peek_word_count_and_output_size() {
    deny_bad(
        Call::new(8).scalars(&[0, 0]).unwrap().struct_out(16),
        Rule::CountOutOfRange,
    );
    deny_bad(
        Call::new(8)
            .scalars(&[0, u64::from(PEEK_MAX_WORDS) + 1])
            .unwrap()
            .struct_out(1024),
        Rule::CountOutOfRange,
    );
    deny_bad(
        Call::new(8).scalars(&[0, 64]).unwrap().struct_out(255),
        Rule::StructureOutputTooSmall,
    );
    deny_bad(
        Call::new(8)
            .scalars(&[0, 64])
            .unwrap()
            .struct_out_absent(256),
        Rule::StructureOutputMissing,
    );

    let plan = allow(Call::new(8).scalars(&[0, 64]).unwrap().struct_out(256));
    assert_eq!(plan.structure_out_size, Some(256));
    assert_eq!(plan.words, Some(64));

    // The handler truncates scalarInput[1] to u32 before the range check.
    let plan = allow(
        Call::new(8)
            .scalars(&[0, 0x1_0000_0004])
            .unwrap()
            .struct_out(16),
    );
    assert_eq!(plan.words, Some(4));
    assert_eq!(plan.structure_out_size, Some(16));
}

#[test]
fn poke_needs_exactly_two_scalars() {
    deny_bad(Call::new(9).scalars(&[0]).unwrap(), Rule::ScalarInputCount);
    assert!(evaluate(&Call::new(9).scalars(&[0, 1]).unwrap()).is_allowed());
}

// ------------------------------------------------------------------- rpc ----

#[test]
fn rpc_structure_sizes() {
    deny_bad(Call::new(10).struct_out(16), Rule::StructureInputMissing);
    deny_bad(
        Call::new(10)
            .struct_in(StructInput::inline(3))
            .struct_out(16),
        Rule::StructureInputTooSmall,
    );
    deny_bad(
        Call::new(10)
            .struct_in(StructInput::inline(8))
            .struct_out(7),
        Rule::StructureOutputTooSmall,
    );
    deny_bad(
        Call::new(10)
            .struct_in(StructInput::inline(8))
            .struct_out_absent(16),
        Rule::StructureOutputMissing,
    );
    assert!(
        evaluate(
            &Call::new(10)
                .struct_in(StructInput::inline(4))
                .struct_out(8)
        )
        .is_allowed()
    );
    assert!(
        evaluate(
            &Call::new(10)
                .struct_in(StructInput::inline(3904))
                .struct_out(8)
        )
        .is_allowed()
    );
    deny_bad(
        Call::new(10)
            .struct_in(StructInput::inline(3905))
            .struct_out(8),
        Rule::StructureInputTooLarge,
    );
}

#[test]
fn rpc_rechecks_admin_and_generation_inside_the_handler() {
    let call = Call::new(10)
        .struct_in(StructInput::inline(8))
        .struct_out(16);
    // The dispatcher already denies this, so exercise the handler rule itself.
    let denied = validate_arguments(&TABLE[10], &normal_state(), &call).unwrap_err();
    assert_eq!(
        denied,
        (Rule::HandlerNotAdministrator, IoReturn::NotPrivileged)
    );

    let stale = ClientState {
        driver_generation: 3,
        ..admin_state()
    };
    let denied = validate_arguments(&TABLE[10], &stale, &call).unwrap_err();
    assert_eq!(denied, (Rule::StaleGeneration, IoReturn::Offline));

    let busy = ClientState {
        reset_busy: true,
        ..admin_state()
    };
    let denied = validate_arguments(&TABLE[10], &busy, &call).unwrap_err();
    assert_eq!(denied, (Rule::ResetInProgress, IoReturn::NotReady));
}

// ------------------------------------------------------------------ vram ----

#[test]
fn vram_word_count_and_direction() {
    deny_bad(
        Call::new(11).scalars(&[0, 0, 0]).unwrap().struct_out(16),
        Rule::CountOutOfRange,
    );
    deny_bad(
        Call::new(11)
            .scalars(&[0, u64::from(VRAM_MAX_WORDS) + 1, 0])
            .unwrap()
            .struct_out(8192),
        Rule::CountOutOfRange,
    );

    // Read: structure output must hold count dwords.
    deny_bad(
        Call::new(11)
            .scalars(&[0, 1024, 0])
            .unwrap()
            .struct_out(4092),
        Rule::StructureOutputTooSmall,
    );
    let plan = allow(
        Call::new(11)
            .scalars(&[0, 1024, 0])
            .unwrap()
            .struct_out(4096),
    );
    assert_eq!(plan.structure_out_size, Some(4096));
    assert_eq!(plan.words, Some(1024));

    // Write: structure input must hold count dwords, and any non-zero selector
    // value means "write".
    deny_bad(
        Call::new(11)
            .scalars(&[0, 1024, 2])
            .unwrap()
            .struct_in(StructInput::inline(4092)),
        Rule::StructureInputTooSmall,
    );
    deny_bad(
        Call::new(11)
            .scalars(&[0, 4, 1])
            .unwrap()
            .struct_in(StructInput::absent()),
        Rule::StructureInputMissing,
    );
    let plan = allow(
        Call::new(11)
            .scalars(&[0, 1024, 1])
            .unwrap()
            .struct_in(StructInput::inline(4096)),
    );
    assert_eq!(plan.copies_structure_in, Some(4096));

    // Write does not require a structure output.
    assert!(
        evaluate(
            &Call::new(11)
                .scalars(&[0, 4, 1])
                .unwrap()
                .struct_in(StructInput::inline(16))
        )
        .is_allowed()
    );
}

// ------------------------------------------------------------------ core ----

#[test]
fn core_method_stream_sizes() {
    deny_bad(
        Call::new(12).struct_in(StructInput::inline(0)),
        Rule::StructureInputTooSmall,
    );
    deny_bad(
        Call::new(12).struct_in(StructInput::inline(3)),
        Rule::StructureInputTooSmall,
    );
    deny_bad(
        Call::new(12).struct_in(StructInput::inline(6)),
        Rule::StructureInputMisaligned,
    );
    deny_bad(
        Call::new(12).struct_in(StructInput::inline((CORE_MAX_BYTES + 4) as u32)),
        Rule::StructureInputTooLarge,
    );
    let plan = allow(Call::new(12).struct_in(StructInput::inline(1024)));
    assert_eq!(plan.copies_structure_in, Some(1024));
    assert_eq!(plan.words, Some(256));
    deny_bad(
        Call::new(12).struct_in(StructInput::inline_without_pointer(8)),
        Rule::StructureInputMissing,
    );
}

// ---------------------------------------------------------------- gsplog ----

#[test]
fn gsplog_clamps_to_4096() {
    deny_bad(
        Call::new(13).scalars(&[0, 0]).unwrap(),
        Rule::StructureOutputMissing,
    );
    deny_bad(
        Call::new(13).scalars(&[0, 0]).unwrap().struct_out(0),
        Rule::StructureOutputTooSmall,
    );
    let plan = allow(Call::new(13).scalars(&[0, 0]).unwrap().struct_out(5000));
    assert_eq!(plan.structure_out_size, Some(GSPLOG_MAX_BYTES));
    let plan = allow(Call::new(13).scalars(&[0, 0]).unwrap().struct_out(100));
    assert_eq!(plan.structure_out_size, Some(100));
}

// ----------------------------------------------------- modeset / srcycle ----

#[test]
fn modeset_needs_one_scalar_output() {
    deny_bad(Call::new(14), Rule::ScalarOutputCount);
    deny_bad(Call::new(16), Rule::ScalarOutputCount);
    assert_eq!(allow(Call::new(14).scalar_out(1)).writes_scalar_out, 1);
    assert_eq!(allow(Call::new(16).scalar_out(1)).writes_scalar_out, 1);
    // srcycle, gpuReset, accelGo and presentStop take no arguments at all; the
    // table already forbids them, so the handler has nothing left to check.
    assert!(evaluate(&Call::new(15)).is_allowed());
    assert!(evaluate(&Call::new(19)).is_allowed());
    assert!(evaluate(&Call::new(32)).is_allowed());
    assert!(evaluate(&Call::new(28)).is_allowed());
}

// ------------------------------------------------------------ submitAsync ----

#[test]
fn submit_async_bounds() {
    deny_bad(Call::new(17).scalar_out(1), Rule::StructureInputMissing);
    deny_bad(
        Call::new(17)
            .struct_in(StructInput::inline(0))
            .scalar_out(1),
        Rule::StructureInputTooSmall,
    );
    deny_bad(
        Call::new(17)
            .struct_in(StructInput::inline(6))
            .scalar_out(1),
        Rule::StructureInputMisaligned,
    );
    deny_bad(
        Call::new(17)
            .struct_in(StructInput::inline((SUBMIT_ASYNC_MAX_BYTES + 4) as u32))
            .scalar_out(1),
        Rule::StructureInputTooLarge,
    );
    let plan = allow(
        Call::new(17)
            .struct_in(StructInput::inline(SUBMIT_ASYNC_MAX_BYTES as u32))
            .scalar_out(1),
    );
    assert_eq!(plan.copies_structure_in, Some(4096));
    assert_eq!(plan.words, Some(1024));
}

// ------------------------------------------------------------ fence waits ----

#[test]
fn fence_timeouts_are_clamped_to_five_seconds() {
    let plan = allow(
        Call::new(18)
            .scalars(&[0, 6_000_000])
            .unwrap()
            .scalar_out(1),
    );
    assert_eq!(plan.timeout_clamp_us, Some(FENCE_MAX_TIMEOUT_US as u32));
    let plan = allow(
        Call::new(18)
            .scalars(&[0, 4_000_000])
            .unwrap()
            .scalar_out(1),
    );
    assert_eq!(plan.timeout_clamp_us, Some(4_000_000));
    let plan = allow(
        Call::new(29)
            .scalars(&[0, 6_000_000])
            .unwrap()
            .scalar_out(1),
    );
    assert_eq!(plan.timeout_clamp_us, Some(FENCE_MAX_TIMEOUT_US as u32));
    let plan = allow(
        Call::new(31)
            .scalars(&[0, 0, 9_000_000])
            .unwrap()
            .scalar_out(1),
    );
    assert_eq!(plan.timeout_clamp_us, Some(FENCE_MAX_TIMEOUT_US as u32));

    deny_bad(
        Call::new(18)
            .scalars(&[0, 100])
            .unwrap()
            .scalar_out_absent(1),
        Rule::ScalarOutputMissing,
    );
    deny_bad(
        Call::new(18).scalars(&[0]).unwrap().scalar_out(1),
        Rule::ScalarInputCount,
    );
}

// -------------------------------------------------------------- va / mem ----

#[test]
fn va_bind_takes_exactly_four_scalars() {
    deny_bad(
        Call::new(20).scalars(&[0, 0, 0]).unwrap(),
        Rule::ScalarInputCount,
    );
    deny_bad(
        Call::new(20).scalars(&[0, 0, 0, 0, 0]).unwrap(),
        Rule::ScalarInputCount,
    );
    assert!(evaluate(&Call::new(20).scalars(&[0, 0, 0, 0]).unwrap()).is_allowed());
}

#[test]
fn exec_segments_shape() {
    deny_bad(
        Call::new(21).scalars(&[0]).unwrap().scalar_out(1),
        Rule::StructureInputMissing,
    );
    deny_bad(
        Call::new(21)
            .scalars(&[0])
            .unwrap()
            .struct_in(StructInput::inline(0))
            .scalar_out(1),
        Rule::StructureInputTooSmall,
    );
    deny_bad(
        Call::new(21)
            .scalars(&[0])
            .unwrap()
            .struct_in(StructInput::inline(8))
            .scalar_out(1),
        Rule::StructureInputMisaligned,
    );
    deny_bad(
        Call::new(21)
            .scalars(&[0])
            .unwrap()
            .struct_in(StructInput::inline(1024 + 16))
            .scalar_out(1),
        Rule::StructureInputTooLarge,
    );
    let plan = allow(
        Call::new(21)
            .scalars(&[0])
            .unwrap()
            .struct_in(StructInput::inline(1024))
            .scalar_out(1),
    );
    assert_eq!(plan.words, Some(EXEC_MAX_SEGMENTS));
    assert_eq!(plan.copies_structure_in, Some(EXEC_MAX_BYTES as u32));
    assert_eq!(plan.writes_scalar_out, 1);
}

#[test]
fn mem_alloc_and_info_output_counts() {
    for count in [0u32, 1, 3] {
        deny_bad(
            Call::new(22).scalars(&[4096, 0]).unwrap().scalar_out(count),
            Rule::ScalarOutputCount,
        );
    }
    assert!(evaluate(&Call::new(22).scalars(&[4096, 0]).unwrap().scalar_out(2)).is_allowed());
    for count in [2u32, 4] {
        deny_bad(Call::new(26).scalar_out(count), Rule::ScalarOutputCount);
    }
    assert!(evaluate(&Call::new(26).scalar_out(3)).is_allowed());
}

#[test]
fn mem_free_rejects_64_bit_handles() {
    deny_bad(
        Call::new(23).scalars(&[1u64 << 32]).unwrap(),
        Rule::HighBitsSet,
    );
    assert!(evaluate(&Call::new(23).scalars(&[0xffff_ffff]).unwrap()).is_allowed());
    assert!(evaluate(&Call::new(23).scalars(&[0]).unwrap()).is_allowed());
}

#[test]
fn va_bind_object_accepts_three_or_five_scalars() {
    deny_bad(
        Call::new(24).scalars(&[1, 0, 0, 0]).unwrap(),
        Rule::ScalarShape,
    );
    assert!(evaluate(&Call::new(24).scalars(&[1, 0, 0]).unwrap()).is_allowed());
    assert!(evaluate(&Call::new(24).scalars(&[1, 0, 0, 0, 0]).unwrap()).is_allowed());
    deny_bad(
        Call::new(24).scalars(&[1u64 << 32, 0, 0]).unwrap(),
        Rule::HighBitsSet,
    );
}

#[test]
fn va_unbind_takes_two_scalars() {
    deny_bad(Call::new(25).scalars(&[0]).unwrap(), Rule::ScalarInputCount);
    assert!(evaluate(&Call::new(25).scalars(&[0, 0]).unwrap()).is_allowed());
}

#[test]
fn present_checks_only_five_of_the_six_scalars() {
    deny_bad(
        Call::new(27).scalars(&[1, 0, 1, 1, 1]).unwrap(),
        Rule::ScalarInputCount,
    );
    deny_bad(
        Call::new(27).scalars(&[1, 0, 1u64 << 32, 1, 1, 1]).unwrap(),
        Rule::HighBitsSet,
    );
    // The VRAM byte offset (scalar 1) is a full 64-bit value; the source never
    // checks its high bits.
    assert!(evaluate(&Call::new(27).scalars(&[1, 1u64 << 40, 1, 1, 1, 1]).unwrap()).is_allowed());
}

// -------------------------------------------------------------- video ----

#[test]
fn video_open_and_engine_fence_bounds() {
    deny_bad(
        Call::new(30).scalars(&[0x100]).unwrap().scalar_out(2),
        Rule::EngineOutOfRange,
    );
    assert!(evaluate(&Call::new(30).scalars(&[0xff]).unwrap().scalar_out(2)).is_allowed());
    deny_bad(
        Call::new(30).scalars(&[0]).unwrap().scalar_out(1),
        Rule::ScalarOutputCount,
    );

    deny_bad(
        Call::new(31)
            .scalars(&[0x100, 0, 100])
            .unwrap()
            .scalar_out(1),
        Rule::EngineOutOfRange,
    );
    assert!(
        evaluate(
            &Call::new(31)
                .scalars(&[0xff, 0, 100])
                .unwrap()
                .scalar_out(1)
        )
        .is_allowed()
    );
}

#[test]
fn user_mem_bind_output_handle() {
    deny_bad(
        Call::new(33).scalars(&[0, 4096, 0, 0]).unwrap(),
        Rule::ScalarOutputCount,
    );
    let plan = allow(
        Call::new(33)
            .scalars(&[0, 4096, 0, 0])
            .unwrap()
            .scalar_out(1),
    );
    assert_eq!(plan.writes_scalar_out, 1);
    // Alignment is enforced inside NVGspControl::userMemBind, not at the
    // user-client boundary: an unaligned address still passes the gate.
    assert!(
        evaluate(
            &Call::new(33)
                .scalars(&[1, 4096, 0, 0])
                .unwrap()
                .scalar_out(1)
        )
        .is_allowed()
    );
}

#[test]
fn mem_adopt_and_channel_kick_high_bits() {
    deny_bad(
        Call::new(38).scalars(&[1u64 << 32]).unwrap().scalar_out(2),
        Rule::HighBitsSet,
    );
    deny_bad(
        Call::new(38).scalars(&[1]).unwrap().scalar_out(1),
        Rule::ScalarOutputCount,
    );
    assert!(evaluate(&Call::new(38).scalars(&[1]).unwrap().scalar_out(2)).is_allowed());

    deny_bad(
        Call::new(39).scalars(&[1u64 << 32]).unwrap(),
        Rule::HighBitsSet,
    );
    assert!(evaluate(&Call::new(39).scalars(&[0xffff_ffff]).unwrap()).is_allowed());
}

#[test]
fn client_channel_takes_a_boolean() {
    deny_bad(
        Call::new(40).scalars(&[2]).unwrap().scalar_out(1),
        Rule::CountOutOfRange,
    );
    deny_bad(
        Call::new(40).scalars(&[0]).unwrap(),
        Rule::ScalarOutputCount,
    );
    assert!(evaluate(&Call::new(40).scalars(&[0]).unwrap().scalar_out(1)).is_allowed());
    assert!(evaluate(&Call::new(40).scalars(&[1]).unwrap().scalar_out(1)).is_allowed());
}

// ----------------------------------------------------------- diagnostics ----

#[test]
fn diagnostic_vram_reserve_needs_three_outputs() {
    deny_bad(
        Call::new(41).scalars(&[4096]).unwrap().scalar_out(2),
        Rule::ScalarOutputCount,
    );
    deny_bad(
        Call::new(41).scalars(&[4096]).unwrap().scalar_out_absent(3),
        Rule::ScalarOutputMissing,
    );
    assert_eq!(
        allow(Call::new(41).scalars(&[4096]).unwrap().scalar_out(3)).writes_scalar_out,
        3
    );
}

#[test]
fn native_runtime_and_isolation_operations() {
    deny_bad(
        Call::new(42).scalars(&[2]).unwrap().scalar_out(3),
        Rule::OperationOutOfRange,
    );
    assert!(evaluate(&Call::new(42).scalars(&[1]).unwrap().scalar_out(3)).is_allowed());

    deny_bad(
        Call::new(44).scalars(&[16]).unwrap().scalar_out(3),
        Rule::OperationOutOfRange,
    );
    assert!(evaluate(&Call::new(44).scalars(&[15]).unwrap().scalar_out(3)).is_allowed());
}

#[test]
fn native_compute_sizes() {
    let state = admin_state();
    for out in [287u32, 289] {
        let denied = state
            .evaluate(
                &Call::new(43)
                    .struct_in(StructInput::inline(80))
                    .struct_out(out),
            )
            .denied()
            .unwrap();
        assert_eq!(denied.rule, Rule::StructureOutputSize, "out {out}");
    }
    deny_bad(
        Call::new(43)
            .struct_in(StructInput::inline(80))
            .struct_out_absent(NATIVE_COMPUTE_RESULT_BYTES),
        Rule::StructureOutputMissing,
    );
    deny_bad(
        Call::new(43)
            .struct_in(StructInput::inline(79))
            .struct_out(NATIVE_COMPUTE_RESULT_BYTES),
        Rule::StructureInputTooSmall,
    );
    deny_bad(
        Call::new(43)
            .struct_in(StructInput::inline(32768 + 64 + 1))
            .struct_out(NATIVE_COMPUTE_RESULT_BYTES),
        Rule::StructureInputTooLarge,
    );
    deny_bad(
        Call::new(43)
            .struct_in(StructInput::inline_without_pointer(80))
            .struct_out(NATIVE_COMPUTE_RESULT_BYTES),
        Rule::StructureInputMissing,
    );
    // A zero-length input fails the size check before the pointer check, like
    // the single `bytes<80 || ... || (!md && !structureInput)` condition.
    deny_bad(
        Call::new(43)
            .struct_in(StructInput::absent())
            .struct_out(NATIVE_COMPUTE_RESULT_BYTES),
        Rule::StructureInputTooSmall,
    );
    // The NAK may arrive as an IOMemoryDescriptor.
    let plan = allow(
        Call::new(43)
            .struct_in(StructInput::descriptor(4096))
            .struct_out(NATIVE_COMPUTE_RESULT_BYTES),
    );
    assert_eq!(plan.copies_structure_in, Some(4096));
    let plan = allow(
        Call::new(43)
            .struct_in(StructInput::inline(32768 + 64))
            .struct_out(NATIVE_COMPUTE_RESULT_BYTES),
    );
    assert_eq!(plan.copies_structure_in, Some(32768 + 64));
    assert_eq!(plan.structure_out_size, Some(NATIVE_COMPUTE_RESULT_BYTES));
    assert!(plan.rechecks_admin);
}

// -------------------------------------------------------- nativeClient615 ----

#[test]
fn native_client_op_shapes() {
    // {op} for 0..4
    for op in 0u64..=4 {
        let plan = allow(Call::new(45).scalars(&[op]).unwrap().scalar_out(3));
        assert_eq!(plan.effect, Effect::NativeClientOp(op as u8));
        assert_eq!(plan.writes_scalar_out, 3);
    }
    // op 4 also accepts an optional engine.
    assert!(evaluate(&Call::new(45).scalars(&[4, 1]).unwrap().scalar_out(3)).is_allowed());
    deny_bad(
        Call::new(45).scalars(&[4, 2]).unwrap().scalar_out(3),
        Rule::EngineOutOfRange,
    );
    // op 5 is {5, va, words} or {5, va, words, engine}.
    assert!(evaluate(&Call::new(45).scalars(&[5, 0, 4]).unwrap().scalar_out(3)).is_allowed());
    assert!(evaluate(&Call::new(45).scalars(&[5, 0, 4, 1]).unwrap().scalar_out(3)).is_allowed());
    deny_bad(
        Call::new(45).scalars(&[5, 0]).unwrap().scalar_out(3),
        Rule::ScalarShape,
    );
    deny_bad(
        Call::new(45)
            .scalars(&[5, 0, 4, 1, 0])
            .unwrap()
            .scalar_out(3),
        Rule::ScalarShape,
    );
    deny_bad(
        Call::new(45).scalars(&[0, 0]).unwrap().scalar_out(3),
        Rule::ScalarShape,
    );
    deny_bad(
        Call::new(45).scalars(&[]).unwrap().scalar_out(3),
        Rule::ScalarInputCount,
    );
    deny_bad(
        Call::new(45).scalars(&[7]).unwrap().scalar_out(3),
        Rule::OperationOutOfRange,
    );
    deny_bad(
        Call::new(45).scalars(&[0]).unwrap().scalar_out(2),
        Rule::ScalarOutputCount,
    );
    deny_bad(
        Call::new(45).scalars(&[0]).unwrap().scalar_out_absent(3),
        Rule::ScalarOutputMissing,
    );
}

#[test]
fn native_client_detile_shape() {
    let mut scalars = [0u64; 14];
    scalars[0] = 6;
    let plan = allow(Call::new(45).scalars(&scalars).unwrap().scalar_out(3));
    assert_eq!(plan.effect, Effect::NativeDetile);
    assert_eq!(plan.op, Some(6));

    // 14 scalars that do not start with op 6 fall through to the normal rules.
    let mut other = [0u64; 14];
    other[0] = 0;
    deny_bad(
        Call::new(45).scalars(&other).unwrap().scalar_out(3),
        Rule::ScalarShape,
    );
    // Op 6 with the wrong count is rejected by the normal op range check.
    deny_bad(
        Call::new(45).scalars(&[6]).unwrap().scalar_out(3),
        Rule::OperationOutOfRange,
    );
    deny_bad(
        Call::new(45).scalars(&scalars).unwrap().scalar_out(2),
        Rule::ScalarOutputCount,
    );
}

#[test]
fn native_client_dispatch_sizes() {
    let plan = allow(Call::new(46).scalar_out(3));
    assert_eq!(plan.copies_structure_in, None, "empty input is a VA query");
    assert_eq!(plan.writes_scalar_out, 3);

    deny_bad(
        Call::new(46)
            .struct_in(StructInput::inline(111))
            .scalar_out(3),
        Rule::StructureInputTooSmall,
    );
    let plan = allow(
        Call::new(46)
            .struct_in(StructInput::inline(NATIVE_DISPATCH_MIN_BYTES as u32))
            .scalar_out(3),
    );
    assert_eq!(plan.copies_structure_in, Some(112));
    let plan = allow(
        Call::new(46)
            .struct_in(StructInput::inline(NATIVE_DISPATCH_MAX_BYTES as u32))
            .scalar_out(3),
    );
    assert_eq!(plan.copies_structure_in, Some(33104));
    deny_bad(
        Call::new(46)
            .struct_in(StructInput::inline((NATIVE_DISPATCH_MAX_BYTES + 1) as u32))
            .scalar_out(3),
        Rule::StructureInputTooLarge,
    );
    deny_bad(
        Call::new(46)
            .struct_in(StructInput::inline_without_pointer(112))
            .scalar_out(3),
        Rule::StructureInputMissing,
    );
    // The descriptor path is length-driven, like `md->getLength()`.
    let plan = allow(
        Call::new(46)
            .struct_in(StructInput::descriptor(112))
            .scalar_out(3),
    );
    assert_eq!(plan.copies_structure_in, Some(112));
    deny_bad(
        Call::new(46)
            .struct_in(StructInput::inline(112))
            .scalar_out(2),
        Rule::ScalarOutputCount,
    );
}

#[test]
fn native_client_memory_shapes() {
    assert!(evaluate(&Call::new(47).scalars(&[0, 0]).unwrap().scalar_out(3)).is_allowed());
    assert!(evaluate(&Call::new(47).scalars(&[1, 0]).unwrap().scalar_out(3)).is_allowed());
    assert!(evaluate(&Call::new(47).scalars(&[3, 0]).unwrap().scalar_out(3)).is_allowed());
    assert!(evaluate(&Call::new(47).scalars(&[4, 0]).unwrap().scalar_out(3)).is_allowed());
    assert!(
        evaluate(
            &Call::new(47)
                .scalars(&[2, 0x1000, 0x1000])
                .unwrap()
                .scalar_out(3)
        )
        .is_allowed()
    );
    deny_bad(
        Call::new(47).scalars(&[2, 0x1000]).unwrap().scalar_out(3),
        Rule::ScalarShape,
    );
    deny_bad(
        Call::new(47).scalars(&[0, 0, 0]).unwrap().scalar_out(3),
        Rule::ScalarShape,
    );
    deny_bad(
        Call::new(47).scalars(&[5, 0]).unwrap().scalar_out(3),
        Rule::OperationOutOfRange,
    );
    deny_bad(
        Call::new(47).scalars(&[0]).unwrap().scalar_out(3),
        Rule::ScalarInputCount,
    );
    deny_bad(
        Call::new(47).scalars(&[0, 0, 0, 0]).unwrap().scalar_out(3),
        Rule::ScalarInputCount,
    );
    deny_bad(
        Call::new(47).scalars(&[0, 0]).unwrap().scalar_out(2),
        Rule::ScalarOutputCount,
    );
}

#[test]
fn native_client_submit_flags_and_routes() {
    let base = Call::new(48).scalars(&[0, 0]).unwrap().scalar_out(3);
    assert_eq!(allow(base).effect, Effect::NativeClientSubmit);

    let probe = Call::new(48).scalars(&[0, 0, 4]).unwrap().scalar_out(3);
    assert_eq!(allow(probe).effect, Effect::DisplayProbe);
    let edid = Call::new(48).scalars(&[0, 0, 8]).unwrap().scalar_out(3);
    assert_eq!(allow(edid).effect, Effect::DisplayEdid);
    // Probe wins when both display bits are set.
    let both = Call::new(48).scalars(&[0, 0, 0xc]).unwrap().scalar_out(3);
    assert_eq!(allow(both).effect, Effect::DisplayProbe);

    deny_bad(
        Call::new(48).scalars(&[0, 0, 0x10]).unwrap().scalar_out(3),
        Rule::FlagBits,
    );
    deny_bad(
        Call::new(48).scalars(&[0, 0, !0]).unwrap().scalar_out(3),
        Rule::FlagBits,
    );
    // Display bits are admin-only even though selector 48 is open to normal
    // clients.
    let denied = normal_state()
        .evaluate(&Call::new(48).scalars(&[0, 0, 4]).unwrap().scalar_out(3))
        .denied()
        .unwrap();
    assert_eq!(denied.code, IoReturn::NotPrivileged);
    assert_eq!(denied.rule, Rule::FlagsRequireAdministrator);
    assert!(
        normal_state()
            .evaluate(&Call::new(48).scalars(&[0, 0, 3]).unwrap().scalar_out(3))
            .is_allowed()
    );
    deny_bad(
        Call::new(48).scalars(&[0]).unwrap().scalar_out(3),
        Rule::ScalarInputCount,
    );
    deny_bad(
        Call::new(48).scalars(&[0, 0, 0, 0]).unwrap().scalar_out(3),
        Rule::ScalarInputCount,
    );
    deny_bad(
        Call::new(48).scalars(&[0, 0]).unwrap().scalar_out(2),
        Rule::ScalarOutputCount,
    );
}

#[test]
fn native_display_sizes() {
    deny_bad(
        Call::new(49)
            .struct_in(StructInput::inline((NATIVE_DISPLAY_MIN_IN - 1) as u32))
            .struct_out(NATIVE_DISPLAY_MIN_OUT),
        Rule::StructureInputTooSmall,
    );
    deny_bad(
        Call::new(49)
            .struct_in(StructInput::inline((NATIVE_DISPLAY_MAX_IN + 1) as u32))
            .struct_out(NATIVE_DISPLAY_MIN_OUT),
        Rule::StructureInputTooLarge,
    );
    deny_bad(
        Call::new(49)
            .struct_in(StructInput::absent())
            .struct_out(NATIVE_DISPLAY_MIN_OUT),
        Rule::StructureInputMissing,
    );
    deny_bad(
        Call::new(49)
            .struct_in(StructInput::inline(16))
            .struct_out(7),
        Rule::StructureOutputTooSmall,
    );
    deny_bad(
        Call::new(49)
            .struct_in(StructInput::inline(16))
            .struct_out(NATIVE_DISPLAY_MAX_OUT + 1),
        Rule::StructureOutputTooLarge,
    );
    deny_bad(
        Call::new(49)
            .struct_in(StructInput::inline(16))
            .struct_out_absent(8),
        Rule::StructureOutputMissing,
    );
    assert!(
        evaluate(
            &Call::new(49)
                .struct_in(StructInput::inline(16))
                .struct_out(8)
        )
        .is_allowed()
    );
    assert!(
        evaluate(
            &Call::new(49)
                .struct_in(StructInput::inline(3904))
                .struct_out(4096)
        )
        .is_allowed()
    );
}

#[test]
fn native_diag_sizes_and_op() {
    let good = Call::new(50)
        .struct_in(StructInput::inline(8))
        .struct_out(24)
        .with_struct_in_head([1, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(allow(good).effect, Effect::SmIssueRate);

    let falcon = Call::new(50)
        .struct_in(StructInput::inline(8))
        .struct_out(24)
        .with_struct_in_head([2, 0, 0, 0, 0, 0, 0, 0]);
    assert_eq!(allow(falcon).effect, Effect::FalconInfo);

    for op in [0u32, 3, u32::MAX] {
        let mut head = [0u8; 8];
        head[0..4].copy_from_slice(&op.to_le_bytes());
        let call = Call::new(50)
            .struct_in(StructInput::inline(8))
            .struct_out(24)
            .with_struct_in_head(head);
        assert_eq!(
            deny_rule(call, Rule::UnsupportedOperation),
            IoReturn::Unsupported
        );
    }

    deny_bad(
        Call::new(50)
            .struct_in(StructInput::inline(7))
            .struct_out(24)
            .with_struct_in_head([1, 0, 0, 0, 0, 0, 0, 0]),
        Rule::StructureInputSize,
    );
    deny_bad(
        Call::new(50)
            .struct_in(StructInput::inline(9))
            .struct_out(24)
            .with_struct_in_head([1, 0, 0, 0, 0, 0, 0, 0]),
        Rule::StructureInputSize,
    );
    deny_bad(
        Call::new(50)
            .struct_in(StructInput::inline(8))
            .struct_out(23)
            .with_struct_in_head([1, 0, 0, 0, 0, 0, 0, 0]),
        Rule::StructureOutputSize,
    );
    deny_bad(
        Call::new(50)
            .struct_in(StructInput::inline(8))
            .struct_out_absent(24)
            .with_struct_in_head([1, 0, 0, 0, 0, 0, 0, 0]),
        Rule::StructureOutputMissing,
    );
    // Without the first eight bytes the crate cannot read `op`; it refuses
    // rather than guessing.
    deny_bad(
        Call::new(50)
            .struct_in(StructInput::inline(8))
            .struct_out(24),
        Rule::StructureInputHeadUnavailable,
    );
}

// ------------------------------------------------------- dispatch sizes -----

#[test]
fn table_level_count_and_size_checks() {
    // Scalar counts the dispatch entry declares.
    deny_bad(Call::new(7).scalar_out(1), Rule::ScalarOutputCount);
    deny_bad(Call::new(12).scalars(&[0]).unwrap(), Rule::ScalarInputCount);
    deny_bad(
        Call::new(24).scalars(&[1, 0]).unwrap(),
        Rule::ScalarShape, // table allows any count; the handler wants 3 or 5
    );
    // Structure input sizes the entry declares.
    deny_bad(
        Call::new(13)
            .scalars(&[0, 0])
            .unwrap()
            .struct_in(StructInput::inline(8)),
        Rule::StructureInputSize,
    );
    // Selector 50 declares exactly eight input bytes and 24 output bytes.
    deny_bad(
        Call::new(50)
            .struct_in(StructInput::inline(8))
            .struct_out(23)
            .with_struct_in_head([1, 0, 0, 0, 0, 0, 0, 0]),
        Rule::StructureOutputSize,
    );
}

#[test]
fn descriptor_only_input_is_rejected_where_the_source_reads_the_pointer() {
    // Only submit, nativeCompute615 and nativeClientDispatch615 handle
    // `structureInputDescriptor`; every other handler dereferences
    // `arguments->structureInput` and must reject a descriptor-only call.
    let cases: [(u32, Call); 7] = [
        (
            11,
            Call::new(11)
                .scalars(&[0, 4, 1])
                .unwrap()
                .struct_in(StructInput::descriptor(16)),
        ),
        (12, Call::new(12).struct_in(StructInput::descriptor(8))),
        (
            17,
            Call::new(17)
                .struct_in(StructInput::descriptor(8))
                .scalar_out(1),
        ),
        (
            21,
            Call::new(21)
                .scalars(&[0])
                .unwrap()
                .struct_in(StructInput::descriptor(16))
                .scalar_out(1),
        ),
        (
            10,
            Call::new(10)
                .struct_in(StructInput::descriptor(8))
                .struct_out(16),
        ),
        (
            49,
            Call::new(49)
                .struct_in(StructInput::descriptor(16))
                .struct_out(8),
        ),
        (
            50,
            Call::new(50)
                .struct_in(StructInput::descriptor(8))
                .struct_out(24)
                .with_struct_in_head([1, 0, 0, 0, 0, 0, 0, 0]),
        ),
    ];
    for (selector, call) in cases {
        let denied = evaluate(&call).denied().unwrap();
        assert_eq!(denied.code, IoReturn::BadArgument, "selector {selector}");
        assert_eq!(
            denied.rule,
            Rule::StructureInputMissing,
            "selector {selector}"
        );
    }
}

#[test]
fn rejected_calls_never_reach_a_handler() {
    // A denial carries no plan at all, so no copy, allocation or write can have
    // been requested: this is the reject-without-copy property.
    let malformed = Call::new(5)
        .struct_in(StructInput::inline((SUBMIT_MAX_BYTES + 4) as u32))
        .scalar_out(1);
    let decision = evaluate(&malformed);
    assert!(!decision.is_allowed());
    assert!(decision.allowed().is_none());
    assert_eq!(
        decision.denied().unwrap().rule,
        Rule::StructureInputTooLarge
    );

    // Same for a huge `core` stream and a malformed native dispatch.
    for call in [
        Call::new(12).struct_in(StructInput::inline(4096)),
        Call::new(46)
            .struct_in(StructInput::inline((NATIVE_DISPATCH_MAX_BYTES + 1) as u32))
            .scalar_out(3),
    ] {
        assert!(!evaluate(&call).is_allowed());
        assert!(evaluate(&call).allowed().is_none());
    }
}
