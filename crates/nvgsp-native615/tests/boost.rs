//! Clock-sample decode and the activity-boost gate truth table.

use nvgsp_native615::boost::{
    BOOST_INTERVAL_NS, BOOST_MODE_SET_3X, BOOST_MODE_TO_MAX, BOOST_PINNED_SECONDS, BOOST_SECONDS,
    BOOST_SET_2X_COMMAND, BOOST_SET_3X_COMMAND, CLK_SAMPLES_PARAMS_BYTES, ClockReport, MAX_SAMPLES,
    PSTATE_COMMAND, boost_allowed, boost_callout_gate, boost_request, boost_transmits,
    clock_sample_transmits, decode_clock_samples, interpret_clock_reply, submit_flags_valid,
    submit_raises_clocks,
};
use nvgsp_native615::{Return, RuntimeGates};

fn put(raw: &mut [u8], at: usize, value: u32) {
    raw[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn params(samples: &[(u32, u32, u32)], tail: u32) -> Vec<u8> {
    let mut raw = vec![0u8; CLK_SAMPLES_PARAMS_BYTES];
    put(&mut raw, 0, tail);
    put(&mut raw, 12, samples.len() as u32);
    for (index, (gpc, dram, active)) in samples.iter().enumerate() {
        let entry = 24 + index * 24;
        put(&mut raw, entry, 0x6150_0000 + index as u32);
        put(&mut raw, entry + 4, 1);
        put(&mut raw, entry + 8, *gpc);
        put(&mut raw, entry + 12, *dram);
        put(&mut raw, entry + 16, 2);
        put(&mut raw, entry + 20, *active);
    }
    raw
}

#[test]
fn golden_clock_decode() {
    let raw = params(
        &[
            (1000, 800_000, 3),
            (1800, 900_000, 5),
            (u32::MAX, 850_000, 7),
        ],
        42,
    );
    let decoded = decode_clock_samples(&raw, 0).unwrap();
    assert_eq!(decoded.tail, 42);
    assert_eq!(
        decoded.report,
        ClockReport {
            status: 0,
            samples: 3,
            last_gpc: u32::MAX,
            max_gpc: 1800,
            last_active: 7,
            last_dram: 850_000,
        }
    );
}

#[test]
fn empty_and_clamped_replies() {
    let empty = decode_clock_samples(&params(&[], 9), 0).unwrap();
    assert_eq!(empty.tail, 9);
    assert_eq!(empty.report.samples, 0);
    assert_eq!(empty.report.max_gpc, 0);
    let mut raw = params(&[(1000, 1, 1)], 0);
    put(&mut raw, 12, MAX_SAMPLES + 50);
    let clamped = decode_clock_samples(&raw, 0).unwrap();
    assert_eq!(clamped.report.samples, MAX_SAMPLES);
    // Entries past the provided one are zero: max stays at the real sample.
    assert_eq!(clamped.report.max_gpc, 1000);
}

#[test]
fn wrong_payload_size_is_a_bad_message() {
    assert!(decode_clock_samples(&[0; 8], 0).is_none());
    let mut long = params(&[], 0);
    long.push(0);
    assert!(decode_clock_samples(&long, 0).is_none());
}

#[test]
fn status_selection_matches_the_source() {
    let raw = params(&[(1500, 700_000, 1)], 0);
    let bad = interpret_clock_reply(Return::IoError, 0, 0, true, true, Some(&raw));
    assert_eq!(bad.status, Return::IoError.raw());
    assert_eq!(bad.samples, 0);
    let bad = interpret_clock_reply(Return::Success, 0, 0, false, true, Some(&raw));
    assert_eq!(bad.status, Return::BadMessageId.raw());
    let refused = interpret_clock_reply(Return::Success, 0x51, 0, true, true, Some(&raw));
    assert_eq!(refused.status, 0x51);
    assert_eq!(refused.samples, 1);
    let header = interpret_clock_reply(Return::Success, 0, 0x2f, true, true, Some(&raw));
    assert_eq!(header.status, 0x2f);
    let failed = interpret_clock_reply(Return::Success, 0x51, 0, true, false, Some(&raw));
    assert_eq!(failed.status, 0x51);
    assert_eq!(failed.samples, 0, "a failed reply has no readable params");
    let missing = interpret_clock_reply(Return::Success, 0, 0, true, true, None);
    assert_eq!(missing.status, Return::BadMessageId.raw());
    let short = interpret_clock_reply(Return::Success, 0, 0, true, true, Some(&[0; 4]));
    assert_eq!(short.status, Return::BadMessageId.raw());
}

#[test]
fn boost_request_modes() {
    let auto = boost_request(false);
    assert_eq!(auto.mode, BOOST_MODE_TO_MAX);
    assert_eq!(auto.seconds, BOOST_SECONDS);
    assert_eq!(auto.command, BOOST_SET_2X_COMMAND);
    let pinned = boost_request(true);
    assert_eq!(pinned.mode, BOOST_MODE_SET_3X);
    assert_eq!(pinned.seconds, BOOST_PINNED_SECONDS);
    assert_eq!(pinned.command, BOOST_SET_3X_COMMAND);
    assert!(!submit_raises_clocks(0, true, false));
    assert!(!submit_raises_clocks(0, false, true));
}

#[test]
fn boost_gate_truth_table() {
    let base = RuntimeGates::ready_runtime();
    assert!(boost_transmits(&base, true));
    assert!(clock_sample_transmits(&base, true));

    let cases: [(&str, fn(&mut RuntimeGates)); 12] = [
        ("not ready", |g| g.ready = false),
        ("busy", |g| g.busy = true),
        ("gmc not ready", |g| g.gmc_init_ready = false),
        ("wrong phase", |g| g.post_init_phase = 26),
        ("mmu pending", |g| g.mmu_fault_pending = true),
        ("late rpc", |g| g.user_rpc_late_pending = true),
        ("rpc active", |g| g.user_rpc_active = true),
        ("rpc outstanding", |g| g.user_rpc_outstanding = true),
        ("reset", |g| g.reset_busy = true),
        ("sleeping", |g| g.sleeping = true),
        ("sequence two", |g| g.sequence = 2),
        ("no proven nak", |g| g.proven_nak_bytes = 0),
    ];
    for (name, mutate) in cases {
        let mut gates = base;
        mutate(&mut gates);
        assert!(
            !boost_transmits(&gates, true),
            "{name} must block the boost"
        );
        assert!(
            !clock_sample_transmits(&gates, true),
            "{name} must block the clock sample"
        );
    }

    // The source does not test stopping_ in nativeControl615.
    let mut stopping = base;
    stopping.stopping = true;
    assert!(boost_transmits(&stopping, true));

    // A missing runtime or a pre-phase-27 init blocks the callout itself.
    assert!(!boost_callout_gate(&base, false));
    let mut early = base;
    early.post_init_phase = 4;
    assert!(!boost_callout_gate(&early, true));

    // The clock request needs the fault buffers; the boost does not.
    let mut no_fault = base;
    no_fault.fault_attempted = false;
    assert!(boost_transmits(&no_fault, true));
    assert!(!clock_sample_transmits(&no_fault, true));
    assert!(!clock_sample_transmits(&base, false));
}

#[test]
fn rate_limit_and_submit_flags() {
    assert!(boost_allowed(0, 0));
    assert!(boost_allowed(1_000, 0));
    assert!(!boost_allowed(BOOST_INTERVAL_NS - 1, 1));
    assert!(boost_allowed(BOOST_INTERVAL_NS, 0));
    assert!(boost_allowed(BOOST_INTERVAL_NS + 5, 5));
    assert!(!boost_allowed(5 + BOOST_INTERVAL_NS - 1, 5));
    assert!(boost_allowed(u64::MAX, 0));

    assert!(submit_flags_valid(0));
    assert!(submit_flags_valid(1));
    assert!(submit_flags_valid(2));
    assert!(submit_flags_valid(3));
    assert!(!submit_flags_valid(4));
    assert!(submit_raises_clocks(0, false, false));
    assert!(submit_raises_clocks(1, false, false));
    assert!(!submit_raises_clocks(2, false, false));
    assert!(!submit_raises_clocks(3, false, false));
    assert_eq!(PSTATE_COMMAND, 0x2080_2068);
}
