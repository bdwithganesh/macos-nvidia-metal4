//! RAMIN/RAMHT address math for the display ctxdma objects.
//!
//! Ports the deterministic parts of `olutSetup` (`NVGspControl.cpp:4882-4890`),
//! `ilutSetup` (`:5016-5025`) and the RAMHT half of `cursorSetup`
//! (`:5084-5113`): the ten-bit XOR hash, the entry word, the chid/hClient slot
//! variants and the four-word ctxdma descriptor.
//!
//! The C++ refuses to overwrite a foreign RAMHT entry and reports the count;
//! that policy needs the live reads and stays in the shim. The pure address
//! arithmetic lives here so it can be tested against captured values.

/// RAMHT base object handle (`0xc0d00001`).
pub const CTXDMA_BASE: u32 = 0xc0d0_0001;
/// The low bits of the base handle that end up in an entry (`& 0x3fff` = 1).
pub const ENTRY_HANDLE_BITS: u32 = CTXDMA_BASE & 0x3fff;
/// Width of one hash group.
pub const HASH_GROUP_MASK: u32 = 0x3ff;
/// RAMHT entry stride in bytes.
pub const RAMHT_ENTRY_BYTES: u32 = 8;
/// The ctxdma kind word written first (`0x5` = VRAM, 32-bit).
pub const CTXDMA_KIND_VRAM: u32 = 0x5;

/// Cursor ctxdma instance offset in RAMIN (`cursorSetup` uses RAMIN+0x20A0).
pub const CURSOR_RAMIN_OFFSET: u32 = 0x20A0;

/// The driver's `while (h) { hash ^= h & 0x3ff; h >>= 10; }`.
pub fn hash10(handle: u32) -> u32 {
    let mut h = handle;
    let mut hash = 0u32;
    while h != 0 {
        hash ^= h & HASH_GROUP_MASK;
        h >>= 10;
    }
    hash
}

/// Second word of a RAMHT entry: handle bits plus the RAMIN offset in 512-byte
/// units shifted to bit 9.
pub fn entry_word(ramin_offset: u32) -> u32 {
    ENTRY_HANDLE_BITS | (ramin_offset << 9)
}

/// Entry word carrying a channel id in bits 31:25 (`ilutSetup` chid 1, the
/// cursor loop's chid 0..3).
pub fn entry_word_for_chid(ramin_offset: u32, chid: u32) -> u32 {
    (chid << 25) | entry_word(ramin_offset)
}

/// RAMHT slot for a plain (nouveau-style) hash: no client term.
pub fn slot(hash: u32) -> u32 {
    hash
}

/// Slot with the channel id folded in (`hash ^ (chid << 6)`).
pub fn chid_slot(hash: u32, chid: u32) -> u32 {
    hash ^ (chid << 6)
}

/// Slot with NVIDIA-RM's hClient term (`hash ^ ((hClient & 0xff) << 2)`).
pub fn hclient_slot(hash: u32, hclient: u32) -> u32 {
    hash ^ ((hclient & 0xff) << 2)
}

/// Four-word ctxdma descriptor: kind, start >> 8, 0, (start + bias) >> 8.
///
/// `start + end_bias` saturates: a caller that reaches the top of the address
/// space produces a bounded descriptor instead of an arithmetic panic.
pub fn ctxdma_words(start: u64, end_bias: u64) -> [u32; 4] {
    [
        CTXDMA_KIND_VRAM,
        (start >> 8) as u32,
        0,
        ((start.saturating_add(end_bias)) >> 8) as u32,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gamma::{
        CTXDMA_END_BIAS, CURSOR_CTX_DMA, ILUT_CHID, ILUT_CTX_DMA, ILUT_RAMIN_OFFSET, OLUT_CTX_DMA,
        OLUT_RAMIN_OFFSET,
    };

    #[test]
    fn hash10_golden_values() {
        // Hand-computed from the XOR-of-10-bit-groups definition.
        assert_eq!(hash10(0xc0d0d006), 60);
        assert_eq!(hash10(0xc0d0d007), 61);
        assert_eq!(hash10(0xc0d0d002), 56);
        assert_eq!(hash10(0), 0);
        assert_eq!(hash10(0x3ff), 0x3ff);
        assert_eq!(hash10(0x400), 1);
        assert_eq!(hash10(0xffff_ffff), 0x3fc);
        // The C++ iterative form and a direct group XOR agree.
        for h in [1u32, 0x1234_5678, 0xdead_beef, 0xc0d0_0001] {
            let mut expect = 0u32;
            for shift in [0u32, 10, 20, 30] {
                expect ^= (h >> shift) & 0x3ff;
            }
            assert_eq!(hash10(h), expect);
        }
    }

    #[test]
    fn olut_entry_and_slots() {
        // olutSetup: entry {kOlutCtxdma, 1 | (0x20C0 << 9)}, written at the
        // plain hash slot and at the hClient-hashed one.
        assert_eq!(ENTRY_HANDLE_BITS, 1);
        assert_eq!(entry_word(OLUT_RAMIN_OFFSET), 0x418001);
        let h = hash10(OLUT_CTX_DMA);
        assert_eq!(h, 60);
        assert_eq!(slot(h), 60);
        assert_eq!(hclient_slot(h, CTXDMA_BASE), 60 ^ 4);
        assert_eq!(hclient_slot(h, 0xc0d0_00ff), 60 ^ (0xff << 2));
        assert_eq!(hclient_slot(h, 0xc0d0_0101), 60 ^ 4); // only bits 7:0 used
    }

    #[test]
    fn ilut_entry_carries_the_channel_id() {
        assert_eq!(
            entry_word_for_chid(ILUT_RAMIN_OFFSET, ILUT_CHID),
            0x0241_C001
        );
        assert_eq!(
            entry_word_for_chid(ILUT_RAMIN_OFFSET, ILUT_CHID) & 0xfe00_0000,
            ILUT_CHID << 25
        );
        let h = hash10(ILUT_CTX_DMA);
        assert_eq!(h, 61);
        assert_eq!(chid_slot(h, 0), 61);
        assert_eq!(chid_slot(h, 1), 61 ^ 64);
        assert_eq!(chid_slot(h, 2), 61 ^ 128);
        assert_eq!(chid_slot(h, 3), 61 ^ 192);
    }

    #[test]
    fn cursor_slots_use_the_plain_term_only() {
        // cursorSetup writes at hash ^ (chid << 6) for chid 0..3, never the
        // hClient term.
        let h = hash10(CURSOR_CTX_DMA);
        assert_eq!(h, 56);
        assert_eq!(chid_slot(h, 0), 56);
        assert_eq!(chid_slot(h, 1), 120);
        assert_eq!(chid_slot(h, 3), 248);
        // The entry points at RAMIN + 0x20A0 and is the cursor ctxdma handle.
        assert_eq!(entry_word(CURSOR_RAMIN_OFFSET), 1 | (0x20A0 << 9));
        assert_eq!(entry_word(0x20A0), 0x414001);
    }

    #[test]
    fn ctxdma_descriptors_match_the_captured_surfaces() {
        // OLUT at 0x3DE002100, span 0x3000: 0x3DE0021 / 0x3DE0050.
        assert_eq!(
            ctxdma_words(0x3DE0_02100, CTXDMA_END_BIAS),
            [0x5, 0x3DE0021, 0, 0x3DE0050]
        );
        // Cursor base 0xFF00000, two 256 KiB buffers (bias 0x7FFFF).
        assert_eq!(
            ctxdma_words(0x0FF0_0000, 0x7FFFF),
            [0x5, 0xFF000, 0, 0xFF7FF]
        );
        assert_eq!(CTXDMA_KIND_VRAM, 5);
        assert_eq!(RAMHT_ENTRY_BYTES, 8);
    }
}
