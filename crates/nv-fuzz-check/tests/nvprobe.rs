//! Target: `nvprobe` — PCI capability-list walk and PCI expansion-ROM chain
//! walk, plus the MSI/MSI-X decoders they feed.
//!
//! The capability walk is driven through the public `PciConfig` trait with
//! both raw byte images and structured linked lists (loops, unaligned
//! pointers, pointers past the image, more than 48 entries). The ROM walk gets
//! raw images and chain-shaped ones built with `rom::build_image`.

use nv_fuzz_check as fz;
use nvprobe::caps::{PCI_CAP_FIRST_OFFSET, find_capability, walk_capabilities};
use nvprobe::msi::{
    MsiControl, MsixControl, MsixTableEntry, decode_bir_offset, decode_specifier,
    msi_masked_vectors, msix_vector_masked,
};
use nvprobe::pci::{ConfigSpace, PCI_STATUS, PCI_STATUS_CAPABILITIES, PciConfig};
use nvprobe::rom::{MAX_IMAGES, build_image, walk_chain};

const PCI_CAPABILITY_POINTER: u16 = 0x34;

fn hammer_config(data: &[u8]) {
    let config = ConfigSpace::from_bytes(data);
    let walk = walk_capabilities(&config);
    let _ = walk.entries.len();
    let _ = walk.end;
    for entry in &walk.entries {
        let _ = entry.offset;
        let _ = entry.id;
        let _ = entry.next;
    }
    let _ = walk.ids().count();
    for id in [0u8, 1, 5, 0x10, 0xff] {
        let _ = find_capability(&config, id);
    }
    let _ = walk.find(0x10);
    let _ = config.size();
    let _ = config.read8(0);
    let _ = config.read16(0);
    let _ = config.read32(0);
}

fn hammer_msi(data: &[u8]) {
    let raw = data.get(..2).map_or(0u16, |s| {
        u16::from_le_bytes([s[0], s.get(1).copied().unwrap_or(0)])
    });
    let control = MsiControl::from_bits(raw);
    let _ = control.vectors_capable();
    let _ = control.vectors_requested();
    let _ = control.mme_exceeds_mmc();
    let _ = control.mmc_out_of_range();
    let _ = control.data_offset();
    let _ = control.mask_offset();
    let _ = msi_masked_vectors(control, fz::peek_u32(data, 4).unwrap_or(0));
    let msix = MsixControl::from_bits(raw);
    let _ = msix.table_size;
    let _ = msix.function_mask;
    if data.len() >= 16 {
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&data[..16]);
        let entry = MsixTableEntry::from_bytes(&bytes);
        let _ = entry.address;
        let _ = entry.data;
        let _ = entry.masked();
        let _ = msix_vector_masked(entry, control.enable);
    }
    let _ = decode_bir_offset(fz::peek_u32(data, 0).unwrap_or(0));
    let _ = decode_specifier(data);
}

fn hammer_rom(data: &[u8]) {
    let chain = walk_chain(data);
    let _ = chain.images;
    let _ = chain.standard_chain_size;
    let _ = chain.published();
}

/// Linked capability list that exercises every termination reason.
fn capability_case(rng: &mut fz::Rng) -> Vec<u8> {
    let size = match rng.below(4) {
        0 => 64,
        1 => 128,
        2 => 256,
        _ => 256,
    };
    let mut config = ConfigSpace::zeroed(size);
    config.set_u16(PCI_STATUS, PCI_STATUS_CAPABILITIES);
    let mut pointer = match rng.below(5) {
        0 => 0,
        1 => 0x40,
        2 => 0x41,          // unaligned
        3 => 0x20,          // below the 0x40 floor
        _ => rng.next_u8(), // arbitrary, usually invalid
    };
    config.set_u8(PCI_CAPABILITY_POINTER, pointer);
    if rng.next_bool() {
        // Build a chain with a deliberate loop half the time.
        let mut visited = Vec::new();
        for _ in 0..64 {
            if pointer == 0 || (pointer as usize) + 2 > size {
                break;
            }
            visited.push(pointer);
            config.set_u8(
                u16::from(pointer),
                *rng.pick(&[0x01, 0x05, 0x10, 0x11, 0xff]),
            );
            let next = if rng.below(6) == 0 {
                *rng.pick(&visited) // loop back
            } else if rng.below(8) == 0 {
                0
            } else {
                (PCI_CAP_FIRST_OFFSET + 4 * rng.below(48) as u8) & !3
            };
            config.set_u8(u16::from(pointer) + 1, next);
            pointer = next;
        }
    }
    config.bytes().to_vec()
}

/// PCI expansion-ROM chain with random block counts and last-image bits.
fn rom_case(rng: &mut fz::Rng) -> Vec<u8> {
    let len = match rng.below(4) {
        0 => 1024,
        1 => 8192,
        2 => 65536,
        _ => 1024 + rng.below(4096),
    };
    let mut rom = vec![0u8; len];
    rng.fill(&mut rom);
    let mut offset = 0usize;
    let mut images = 0u32;
    while offset + 0x30 <= len && images < MAX_IMAGES {
        // build_image writes the 0x55AA header, the PCIR pointer and the last
        // bit; the remaining fields stay attacker-controlled.
        let last = rng.below(4) == 0;
        let blocks = match rng.below(5) {
            0 => 0u16,
            1 => 1,
            2 => rng.next_u32() as u16,
            3 => (MAX_IMAGES - images) as u16,
            _ => 4 + rng.below(64) as u16,
        };
        build_image(&mut rom, offset, blocks, last);
        let third = rng.next_u8();
        rom[offset + 0x1a + 20] = *rng.pick(&[0u8, 0xe0, third]);
        let advance = (usize::from(blocks) * 512).max(512);
        if advance == 0 {
            break;
        }
        offset = match offset.checked_add(advance) {
            Some(value) if value <= len => value,
            _ => break,
        };
        images += 1;
    }
    rom
}

#[test]
fn fuzz_nvprobe() {
    let mut valid = ConfigSpace::zeroed(256);
    valid.set_u16(PCI_STATUS, PCI_STATUS_CAPABILITIES);
    valid.set_u8(0x34, 0x40);
    valid.set_u8(0x40, 0x05);
    valid.set_u8(0x41, 0x50);
    valid.set_u8(0x50, 0x10);
    valid.set_u8(0x51, 0x00);
    let walk = walk_capabilities(&valid);
    assert_eq!(walk.ids().collect::<Vec<_>>(), vec![0x05, 0x10]);
    let mut valid_rom = vec![0u8; 4096];
    build_image(&mut valid_rom, 0, 8, true);
    assert_eq!(walk_chain(&valid_rom).images, 1);

    let mut run = fz::TargetRun::new("nvprobe");
    let config = fz::Config::from_env();

    let valid_cfg = valid.bytes().to_vec();
    for cut in 0..=valid_cfg.len() {
        let input = &valid_cfg[..cut];
        run.check("truncate", None, input, "config space prefix", || {
            hammer_config(input);
        });
    }
    for bit in 0..valid_cfg.len() * 8 {
        let input = fz::bit_flip(&valid_cfg, bit);
        run.check("bitflip", None, &input, "config space bit", || {
            hammer_config(&input);
        });
    }
    for cut in 0..=valid_rom.len() {
        let input = &valid_rom[..cut];
        run.check("truncate", None, input, "rom prefix", || {
            hammer_rom(input);
        });
    }
    for bit in 0..valid_rom.len() * 8 {
        let input = fz::bit_flip(&valid_rom, bit);
        run.check("bitflip", None, &input, "rom bit", || {
            hammer_rom(&input);
        });
    }

    for iteration in config.iterations() {
        let mut rng = fz::case_rng(config.seed, iteration);
        match iteration % 5 {
            0 => {
                let input = fz::mutate(&mut rng, &valid_cfg);
                run.check("mutate", Some(iteration), &input, "config space", || {
                    hammer_config(&input);
                });
            }
            1 => {
                let input = capability_case(&mut rng);
                run.check(
                    "oversized",
                    Some(iteration),
                    &input,
                    "linked capability list",
                    || {
                        hammer_config(&input);
                    },
                );
            }
            2 => {
                let input = fz::random_bytes_skewed(&mut rng, 512);
                run.check(
                    "random",
                    Some(iteration),
                    &input,
                    "raw config bytes",
                    || {
                        hammer_config(&input);
                        hammer_msi(&input);
                    },
                );
            }
            3 => {
                let input = rom_case(&mut rng);
                run.check("oversized", Some(iteration), &input, "rom chain", || {
                    hammer_rom(&input);
                });
            }
            _ => {
                let input = fz::mutate(&mut rng, &valid_rom);
                run.check("mutate", Some(iteration), &input, "rom", || {
                    hammer_rom(&input);
                    hammer_msi(&input);
                });
            }
        }
    }

    run.finish();
}
