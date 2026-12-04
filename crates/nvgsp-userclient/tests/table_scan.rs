//! Table completeness: the Rust selector table against the C++ registration
//! list.
//!
//! The fixture holds verbatim excerpts of
//! `NVGspControl/NVGspControlUserClient.cpp` (dispatch array, admin allowlist,
//! generation-gate switch, auto-channel condition). When the original source is
//! reachable (env `NVGSP_USERCLIENT_SOURCE`, else the default export path) the
//! same parser runs over it and the two views must agree, so the fixture cannot
//! silently drift from the source it claims to quote.

use nvgsp_userclient::table::{
    ADMIN_ALLOWLIST_CASES, AUTO_CHANNEL, Access, Count, Dispatch, GENERATION_GATED, Handler,
    NON_ADMIN_ALLOWED, SELECTOR_COUNT, Size, TABLE, lookup,
};

const FIXTURE: &str = include_str!("fixtures/userclient_dispatch.cpp");

/// `C:\hw\src` export used by the workspace; overridable for other machines.
const DEFAULT_SOURCE: &str =
    r"C:\hw\src\drivers\nvidia-metal-drivers-macos\NVGspControl\NVGspControlUserClient.cpp";

#[derive(Debug, PartialEq, Eq)]
struct Row {
    name: String,
    scalars_in: u32,
    struct_in: u32,
    scalars_out: u32,
    struct_out: u32,
}

const VARIABLE: u32 = 0xffff_ffff;

fn parse_field(text: &str) -> Option<u32> {
    match text {
        "kIOUCVariableStructureSize" => Some(VARIABLE),
        "sizeof(nvgsp::ComputeResult615)" => Some(288),
        other => other.parse().ok(),
    }
}

/// Split a span into the `{handler, a, b, c, d}` initialisers it contains.
fn dispatch_rows(text: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    for line in text.lines() {
        let Some(open) = line.find('{') else { continue };
        let Some(close) = line[open..].find('}').map(|offset| offset + open) else {
            continue;
        };
        if close <= open {
            continue;
        }
        let body = &line[open + 1..close];
        let parts: Vec<&str> = body.split(',').map(str::trim).collect();
        if parts.len() != 5 {
            continue;
        }
        let name = parts[0];
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric()) {
            continue;
        }
        let Some(scalars_in) = parse_field(parts[1]) else {
            continue;
        };
        let Some(struct_in) = parse_field(parts[2]) else {
            continue;
        };
        let Some(scalars_out) = parse_field(parts[3]) else {
            continue;
        };
        let Some(struct_out) = parse_field(parts[4]) else {
            continue;
        };
        rows.push(Row {
            name: name.to_string(),
            scalars_in,
            struct_in,
            scalars_out,
            struct_out,
        });
    }
    rows
}

/// Every `case N:` number inside a span, sorted and deduplicated.
fn case_numbers(text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("case ") {
        rest = &rest[at + 5..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            out.push(digits.parse().expect("case number"));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// `selector == N` numbers inside the auto-channel condition.
fn selector_equals_numbers(text: &str) -> Vec<u32> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("selector == ") {
        rest = &rest[at + "selector == ".len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !digits.is_empty() {
            out.push(digits.parse().expect("selector number"));
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

struct Regions {
    dispatch: Vec<Row>,
    admin: Vec<u32>,
    generation: Vec<u32>,
    auto_channel: Vec<u32>,
}

fn carve(text: &str, start: &str, end: &str) -> Option<String> {
    let a = text.find(start)?;
    let rest = &text[a + start.len()..];
    let b = rest.find(end)?;
    Some(rest[..b].to_string())
}

fn parse_regions(text: &str) -> Regions {
    let dispatch = carve(
        text,
        "static const IOExternalMethodDispatch methods[] = {",
        "\n    };",
    )
    .expect("dispatch region");
    let admin =
        carve(text, "if (!admin_) {", "// 0.110.0: after a GPU reset").expect("admin region");
    let generation = carve(
        text,
        "// 0.110.0: after a GPU reset",
        "// 0.178.6: own GR channel",
    )
    .expect("generation region");
    let auto = carve(
        text,
        "// 0.178.6: own GR channel",
        "return super::externalMethod",
    )
    .expect("auto-channel region");
    Regions {
        dispatch: dispatch_rows(&dispatch),
        admin: case_numbers(&admin),
        generation: case_numbers(&generation),
        auto_channel: selector_equals_numbers(&auto),
    }
}

fn variable_count(value: u32) -> Count {
    if value == VARIABLE {
        Count::Variable
    } else {
        Count::Exact(value)
    }
}

fn variable_size(value: u32) -> Size {
    if value == VARIABLE {
        Size::Variable
    } else {
        Size::Exact(value)
    }
}

#[test]
fn table_has_one_entry_per_selector() {
    assert_eq!(TABLE.len(), SELECTOR_COUNT);
    assert_eq!(SELECTOR_COUNT, 51);
    for (index, entry) in TABLE.iter().enumerate() {
        assert_eq!(
            entry.selector as usize, index,
            "selector {index} out of order"
        );
        assert_eq!(lookup(entry.selector), Some(*entry));
    }
    assert_eq!(lookup(51), None);
    assert_eq!(lookup(u32::MAX), None);
}

#[test]
fn fixture_dispatch_matches_rust_table() {
    let rows = parse_regions(FIXTURE).dispatch;
    assert_eq!(rows.len(), SELECTOR_COUNT, "C++ registers 51 selectors");

    for (index, (row, entry)) in rows.iter().zip(TABLE.iter()).enumerate() {
        // Entry 37 is `{nullptr, ...}` in C++ because it is answered before the
        // table; the Rust table still records the selector and its sizes.
        let expected_name = if row.name == "nullptr" {
            "generationStatus"
        } else {
            row.name.as_str()
        };
        assert_eq!(entry.handler().name(), expected_name, "selector {index}");
        assert_eq!(
            entry.scalar_input,
            variable_count(row.scalars_in),
            "selector {index} scalars in"
        );
        assert_eq!(
            entry.structure_input,
            variable_size(row.struct_in),
            "selector {index} struct in"
        );
        assert_eq!(
            entry.scalar_output,
            variable_count(row.scalars_out),
            "selector {index} scalars out"
        );
        assert_eq!(
            entry.structure_output,
            variable_size(row.struct_out),
            "selector {index} struct out"
        );
    }
}

#[test]
fn every_handler_variant_is_registered() {
    // One variant per distinct C++ handler, plus GenerationStatus for the
    // `nullptr` slot. `Submit` is registered twice (selectors 5 and 6).
    let mut seen: Vec<&'static str> = TABLE.iter().map(|entry| entry.handler().name()).collect();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), 50, "50 distinct handlers");
    assert_eq!(
        TABLE
            .iter()
            .filter(|entry| entry.handler() == Handler::Submit)
            .count(),
        2
    );
}

#[test]
fn fixture_admin_allowlist_matches_table() {
    let allow = parse_regions(FIXTURE).admin;
    assert_eq!(allow, ADMIN_ALLOWLIST_CASES.to_vec());
    // Selector 37 is effectively available to normal clients because it is
    // answered before the gate; it is not in the C++ case list.
    assert!(!ADMIN_ALLOWLIST_CASES.contains(&37));
    let mut effective = ADMIN_ALLOWLIST_CASES.to_vec();
    effective.push(37);
    effective.sort_unstable();
    assert_eq!(effective, NON_ADMIN_ALLOWED.to_vec());

    for entry in TABLE.iter() {
        let allowed = NON_ADMIN_ALLOWED.contains(&entry.selector);
        let expected = if allowed {
            Access::Normal
        } else {
            Access::Administrator
        };
        assert_eq!(entry.access, expected, "selector {}", entry.selector);
    }
    assert_eq!(
        TABLE
            .iter()
            .filter(|entry| entry.access == Access::Administrator)
            .count(),
        33
    );
}

#[test]
fn fixture_generation_gate_matches_table() {
    let gated = parse_regions(FIXTURE).generation;
    assert_eq!(gated, GENERATION_GATED.to_vec());
    for entry in TABLE.iter() {
        assert_eq!(
            entry.generation_gate,
            GENERATION_GATED.contains(&entry.selector),
            "selector {}",
            entry.selector
        );
    }
    // Freeing, present-stop and memInfo stay available for cleanup.
    for selector in [23u32, 26, 28, 19] {
        assert!(!TABLE[selector as usize].generation_gate);
    }
}

#[test]
fn fixture_auto_channel_matches_table() {
    let auto = parse_regions(FIXTURE).auto_channel;
    assert_eq!(auto, AUTO_CHANNEL.to_vec());
    for entry in TABLE.iter() {
        assert_eq!(
            entry.auto_channel,
            AUTO_CHANNEL.contains(&entry.selector),
            "selector {}",
            entry.selector
        );
    }
}

#[test]
fn handler_admin_rechecks_are_the_source_ones() {
    let mut rechecks: Vec<u32> = TABLE
        .iter()
        .filter(|entry| entry.handler_admin_recheck)
        .map(|entry| entry.selector)
        .collect();
    rechecks.sort_unstable();
    assert_eq!(rechecks, vec![10, 41, 42, 43, 44, 49, 50]);
    // `rpc` repeats generationStatus() even though the dispatcher does not gate
    // it, because the handler calls it itself.
    assert!(TABLE[10].handler_generation_recheck);
    assert!(!TABLE[10].generation_gate);
    assert_eq!(
        TABLE
            .iter()
            .filter(|entry| entry.handler_generation_recheck)
            .count(),
        2 // 10 and the selector-37 query itself
    );
}

#[test]
fn dispatch_enum_has_one_variant_per_selector() {
    assert_eq!(Dispatch::ALL.len(), SELECTOR_COUNT);
    for (index, dispatch) in Dispatch::ALL.iter().enumerate() {
        assert_eq!(dispatch.selector() as usize, index);
        assert_eq!(Dispatch::from_selector(index as u32), Some(*dispatch));
        assert_eq!(TABLE[index].dispatch, *dispatch);
        assert_eq!(dispatch.handler(), TABLE[index].handler());
    }
    assert_eq!(Dispatch::from_selector(51), None);
    assert_eq!(Dispatch::from_selector(u32::MAX), None);

    // Selectors 5 and 6 share the C++ handler but are distinct variants.
    assert_ne!(Dispatch::SubmitGr, Dispatch::SubmitCe);
    assert_eq!(Dispatch::SubmitGr.handler(), Handler::Submit);
    assert_eq!(Dispatch::SubmitCe.handler(), Handler::Submit);
    assert_eq!(Dispatch::SubmitGr.selector(), 5);
    assert_eq!(Dispatch::SubmitCe.selector(), 6);
}

#[test]
#[ignore = "documentation helper: prints the selector table as markdown"]
fn dump_table_markdown() {
    let count = |c: Count| match c {
        Count::Exact(n) => n.to_string(),
        Count::Variable => "V".to_string(),
    };
    let size = |s: Size| match s {
        Size::Exact(n) => n.to_string(),
        Size::Variable => "V".to_string(),
    };
    println!(
        "| # | dispatch | handler | sIn | structIn | sOut | structOut | access | gen | auto |"
    );
    println!("|---|---|---|---|---|---|---|---|---|---|");
    for entry in TABLE.iter() {
        println!(
            "| {} | `{:?}` | `{}` | {} | {} | {} | {} | {} | {} | {} |",
            entry.selector,
            entry.dispatch,
            entry.handler().name(),
            count(entry.scalar_input),
            size(entry.structure_input),
            count(entry.scalar_output),
            size(entry.structure_output),
            if entry.access == Access::Administrator {
                "admin"
            } else {
                "normal"
            },
            if entry.generation_gate { "yes" } else { "-" },
            if entry.auto_channel { "yes" } else { "-" },
        );
    }
}

#[test]
fn live_source_matches_fixture_when_present() {
    let path =
        std::env::var("NVGSP_USERCLIENT_SOURCE").unwrap_or_else(|_| DEFAULT_SOURCE.to_string());
    let Ok(text) = std::fs::read_to_string(&path) else {
        // The export is not on this machine; the fixture remains the reference.
        return;
    };
    let text = text.replace("\r\n", "\n");
    let live = parse_regions(&text);
    let fixture = parse_regions(FIXTURE);
    assert_eq!(live.dispatch.len(), SELECTOR_COUNT, "live dispatch rows");
    assert_eq!(live.dispatch, fixture.dispatch, "dispatch table drifted");
    assert_eq!(live.admin, fixture.admin, "admin allowlist drifted");
    assert_eq!(
        live.generation, fixture.generation,
        "generation gate drifted"
    );
    assert_eq!(
        live.auto_channel, fixture.auto_channel,
        "auto-channel drifted"
    );
}
