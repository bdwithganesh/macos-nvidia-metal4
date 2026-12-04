//! Cache-key goldens, `.nak`/`.abi` validation and the reuse/manifest rules.
//! Every expected value below is either copied from the C or computed with
//! an independent SHA-256 (Python `hashlib`) from the exact C format string.

use nvmtl_core::cache::*;

fn stamp() -> CacheStamp {
    CacheStamp {
        size: 1234,
        mtime_sec: 1_700_000_000,
    }
}

fn nak(header: &[(usize, u32)], len: usize) -> Vec<u8> {
    let mut b = vec![0u8; len.max(64)];
    b[0..4].copy_from_slice(&NAK_MAGIC.to_le_bytes());
    for (i, v) in header {
        b[4 * i..4 * i + 4].copy_from_slice(&v.to_le_bytes());
    }
    b
}

#[test]
fn glsl_key_golden() {
    assert_eq!(NV_AIR_CACHE_SCHEMA, 4);
    assert_eq!(
        glsl_cache_key(stamp(), "kernel void k() {}"),
        "8fa0b0560129248ab88154e6de128f80"
    );
    assert_eq!(
        cache_file_name(&glsl_cache_key(stamp(), "kernel void k() {}")),
        "8fa0b0560129248ab88154e6de128f80.nak"
    );
}

#[test]
fn air_key_golden() {
    let extra = ["link=a@/x.air".to_string(), "fc=1".to_string()];
    assert_eq!(
        air_cache_key(stamp(), "lib.metallib", "kern", [8, 4, 1], &extra),
        "36f294428f2829c6f052784930a156db"
    );
    // An empty extra list leaves an empty field, hence the `||`.
    assert_eq!(
        air_cache_key(stamp(), "lib.metallib", "kern", [8, 4, 1], &[]),
        "c9dd6d31f930e32d2fd486cb52bc436d"
    );
}

#[test]
fn bundled_key_golden() {
    assert_eq!(
        bundled_cache_key("kernel void k() {}"),
        "a44357eb782ffe27d1a7e354fc01c7f1"
    );
}

#[test]
fn key_is_deterministic_and_field_sensitive() {
    let a = glsl_cache_key(stamp(), "kernel void k() {}");
    assert_eq!(a, glsl_cache_key(stamp(), "kernel void k() {}"));

    let mut s = stamp();
    s.size += 1;
    assert_ne!(a, glsl_cache_key(s, "kernel void k() {}"));
    let mut s = stamp();
    s.mtime_sec += 1;
    assert_ne!(a, glsl_cache_key(s, "kernel void k() {}"));
    assert_ne!(a, glsl_cache_key(stamp(), "kernel void k() { }"));

    let air = air_cache_key(stamp(), "lib.metallib", "kern", [8, 4, 1], &[]);
    assert_ne!(
        air,
        air_cache_key(stamp(), "lib.metallib", "kern", [8, 4, 2], &[])
    );
    assert_ne!(
        air,
        air_cache_key(stamp(), "other.metallib", "kern", [8, 4, 1], &[])
    );
}

#[test]
fn generated_keys_are_hex32() {
    for k in [
        glsl_cache_key(stamp(), "x"),
        bundled_cache_key("x"),
        air_cache_key(stamp(), "l", "f", [1, 1, 1], &[]),
    ] {
        assert!(is_hex_key(&k), "{k}");
        assert_eq!(k.len(), 32);
    }
    assert!(!is_hex_key("348D091726EF99808C2B915B7A77D644"));
    assert!(!is_hex_key("348d091726ef99808c2b915b7a77d64"));
}

#[test]
fn cache_path_rejects_traversal_and_separators() {
    let root = "/tmp/cache";
    assert_eq!(
        cache_path(root, "348d091726ef99808c2b915b7a77d644.nak").unwrap(),
        "/tmp/cache/348d091726ef99808c2b915b7a77d644.nak"
    );
    for bad in [
        "..",
        ".",
        "../evil.nak",
        "a/../b.nak",
        "/abs.nak",
        "sub/file.nak",
        "sub\\file.nak",
        "C:/x.nak",
        "c:x.nak",
        "",
        ".hidden",
        "has space.nak",
        "nul\u{0}byte",
    ] {
        assert!(cache_path(root, bad).is_err(), "accepted {bad:?}");
    }
    assert_eq!(
        cache_path("/tmp/cache/", "x.nak").unwrap(),
        "/tmp/cache/x.nak"
    );
}

#[test]
fn cache_directory_layout() {
    assert_eq!(
        user_cache_dir("/Users/apple"),
        "/Users/apple/Library/Caches/org.local.macosdevicelab.NVMTLDriver"
    );
    assert_eq!(
        fallback_cache_dir("/var/folders/T/"),
        "/var/folders/T/nvmtl-cache"
    );
    assert_eq!(fallback_cache_dir(""), "/tmp/nvmtl-cache");
    assert_eq!(cache_probe_name(42, "UUID"), ".probe.42.UUID");
    assert_eq!(CACHE_DIR_MODE, 0o700);
    assert_eq!(CACHE_PROBE_MODE, 0o600);
}

#[test]
fn safe_cache_file_requires_regular_and_owned() {
    assert!(safe_cache_file(true, true, 501, 501));
    assert!(!safe_cache_file(false, true, 501, 501));
    assert!(!safe_cache_file(true, false, 501, 501)); // symlink / directory
    assert!(!safe_cache_file(true, true, 0, 501)); // planted by another user
}

#[test]
fn nak_layout_boundaries() {
    assert!(!nak_layout_ok(63, 0, 0));
    assert!(nak_layout_ok(64, 0, 0));
    assert!(nak_layout_ok(64 + 10, 10, 0));
    assert!(!nak_layout_ok(64 + 10, 11, 0));
    assert!(nak_layout_ok(64 + 10, 0, 10));
    assert!(!nak_layout_ok(64 + 10, 0, 11));
    assert!(nak_layout_ok(64 + 10, 5, 5));
    assert!(!nak_layout_ok(64 + 10, 6, 5));
    // Subtraction-based: a huge code size cannot wrap.
    assert!(!nak_layout_ok(64, u64::MAX, 0));
    assert!(!nak_layout_ok(64, 0, u64::MAX));
}

#[test]
fn every_short_header_is_a_typed_rejection() {
    // The header words are read through a checked helper; no length below 64
    // reaches an index, and 64 zero bytes is `BadMagic`, not a panic.
    for len in 0..NAK_HEADER_BYTES {
        assert_eq!(
            NakHeader::parse(&vec![0u8; len], true),
            Err(CacheError::ShortNak { len })
        );
    }
    assert_eq!(
        NakHeader::parse(&[0u8; NAK_HEADER_BYTES], false),
        Err(CacheError::BadMagic { found: 0 })
    );
    assert!(!glsl_cache_reusable(true, &[0u8; NAK_HEADER_BYTES]));
}

#[test]
fn glsl_nak_header() {
    let b = nak(&[(1, 1024), (2, 32), (3, 8), (4, 16), (8, 2)], 64 + 1024);
    let h = NakHeader::parse(&b, true).unwrap();
    assert_eq!(h.code_bytes, 1024);
    assert_eq!(h.regs, 32);
    assert_eq!(h.slm, 8);
    assert_eq!(h.smem, 16);
    assert_eq!(h.barriers, 2);
    assert_eq!(h.sph_bytes, 0);
    assert!(!h.sample_shading);
    assert_eq!(h.payload_range(), (64, 1024));
}

#[test]
fn glsl_nak_rejects_bad_magic_short_and_unaligned() {
    let mut b = nak(&[(1, 64)], 128);
    b[0] = b'X';
    assert!(matches!(
        NakHeader::parse(&b, true),
        Err(CacheError::BadMagic { .. })
    ));

    assert!(matches!(
        NakHeader::parse(&[0u8; 63], true),
        Err(CacheError::ShortNak { len: 63 })
    ));

    let b = nak(&[(1, 65)], 200);
    assert!(matches!(
        NakHeader::parse(&b, true),
        Err(CacheError::UnalignedCode { bytes: 65 })
    ));
    // AIR does not require 4-byte code alignment.
    assert!(NakHeader::parse(&b, false).is_ok());

    let b = nak(&[(1, 1000)], 128);
    assert!(matches!(
        NakHeader::parse(&b, true),
        Err(CacheError::NakLayout { .. })
    ));
}

#[test]
fn air_nak_header_includes_sph() {
    // h[10] = 32 dwords = 128 bytes of SPH in front of 64 bytes of code.
    let b = nak(&[(1, 64), (9, 4), (10, 32), (11, 1)], 64 + 128 + 64);
    let h = NakHeader::parse(&b, false).unwrap();
    assert_eq!(h.sph_bytes, 128);
    assert!(h.sample_shading); // h[9] == 4 && h[11] != 0
    assert_eq!(h.payload_range(), (64, 192));

    let short = nak(&[(1, 65), (10, 32)], 64 + 128 + 64);
    assert!(matches!(
        NakHeader::parse(&short, false),
        Err(CacheError::NakLayout { .. })
    ));
    // Exactly one byte short.
    let exact = nak(&[(1, 64), (10, 32)], 64 + 128 + 64);
    assert!(NakHeader::parse(&exact, false).is_ok());
    let exact_short = &exact[..exact.len() - 1];
    assert!(NakHeader::parse(exact_short, false).is_err());
}

#[test]
fn reuse_rules() {
    let mut good = nak(&[(1, 64)], 128);
    assert!(glsl_cache_reusable(true, &good));
    assert!(!glsl_cache_reusable(false, &good));
    assert!(!glsl_cache_reusable(true, &good[..63]));
    good[0] = 0;
    assert!(!glsl_cache_reusable(true, &good));

    assert!(air_cache_reusable(false, true, true));
    assert!(!air_cache_reusable(true, true, true));
    assert!(!air_cache_reusable(false, false, true));
    assert!(!air_cache_reusable(false, true, false));
}

#[test]
fn publish_order_and_rename_tolerance() {
    assert_eq!(PUBLISH_ORDER, [".cdata", ".ts", ".abi", ""]);
    assert!(publish_rename_ok(None));
    assert!(publish_rename_ok(Some(ENOENT)));
    assert!(!publish_rename_ok(Some(13))); // EACCES
    assert_eq!(AIR_SIDECARS, [".cdata", ".ts", ".abi"]);
}

const ABI: &str = "nbuf 3
ntex 2
stage 1
io pos,uv
refl 1 2 3 4 5 6 7 8 9 10 11 12
reflm 1 2 3 4 5
refli 1 2 3 4 5 6
mesh 1 2 3 4 5 6 7 8 9
tess 2 3
nsamp 2
csamp s 0x3C00
csamp s 0x3800
cdata 128 64
rtread 256 f
";

#[test]
fn abi_record_full_fixture() {
    let r = AbiRecord::parse(ABI);
    assert_eq!(r.nbuf, 3);
    assert_eq!(r.ntex, 2);
    assert_eq!(r.stage, 1);
    assert_eq!(r.io.as_deref(), Some("pos,uv"));
    assert_eq!(r.refl.len(), 3);
    assert_eq!(r.refl[0], "refl 1 2 3 4 5 6 7 8 9 10 11 12");
    assert_eq!(r.refl[2], "refli 1 2 3 4 5 6");
    assert_eq!(r.mesh, Some([1, 2, 3, 4, 5, 6, 7, 8, 9]));
    assert_eq!((r.tess_domain, r.tess_cps), (2, 3));
    assert_eq!(r.nsamp, 2);
    assert_eq!(r.const_sampler_bits, vec![0x3C00, 0x3800]);
    assert_eq!(r.nconst_samp(), 2);
    assert_eq!(r.cdata_offset, 128);
    assert_eq!(r.cdata_bytes, 64);
    assert_eq!(r.cdata_dword(), 32);
    assert_eq!(r.rt_read_dword, 64);
    assert_eq!(r.rt_read_mask, 0xf);
}

#[test]
fn abi_parse_follows_nsstring_splitting() {
    // A double space makes the operand empty, so intValue is 0.
    let r = AbiRecord::parse("nbuf  3\n");
    assert_eq!(r.nbuf, 0);
    // A tab is not a separator: the line has one field and is ignored.
    let r = AbiRecord::parse("stage\t1\n");
    assert_eq!(r.stage, 0);
    // `io` takes everything after the third character.
    let r = AbiRecord::parse("io \n");
    assert_eq!(r.io.as_deref(), Some(""));
    // Short reflection lines are ignored by their field-count gates.
    let r = AbiRecord::parse("refl 1 2 3\nreflm 1 2 3 4\nrefli 1 2 3 4 5\n");
    assert!(r.refl.is_empty());
    let r = AbiRecord::parse("mesh 1 2 3\n");
    assert_eq!(r.mesh, None);
    let r = AbiRecord::parse("cdata 4\n");
    assert_eq!((r.cdata_offset, r.cdata_bytes), (0, 0));
}

#[test]
fn objc_value_parsers() {
    assert_eq!(objc_int_value("42"), 42);
    assert_eq!(objc_int_value("  -7x"), -7);
    assert_eq!(objc_int_value("0x10"), 0);
    assert_eq!(objc_int_value(""), 0);
    assert_eq!(objc_int_value("99999999999999"), i32::MAX);
    assert_eq!(strtoull_hex("0x3C00"), 0x3C00);
    assert_eq!(strtoull_hex("  ff"), 0xff);
    assert_eq!(strtoull_hex("12zz"), 0x12);
    assert_eq!(strtoull_hex("zz"), 0);
    assert_eq!(strtoull_hex("0xFFFFFFFFFFFFFFFF"), u64::MAX);
}

#[test]
fn cdata_length_gate() {
    let r = AbiRecord::parse("cdata 0 64\n");
    assert!(r.check_cdata_len(Some(64)).is_ok());
    assert!(r.check_cdata_len(Some(63)).is_err());
    assert!(r.check_cdata_len(None).is_err());
    let r = AbiRecord::parse("nbuf 1\n");
    assert!(r.check_cdata_len(None).is_ok());
}

#[test]
fn kernel_variants() {
    assert_eq!(kernel_variant_key(8, 4, 1), "8,4,1");
    assert!(!kernel_variant_needed(256, 1, 1));
    assert!(!kernel_variant_needed(0, 1, 1));
    assert!(!kernel_variant_needed(1, 1, 0));
    assert!(kernel_variant_needed(8, 4, 1));
    assert!(kernel_variant_needed(1024, 1, 1));
    assert!(!kernel_variant_needed(1025, 1, 1));
    assert!(!kernel_variant_needed(65536, 65536, 1));
}
