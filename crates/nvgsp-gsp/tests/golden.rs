//! Golden vectors generated from the C++ source of truth.
//!
//! Every hex string below is the output of
//! `crates/nvgsp-gsp/tests/oracle/golden_oracle.cpp`, compiled against the
//! real headers in `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVGspCore`.
//! The oracle prints one `HEX <name> <bytes>` line per vector; these values are
//! copied verbatim. Do not regenerate them from the Rust side.

use nvgsp_gsp::commands::{
    BoostSet, ConnectStateQuery, DpAuxParams, DpSetPower, PstateQuery, SmIssueRateQuery,
};
use nvgsp_gsp::init_args::{LibosMemoryRegion, build_gsp_arguments};
use nvgsp_gsp::msgq::{MsgqV2Header, build_rpc_record};
use nvgsp_gsp::registry::{build_registry, encode_nvkv};

fn h(hex: &str) -> Vec<u8> {
    let cleaned: String = hex.chars().filter(|c| !c.is_whitespace()).collect();
    assert_eq!(cleaned.len() % 2, 0, "odd hex string");
    (0..cleaned.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&cleaned[i..i + 2], 16).expect("hex byte"))
        .collect()
}

#[test]
fn pstate_request_matches_cpp() {
    assert_eq!(
        PstateQuery::new().build().unwrap(),
        h(
            "0100d0c08020d0c0682080200000000004000000000000000000000000000000000000000000000000000000"
        )
    );
}

#[test]
fn boost_2x_request_matches_cpp() {
    assert_eq!(
        BoostSet::to_max().build().unwrap(),
        h(
            "0100d0c08020d0c09a0a8020000000000800000000000000000000000000000000000000000000000200000003000000"
        )
    );
}

#[test]
fn boost_3x_request_matches_cpp() {
    assert_eq!(
        BoostSet::pinned().build().unwrap(),
        h(
            "0100d0c08020d0c09b0a80200000000008000000000000000000000000000000000000000000000003000000ffffffff"
        )
    );
}

#[test]
fn dp_aux_dpcd_read_matches_cpp() {
    assert_eq!(
        DpAuxParams::read(0x200, 0x202, 2).unwrap().build().unwrap(),
        h(
            "0100d0c07300d0c04113730000000000300000000000000000000000000000000000000000000000000000000002000000000000090000000202000000000000000000000000000000000000010000000000000000000000"
        )
    );
}

#[test]
fn dp_aux_i2c_read_matches_cpp() {
    assert_eq!(
        DpAuxParams::i2c_read(0x200, 0x50, 16)
            .unwrap()
            .build()
            .unwrap(),
        h(
            "0100d0c07300d0c041137300000000003000000000000000000000000000000000000000000000000000000000020000000000000500000050000000000000000000000000000000000000000f0000000000000000000000"
        )
    );
}

#[test]
fn dp_set_power_params_match_cpp() {
    assert_eq!(
        DpSetPower::on().params().to_vec(),
        h(
            "000000000002000000000000080000000006000001000000000000000000000000000000000000000000000000000000"
        )
    );
    assert_eq!(
        DpSetPower::off().params().to_vec(),
        h(
            "000000000002000000000000080000000006000002000000000000000000000000000000000000000000000000000000"
        )
    );
}

#[test]
fn connect_state_request_matches_cpp() {
    assert_eq!(
        ConnectStateQuery::new().build().unwrap(),
        h(
            "0100d0c07300d0c008017300000000001000000000000000000000000000000000000000000000000000000000000000007f000000000000"
        )
    );
}

#[test]
fn sm_issue_rate_request_matches_cpp() {
    assert_eq!(
        SmIssueRateQuery.build().unwrap(),
        h(
            "0100d0c08020d0c030128020000000002000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000"
        )
    );
}

#[test]
fn msgq_v2_header_matches_cpp() {
    let mut out = [0u8; 32];
    MsgqV2Header::production().write_into(&mut out).unwrap();
    assert_eq!(
        out.to_vec(),
        h("0200000000000400001000003f00000000100000000000000000000000000000")
    );
}

#[test]
fn queue_record_head_matches_cpp() {
    let payload: Vec<u8> = (0u8..48).collect();
    let record = build_rpc_record(76, &payload, 0x8000_0001).unwrap();
    assert_eq!(record.len(), 4096);
    assert_eq!(
        record[..96].to_vec(),
        h(
            "5054434d68000000010000c07ede102550000000000000000000000356525043500000004c000000ffffffffffffffff0100008000000000000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f2021222324252627"
        )
    );
    assert!(record[104..].iter().all(|b| *b == 0));
}

#[test]
fn gsp_arguments_matches_cpp() {
    let args = build_gsp_arguments(0x1234_5678_9ab0, 0xabc000, 0x123, 0xdead0000);
    assert_eq!(
        args.to_bytes().unwrap().to_vec(),
        h(
            "47535020b800000002000000000000000000000000000000b09a78563412000000100000000000000010040000000000180000000010000000000100040000000c00000081000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000adde00000000001000000000000000c0ab0000000000230100000000000000000000000000000000000000000000"
        )
    );
}

#[test]
fn libos_login_region_matches_cpp() {
    let region = LibosMemoryRegion::log("LOGINIT", 0x0112_2334_4000, 0x10000);
    assert_eq!(
        region.to_bytes().to_vec(),
        h("54494e49474f4c00004034231201000000000100000000000101000000000000")
    );
}

#[test]
fn registry_table_matches_cpp() {
    let table = build_registry(b"Key=1;Name=abc;Hex=0x10", 512).unwrap();
    assert_eq!(table.entries, 3);
    assert_eq!(
        table.bytes,
        h(
            "4900000003000000380000000100000001000000040000003c000000030000004100000004000000450000000100000010000000040000004b6579004e616d65006162630048657800"
        )
    );
}

#[test]
fn registry_nvkv_matches_cpp() {
    let table = build_registry(b"Key=1;Name=abc;Hex=0x10", 512).unwrap();
    assert_eq!(
        encode_nvkv(&table.bytes, 512).unwrap(),
        h(
            "70300030040000004b65790000000000713000000100000070300030050000004e616d650000000072300030040000006162630000000000703000300400000048657800000000007130000010000000"
        )
    );
}

#[test]
fn empty_registry_matches_cpp() {
    let table = build_registry(b"", 8).unwrap();
    assert_eq!(table.entries, 0);
    assert_eq!(table.bytes, h("0800000000000000"));
    assert!(encode_nvkv(&table.bytes, 64).unwrap().is_empty());
}
