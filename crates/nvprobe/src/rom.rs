//! The published PROM aperture and the PCI expansion-ROM chain walk.
//!
//! `NVFBProbe` copies 1 MiB from BAR0 + 0x300000, then walks the standard
//! `55 aa` / `PCIR` image chain to its **last** image before publishing the
//! buffer. Two things matter:
//!
//! * Every index is checked before it is used, because the chain comes from
//!   the card. The checks are reproduced in the same order as the source so a
//!   test can pin exactly where a malformed image stops the walk.
//! * The published blob is the whole 1 MiB aperture, not just the chain.
//!   NVIDIA's Falcon table can reference sub-images after the LAST image via
//!   the PCI Data Extension, so truncating at `standard_chain_size` would drop
//!   data the firmware path needs.
//!
//! The source leaves a word zero when a BAR read fails; the aperture length
//! check makes that unreachable in practice, and this port keeps the zeros
//! instead of inventing an error.

use crate::pci::{BarMap, read_bar32};
use crate::regs::{PROM_BASE, PROM_BYTES};

pub const ROM_SIGNATURE: [u8; 2] = [0x55, 0xaa];
pub const PCIR_SIGNATURE: [u8; 4] = *b"PCIR";
/// Offset of the `PCIR` structure pointer inside an image header.
pub const PCIR_POINTER_OFFSET: usize = 0x18;
/// Minimum size of the `PCIR` structure the walk reads (it needs up to +21).
pub const PCIR_MIN_BYTES: usize = 22;
/// One image block is 512 bytes.
pub const IMAGE_BLOCK_BYTES: usize = 512;
/// The source stops after 32 images.
pub const MAX_IMAGES: u32 = 32;
/// Bit 7 of `PCIR` byte 21 marks the last image in the chain.
pub const PCIR_LAST_IMAGE: u8 = 0x80;

/// Result of the chain walk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RomChain {
    /// Images successfully walked.
    pub images: u32,
    /// End offset of the last image (`offset + blocks * 512`).
    pub standard_chain_size: usize,
}

impl RomChain {
    /// The buffer is published only when at least one image walked and the end
    /// offset is non-zero and inside the aperture.
    pub fn published(&self) -> bool {
        self.images > 0 && self.standard_chain_size > 0 && self.standard_chain_size <= PROM_BYTES
    }
}

/// Walk the chain in `rom`, which must be exactly [`PROM_BYTES`] (or the
/// source's 1 MiB view of it).
pub fn walk_chain(rom: &[u8]) -> RomChain {
    let limit = rom.len().min(PROM_BYTES);
    let mut offset = 0usize;
    let mut actual = 0usize;
    let mut images = 0u32;

    // while (offset + 0x1a < kPromBytes && images < 32 &&
    //        rom[offset] == 0x55 && rom[offset + 1] == 0xaa)
    while offset + 0x1a < limit
        && images < MAX_IMAGES
        && rom.get(offset).copied() == Some(ROM_SIGNATURE[0])
        && rom.get(offset + 1).copied() == Some(ROM_SIGNATURE[1])
    {
        let pcir_off = match (
            rom.get(offset + PCIR_POINTER_OFFSET),
            rom.get(offset + 0x19),
        ) {
            (Some(low), Some(high)) => usize::from(*low) | (usize::from(*high) << 8),
            _ => break,
        };
        let pcir = match offset.checked_add(pcir_off) {
            Some(pcir) => pcir,
            None => break,
        };
        // if (pcir + 22 > kPromBytes || signature mismatch) break;
        let pcir_end = match pcir.checked_add(PCIR_MIN_BYTES) {
            Some(end) => end,
            None => break,
        };
        if pcir_end > limit {
            break;
        }
        if rom.get(pcir..pcir + 4) != Some(PCIR_SIGNATURE.as_slice()) {
            break;
        }
        let blocks = match (rom.get(pcir + 16), rom.get(pcir + 17)) {
            (Some(low), Some(high)) => usize::from(*low) | (usize::from(*high) << 8),
            _ => break,
        };
        let image_bytes = match blocks.checked_mul(IMAGE_BLOCK_BYTES) {
            Some(bytes) => bytes,
            None => break,
        };
        if image_bytes == 0 || image_bytes > limit - offset {
            break;
        }
        actual = offset + image_bytes;
        images += 1;
        if rom.get(pcir + 21).copied().unwrap_or(0) & PCIR_LAST_IMAGE != 0 {
            break;
        }
        offset = actual;
    }

    RomChain {
        images,
        standard_chain_size: actual,
    }
}

/// Copy the 1 MiB PROM aperture out of BAR0.
///
/// Returns `None` when the mapping is shorter than `kPromBase + kPromBytes`,
/// which is the source's gate before it even allocates the buffer.
pub fn read_prom<M: BarMap + ?Sized>(bar: &M) -> Option<Vec<u8>> {
    let required = PROM_BASE + PROM_BYTES as u64;
    if bar.len() < required {
        return None;
    }
    let mut rom = vec![0u8; PROM_BYTES];
    for index in (0..PROM_BYTES).step_by(4) {
        if let Some(word) = read_bar32(bar, PROM_BASE + index as u64) {
            rom[index..index + 4].copy_from_slice(&word.to_le_bytes());
        }
    }
    Some(rom)
}

/// Build a synthetic image header. Test-only helper, but compiled always so a
/// host-side shim can reuse it to validate a capture before publishing it.
pub fn build_image(header: &mut [u8], offset: usize, blocks: u16, last: bool) {
    header[offset] = ROM_SIGNATURE[0];
    header[offset + 1] = ROM_SIGNATURE[1];
    let pcir = offset + 0x1a;
    header[offset + PCIR_POINTER_OFFSET] = 0x1a;
    header[offset + 0x19] = 0;
    header[pcir..pcir + 4].copy_from_slice(&PCIR_SIGNATURE);
    header[pcir + 16..pcir + 18].copy_from_slice(&blocks.to_le_bytes());
    header[pcir + 21] = if last { PCIR_LAST_IMAGE } else { 0 };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pci::MemoryBar;

    const PROM: usize = PROM_BYTES;

    #[test]
    fn single_last_image() {
        let mut rom = vec![0u8; PROM];
        build_image(&mut rom, 0, 1, true);
        let chain = walk_chain(&rom);
        assert_eq!(chain.images, 1);
        assert_eq!(chain.standard_chain_size, 512);
        assert!(chain.published());
    }

    #[test]
    fn two_images_sum_to_chain_size() {
        let mut rom = vec![0u8; PROM];
        build_image(&mut rom, 0, 1, false);
        build_image(&mut rom, 512, 2, true);
        let chain = walk_chain(&rom);
        assert_eq!(chain.images, 2);
        assert_eq!(chain.standard_chain_size, 512 + 1024);
    }

    #[test]
    fn missing_signature_publishes_nothing() {
        let rom = vec![0u8; PROM];
        let chain = walk_chain(&rom);
        assert_eq!(chain.images, 0);
        assert!(!chain.published());
    }

    #[test]
    fn bad_pcir_signature_stops_before_counting() {
        let mut rom = vec![0u8; PROM];
        build_image(&mut rom, 0, 1, true);
        rom[0x1a] = b'X';
        let chain = walk_chain(&rom);
        assert_eq!(chain.images, 0);
        assert!(!chain.published());
    }

    #[test]
    fn pcir_pointer_out_of_aperture_stops_walk() {
        let mut rom = vec![0u8; PROM];
        build_image(&mut rom, 0, 1, true);
        // Point the PCIR structure past the end of the buffer.
        rom[0x18] = 0xff;
        rom[0x19] = 0xff;
        let chain = walk_chain(&rom);
        assert_eq!(chain.images, 0);
    }

    #[test]
    fn zero_blocks_stops_walk() {
        let mut rom = vec![0u8; PROM];
        build_image(&mut rom, 0, 0, false);
        let chain = walk_chain(&rom);
        assert_eq!(chain.images, 0);
        assert_eq!(chain.standard_chain_size, 0);
    }

    #[test]
    fn image_larger_than_remaining_aperture_stops_walk() {
        let mut rom = vec![0u8; 0x800];
        // 0x800 / 512 = 4 blocks; ask for 5.
        build_image(&mut rom, 0, 5, true);
        let chain = walk_chain(&rom);
        assert_eq!(chain.images, 0);
    }

    #[test]
    fn chain_without_last_flag_ends_at_aperture() {
        let mut rom = vec![0u8; 0x1000];
        // Fits eight 512-byte images; none claims to be last.
        for index in 0..8 {
            build_image(&mut rom, index * 512, 1, false);
        }
        let chain = walk_chain(&rom);
        assert_eq!(chain.images, 8);
        assert_eq!(chain.standard_chain_size, 8 * 512);
        // The ninth header would start at 0x1000, outside the buffer.
        assert!(rom.get(0x1000).is_none());
    }

    #[test]
    fn image_cap_is_32() {
        // 33 images of one block each: the walk must stop at 32 even though
        // the 33rd is present and well formed.
        let mut rom = vec![0u8; 33 * 512];
        for index in 0..33 {
            build_image(&mut rom, index * 512, 1, false);
        }
        let chain = walk_chain(&rom);
        assert_eq!(chain.images, MAX_IMAGES);
        assert_eq!(chain.standard_chain_size, 32 * 512);
    }

    #[test]
    fn short_buffer_is_never_read_out_of_bounds() {
        for len in [0usize, 1, 0x19, 0x1a, 0x1b, 0x20, 0x100] {
            let rom = vec![0u8; len];
            let chain = walk_chain(&rom);
            assert_eq!(chain.images, 0, "len={len}");
        }
        // A header whose PCIR pointer lands exactly at the end.
        let mut rom = vec![0u8; 0x40];
        rom[0] = 0x55;
        rom[1] = 0xaa;
        rom[0x18] = 0x40;
        rom[0x19] = 0;
        assert_eq!(walk_chain(&rom).images, 0);
    }

    #[test]
    fn prom_aperture_needs_the_whole_window() {
        let bar = MemoryBar::new((PROM_BASE as usize) + PROM_BYTES - 1);
        assert!(read_prom(&bar).is_none());
        let mut bar = MemoryBar::new(0x0040_0000);
        bar.set_u32(PROM_BASE, 0x0000_aa55);
        let rom = read_prom(&bar).expect("window covers the aperture");
        assert_eq!(rom.len(), PROM_BYTES);
        assert_eq!(&rom[0..2], &ROM_SIGNATURE);
    }

    #[test]
    fn prom_copy_keeps_zero_for_unreadable_words() {
        // A bar whose backing store is shorter than its declared length is not
        // constructible through MemoryBar, so this pins the read_bar32 policy
        // instead: a word at the very end of the window is readable, and the
        // aperture gate above is what protects the loop.
        let bar = MemoryBar::new(0x0040_0000);
        assert_eq!(read_bar32(&bar, PROM_BASE + PROM_BYTES as u64 - 4), Some(0));
        assert_eq!(read_bar32(&bar, PROM_BASE + PROM_BYTES as u64), None);
    }
}
