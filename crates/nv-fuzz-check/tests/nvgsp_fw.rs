//! Target: `nvgsp-fw` — package/VBIOS/FWSEC/Booter/WPR/GMC parsers and
//! builders.
//!
//! Fixtures: the crate's own `tests/support/fixtures.rs` builders are compiled
//! in through `#[path]` (no copy), plus a full valid package assembled from the
//! crate's public `PackageHeader`/`PackageEntry` encoders.

#[path = "../../nvgsp-fw/tests/support/fixtures.rs"]
mod fixtures;

use nv_fuzz_check as fz;
use nvgsp_fw::booter::{FalconLayout, FirmwareWrapperHeader, HsHeaderV2, parse_booter_load};
use nvgsp_fw::fwsec::{DMEM_MAPPER_V3_BYTES, FalconDmemMapperV3, FwsecDescV3, parse_fwsec_v3};
use nvgsp_fw::gmc::{
    GmcHeader, GspQueueElementHeader, GspSystemInfoParameters, NvkvWriter, build_gmc_init,
    encode_registry, gmc_read32, hypervisor_type, parse_gmc_init_response, parse_gmc_mmu_notice615,
};
use nvgsp_fw::initargs::{GspArgumentsCached, build_gsp_arguments, init_arg_id};
use nvgsp_fw::initq::init_queue_reset_state;
use nvgsp_fw::package::{
    BOOT_DESCRIPTOR_BYTES, PACKAGE_ENTRIES, PACKAGE_ENTRY_BYTES, PACKAGE_HEADER_BYTES,
    PACKAGE_MAGIC, PACKAGE_VERSION, PackageEntry, PackageHeader,
};
use nvgsp_fw::parse_package as parse_package_top;
use nvgsp_fw::sequencer::{SequencerProgram, encode_message};
use nvgsp_fw::vbios::parse_vbios_fwsec;
use nvgsp_fw::wpr::{
    BootDma, BootUcodeDesc, FbLayout, WprMeta, ad103_heap_size, align_down, align_up,
    build_ad103_wpr_meta, fill_radix_tables, image_range, plan_ad103_fb_layout, radix_layout,
    valid_boot_ucode_desc,
};

fn poke16(bytes: &mut [u8], at: usize, value: u16) {
    if let Some(slot) = bytes.get_mut(at..at + 2) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
}

/// Assemble a complete, valid v2 package from the public encoders.
fn valid_package() -> Vec<u8> {
    let booter = fixtures::build_booter_load(0x400, 2, 0, 0, 0).bytes;
    let parts: [(&[u8], u32); 5] = [
        (&[0u8; 1 << 20], 1),
        (&[0xa5u8; 4096], 2),
        (&[0x5au8; 0x1000], 3),
        (&[0u8; BOOT_DESCRIPTOR_BYTES], 4),
        (&booter, 5),
    ];
    let ucodes = vec![0u8; 4096];
    let payload_start = PACKAGE_HEADER_BYTES + PACKAGE_ENTRIES as usize * PACKAGE_ENTRY_BYTES;
    let mut total = payload_start;
    for (bytes, _) in &parts {
        total += bytes.len();
        total = (total + 7) & !7;
    }
    total += ucodes.len();
    let mut out = vec![0u8; total];
    let header = PackageHeader {
        magic: PACKAGE_MAGIC,
        version: PACKAGE_VERSION,
        entry_count: PACKAGE_ENTRIES,
        total_bytes: total as u64,
        reserved: 0,
    };
    assert!(header.encode(&mut out[..PACKAGE_HEADER_BYTES]));
    let mut at = payload_start;
    let mut write_entry = |index: usize, kind: u32, bytes: &[u8], at: &mut usize| {
        let entry = PackageEntry {
            entry_type: kind,
            flags: 0,
            offset: *at as u64,
            size: bytes.len() as u64,
            reserved: 0,
        };
        assert!(entry.encode(&mut out[PACKAGE_HEADER_BYTES + index * PACKAGE_ENTRY_BYTES..]));
        out[*at..*at + bytes.len()].copy_from_slice(bytes);
        *at = (*at + bytes.len() + 7) & !7;
    };
    for (index, (bytes, kind)) in parts.iter().enumerate() {
        write_entry(index, *kind, bytes, &mut at);
    }
    write_entry(5, 6, &ucodes, &mut at);
    out
}

/// Assemble a valid GMC init response by patching the response flag into the
/// request record the builder emits.
fn valid_gmc_response() -> Vec<u8> {
    let system = GspSystemInfoParameters {
        bar0: 0x1000_0000,
        bar1: 0x2000_0000,
        bar2: 0x3000_0000,
        pci_device_id: 0x2704,
        hypervisor_type: 4,
        ..GspSystemInfoParameters::default()
    };
    let mut record = vec![0u8; 65536];
    let n = build_gmc_init(&mut record, &system, None).expect("gmc build");
    record.truncate(n as usize);
    let command = u32::from_le_bytes(record[24..28].try_into().unwrap());
    record[24..28].copy_from_slice(&(command | 0x0100_0000).to_le_bytes());
    assert!(parse_gmc_init_response(&record).is_ok());
    record
}

fn hammer_fw(data: &[u8]) {
    // --- top-level parsers -------------------------------------------------
    let _ = parse_package_top(data);
    let _ = parse_booter_load(data);
    let _ = parse_fwsec_v3(data, data);
    let _ = parse_fwsec_v3(data, &[]);
    let _ = parse_vbios_fwsec(data);
    let _ = parse_gmc_init_response(data);
    let _ = parse_gmc_mmu_notice615(data);

    // Split the input in half and use both halves as descriptor + image so the
    // FWSEC "descriptor too short / stored size mismatch" paths run too.
    if data.len() >= 2 {
        let mid = data.len() / 2;
        let _ = parse_fwsec_v3(&data[..mid], &data[mid..]);
    }

    // --- field decoders ----------------------------------------------------
    let _ = FirmwareWrapperHeader::decode(data);
    let _ = HsHeaderV2::decode(data);
    let _ = FalconLayout::decode(data);
    let _ = FwsecDescV3::decode(data);
    let _ = FalconDmemMapperV3::decode(data);
    let _ = GmcHeader::decode(data);
    let _ = GspQueueElementHeader::decode(data);
    let _ = BootUcodeDesc::decode(data);
    let _ = WprMeta::from_bytes(data);
    let _ = GspArgumentsCached::from_bytes(data);
    let _ = gmc_read32(data);

    // --- re-encoders / builders driven by the malformed bytes --------------
    if let Some(desc) = FwsecDescV3::decode(data) {
        let mut out = [0u8; 44];
        let _ = desc.encode(&mut out);
    }
    if let Some(mapper) = FalconDmemMapperV3::decode(data) {
        let mut out = [0u8; DMEM_MAPPER_V3_BYTES];
        let _ = mapper.encode(&mut out);
    }
    if let Some(header) = PackageHeader::decode(data) {
        let mut out = [0u8; PACKAGE_HEADER_BYTES];
        let _ = header.encode(&mut out);
    }
    if let Some(entry) = PackageEntry::decode(data) {
        let mut out = [0u8; PACKAGE_ENTRY_BYTES];
        let _ = entry.encode(&mut out);
    }
    if let Some(meta) = WprMeta::from_bytes(data) {
        let mut out = [0u8; 256];
        let _ = meta.write_to(&mut out);
    }
    if let Some(args) = GspArgumentsCached::from_bytes(data) {
        let mut out = [0u8; 184];
        let _ = args.write_to(&mut out);
    }
    if let Some(desc) = BootUcodeDesc::decode(data) {
        let mut out = [0u8; 84];
        let _ = desc.write_to(&mut out);
        let _ = valid_boot_ucode_desc(&desc, data.len() as u64);
    }

    // --- sequencer ---------------------------------------------------------
    if let Ok(program) = SequencerProgram::decode(data) {
        let _ = program.validate();
    }
    let mut seq_out = vec![0u8; data.len().min(4096)];
    let _ = encode_message(&mut seq_out, 4096, [0; 8], &[0, 1, 2, 3]);
    if let Ok(program) = SequencerProgram::decode(&seq_out) {
        let _ = program.validate();
    }

    // --- small pure helpers ------------------------------------------------
    let mut kv_buf = [0u8; 128];
    let mut kv = NvkvWriter::new(&mut kv_buf);
    let _ = kv.word(u64::MAX);
    let _ = kv.u32(0x3070, 1);
    let _ = kv.u64(0x3071, u64::MAX);
    let _ = kv.bytes(0x3072, data);
    let _ = encode_registry(&mut kv, Some(data));
    let _ = hypervisor_type(
        data.first().copied().unwrap_or(0) as u32,
        data.get(1).copied().unwrap_or(0) as u32,
        data.get(2).copied().unwrap_or(0) as u32,
    );
    let _ = init_queue_reset_state(
        data.len() as u64,
        data.get(1).copied().unwrap_or(0) as u64,
        data.first().copied().unwrap_or(0) as u32,
        data.get(2).copied().unwrap_or(0) as u32,
    );
    let _ = init_arg_id("GSP_LIBOS");
    let _ = build_gsp_arguments(
        data.len() as u64,
        data.get(3).copied().unwrap_or(0) as u64,
        data.len() as u64,
        u64::from(data.get(4).copied().unwrap_or(0)),
    );
    let word = data
        .get(..8)
        .and_then(|s| s.try_into().ok())
        .map_or(0u64, u64::from_le_bytes);
    let _ = radix_layout(word);
    let _ = plan_ad103_fb_layout(
        word | (256 << 20),
        word & 1 != 0,
        word,
        word >> 20,
        word >> 21,
    );
    let _ = ad103_heap_size(word);
    let _ = align_down(word, 4096);
    let _ = align_up(word, 4096);
    let _ = image_range(word, word >> 1, word);

    // --- WPR builder with structured random fields --------------------------
    let fb = FbLayout {
        fb_size: word,
        gsp_fw_wpr_start: word / 4,
        gsp_fw_offset: word / 3,
        boot_bin_offset: word / 2,
        frts_offset: word.wrapping_add(1),
        ..FbLayout::default()
    };
    let desc = BootUcodeDesc {
        version: data.first().copied().unwrap_or(0) as u32,
        bootloader_offset: word as u32,
        bootloader_size: (word >> 32) as u32,
        fb_reserved_size: word as u32,
        monitor_enabled: 1,
        ..BootUcodeDesc::default()
    };
    let dma = BootDma {
        radix_root: word & !4095,
        bootloader: (word >> 8) & !4095,
        signature: (word >> 16) & !4095,
        signature_bytes: 4096,
    };
    let _ = build_ad103_wpr_meta(&fb, &desc, word >> 40, word >> 44, &dma);

    let layout = radix_layout(word & 0x00ff_ffff).unwrap_or_default();
    let mut table = vec![0u8; (layout.table_bytes as usize).min(4096)];
    let _ = fill_radix_tables(
        &layout,
        &mut table,
        |page| Some(page * 4096),
        |page| Some(page * 4096),
    );
}

/// Header/entry-shaped package input: reaches the entry validation loop
/// instead of stopping at the magic check.
fn package_case(rng: &mut fz::Rng) -> Vec<u8> {
    let version = if rng.next_bool() { 1 } else { PACKAGE_VERSION };
    let count = if version == 1 { 5 } else { PACKAGE_ENTRIES };
    let extra = rng.below(512);
    let len = PACKAGE_HEADER_BYTES + count as usize * PACKAGE_ENTRY_BYTES + extra;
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
    let mut previous_end = PACKAGE_HEADER_BYTES as u64 + u64::from(count) * 32;
    for index in 0..count as usize {
        let base = PACKAGE_HEADER_BYTES + index * PACKAGE_ENTRY_BYTES;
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

/// ROM-shaped input: a PCI expansion header at 0 whose PCIR/NPDS signature is
/// at the pointer target, so the image-chain walk runs on real fields.
fn vbios_case(rng: &mut fz::Rng) -> Vec<u8> {
    let len = 512 + rng.below(4096);
    let mut out = vec![0u8; len];
    let pcir = 0x1a;
    out[..2].copy_from_slice(&[0x55, 0xaa]);
    poke16(&mut out, 0x18, pcir as u16);
    if rng.next_bool() {
        out[pcir..pcir + 4].copy_from_slice(b"PCIR");
    } else {
        out[pcir..pcir + 4].copy_from_slice(b"NPDS");
    }
    poke16(&mut out, pcir + 16, rng.next_u32() as u16); // image blocks
    out[pcir + 20] = match rng.below(3) {
        0 => 0,
        1 => 0xe0,
        _ => rng.next_u8(),
    };
    out[pcir + 21] = if rng.next_bool() { 0x80 } else { rng.next_u8() };
    poke16(&mut out, pcir + 10, rng.next_u32() as u16); // NPDE pointer
    if rng.next_bool() {
        // Plausible BIT header so the Falcon-table path is reachable.
        let token = pcir + 24;
        if token + 12 < len {
            out[token..token + 6].copy_from_slice(&[0xff, 0xb8, b'B', b'I', b'T', 0]);
            out[token + 8] = 6; // header size
            out[token + 9] = if rng.next_bool() { 6 } else { 8 };
            out[token + 10] = rng.next_u8();
        }
    }
    out
}

/// Sequencer-shaped input: header sizes and random opcode words.
fn sequencer_case(rng: &mut fz::Rng) -> Vec<u8> {
    let words = rng.below(24);
    let len = 120 + words * 4 + rng.below(16);
    let mut out = vec![0u8; len];
    let buffer_size = 4096 + rng.below(4096) as u32;
    fz::poke_u32(&mut out, 80, buffer_size);
    fz::poke_u32(&mut out, 84, words as u32);
    for index in 0..8 {
        fz::poke_u32(&mut out, 88 + index * 4, rng.next_u32());
    }
    for index in 0..words {
        let opcode = rng.below(10) as u32;
        fz::poke_u32(&mut out, 120 + index * 4, opcode);
    }
    out
}

/// FWSEC-shaped descriptor + image pair with random load sizes.
fn fwsec_case(rng: &mut fz::Rng) -> (Vec<u8>, Vec<u8>) {
    let signatures = rng.below(4) as u8;
    let desc_len = 44 + signatures as usize * 384;
    let mut desc = vec![0u8; desc_len];
    let vdesc = ((desc_len as u32) << 16) | (3 << 8);
    fz::poke_u32(&mut desc, 0, vdesc);
    let image_len = rng.below(2048);
    fz::poke_u32(&mut desc, 4, image_len as u32);
    fz::poke_u32(&mut desc, 8, rng.next_u32()); // pkc offset
    fz::poke_u32(&mut desc, 12, rng.next_u32()); // interface offset
    fz::poke_u32(&mut desc, 24, rng.next_u32()); // imem load
    fz::poke_u32(&mut desc, 32, rng.next_u32()); // dmem load
    fz::poke_u32(&mut desc, 40, rng.next_u32()); // engine mask/ucode
    desc[36] = signatures;
    desc[38..40].copy_from_slice(&rng.next_u32().to_le_bytes()[..2]);
    desc[42..44].copy_from_slice(&rng.next_u32().to_le_bytes()[..2]);
    let mut image = vec![0u8; image_len];
    rng.fill(&mut image);
    (desc, image)
}

#[test]
fn fuzz_nvgsp_fw() {
    // Fixture sanity: if the project fixture builders drift, fail loudly here
    // instead of silently fuzzing an invalid corpus.
    let booter = fixtures::build_booter_load(0x400, 2, 3, 1, 2);
    assert!(parse_booter_load(&booter.bytes).is_ok());
    let fwsec = fixtures::build_fwsec(2, 0b1010);
    assert!(parse_fwsec_v3(&fwsec.descriptor, &fwsec.image).is_ok());
    let package = valid_package();
    assert!(parse_package_top(&package).is_ok());
    let gmc = valid_gmc_response();
    assert!(parse_gmc_init_response(&gmc).is_ok());

    let mut run = fz::TargetRun::new("nvgsp_fw");
    let config = fz::Config::from_env();

    // Every truncation prefix of two valid fixtures (booter + FWSEC pair).
    for cut in 0..=booter.bytes.len() {
        let input = &booter.bytes[..cut];
        run.check("truncate", None, input, "booter prefix", || {
            hammer_fw(input);
        });
    }
    for cut in 0..=fwsec.descriptor.len() {
        let input = &fwsec.descriptor[..cut];
        run.check("truncate", None, input, "fwsec descriptor prefix", || {
            hammer_fw(input);
        });
    }
    for cut in 0..=fwsec.image.len() {
        let input = &fwsec.image[..cut];
        run.check("truncate", None, input, "fwsec image prefix", || {
            hammer_fw(input);
        });
    }

    // Single-bit sweeps over both fixtures.
    for bit in 0..booter.bytes.len() * 8 {
        let input = fz::bit_flip(&booter.bytes, bit);
        run.check("bitflip", None, &input, "booter bit", || {
            hammer_fw(&input);
        });
    }
    for bit in 0..fwsec.descriptor.len() * 8 {
        let input = fz::bit_flip(&fwsec.descriptor, bit);
        run.check("bitflip", None, &input, "fwsec descriptor bit", || {
            hammer_fw(&input);
        });
    }

    for iteration in config.iterations() {
        let mut rng = fz::case_rng(config.seed, iteration);
        match iteration % 6 {
            0 => {
                let input = fz::random_bytes_skewed(&mut rng, 8192);
                run.check("random", Some(iteration), &input, "raw bytes", || {
                    hammer_fw(&input);
                });
            }
            1 => {
                let input = fz::mutate(&mut rng, &booter.bytes);
                run.check("mutate", Some(iteration), &input, "booter", || {
                    hammer_fw(&input);
                });
            }
            2 => {
                let input = fz::mutate(&mut rng, &fwsec.descriptor);
                run.check(
                    "mutate",
                    Some(iteration),
                    &input,
                    "fwsec descriptor",
                    || {
                        hammer_fw(&input);
                    },
                );
            }
            3 => {
                let input = package_case(&mut rng);
                run.check(
                    "oversized",
                    Some(iteration),
                    &input,
                    "package header/entries",
                    || {
                        let _ = parse_package_top(&input);
                        hammer_fw(&input);
                    },
                );
            }
            4 => {
                let input = vbios_case(&mut rng);
                run.check(
                    "oversized",
                    Some(iteration),
                    &input,
                    "vbios rom chain",
                    || {
                        let _ = parse_vbios_fwsec(&input);
                    },
                );
            }
            _ => match rng.below(3) {
                0 => {
                    let input = sequencer_case(&mut rng);
                    run.check(
                        "oversized",
                        Some(iteration),
                        &input,
                        "sequencer words",
                        || {
                            if let Ok(program) = SequencerProgram::decode(&input) {
                                let _ = program.validate();
                            }
                        },
                    );
                }
                1 => {
                    let (desc, image) = fwsec_case(&mut rng);
                    let note = format!("desc={} image={}", desc.len(), image.len());
                    run.check("oversized", Some(iteration), &desc, &note, || {
                        let _ = parse_fwsec_v3(&desc, &image);
                    });
                }
                _ => {
                    let input = fz::random_bytes(&mut rng, 4096);
                    run.check("random", Some(iteration), &input, "raw bytes", || {
                        hammer_fw(&input);
                    });
                }
            },
        }
    }

    run.finish();
}
