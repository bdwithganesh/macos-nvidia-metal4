//! Target: `nvgsp-gsp` — control build/decode, msgq framing, registry and
//! diagnostic codecs.
//!
//! Fixtures are produced by the crate's own public builders
//! (`build_control`, `encode_control_reply`, `build_rpc_record`,
//! `MsgqV2Header::production`) so they cannot drift from the ABI.

use nv_fuzz_check as fz;
use nvgsp_gsp::abi::{ControlHeader615, GspQueueElementHeader, RpcMessageHeader};
use nvgsp_gsp::commands::{
    BoostSet, ConnectStateQuery, DpAuxParams, DpSetPower, PstateQuery, SmIssueRateQuery,
    decode_dp_aux_reply,
};
use nvgsp_gsp::control::{
    ExpectedControl, build_control, decode_control_reply, decode_control_reply_exact,
    encode_control_reply,
};
use nvgsp_gsp::diagnostic::{AllocHeader615, FreeParams615, diagnostic_request_615};
use nvgsp_gsp::msgq::{
    MsgqV2Header, StatusHeaderView, build_rpc_record, elements_for, parse_element, plan_enqueue,
    write_record,
};
use nvgsp_gsp::registry::{build_registry, encode_nvkv, parse_registry_number};

const CLIENT: u32 = 0xc0d0_0001;
const OBJECT: u32 = 0xc0d0_2080;
const COMMAND: u32 = 0x2080_2068;

fn valid_request() -> Vec<u8> {
    build_control(CLIENT, OBJECT, COMMAND, &[0u8; 4]).expect("control build")
}

fn valid_reply() -> Vec<u8> {
    let expected = ExpectedControl::for_params(CLIENT, OBJECT, COMMAND, &[0u8; 4]);
    encode_control_reply(expected, &[0u8; 4], 0, 0, 0, 0, 7).expect("control reply")
}

fn valid_rpc() -> Vec<u8> {
    build_rpc_record(76, &[0u8; 12], 0x8000_0001).expect("rpc record")
}

fn hammer_gsp(data: &[u8]) {
    // --- headers / element ------------------------------------------------
    let _ = ControlHeader615::parse(data);
    let _ = RpcMessageHeader::parse(data);
    let _ = GspQueueElementHeader::parse(data);
    let _ = MsgqV2Header::parse(data);
    let _ = parse_element(data);
    let _ = AllocHeader615::parse(data);
    let _ = FreeParams615::parse(data);

    // --- control replies ---------------------------------------------------
    let expected = ExpectedControl::for_params(CLIENT, OBJECT, COMMAND, &[]);
    let _ = decode_control_reply(data, expected);
    let _ = decode_control_reply_exact(data, expected);
    // A second expectation with a different params size reaches the length
    // cross-checks.
    let expected4 = ExpectedControl::for_params(CLIENT, OBJECT, COMMAND, &[0; 4]);
    let _ = decode_control_reply(data, expected4);
    let _ = decode_control_reply_exact(data, expected4);

    // --- command codecs ----------------------------------------------------
    let _ = PstateQuery::new().decode(data);
    let _ = BoostSet::to_max().decode_ack(data);
    let _ = ConnectStateQuery::new().decode(data);
    let _ = SmIssueRateQuery.decode(data);
    let _ = DpAuxParams::parse(data);
    if let Ok(reply) = decode_dp_aux_reply(data) {
        let _ = reply.bytes_done();
        let _ = reply.reply_code();
        let _ = reply.read_data(16);
        let _ = reply.data();
    }
    if let Ok(params) = DpAuxParams::parse(data) {
        let _ = params.to_bytes();
        let _ = DpSetPower::on().params();
    }

    // --- msgq --------------------------------------------------------------
    let _ = elements_for(data.len());
    if let Ok(header) = MsgqV2Header::parse(data) {
        let _ = header.is_published();
        let mut out = [0u8; 32];
        let _ = header.write_into(&mut out);
        let view = StatusHeaderView::from_v2(
            &header,
            data.first().copied().unwrap_or(0) as u32,
            data.get(1).copied().unwrap_or(0) as u32,
        );
        let _ = view.is_linked();
    }
    let word = |offset: usize| fz::peek_u32(data, offset).unwrap_or(0);
    let _ = plan_enqueue(word(0), word(4), data.len());
    if let Ok(plan) = plan_enqueue(word(0), word(4), data.len()) {
        let mut queue = vec![0u8; 0x4_0000];
        let record = vec![0u8; plan.elements as usize * 4096];
        let _ = write_record(&mut queue, plan, &record);
        let _ = write_record(&mut queue, plan, data);
        let _ = plan.slot(plan.elements);
    }

    // --- registry ----------------------------------------------------------
    let _ = build_registry(data, data.len().min(4096));
    let _ = build_registry(data, 8);
    let _ = encode_nvkv(data, data.len().min(4096));
    let _ = parse_registry_number(data);

    // --- diagnostics -------------------------------------------------------
    let _ = diagnostic_request_615(word(0), data, &[]);
    let _ = diagnostic_request_615(word(0), data, data);
    if let Ok(header) = AllocHeader615::parse(data) {
        let _ = header.encode(data);
    }
    if let Ok(params) = FreeParams615::parse(data) {
        let mut out = [0u8; 16];
        let _ = params.write_into(&mut out);
    }
}

/// A syntactically plausible status record: element + RPC + control headers
/// with random, often oversized, length fields. This reaches the length
/// cross-checks that raw bytes almost never reach.
fn reply_case(rng: &mut fz::Rng) -> Vec<u8> {
    let params = rng.below(48);
    let mut out = vec![0u8; 96 + params];
    // element header (24)
    fz::poke_u32(&mut out, 0, 0x4D43_5450);
    fz::poke_u32(
        &mut out,
        4,
        if rng.below(4) == 0 {
            rng.next_u32()
        } else {
            (72 + params) as u32
        },
    );
    fz::poke_u32(&mut out, 8, 0xC000_0001);
    fz::poke_u32(&mut out, 12, 0x7e | (0x10de << 8) | (0x25 << 24));
    fz::poke_u32(
        &mut out,
        16,
        if rng.below(4) == 0 {
            rng.next_u32()
        } else {
            (48 + params) as u32
        },
    );
    fz::poke_u32(&mut out, 20, 0);
    // rpc header (32) at 24
    fz::poke_u32(
        &mut out,
        24,
        if rng.below(4) == 0 {
            rng.next_u32()
        } else {
            0x0300_0000
        },
    );
    fz::poke_u32(&mut out, 28, 0x4350_5256);
    fz::poke_u32(
        &mut out,
        32,
        match rng.below(3) {
            0 => rng.next_u32(),
            1 => u32::MAX,
            _ => (48 + params) as u32,
        },
    );
    fz::poke_u32(&mut out, 36, 76);
    fz::poke_u32(&mut out, 40, rng.next_u32());
    fz::poke_u32(&mut out, 44, rng.next_u32());
    fz::poke_u32(&mut out, 48, rng.next_u32());
    fz::poke_u32(&mut out, 52, 0);
    // control header (40) at 56
    fz::poke_u32(
        &mut out,
        56,
        if rng.below(6) == 0 {
            rng.next_u32()
        } else {
            CLIENT
        },
    );
    fz::poke_u32(
        &mut out,
        60,
        if rng.below(6) == 0 {
            rng.next_u32()
        } else {
            OBJECT
        },
    );
    fz::poke_u32(
        &mut out,
        64,
        if rng.below(6) == 0 {
            rng.next_u32()
        } else {
            COMMAND
        },
    );
    fz::poke_u32(
        &mut out,
        68,
        if rng.below(8) == 0 { rng.next_u32() } else { 0 },
    );
    fz::poke_u32(&mut out, 72, params as u32);
    fz::poke_u32(
        &mut out,
        76,
        if rng.below(8) == 0 { rng.next_u32() } else { 0 },
    );
    fz::poke_u32(&mut out, 80, 0);
    fz::poke_u32(&mut out, 84, 0);
    fz::poke_u64(
        &mut out,
        88,
        if rng.below(8) == 0 { rng.next_u64() } else { 0 },
    );
    rng.fill(&mut out[96..]);
    out
}

/// Oversized multi-slot RPC payload: the slot count sits right at the
/// 16-element admission limit.
fn rpc_case(rng: &mut fz::Rng) -> Vec<u8> {
    let payload_len = match rng.below(6) {
        0 => 0,
        1 => 4096,
        2 => 4096 * 15,
        3 => 4096 * 16,
        4 => rng.below(70_000),
        _ => rng.below(128),
    };
    let mut payload = vec![0u8; payload_len];
    rng.fill(&mut payload);
    let function = match rng.below(4) {
        0 => 76,
        1 => 10,
        2 => 103,
        _ => rng.next_u32(),
    };
    let record = build_rpc_record(function, &payload, rng.next_u32());
    let mut out = record.unwrap_or_else(|_| vec![0u8; payload_len.min(4096)]);
    if rng.next_bool() && out.len() >= 24 {
        let at = rng.below(out.len() - 3);
        fz::poke_u32(
            &mut out,
            at,
            if rng.next_bool() {
                u32::MAX
            } else {
                rng.next_u32()
            },
        );
    }
    out
}

/// Registry spec text with malformed separators and oversized numbers.
fn registry_case(rng: &mut fz::Rng) -> (Vec<u8>, usize) {
    let mut spec = vec![0u8; rng.below(512)];
    rng.fill(&mut spec);
    // Sprinkle in the characters that drive the tokenizer.
    for _ in 0..rng.below(24) {
        if !spec.is_empty() {
            let at = rng.below(spec.len());
            spec[at] = *rng.pick(b"=; \t\n\0x0123456789abcdefABCDEF");
        }
    }
    let capacity = match rng.below(5) {
        0 => 0,
        1 => 8,
        2 => 32,
        3 => rng.below(4096),
        _ => rng.next_u32() as usize,
    };
    (spec, capacity)
}

#[test]
fn fuzz_nvgsp_gsp() {
    let request = valid_request();
    let reply = valid_reply();
    let rpc = valid_rpc();
    let expected = ExpectedControl::for_params(CLIENT, OBJECT, COMMAND, &[0u8; 4]);
    assert!(decode_control_reply(&reply, expected).is_ok());
    assert!(decode_control_reply_exact(&reply, expected).is_ok());
    assert!(parse_element(&rpc).is_ok());
    let mut header_bytes = [0u8; 32];
    MsgqV2Header::production()
        .write_into(&mut header_bytes)
        .unwrap();
    assert!(MsgqV2Header::parse(&header_bytes).unwrap().is_published());

    let mut run = fz::TargetRun::new("nvgsp_gsp");
    let config = fz::Config::from_env();

    // Exhaustive truncations / bit flips on the three builder fixtures.
    for cut in 0..=request.len() {
        let input = &request[..cut];
        run.check("truncate", None, input, "control request prefix", || {
            hammer_gsp(input);
        });
    }
    for cut in 0..=reply.len() {
        let input = &reply[..cut];
        run.check("truncate", None, input, "control reply prefix", || {
            hammer_gsp(input);
        });
    }
    for cut in 0..=rpc.len() {
        let input = &rpc[..cut];
        run.check("truncate", None, input, "rpc record prefix", || {
            hammer_gsp(input);
        });
    }
    for bit in 0..reply.len() * 8 {
        let input = fz::bit_flip(&reply, bit);
        run.check("bitflip", None, &input, "control reply bit", || {
            hammer_gsp(&input);
        });
    }
    for bit in 0..rpc.len() * 8 {
        let input = fz::bit_flip(&rpc, bit);
        run.check("bitflip", None, &input, "rpc record bit", || {
            hammer_gsp(&input);
        });
    }

    for iteration in config.iterations() {
        let mut rng = fz::case_rng(config.seed, iteration);
        match iteration % 5 {
            0 => {
                let input = fz::random_bytes_skewed(&mut rng, 4096);
                run.check("random", Some(iteration), &input, "raw bytes", || {
                    hammer_gsp(&input);
                });
            }
            1 => {
                let base = if rng.next_bool() { &reply } else { &rpc };
                let input = fz::mutate(&mut rng, base);
                run.check("mutate", Some(iteration), &input, "reply/rpc", || {
                    hammer_gsp(&input);
                });
            }
            2 => {
                let input = reply_case(&mut rng);
                run.check(
                    "oversized",
                    Some(iteration),
                    &input,
                    "reply lengths",
                    || {
                        hammer_gsp(&input);
                    },
                );
            }
            3 => {
                let input = rpc_case(&mut rng);
                run.check(
                    "oversized",
                    Some(iteration),
                    &input,
                    "rpc slot count",
                    || {
                        hammer_gsp(&input);
                    },
                );
            }
            _ => {
                let (spec, capacity) = registry_case(&mut rng);
                let note = format!("capacity={capacity}");
                run.check("oversized", Some(iteration), &spec, &note, || {
                    let _ = build_registry(&spec, capacity);
                    let _ = encode_nvkv(&spec, capacity);
                    let _ = parse_registry_number(&spec);
                });
            }
        }
    }

    run.finish();
}
