//! Privilege gate, reset-generation gate and gate ordering.

mod common;

use common::{admin_state, normal_state, valid_call};
use nvgsp_userclient::gate::OwnChannelBudget;
use nvgsp_userclient::table::{AUTO_CHANNEL, Dispatch, NON_ADMIN_ALLOWED, SELECTOR_COUNT, TABLE};
use nvgsp_userclient::{Call, ClientState, Decision, IoReturn, Privilege, Rule};

#[test]
fn well_formed_calls_are_allowed_for_administrator() {
    let state = admin_state();
    for selector in 0..SELECTOR_COUNT as u32 {
        let decision = state.evaluate(&valid_call(selector));
        assert!(
            decision.is_allowed(),
            "selector {selector} denied: {:?}",
            decision.denied()
        );
        let allowed = decision.allowed().unwrap();
        assert_eq!(allowed.selector, selector);
        assert_eq!(allowed.dispatch, Dispatch::from_selector(selector).unwrap());
        assert_eq!(allowed.handler, TABLE[selector as usize].handler());
        assert_eq!(allowed.dispatch.selector(), selector);
    }
}

#[test]
fn normal_client_can_use_every_allowlisted_selector() {
    let state = normal_state();
    for selector in NON_ADMIN_ALLOWED {
        let decision = state.evaluate(&valid_call(selector));
        assert!(
            decision.is_allowed(),
            "allowlisted selector {selector} denied: {:?}",
            decision.denied()
        );
    }
}

#[test]
fn every_admin_selector_denied_for_normal_client() {
    let state = normal_state();
    let mut denied_count = 0;
    for selector in 0..SELECTOR_COUNT as u32 {
        let decision = state.evaluate(&valid_call(selector));
        if NON_ADMIN_ALLOWED.contains(&selector) {
            continue;
        }
        denied_count += 1;
        let denied = decision
            .denied()
            .unwrap_or_else(|| panic!("admin selector {selector} was allowed"));
        assert_eq!(denied.code, IoReturn::NotPrivileged, "selector {selector}");
        assert_eq!(denied.rule, Rule::NotAdministrator, "selector {selector}");
        assert_eq!(denied.code.raw(), 0xe000_02c1);
    }
    assert_eq!(denied_count, 33);
}

#[test]
fn admin_gate_precedes_argument_validation() {
    let state = normal_state();
    // Selector 50 with no arguments at all: the admin gate must answer first.
    let decision = state.evaluate(&Call::new(50));
    let denied = decision.denied().unwrap();
    assert_eq!(denied.code, IoReturn::NotPrivileged);
    assert_eq!(denied.rule, Rule::NotAdministrator);

    // Selector 5 with the wrong scalar count is not admin-only? It is: still
    // NotPrivileged, never kIOReturnBadArgument.
    let decision = state.evaluate(&Call::new(5).scalars(&[1, 2]).unwrap());
    assert_eq!(decision.code(), IoReturn::NotPrivileged);
}

#[test]
fn unknown_selector_is_unsupported_for_both_privileges() {
    for state in [admin_state(), normal_state()] {
        for selector in [SELECTOR_COUNT as u32, 52, 4096, u32::MAX] {
            let decision = state.evaluate(&Call::new(selector));
            let denied = decision.denied().unwrap();
            assert_eq!(denied.code, IoReturn::Unsupported);
            assert_eq!(denied.code.raw(), 0xe000_02c7);
            assert_eq!(denied.rule, Rule::UnknownSelector);
            assert_eq!(denied.selector, Some(selector));
        }
    }
}

#[test]
fn generation_mismatch_reports_offline() {
    let state = ClientState {
        generation_at_open: 7,
        driver_generation: 8,
        ..admin_state()
    };
    let decision = state.evaluate(&valid_call(18));
    let denied = decision.denied().unwrap();
    assert_eq!(denied.code, IoReturn::Offline);
    assert_eq!(denied.code.raw(), 0xe000_02d7);
    assert_eq!(denied.rule, Rule::StaleGeneration);
}

#[test]
fn reset_in_progress_reports_not_ready() {
    let state = ClientState {
        reset_busy: true,
        ..admin_state()
    };
    let decision = state.evaluate(&valid_call(21));
    let denied = decision.denied().unwrap();
    assert_eq!(denied.code, IoReturn::NotReady);
    assert_eq!(denied.code.raw(), 0xe000_02d8);
    assert_eq!(denied.rule, Rule::ResetInProgress);
}

#[test]
fn generation_gate_precedes_dispatch_size_checks() {
    // No scalars at all for a selector that wants two, and a stale generation:
    // the kernel reports the generation, not the scalars.
    let state = ClientState {
        driver_generation: 9,
        ..admin_state()
    };
    let decision = state.evaluate(&Call::new(18));
    assert_eq!(decision.code(), IoReturn::Offline);
    assert_eq!(decision.denied().unwrap().rule, Rule::StaleGeneration);
}

#[test]
fn admin_gate_precedes_generation_gate() {
    let state = ClientState {
        driver_generation: 9,
        ..normal_state()
    };
    // Selector 20 is admin-only and generation-gated; the admin answer wins.
    let decision = state.evaluate(&valid_call(20));
    assert_eq!(decision.code(), IoReturn::NotPrivileged);
}

#[test]
fn cleanup_selectors_ignore_generation() {
    let stale = ClientState {
        generation_at_open: 1,
        driver_generation: 2,
        ..admin_state()
    };
    for selector in [23u32, 26, 28] {
        assert!(
            stale.evaluate(&valid_call(selector)).is_allowed(),
            "selector {selector} must stay available for cleanup"
        );
    }
    // gpuReset itself is not generation-gated either.
    assert!(stale.evaluate(&valid_call(19)).is_allowed());
}

#[test]
fn driver_absent_is_bad_argument_except_the_generation_query() {
    let state = ClientState {
        driver_present: false,
        ..admin_state()
    };
    let decision = state.evaluate(&valid_call(26));
    let denied = decision.denied().unwrap();
    assert_eq!(denied.code, IoReturn::BadArgument);
    assert_eq!(denied.rule, Rule::NoDriver);

    // Selector 37 reports the lost driver as offline, exactly like
    // generationStatus() returning kIOReturnOffline.
    let decision = state.evaluate(&Call::new(37).scalar_out(1));
    let denied = decision.denied().unwrap();
    assert_eq!(denied.code, IoReturn::Offline);
    assert_eq!(denied.rule, Rule::NoDriver);
}

#[test]
fn generation_query_returns_open_time_generation() {
    let state = ClientState {
        generation_at_open: 12,
        driver_generation: 12,
        ..normal_state()
    };
    let decision = state.evaluate(&Call::new(37).scalar_out(1));
    let allowed = decision.allowed().unwrap();
    assert_eq!(allowed.selector, 37);
    assert_eq!(allowed.plan.writes_scalar_out, 1);
    assert_eq!(allowed.plan.scalar_out_value, Some(12));
}

#[test]
fn generation_query_argument_rules() {
    let state = normal_state();
    let cases = [
        (
            Call::new(37).scalar_out(1).scalars(&[0]).unwrap(),
            Rule::ScalarInputCount,
        ),
        (
            Call::new(37)
                .scalar_out(1)
                .struct_in(nvgsp_userclient::StructInput::inline(8)),
            Rule::StructureInputSize,
        ),
        (Call::new(37), Rule::ScalarOutputCount),
        (
            Call::new(37).scalar_out_absent(1),
            Rule::ScalarOutputMissing,
        ),
    ];
    for (call, rule) in cases {
        let denied = state.evaluate(&call).denied().unwrap();
        assert_eq!(denied.code, IoReturn::BadArgument, "{rule:?}");
        assert_eq!(denied.rule, rule);
    }
}

#[test]
fn generation_query_is_gated() {
    let busy = ClientState {
        reset_busy: true,
        ..normal_state()
    };
    assert_eq!(
        busy.evaluate(&Call::new(37).scalar_out(1)).code(),
        IoReturn::NotReady
    );

    let stale = ClientState {
        driver_generation: 99,
        ..normal_state()
    };
    let denied = stale
        .evaluate(&Call::new(37).scalar_out(1))
        .denied()
        .unwrap();
    assert_eq!(denied.code, IoReturn::Offline);
    assert_eq!(denied.rule, Rule::StaleGeneration);
}

#[test]
fn auto_channel_open_only_for_source_selectors() {
    let state = ClientState {
        own_channel_auto: true,
        ..admin_state()
    };
    for selector in 0..SELECTOR_COUNT as u32 {
        let decision = state.evaluate(&valid_call(selector));
        let plan = decision.allowed().unwrap().plan;
        assert_eq!(
            plan.auto_channel_open,
            AUTO_CHANNEL.contains(&selector),
            "selector {selector}"
        );
    }
    assert_eq!(AUTO_CHANNEL, [5, 6, 17, 21, 22]);
}

#[test]
fn auto_channel_needs_the_nvram_opt_in() {
    let state = admin_state(); // own_channel_auto = false
    let plan = state.evaluate(&valid_call(5)).allowed().unwrap().plan;
    assert!(!plan.auto_channel_open);
}

#[test]
fn auto_channel_budget_stops_after_three_failures() {
    let mut budget = OwnChannelBudget::default();
    assert!(budget.should_attempt());
    for expected in 1..=3u8 {
        budget.record(false);
        assert_eq!(budget.tries, expected);
    }
    assert!(!budget.should_attempt(), "three failed opens give up");

    let mut opened = OwnChannelBudget::default();
    opened.record(true);
    assert_eq!(opened.tries, OwnChannelBudget::MAX_TRIES);
    assert!(
        !opened.should_attempt(),
        "a successful open pins the counter"
    );
}

#[test]
fn privilege_capture_maps_the_admin_key() {
    assert_eq!(nvgsp_userclient::ADMIN_PRIVILEGE_KEY, "root");
    assert_eq!(Privilege::from_admin_flag(true), Privilege::Administrator);
    assert_eq!(Privilege::from_admin_flag(false), Privilege::Normal);
    assert!(Privilege::Administrator.is_administrator());
    assert!(!Privilege::Normal.is_administrator());
}

#[test]
fn decision_helpers_report_the_same_code() {
    let allowed = admin_state().evaluate(&valid_call(26));
    assert_eq!(allowed.code(), IoReturn::Success);
    assert!(allowed.denied().is_none());

    let rejected: Decision = normal_state().evaluate(&valid_call(7));
    assert_eq!(rejected.code(), IoReturn::NotPrivileged);
    assert!(rejected.allowed().is_none());
}
