//! Input parsing: environment flags, NVRAM receipts and the feature profile.
//!
//! These are the only places the C code looks at the outside world
//! (`NVMTL4.m:66-98`, `NVMTLDevice.m:6167-6175, 6275-6285, 8720`), so they are
//! modelled as pure functions with the same edge cases.

use nvmtl_caps::{
    DEFAULT_FEATURE_PROFILE, ENV_FEATURE_PROFILE, ENV_MESH, ENV_METAL3, ENV_METAL4,
    ENV_METAL4_FAMILY, ENV_OPENGL, ENV_UNIFIED, MeshOptIn, NvramReceipts, PARAVIRT_FEATURE_PROFILE,
    PerProcessFlags, RECEIPT_FILE_DIR, RECEIPT_METAL3, RECEIPT_METAL4, ReceiptState, env_flag,
    parse_feature_profile, receipt_file_honored,
};

#[test]
fn names_match_the_driver_strings() {
    assert_eq!(ENV_METAL3, "NVMTL_METAL3");
    assert_eq!(ENV_METAL4, "NVMTL_METAL4");
    assert_eq!(ENV_METAL4_FAMILY, "NVMTL_METAL4_FAMILY");
    assert_eq!(ENV_MESH, "NVMTL_MESH");
    assert_eq!(ENV_UNIFIED, "NVMTL_UNIFIED");
    assert_eq!(ENV_OPENGL, "NVMTL_OPENGL");
    assert_eq!(ENV_FEATURE_PROFILE, "NVMTL_FEATURE_PROFILE");
    assert_eq!(RECEIPT_METAL3, "nvmtl-metal3");
    assert_eq!(RECEIPT_METAL4, "nvmtl-metal4");
    assert_eq!(RECEIPT_FILE_DIR, "/Library/Preferences");
}

#[test]
fn env_flag_matches_nv_m4_env_flag() {
    assert!(!env_flag(None));
    assert!(!env_flag(Some("")));
    assert!(!env_flag(Some("0")));
    assert!(!env_flag(Some("00")));
    assert!(!env_flag(Some("01")));
    assert!(!env_flag(Some("0x1")));
    assert!(env_flag(Some("1")));
    assert!(env_flag(Some("10")));
    assert!(env_flag(Some("true")));
    assert!(env_flag(Some(" 1")));
    assert!(env_flag(Some("yes")));
}

#[test]
fn receipt_state_matches_the_nvram_reader() {
    assert_eq!(ReceiptState::default(), ReceiptState::Absent);
    assert_eq!(ReceiptState::from_bytes(None), ReceiptState::Absent);
    assert_eq!(ReceiptState::from_bytes(Some(b"")), ReceiptState::Off);
    assert_eq!(ReceiptState::from_bytes(Some(b"0")), ReceiptState::Off);
    assert_eq!(ReceiptState::from_bytes(Some(b"1")), ReceiptState::On);
    assert_eq!(ReceiptState::from_bytes(Some(b"10")), ReceiptState::On);
    assert_eq!(ReceiptState::from_bytes(Some(b"\x01")), ReceiptState::Off);

    assert_eq!(ReceiptState::from_string(None), ReceiptState::Absent);
    assert_eq!(ReceiptState::from_string(Some("")), ReceiptState::Off);
    assert_eq!(ReceiptState::from_string(Some("0")), ReceiptState::Off);
    assert_eq!(ReceiptState::from_string(Some("1")), ReceiptState::On);
    assert_eq!(ReceiptState::from_string(Some("yes")), ReceiptState::Off);

    assert!(ReceiptState::On.is_on());
    assert!(ReceiptState::On.is_present());
    assert!(!ReceiptState::Off.is_on());
    assert!(ReceiptState::Off.is_present());
    assert!(!ReceiptState::Absent.is_on());
    assert!(!ReceiptState::Absent.is_present());

    assert_eq!(NvramReceipts::default(), NvramReceipts::NONE);
    assert!(NvramReceipts::ALL_ON.metal3.is_on());
    assert!(NvramReceipts::ALL_ON.metal4.is_on());
}

#[test]
fn receipt_file_fallback_needs_root_owned_regular_non_writable() {
    assert!(receipt_file_honored(true, 0, 0o644));
    assert!(receipt_file_honored(true, 0, 0o600));
    assert!(receipt_file_honored(true, 0, 0o444));
    assert!(!receipt_file_honored(false, 0, 0o644), "not a regular file");
    assert!(
        !receipt_file_honored(true, 501, 0o644),
        "must be root-owned"
    );
    assert!(!receipt_file_honored(true, 0, 0o664), "group-writable");
    assert!(!receipt_file_honored(true, 0, 0o646), "other-writable");
    assert!(!receipt_file_honored(true, 0, 0o666), "world-writable");
}

#[test]
fn feature_profile_parser_matches_strtoul_base_zero() {
    assert_eq!(parse_feature_profile(None), 0);
    assert_eq!(parse_feature_profile(Some("")), 0);
    assert_eq!(parse_feature_profile(Some("abc")), 0);
    assert_eq!(parse_feature_profile(Some("0x")), 0);
    assert_eq!(parse_feature_profile(Some("0")), 0);
    assert_eq!(parse_feature_profile(Some("08")), 0, "octal stops at 8");
    assert_eq!(parse_feature_profile(Some("0x2710")), 0x2710);
    assert_eq!(parse_feature_profile(Some("0X2711")), 0x2711);
    assert_eq!(
        parse_feature_profile(Some("0x2710")),
        PARAVIRT_FEATURE_PROFILE
    );
    assert_eq!(parse_feature_profile(Some("10000")), 0x2710);
    assert_eq!(parse_feature_profile(Some(" 0x2710")), 0x2710);
    assert_eq!(parse_feature_profile(Some("0x2711x")), 0x2711);
    // Decimal, not hex: the driver would see 2710, not 0x2710.
    assert_eq!(parse_feature_profile(Some("2710")), 2710);
    assert_ne!(
        parse_feature_profile(Some("2710")),
        PARAVIRT_FEATURE_PROFILE
    );
    assert_eq!(
        parse_feature_profile(Some("0x2711")),
        DEFAULT_FEATURE_PROFILE
    );
}

#[test]
fn mesh_gate_uses_strcmp_not_the_first_byte_rule() {
    assert_eq!(MeshOptIn::parse(None), MeshOptIn::Default);
    assert_eq!(MeshOptIn::parse(Some("0")), MeshOptIn::ForceOff);
    assert_eq!(MeshOptIn::parse(Some("1")), MeshOptIn::ForceOn);
    assert_eq!(MeshOptIn::parse(Some("")), MeshOptIn::ForceOn);
    assert_eq!(MeshOptIn::parse(Some("00")), MeshOptIn::ForceOn);
    assert_eq!(MeshOptIn::parse(Some("false")), MeshOptIn::ForceOn);
}

#[test]
fn per_process_flags_come_from_the_documented_variables() {
    let flags = PerProcessFlags::from_lookup(|key| match key {
        "NVMTL_METAL3" => Some("1".to_string()),
        "NVMTL_METAL4" => Some("1".to_string()),
        "NVMTL_METAL4_FAMILY" => Some("0".to_string()),
        "NVMTL_MESH" => Some("0".to_string()),
        "NVMTL_UNIFIED" => Some("0".to_string()),
        "NVMTL_OPENGL" => Some("0".to_string()),
        "NVMTL_FEATURE_PROFILE" => Some("0x2710".to_string()),
        _ => None,
    });
    assert!(flags.metal3);
    assert!(flags.metal4);
    assert!(!flags.metal4_family, "first byte '0' is off");
    assert_eq!(flags.mesh, MeshOptIn::ForceOff);
    assert!(flags.unified_memory, "presence of the variable is enough");
    assert!(!flags.opengl, "only the literal 0 disables OpenGL");
    assert_eq!(flags.feature_profile, PARAVIRT_FEATURE_PROFILE);
    assert!(flags.is_paravirt());

    let unset = PerProcessFlags::from_lookup(|_| None);
    assert_eq!(unset, PerProcessFlags::default());
    assert!(!unset.is_paravirt());
}
