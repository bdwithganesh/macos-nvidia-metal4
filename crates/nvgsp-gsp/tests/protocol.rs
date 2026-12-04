//! Round-trip, rejection, status, sequence and whitelist tests.
//!
//! Reply builders here use the public `encode_control_reply` helper, which
//! writes the same 24/32/40-byte layout as `decodeControlReply615`.

use nvgsp_gsp::abi::{
    ControlHeader615, LIFECYCLE_CLIENT_615, LIFECYCLE_DEVICE_615, LIFECYCLE_MEMORY_615,
    LIFECYCLE_SUBDEVICE_615, LIFECYCLE_VASPACE_615, RPC_FUNCTION_CONTROL, diagnostic_baseline_615,
    diagnostic_handle_615, rpc_late_match_615, rpc_reply_completed_615,
};
use nvgsp_gsp::abi::{MSGQ_MSG_COUNT, MSGQ_MSG_SIZE};
use nvgsp_gsp::commands::{
    BoostSet, ConnectStateQuery, DpAuxParams, DpSetPower, PstateQuery, SM_ISSUE_RATE_615,
    SmIssueRateQuery,
};
use nvgsp_gsp::control::{
    build_control, decode_control_reply, decode_control_reply_exact, encode_control_reply,
};
use nvgsp_gsp::deferred::{legacy_control_envelope, set_registry_rpc_73};
use nvgsp_gsp::diagnostic::{
    AllocHeader615, FreeParams615, diagnostic_function_allowed, diagnostic_request_615,
};
use nvgsp_gsp::error::{Error, Status};
use nvgsp_gsp::init_args::{
    GSP_LOGS, InitQueueResetState, LibosMemoryRegion, build_gsp_arguments, build_libos_regions,
    init_arg_id, init_queue_reset_state,
};
use nvgsp_gsp::msgq::{
    CommandQueue, MsgqV2Header, RpcSequencer, StatusHeaderView, build_rpc_record, elements_for,
    parse_element, plan_enqueue, publish_status_read, status_entry_offset, write_record,
};
use nvgsp_gsp::registry::{
    REGISTRY_TYPE_DWORD, REGISTRY_TYPE_STRING, build_registry, encode_nvkv, parse_registry_number,
};

fn ok_reply(exp: nvgsp_gsp::control::ExpectedControl, params: &[u8]) -> Vec<u8> {
    encode_control_reply(exp, params, 0, 0, 0, 0, 0x8000_0001).unwrap()
}

// ---------------------------------------------------------------------------
// Round-trip
// ---------------------------------------------------------------------------

#[test]
fn pstate_round_trip() {
    let query = PstateQuery::new();
    let reply = ok_reply(query.expected(), &0x1a_u32.to_le_bytes());
    assert_eq!(query.decode(&reply).unwrap(), 0x1a);
}

#[test]
fn boost_round_trip() {
    let boost = BoostSet::to_max();
    let reply = ok_reply(boost.expected(), &[0u8; 8]);
    boost.decode_ack(&reply).unwrap();
}

#[test]
fn connect_state_round_trip() {
    let query = ConnectStateQuery::new();
    let mut params = [0u8; 16];
    params[8..12].copy_from_slice(&0x200_u32.to_le_bytes());
    let reply = ok_reply(query.expected(), &params);
    assert_eq!(query.decode(&reply).unwrap(), 0x200);
}

#[test]
fn dp_aux_read_round_trip() {
    let params = DpAuxParams::read(0x200, 0x202, 2).unwrap();
    let mut echoed = params.to_bytes();
    echoed[20] = 0x11;
    echoed[21] = 0x22;
    echoed[36..40].copy_from_slice(&2_u32.to_le_bytes());
    let reply = ok_reply(params.expected(), &echoed);
    let parsed = nvgsp_gsp::commands::decode_dp_aux_reply(&reply).unwrap();
    assert_eq!(parsed.data()[0], 0x11);
    assert_eq!(parsed.data()[1], 0x22);
    assert_eq!(parsed.read_data(2).unwrap(), &[0x11, 0x22]);
    assert_eq!(parsed.bytes_done().unwrap(), 2);
    assert_eq!(parsed.reply_code().unwrap(), 0);
}

#[test]
fn dp_set_power_round_trip() {
    let power = DpSetPower::off();
    let reply = ok_reply(
        nvgsp_gsp::control::ExpectedControl {
            client: LIFECYCLE_CLIENT_615,
            object: nvgsp_gsp::abi::DISPLAY_COMMON_615,
            command: nvgsp_gsp::commands::DP_AUXCH_CTRL_615,
            params_bytes: 48,
        },
        &power.params(),
    );
    power.decode_ack(&reply).unwrap();
}

#[test]
fn dp_set_power_accepts_an_explicit_display() {
    let params = DpSetPower::with_display(true, 0x400).params();
    assert_eq!(u32::from_le_bytes(params[4..8].try_into().unwrap()), 0x400);
    assert_eq!(params[20], nvgsp_gsp::commands::DPCD_POWER_D0);
}

#[test]
fn control_payload_limit_is_the_3900_byte_transport_limit() {
    let max = nvgsp_gsp::control::MAX_CONTROL_PARAMS;
    assert_eq!(max, 3860);
    assert!(
        build_control(
            LIFECYCLE_CLIENT_615,
            LIFECYCLE_SUBDEVICE_615,
            0x2080_2068,
            &vec![0u8; max]
        )
        .is_ok()
    );
    assert_eq!(
        build_control(
            LIFECYCLE_CLIENT_615,
            LIFECYCLE_SUBDEVICE_615,
            0x2080_2068,
            &vec![0u8; max + 1]
        )
        .unwrap_err(),
        Error::ParamsTooLarge { max, got: max + 1 }
    );
}

#[test]
fn sm_issue_rate_round_trip() {
    let fields = [0u8, 1, 2, 3, 4, 5, 6, 7, 8];
    let mut params = [0u8; 32];
    params[16..25].copy_from_slice(&fields);
    let reply = ok_reply(SmIssueRateQuery.expected(), &params);
    let parsed = SmIssueRateQuery.decode(&reply).unwrap();
    assert_eq!(parsed.fields, fields);
    assert_eq!(parsed.field(0), Some(0));
    assert_eq!(parsed.rate(0), "full");
    assert_eq!(parsed.rate(1), "1/2");
    assert_eq!(parsed.rate(2), "undefined");
    assert_eq!(parsed.rate(8), "undefined");
    assert_eq!(nvgsp_gsp::commands::sm_issue_rate_name(2, 1), "reduced");
    assert_eq!(nvgsp_gsp::commands::sm_issue_rate_name(0, 6), "1/64");
    assert_eq!(
        parsed.describe(),
        "imla0=0,fmla16=1,dp=2,fmla32=3,ffma=4,imla1=5,imla2=6,imla3=7,imla4=8"
    );
}

// ---------------------------------------------------------------------------
// Reply rejection
// ---------------------------------------------------------------------------

#[test]
fn wrong_client_is_rejected() {
    let exp = PstateQuery::new().expected();
    let reply = ok_reply(exp, &[0u8; 4]);
    let wrong = nvgsp_gsp::control::ExpectedControl {
        client: LIFECYCLE_DEVICE_615,
        ..exp
    };
    assert_eq!(
        decode_control_reply(&reply, wrong).unwrap_err(),
        Error::Mismatch {
            field: "control.client",
            expected: LIFECYCLE_DEVICE_615,
            got: LIFECYCLE_CLIENT_615,
        }
    );
}

#[test]
fn wrong_object_is_rejected() {
    let exp = PstateQuery::new().expected();
    let reply = ok_reply(exp, &[0u8; 4]);
    let wrong = nvgsp_gsp::control::ExpectedControl {
        object: LIFECYCLE_DEVICE_615,
        ..exp
    };
    assert_eq!(
        decode_control_reply(&reply, wrong).unwrap_err(),
        Error::Mismatch {
            field: "control.object",
            expected: LIFECYCLE_DEVICE_615,
            got: LIFECYCLE_SUBDEVICE_615,
        }
    );
}

#[test]
fn wrong_command_is_rejected() {
    let exp = PstateQuery::new().expected();
    let reply = ok_reply(exp, &[0u8; 4]);
    let wrong = nvgsp_gsp::control::ExpectedControl {
        command: SM_ISSUE_RATE_615,
        ..exp
    };
    assert_eq!(
        decode_control_reply(&reply, wrong).unwrap_err(),
        Error::Mismatch {
            field: "control.command",
            expected: SM_ISSUE_RATE_615,
            got: nvgsp_gsp::commands::PERF_GET_CURRENT_PSTATE_615,
        }
    );
}

#[test]
fn wrong_params_size_is_rejected() {
    let exp = PstateQuery::new().expected();
    let reply = ok_reply(exp, &[0u8; 4]);
    let wrong = nvgsp_gsp::control::ExpectedControl {
        params_bytes: 8,
        ..exp
    };
    assert_eq!(
        decode_control_reply(&reply, wrong).unwrap_err(),
        Error::Mismatch {
            field: "control.paramsBytes",
            expected: 8,
            got: 4,
        }
    );
}

#[test]
fn wrong_rpc_function_is_rejected() {
    let exp = PstateQuery::new().expected();
    let mut reply = ok_reply(exp, &[0u8; 4]);
    reply[36..40].copy_from_slice(&77_u32.to_le_bytes());
    assert_eq!(
        decode_control_reply(&reply, exp).unwrap_err(),
        Error::Mismatch {
            field: "rpc.function",
            expected: RPC_FUNCTION_CONTROL,
            got: 77,
        }
    );
}

#[test]
fn bad_rpc_magic_is_rejected() {
    let exp = PstateQuery::new().expected();
    let mut reply = ok_reply(exp, &[0u8; 4]);
    reply[24..28].copy_from_slice(&0_u32.to_le_bytes());
    assert_eq!(
        decode_control_reply(&reply, exp).unwrap_err(),
        Error::BadMagic {
            field: "rpc.headerVersion",
            expected: nvgsp_gsp::abi::RPC_HEADER_VERSION,
            got: 0,
        }
    );
    let mut reply = ok_reply(exp, &[0u8; 4]);
    reply[28..32].copy_from_slice(&0_u32.to_le_bytes());
    assert_eq!(
        decode_control_reply(&reply, exp).unwrap_err(),
        Error::BadMagic {
            field: "rpc.signature",
            expected: nvgsp_gsp::abi::RPC_SIGNATURE,
            got: 0,
        }
    );
}

#[test]
fn bad_rpc_length_is_rejected() {
    let exp = PstateQuery::new().expected();
    let mut reply = ok_reply(exp, &[0u8; 4]);
    reply[32..36].copy_from_slice(&0xffff_u32.to_le_bytes());
    assert_eq!(
        decode_control_reply(&reply, exp).unwrap_err(),
        Error::BadLength {
            length: 0xffff,
            total: 100,
        }
    );
}

#[test]
fn non_zero_reserved_is_rejected() {
    let exp = PstateQuery::new().expected();
    let mut reply = ok_reply(exp, &[0u8; 4]);
    reply[88..96].copy_from_slice(&1_u64.to_le_bytes());
    assert_eq!(
        decode_control_reply(&reply, exp).unwrap_err(),
        Error::NonZeroReserved
    );
}

#[test]
fn short_reply_is_rejected() {
    let exp = PstateQuery::new().expected();
    let reply = ok_reply(exp, &[0u8; 4]);
    assert_eq!(
        decode_control_reply(&reply[..95], exp).unwrap_err(),
        Error::ShortBuffer { need: 96, got: 95 }
    );
    assert_eq!(
        decode_control_reply(&reply[..56], exp).unwrap_err(),
        Error::ShortBuffer { need: 96, got: 56 }
    );
}

#[test]
fn exact_length_is_enforced_by_native_decoders() {
    let exp = PstateQuery::new().expected();
    let reply = ok_reply(exp, &[0u8; 4]);
    assert_eq!(
        decode_control_reply_exact(&reply[..99], exp).unwrap_err(),
        Error::LengthMismatch {
            expected: 100,
            got: 99,
        }
    );
    let mut trailing = reply.clone();
    trailing.extend_from_slice(&[0u8; 4]);
    assert!(decode_control_reply(&trailing, exp).is_ok());
    assert_eq!(
        decode_control_reply_exact(&trailing, exp).unwrap_err(),
        Error::LengthMismatch {
            expected: 100,
            got: 104,
        }
    );
}

// ---------------------------------------------------------------------------
// Status propagation
// ---------------------------------------------------------------------------

#[test]
fn rpc_status_propagates() {
    let exp = PstateQuery::new().expected();
    let reply = encode_control_reply(exp, &[0u8; 4], 0x2a, 0, 0, 0, 0).unwrap();
    let decoded = decode_control_reply(&reply, exp).unwrap();
    assert!(!decoded.successful());
    assert_eq!(decoded.status().first(), 0x2a);
    assert_eq!(
        PstateQuery::new().decode(&reply).unwrap_err(),
        Error::Status(Status::new(0x2a, 0, 0, 0))
    );
}

#[test]
fn private_and_control_status_propagate_in_order() {
    let exp = PstateQuery::new().expected();
    let reply = encode_control_reply(exp, &[0u8; 4], 0, 0x33, 0x44, 0, 0).unwrap();
    let decoded = decode_control_reply(&reply, exp).unwrap();
    assert_eq!(decoded.status().first(), 0x33);
    let reply = encode_control_reply(exp, &[0u8; 4], 0, 0, 0x44, 0, 0).unwrap();
    let decoded = decode_control_reply(&reply, exp).unwrap();
    assert_eq!(decoded.status().first(), 0x44);
    assert_eq!(
        PstateQuery::new().decode(&reply).unwrap_err(),
        Error::Status(Status::new(0, 0, 0x44, 0))
    );
}

#[test]
fn rpc_flags_fail_without_a_numeric_status() {
    let exp = PstateQuery::new().expected();
    let reply = encode_control_reply(exp, &[0u8; 4], 0, 0, 0, 1, 0).unwrap();
    let decoded = decode_control_reply(&reply, exp).unwrap();
    assert!(!decoded.successful());
    assert_eq!(decoded.status().first(), 0);
    assert_eq!(
        PstateQuery::new().decode(&reply).unwrap_err(),
        Error::Status(Status::new(0, 0, 0, 1))
    );
}

#[test]
fn sm_issue_rate_rejects_status_and_flags() {
    let exp = SmIssueRateQuery.expected();
    let reply = encode_control_reply(exp, &[0u8; 32], 0x2a, 0, 0, 0, 0).unwrap();
    assert_eq!(
        SmIssueRateQuery.decode(&reply).unwrap_err(),
        Error::Status(Status::new(0x2a, 0, 0, 0))
    );
    let reply = encode_control_reply(exp, &[0u8; 32], 0, 0, 0, 1, 0).unwrap();
    assert_eq!(
        SmIssueRateQuery.decode(&reply).unwrap_err(),
        Error::Status(Status::new(0, 0, 0, 1))
    );
}

#[test]
fn status_success_predicate() {
    assert!(Status::new(0, 0, 0, 0).is_success());
    assert!(!Status::new(1, 0, 0, 0).is_success());
    assert!(!Status::new(0, 0, 0, 1).is_success());
    assert_eq!(Status::new(0x2a, 0x33, 0x44, 0).first(), 0x2a);
    assert_eq!(Status::new(0, 0x33, 0x44, 0).first(), 0x33);
    assert_eq!(Status::new(0, 0, 0x44, 0).first(), 0x44);
}

// ---------------------------------------------------------------------------
// msgq v2 framing and wrap rules
// ---------------------------------------------------------------------------

#[test]
fn element_counts_match_geometry() {
    assert_eq!(elements_for(4096).unwrap(), 1);
    assert_eq!(elements_for(4097).unwrap(), 2);
    assert_eq!(elements_for(65536).unwrap(), 16);
    assert!(elements_for(0).is_err());
    assert!(elements_for(65537).is_err());
}

#[test]
fn one_slot_must_stay_free() {
    assert!(plan_enqueue(0, 0, 4096).is_ok());
    assert!(plan_enqueue(61, 0, 4096).is_ok());
    assert_eq!(
        plan_enqueue(62, 0, 4096).unwrap_err(),
        Error::QueueFull {
            used: 62,
            elements: 1,
        }
    );
    assert_eq!(
        plan_enqueue(63, 0, 4096).unwrap_err(),
        Error::QueueFull {
            used: 63,
            elements: 1,
        }
    );
    // A tail ahead of the producer is refused by the same rule.
    assert!(plan_enqueue(1, 5, 4096).is_err());
}

#[test]
fn producer_wraps_slots_not_counters() {
    let plan = plan_enqueue(62, 61, 2 * 4096).unwrap();
    assert_eq!(plan.first_slot, 62);
    assert_eq!(plan.slot(0), 62);
    assert_eq!(plan.slot(1), 0);
    assert_eq!(plan.write_after, 64);
    assert_eq!(plan.write_after % MSGQ_MSG_COUNT, 1);
}

#[test]
fn record_copies_across_the_wrap() {
    let mut queue = vec![0u8; nvgsp_gsp::abi::GSP_QUEUE_BYTES as usize];
    let plan = plan_enqueue(62, 61, 2 * MSGQ_MSG_SIZE as usize).unwrap();
    let mut record = vec![0u8; 2 * MSGQ_MSG_SIZE as usize];
    record[0] = 0xaa;
    record[MSGQ_MSG_SIZE as usize] = 0xbb;
    write_record(&mut queue, plan, &record).unwrap();
    let slot_62 = MSGQ_MSG_SIZE as usize + 62 * MSGQ_MSG_SIZE as usize;
    let slot_0 = MSGQ_MSG_SIZE as usize;
    assert_eq!(queue[slot_62], 0xaa);
    assert_eq!(queue[slot_0], 0xbb);
    assert_eq!(
        queue[MSGQ_MSG_SIZE as usize + 61 * MSGQ_MSG_SIZE as usize],
        0
    );
}

#[test]
fn command_queue_restores_initial_pointer() {
    let mut queue = CommandQueue::new(3);
    assert_eq!(queue.write_ptr(), 3);
    let plan = queue.plan(0, 4096).unwrap();
    queue.commit(plan);
    assert_eq!(queue.write_ptr(), 4);
    queue.restore();
    assert_eq!(queue.write_ptr(), 3);
    assert_eq!(queue.initial(), 3);
}

#[test]
fn status_read_pointer_wraps_monotonically() {
    assert_eq!(publish_status_read(0, 0).unwrap(), (0, 0));
    assert_eq!(publish_status_read(0, 1).unwrap(), (1, 1));
    assert_eq!(publish_status_read(63, 1).unwrap(), (1, 64));
    assert_eq!(publish_status_read(63, 0).unwrap(), (0, 63));
    assert!(publish_status_read(0, 63).is_err());
}

#[test]
fn status_header_view_links_only_with_exact_geometry() {
    let v2 = MsgqV2Header::production();
    let view = StatusHeaderView::from_v2(&v2, 64, 63);
    assert_eq!(view.write_ptr, 1);
    assert_eq!(view.read_ptr, 0);
    assert!(view.is_linked());
    let bad = StatusHeaderView {
        read_ptr: 63,
        ..view
    };
    assert!(!bad.is_linked());
    let bad = StatusHeaderView {
        msg_count: 64,
        ..view
    };
    assert!(!bad.is_linked());
}

#[test]
fn msgq_header_round_trip_and_validation() {
    let header = MsgqV2Header::production();
    let mut bytes = [0u8; 32];
    header.write_into(&mut bytes).unwrap();
    assert_eq!(MsgqV2Header::parse(&bytes).unwrap(), header);
    assert!(header.is_published());
    let bad = MsgqV2Header {
        msg_count: 62,
        ..header
    };
    assert!(!bad.is_published());
}

#[test]
fn multi_slot_record_headers_are_consistent() {
    let payload = vec![0u8; 5000];
    let record = build_rpc_record(76, &payload, 0x8000_0002).unwrap();
    assert_eq!(record.len(), 2 * MSGQ_MSG_SIZE as usize);
    let element = parse_element(&record).unwrap();
    assert_eq!(element.mctp_payload_size, 24 + 32 + 5000);
    assert_eq!(element.nvdm_payload_size, 32 + 5000);
    assert_eq!(element.reserved, 0);
    let rpc = nvgsp_gsp::abi::RpcMessageHeader::parse(&record[24..56]).unwrap();
    assert_eq!(rpc.length, 32 + 5000);
    assert_eq!(rpc.result, 0xffff_ffff);
    assert_eq!(rpc.private_result, 0xffff_ffff);
    assert_eq!(rpc.sequence, 0x8000_0002);
}

#[test]
fn rpc_record_limit_is_sixteen_slots() {
    assert!(build_rpc_record(76, &vec![0u8; 65480], 0).is_ok());
    assert!(build_rpc_record(76, &vec![0u8; 65481], 0).is_err());
}

#[test]
fn status_entry_offset_matches_shared_layout() {
    assert_eq!(status_entry_offset(0), 0x42000);
    assert_eq!(status_entry_offset(1), 0x42000 + 4096);
}

#[test]
fn sequence_generator_wraps_without_zero() {
    let mut sequencer = RpcSequencer::new();
    assert_eq!(sequencer.next_sequence(), 0x8000_0001);
    sequencer.set_counter(0x7fff_fffe);
    assert_eq!(sequencer.next_sequence(), 0xffff_ffff);
    assert_eq!(sequencer.next_sequence(), 0x8000_0000);
    assert_eq!(sequencer.next_sequence(), 0x8000_0001);
    assert_ne!(sequencer.next_sequence(), 0);
}

#[test]
fn reply_completion_predicates() {
    assert!(rpc_reply_completed_615(false, 56, 7, 7));
    assert!(!rpc_reply_completed_615(false, 55, 7, 7));
    assert!(!rpc_reply_completed_615(false, 56, 6, 7));
    assert!(!rpc_reply_completed_615(true, 96, 7, 7));
    assert!(rpc_late_match_615(
        true,
        76,
        0x8000_0001,
        76,
        0x8000_0001,
        3,
        3
    ));
    assert!(!rpc_late_match_615(true, 76, 0, 76, 0x8000_0001, 3, 3));
    assert!(!rpc_late_match_615(
        false,
        76,
        0x8000_0001,
        76,
        0x8000_0001,
        3,
        3
    ));
    assert!(!rpc_late_match_615(
        true,
        76,
        0x8000_0001,
        76,
        0x8000_0001,
        2,
        3
    ));
}

// ---------------------------------------------------------------------------
// Diagnostic whitelist
// ---------------------------------------------------------------------------

fn control_payload(client: u32, object: u32, command: u32, params: &[u8]) -> Vec<u8> {
    let header = ControlHeader615::request(client, object, command, params.len() as u32);
    let mut out = vec![0u8; 40 + params.len()];
    header.write_into(&mut out).unwrap();
    out[40..].copy_from_slice(params);
    out
}

fn alloc_payload(object: u32, object_class: u32) -> Vec<u8> {
    let header = AllocHeader615 {
        client: LIFECYCLE_CLIENT_615,
        parent: LIFECYCLE_DEVICE_615,
        object,
        object_class,
        status: 0,
        params_bytes: 0,
        flags: 0,
        reserved: 0,
    };
    header.encode(&[]).unwrap()
}

#[test]
fn diagnostic_function_whitelist_is_exact() {
    assert!(diagnostic_function_allowed(10));
    assert!(diagnostic_function_allowed(76));
    assert!(diagnostic_function_allowed(103));
    assert!(!diagnostic_function_allowed(14));
    assert!(!diagnostic_function_allowed(15));
    assert!(!diagnostic_function_allowed(99));
}

#[test]
fn diagnostic_control_accepts_display_object() {
    let payload = control_payload(
        LIFECYCLE_CLIENT_615,
        nvgsp_gsp::abi::DISPLAY_COMMON_615,
        0x730108,
        &[0u8; 16],
    );
    assert!(diagnostic_request_615(76, &payload, &[]));
}

#[test]
fn diagnostic_control_rejects_bad_fields() {
    let mut payload = control_payload(
        LIFECYCLE_CLIENT_615,
        nvgsp_gsp::abi::DISPLAY_COMMON_615,
        0x730108,
        &[0u8; 16],
    );
    payload[0..4].copy_from_slice(&LIFECYCLE_DEVICE_615.to_le_bytes());
    assert!(!diagnostic_request_615(76, &payload, &[]));

    let mut payload = control_payload(
        LIFECYCLE_CLIENT_615,
        nvgsp_gsp::abi::DISPLAY_COMMON_615,
        0x730108,
        &[0u8; 16],
    );
    payload[12..16].copy_from_slice(&1_u32.to_le_bytes()); // status
    assert!(!diagnostic_request_615(76, &payload, &[]));

    let mut payload = control_payload(
        LIFECYCLE_CLIENT_615,
        nvgsp_gsp::abi::DISPLAY_COMMON_615,
        0x730108,
        &[0u8; 16],
    );
    payload[20..24].copy_from_slice(&1_u32.to_le_bytes()); // rpcFlags
    assert!(!diagnostic_request_615(76, &payload, &[]));

    let mut payload = control_payload(
        LIFECYCLE_CLIENT_615,
        nvgsp_gsp::abi::DISPLAY_COMMON_615,
        0x730108,
        &[0u8; 16],
    );
    payload[32..40].copy_from_slice(&1_u64.to_le_bytes()); // reserved
    assert!(!diagnostic_request_615(76, &payload, &[]));

    let mut payload = control_payload(
        LIFECYCLE_CLIENT_615,
        nvgsp_gsp::abi::DISPLAY_COMMON_615,
        0x730108,
        &[0u8; 16],
    );
    payload[8..12].copy_from_slice(&0_u32.to_le_bytes()); // command 0
    assert!(!diagnostic_request_615(76, &payload, &[]));
}

#[test]
fn diagnostic_control_rejects_oversize_payload() {
    assert!(!diagnostic_request_615(76, &vec![0u8; 3901], &[]));
}

#[test]
fn diagnostic_alloc_requires_listed_class() {
    let payload = alloc_payload(nvgsp_gsp::abi::DISPLAY_COMMON_615, 0x73);
    let classes = 0x73_u32.to_le_bytes();
    assert!(diagnostic_request_615(103, &payload, &classes));
    assert!(!diagnostic_request_615(103, &payload, &[]));
    let classes = 0x80_u32.to_le_bytes();
    assert!(!diagnostic_request_615(103, &payload, &classes));
    let classes = [0x73u8, 0x00, 0x00, 0x00, 0x80, 0x00, 0x00, 0x00];
    assert!(diagnostic_request_615(103, &payload, &classes));
    let classes = [0x73u8, 0x00];
    assert!(!diagnostic_request_615(103, &payload, &classes));
}

#[test]
fn diagnostic_alloc_rejects_baseline_object() {
    let payload = alloc_payload(LIFECYCLE_CLIENT_615, 0x00);
    let classes = 0_u32.to_le_bytes();
    assert!(!diagnostic_request_615(103, &payload, &classes));
}

#[test]
fn diagnostic_free_requires_diagnostic_object() {
    let free = FreeParams615 {
        client: LIFECYCLE_CLIENT_615,
        parent: 0,
        object: nvgsp_gsp::abi::DISPLAY_COMMON_615,
        status: 0,
    };
    let mut payload = vec![0u8; 16];
    free.write_into(&mut payload).unwrap();
    assert!(diagnostic_request_615(10, &payload, &[]));

    let baseline = FreeParams615 {
        object: LIFECYCLE_MEMORY_615,
        ..free
    };
    let mut payload = vec![0u8; 16];
    baseline.write_into(&mut payload).unwrap();
    assert!(!diagnostic_request_615(10, &payload, &[]));

    let with_parent = FreeParams615 { parent: 1, ..free };
    let mut payload = vec![0u8; 16];
    with_parent.write_into(&mut payload).unwrap();
    assert!(!diagnostic_request_615(10, &payload, &[]));

    assert!(!diagnostic_request_615(10, &[0u8; 15], &[]));
}

#[test]
fn diagnostic_handle_predicates() {
    assert!(diagnostic_handle_615(LIFECYCLE_CLIENT_615));
    assert!(diagnostic_handle_615(LIFECYCLE_DEVICE_615));
    assert!(diagnostic_handle_615(LIFECYCLE_SUBDEVICE_615));
    assert!(diagnostic_handle_615(LIFECYCLE_VASPACE_615));
    assert!(diagnostic_handle_615(LIFECYCLE_MEMORY_615));
    assert!(!diagnostic_handle_615(0x1234_5678));
    assert!(diagnostic_baseline_615(LIFECYCLE_MEMORY_615));
    assert!(!diagnostic_baseline_615(nvgsp_gsp::abi::DISPLAY_COMMON_615));
}

// ---------------------------------------------------------------------------
// Init arguments and init-queue reset
// ---------------------------------------------------------------------------

#[test]
fn init_arg_id_packs_eight_bytes() {
    assert_eq!(init_arg_id("LOGINIT"), 0x004c_4f47_494e_4954);
    assert_eq!(init_arg_id(""), 0);
    assert_eq!(init_arg_id("ABCDEFGHI"), 0x4142_4344_4546_4748);
    assert_eq!(init_arg_id("A\0B"), 0x41);
    assert_eq!(init_arg_id("RMARGS"), 0x0000_524d_4152_4753);
}

#[test]
fn libos_regions_match_log_table() {
    let addresses = [
        0x1000, 0x2000, 0x3000, 0x4000, 0x5000, 0x6000, 0x7000, 0x8000,
    ];
    let regions = build_libos_regions(&addresses, 0x9000);
    assert_eq!(regions.len(), 9 * 32);
    let first = LibosMemoryRegion::log("LOGINIT", 0x1000, 0x10000);
    assert_eq!(&regions[..32], &first.to_bytes());
    let last = LibosMemoryRegion::log("RMARGS", 0x9000, 4096);
    assert_eq!(&regions[256..288], &last.to_bytes());
    assert_eq!(GSP_LOGS[0].id, "LOGINIT");
    assert_eq!(GSP_LOGS[7].bytes, 0x1000);
}

#[test]
fn init_queue_reset_window() {
    assert_eq!(
        init_queue_reset_state(0, 100, 1, 0),
        InitQueueResetState::Parse
    );
    assert_eq!(
        init_queue_reset_state(10, 5, 1, 0),
        InitQueueResetState::AwaitProducer
    );
    assert_eq!(
        init_queue_reset_state(10, 10, 1, 0),
        InitQueueResetState::TimedOut
    );
    assert_eq!(
        init_queue_reset_state(10, 0, 0, 0),
        InitQueueResetState::Parse
    );
    assert_eq!(
        init_queue_reset_state(10, 0, 1, 1),
        InitQueueResetState::Parse
    );
}

#[test]
fn gsp_arguments_offsets_are_stable() {
    let args = build_gsp_arguments(0x1000, 0, 0, 0);
    let bytes = args.to_bytes().unwrap();
    assert_eq!(bytes.len(), 184);
    assert_eq!(&bytes[0..4], b"GSP ");
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 184);
    assert_eq!(u32::from_le_bytes(bytes[16..20].try_into().unwrap()), 0); // MQ flags
    assert_eq!(
        u64::from_le_bytes(bytes[24..32].try_into().unwrap()),
        0x1000
    );
    assert_eq!(
        u32::from_le_bytes(bytes[68..72].try_into().unwrap()),
        nvgsp_gsp::abi::GSP_QUEUE_PAGES
    );
    assert_eq!(u64::from_le_bytes(bytes[136..144].try_into().unwrap()), 0);
}

// ---------------------------------------------------------------------------
// Registry negatives
// ---------------------------------------------------------------------------

#[test]
fn registry_number_parser() {
    assert_eq!(parse_registry_number(b"123"), Some(123));
    assert_eq!(parse_registry_number(b"0x10"), Some(16));
    assert_eq!(parse_registry_number(b"0XfF"), Some(255));
    assert_eq!(parse_registry_number(b"0x"), None);
    assert_eq!(parse_registry_number(b"12a"), None);
    assert_eq!(parse_registry_number(b"4294967296"), None);
    assert_eq!(parse_registry_number(b""), None);
}

#[test]
fn registry_skips_malformed_items() {
    let table = build_registry(b"=x;k=;noeq; A = 1 ;B=0x2", 256).unwrap();
    assert_eq!(table.entries, 2);
    assert_eq!(table.bytes[8 + 4], REGISTRY_TYPE_DWORD);
    let text = String::from_utf8_lossy(&table.bytes);
    assert!(text.contains("A"));
    assert!(text.contains("B"));
    assert!(!text.contains("noeq"));
}

#[test]
fn registry_rejects_more_than_32_entries() {
    let mut spec = String::new();
    for i in 0..33 {
        spec.push_str(&format!("K{i}=1;"));
    }
    assert!(build_registry(spec.as_bytes(), 4096).is_err());
}

#[test]
fn registry_rejects_overflow() {
    assert!(build_registry(b"A=1", 8).is_err());
    assert!(build_registry(b"A=very-long-value", 16).is_err());
}

#[test]
fn registry_encodes_both_value_kinds() {
    let table = build_registry(b"Key=1;Name=abc;Hex=0x10", 512).unwrap();
    assert_eq!(table.bytes[8 + 4], REGISTRY_TYPE_DWORD);
    assert_eq!(table.bytes[8 + 16 + 4], REGISTRY_TYPE_STRING);
    assert_eq!(table.bytes[8 + 32 + 4], REGISTRY_TYPE_DWORD);
}

#[test]
fn nvkv_rejects_inconsistent_tables() {
    assert!(encode_nvkv(&[0u8; 4], 64).is_err());
    let mut table = build_registry(b"Key=1", 64).unwrap().bytes;
    table[4..8].copy_from_slice(&2_u32.to_le_bytes()); // count larger than size allows
    assert!(encode_nvkv(&table, 64).is_err());

    let mut table = build_registry(b"Key=1", 64).unwrap().bytes;
    table[8 + 4] = 9; // unknown type
    assert!(encode_nvkv(&table, 64).is_err());

    let mut table = build_registry(b"Name=abc", 64).unwrap().bytes;
    let last = table.len() - 1;
    table[last] = b'z'; // string terminator removed
    assert!(encode_nvkv(&table, 64).is_err());
}

#[test]
fn nvkv_rejects_small_capacity() {
    let table = build_registry(b"Key=1;Name=abc", 128).unwrap();
    assert!(encode_nvkv(&table.bytes, 8).is_err());
}

// ---------------------------------------------------------------------------
// Deferred paths
// ---------------------------------------------------------------------------

#[test]
fn deferred_paths_are_named() {
    assert!(matches!(
        set_registry_rpc_73(&[]),
        Err(Error::Unsupported(_))
    ));
    // The GMCAPI init envelope is provided by nvgsp-fw::build_gmc_init (typed
    // system info + registry) and is tested there; it is not a gsp stub.
    assert!(matches!(
        legacy_control_envelope(),
        Err(Error::Unsupported(_))
    ));
}
