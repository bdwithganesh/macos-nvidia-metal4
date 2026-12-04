//! Output/input LUT construction.
//!
//! Ports `NVGspControl::olutSetup` (`NVGspControl.cpp:4854-4893`), the LUT half
//! of `gammaSet` (`:4895-5006`) and `ilutSetup` (`:5008-5028`).
//!
//! Both LUTs are 1025 UNORM16 entries stored as two dwords per entry
//! (`R | G << 16`, `B`) after a 32-byte (four 8-byte) VSS header, i.e. 2058
//! dwords. The entries are UNORM16, not FP16: the 0.180.174 change notes that
//! an FP16 encoding put white at `0x3BFC` (23 % of full scale) and the panel
//! looked washed out. `gammaSet` quantises a 3-plane 16-bit table with
//! `(i * (count - 1) + 511) / 1023`.
//!
//! Nothing here uploads anything. `vramAccess` ranges, the ctxdma/RAMHT
//! programming and the "read back and compare" verification stay in the shim.

/// Number of LUT entries, including the duplicated endpoint at index 1024.
pub const OLUT_ENTRIES: usize = 1025;
/// The C++ writes `(4 + 1025) * 2` dwords: four 8-byte VSS header words plus
/// two dwords per entry.
pub const OLUT_WORDS: usize = (4 + OLUT_ENTRIES) * 2;
/// First entry dword, i.e. the header is 8 dwords.
pub const OLUT_HEADER_WORDS: usize = 8;
/// Bytes of one UNORM16 entry.
pub const OLUT_ENTRY_BYTES: usize = 8;
/// Full-scale UNORM16 value.
pub const UNORM16_MAX: u32 = 0xFFFF;
/// `gammaSet` accepts 2..=4096 source entries.
pub const GAMMA_COUNT_MIN: usize = 2;
/// Upper bound on the caller's table size.
pub const GAMMA_COUNT_MAX: usize = 4096;
/// Quantiser midpoint: `(i * (count - 1) + 511) / 1023`.
pub const GAMMA_QUANT_BIAS: u32 = 511;
/// Quantiser divisor.
pub const GAMMA_QUANT_DIVISOR: u32 = 1023;

/// Native615 output-LUT surface: `0x3DE000000 + 0x2100`, where `disp_all.py`
/// puts the head OLUT after the window ILUT.
pub const NATIVE_OLUT_SURFACE: u64 = 0x3DE000000 + 0x2100;
/// Legacy GR-scratch LUT offset (`scratchOffset_ + 0xFF80000`).
pub const LEGACY_LUT_SCRATCH_OFFSET: u64 = 0xFF80000;
/// `gammaSet`'s minimum scratch bump before the legacy surface is usable.
pub const LEGACY_SCRATCH_MIN: u64 = 0xFF90000;

/// OLUT ctxdma handle.
pub const OLUT_CTX_DMA: u32 = 0xc0d0d006;
/// ILUT ctxdma handle.
pub const ILUT_CTX_DMA: u32 = 0xc0d0d007;
/// Cursor ctxdma handle (same RAMHT shape, see [`crate::cursor`]).
pub const CURSOR_CTX_DMA: u32 = 0xc0d0d002;

/// OLUT ctxdma instance offset in RAMIN.
pub const OLUT_RAMIN_OFFSET: u32 = 0x20C0;
/// ILUT ctxdma instance offset in RAMIN.
pub const ILUT_RAMIN_OFFSET: u32 = 0x20E0;
/// The ctxdma limit word is `(start + 0x2fff) >> 8`, i.e. a 0x3000-byte span.
pub const CTXDMA_END_BIAS: u64 = 0x2FFF;
/// ILUT ctxdma channel id (window 0 lives on chid 1).
pub const ILUT_CHID: u32 = 1;

/// Why a gamma table was rejected, mirroring the `gammaSet` argument checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GammaError {
    /// `count < 2`.
    CountTooSmall,
    /// `count > 4096`.
    CountTooLarge,
    /// The plane slice does not hold exactly `3 * count` entries.
    PlaneSize,
}

/// One built 1025-entry LUT, 2058 dwords.
///
/// The array is a plain value so the kernel shim can put it straight on the
/// stack; no allocation, no interior mutability.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct GammaLut {
    words: [u32; OLUT_WORDS],
}

impl GammaLut {
    /// An all-zero LUT (header and entries zero), the `bzero` starting point
    /// of both C++ builders.
    pub const fn zeroed() -> Self {
        Self {
            words: [0; OLUT_WORDS],
        }
    }

    /// The identity ramp from `olutSetup`: `v = (i * 0xffff + 512) / 1024`,
    /// with index 1024 pinned to `0xffff`.
    pub fn identity() -> Self {
        let mut me = Self::zeroed();
        for i in 0..OLUT_ENTRIES {
            let v = identity_value(i as u32) as u16;
            me.set_entry(i, v, v, v);
        }
        me
    }

    /// Builds a LUT from a 3-plane 16-bit table: R at `[0..count]`, G at
    /// `[count..2*count]`, B at `[2*count..3*count]`, quantised with the
    /// `(i * (count - 1) + 511) / 1023` rule.
    pub fn from_rgb_planes(rgb: &[u16], count: usize) -> Result<Self, GammaError> {
        if count < GAMMA_COUNT_MIN {
            return Err(GammaError::CountTooSmall);
        }
        if count > GAMMA_COUNT_MAX {
            return Err(GammaError::CountTooLarge);
        }
        if rgb.len() != count * 3 {
            return Err(GammaError::PlaneSize);
        }
        let mut me = Self::zeroed();
        for i in 0..OLUT_ENTRIES {
            let j = gamma_index(i as u32, count);
            me.set_entry(i, rgb[j], rgb[count + j], rgb[count * 2 + j]);
        }
        Ok(me)
    }

    /// Raw dwords as uploaded.
    pub fn words(&self) -> &[u32; OLUT_WORDS] {
        &self.words
    }

    /// One raw dword.
    pub fn word(&self, index: usize) -> Option<u32> {
        self.words.get(index).copied()
    }

    /// Decoded `[R, G, B]` UNORM16 entry, or `None` past index 1024.
    pub fn entry(&self, index: usize) -> Option<[u16; 3]> {
        if index >= OLUT_ENTRIES {
            return None;
        }
        let rgba = self.words[OLUT_HEADER_WORDS + index * 2];
        let b = self.words[OLUT_HEADER_WORDS + index * 2 + 1];
        Some([rgba as u16, (rgba >> 16) as u16, b as u16])
    }

    /// Writes the little-endian byte image of the LUT (8256 bytes).
    pub fn write_bytes_le(&self, out: &mut [u8]) -> bool {
        if out.len() < OLUT_WORDS * 4 {
            return false;
        }
        for (i, w) in self.words.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
        }
        true
    }

    fn set_entry(&mut self, index: usize, r: u16, g: u16, b: u16) {
        self.words[OLUT_HEADER_WORDS + index * 2] = u32::from(r) | (u32::from(g) << 16);
        self.words[OLUT_HEADER_WORDS + index * 2 + 1] = u32::from(b);
    }
}

impl core::fmt::Debug for GammaLut {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("GammaLut")
            .field("words", &OLUT_WORDS)
            .field("first", &self.entry(0))
            .field("middle", &self.entry(512))
            .field("last", &self.entry(1024))
            .finish()
    }
}

impl Default for GammaLut {
    fn default() -> Self {
        Self::zeroed()
    }
}

/// `olutSetup` identity value for entry `i`.
pub fn identity_value(i: u32) -> u32 {
    if i >= 1024 {
        UNORM16_MAX
    } else {
        (i * UNORM16_MAX + 512) / 1024
    }
}

/// `gammaSet` source index for LUT entry `i`.
///
/// Index 1024 is pinned to the last source entry, so the LUT always ends at
/// full scale; otherwise `(i * (count - 1) + 511) / 1023`.
pub fn gamma_index(i: u32, count: usize) -> usize {
    if count < GAMMA_COUNT_MIN {
        return 0;
    }
    if i >= 1024 {
        return count - 1;
    }
    let c = count as u32;
    ((i * (c - 1) + GAMMA_QUANT_BIAS) / GAMMA_QUANT_DIVISOR) as usize
}

/// The `gammaSet` surface address: the native615 LUT unless the native path is
/// unavailable, in which case the legacy scratch offset is used.
pub fn lut_surface(native: bool, scratch_offset: u64) -> Option<u64> {
    if native {
        Some(NATIVE_OLUT_SURFACE)
    } else if scratch_offset >= LEGACY_SCRATCH_MIN {
        Some(scratch_offset + LEGACY_LUT_SCRATCH_OFFSET)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lut_geometry_is_2058_dwords() {
        assert_eq!(OLUT_WORDS, 2058);
        assert_eq!(OLUT_WORDS * 4, 8232);
        assert_eq!(OLUT_HEADER_WORDS, 8);
        let lut = GammaLut::zeroed();
        assert_eq!(lut.words().len(), 2058);
        assert_eq!(lut.word(0), Some(0));
        assert_eq!(lut.word(OLUT_WORDS - 1), Some(0));
        assert_eq!(lut.word(OLUT_WORDS), None);
        assert_eq!(lut.entry(OLUT_ENTRIES), None);
    }

    #[test]
    fn identity_ramp_endpoints_and_midpoint() {
        let lut = GammaLut::identity();
        assert_eq!(lut.entry(0), Some([0x0000, 0x0000, 0x0000]));
        assert_eq!(lut.entry(512), Some([0x8000, 0x8000, 0x8000]));
        assert_eq!(lut.entry(1024), Some([0xFFFF, 0xFFFF, 0xFFFF]));
        // (1023 * 65535 + 512) / 1024 = 65471, so the ramp is not a plain
        // 64x shift: entry 1023 is 0xFFBF.
        assert_eq!(lut.entry(1023), Some([0xFFBF, 0xFFBF, 0xFFBF]));
        // Header stays zero: no VSS words are part of the entry image.
        for w in &lut.words()[..OLUT_HEADER_WORDS] {
            assert_eq!(*w, 0);
        }
        // Every entry is present and monotone.
        let mut prev = 0u16;
        for i in 0..OLUT_ENTRIES {
            let v = lut.entry(i).unwrap()[0];
            assert!(v >= prev);
            prev = v;
        }
    }

    #[test]
    fn identity_word_layout_is_rg_then_b() {
        let lut = GammaLut::identity();
        // Entry 1 is (1 * 65535 + 512) / 1024 = 64; entries start at word 8.
        let entry1 = 64u32;
        assert_eq!(lut.word(10), Some(entry1 | (entry1 << 16)));
        assert_eq!(lut.word(11), Some(entry1));
        // Entry 2 is (2 * 65535 + 512) / 1024 = 128.
        let entry2 = 128u32;
        assert_eq!(lut.word(12), Some(entry2 | (entry2 << 16)));
        assert_eq!(lut.word(13), Some(entry2));
        // Entry 0 occupies words 8 and 9 and is zero.
        assert_eq!(lut.word(8), Some(0));
        assert_eq!(lut.word(9), Some(0));
    }

    #[test]
    fn gamma_index_matches_the_cpp_formula() {
        // count == 1024 is the 1:1 case the C++ comment claims.
        for i in 0..1024u32 {
            assert_eq!(gamma_index(i, 1024), i as usize);
        }
        assert_eq!(gamma_index(1024, 1024), 1023);
        // count == 3: 0 for 0..=255, 1 for 256..=767, 2 for 768..=1024.
        assert_eq!(gamma_index(0, 3), 0);
        assert_eq!(gamma_index(255, 3), 0);
        assert_eq!(gamma_index(256, 3), 1);
        assert_eq!(gamma_index(767, 3), 1);
        assert_eq!(gamma_index(768, 3), 2);
        assert_eq!(gamma_index(1023, 3), 2);
        assert_eq!(gamma_index(1024, 3), 2);
        // count == 2: the switch happens at 512.
        assert_eq!(gamma_index(511, 2), 0);
        assert_eq!(gamma_index(512, 2), 1);
        // Explicit formula check on a few odd points.
        for (i, c) in [(1u32, 4096usize), (511, 100), (1023, 999)] {
            let expect = ((i * (c as u32 - 1) + 511) / 1023) as usize;
            assert_eq!(gamma_index(i, c), expect);
        }
        // Degenerate count must not underflow.
        assert_eq!(gamma_index(0, 0), 0);
        assert_eq!(gamma_index(1024, 0), 0);
    }

    #[test]
    fn gamma_lut_endpoints_from_three_planes() {
        // 2-entry table: black and white on every plane.
        let mut planes = [0u16; 6];
        planes[1] = 0xFFFF;
        planes[3] = 0xFFFF;
        planes[5] = 0xFFFF;
        let lut = GammaLut::from_rgb_planes(&planes, 2).unwrap();
        assert_eq!(lut.entry(0), Some([0x0000, 0x0000, 0x0000]));
        assert_eq!(lut.entry(511), Some([0x0000, 0x0000, 0x0000]));
        assert_eq!(lut.entry(512), Some([0xFFFF, 0xFFFF, 0xFFFF]));
        assert_eq!(lut.entry(1024), Some([0xFFFF, 0xFFFF, 0xFFFF]));
    }

    #[test]
    fn gamma_lut_keeps_planes_separate() {
        // R ramp, G inverted, B constant 0x1234.
        let count = 8usize;
        let mut planes = [0u16; 24];
        for i in 0..count {
            planes[i] = (i as u16) * 0x1000;
            planes[count + i] = 0xFFFF - (i as u16) * 0x1000;
            planes[count * 2 + i] = 0x1234;
        }
        let lut = GammaLut::from_rgb_planes(&planes, count).unwrap();
        assert_eq!(lut.entry(0), Some([0x0000, 0xFFFF, 0x1234]));
        assert_eq!(lut.entry(1024), Some([0x7000, 0x8FFF, 0x1234]));
        // Middle entry maps through (512 * 7 + 511) / 1023 = 4.
        assert_eq!(lut.entry(512), Some([0x4000, 0xBFFF, 0x1234]));
        // R | G << 16 packing.
        let e = lut.word(OLUT_HEADER_WORDS + 2 * 512).unwrap();
        assert_eq!(e & 0xffff, 0x4000);
        assert_eq!(e >> 16, 0xBFFF);
        assert_eq!(lut.word(OLUT_HEADER_WORDS + 2 * 512 + 1), Some(0x1234));
    }

    #[test]
    fn gamma_argument_checks() {
        let planes = [0u16; 8];
        assert_eq!(
            GammaLut::from_rgb_planes(&planes, 1),
            Err(GammaError::CountTooSmall)
        );
        assert_eq!(
            GammaLut::from_rgb_planes(&planes, 4097),
            Err(GammaError::CountTooLarge)
        );
        // 8 entries is 24 plane values; a 8-element slice is short.
        assert_eq!(
            GammaLut::from_rgb_planes(&planes, 2),
            Err(GammaError::PlaneSize)
        );
        let good = [0u16; 6];
        assert!(GammaLut::from_rgb_planes(&good, 2).is_ok());
        // The largest accepted table.
        let big = [0x4321u16; GAMMA_COUNT_MAX * 3];
        let lut = GammaLut::from_rgb_planes(&big, GAMMA_COUNT_MAX).unwrap();
        assert_eq!(lut.entry(1024), Some([0x4321, 0x4321, 0x4321]));
    }

    #[test]
    fn byte_image_is_little_endian_and_complete() {
        let lut = GammaLut::identity();
        let mut out = [0u8; OLUT_WORDS * 4];
        assert!(lut.write_bytes_le(&mut out));
        // Entry 0 / channel R sits at byte 32.
        assert_eq!(&out[32..36], &[0x00, 0x00, 0x00, 0x00]);
        // Entry 512 = 0x8000: R word is 0x80008000.
        let off = (OLUT_HEADER_WORDS + 512 * 2) * 4;
        assert_eq!(&out[off..off + 4], &[0x00, 0x80, 0x00, 0x80]);
        // Entry 1024 = 0xffff.
        let off = (OLUT_HEADER_WORDS + 1024 * 2) * 4;
        assert_eq!(&out[off..off + 4], &[0xFF, 0xFF, 0xFF, 0xFF]);
        // A short buffer is refused instead of being overrun.
        let mut small = [0u8; 16];
        assert!(!lut.write_bytes_le(&mut small));
    }

    #[test]
    fn surface_addresses_match_the_cpp() {
        // 0x3DE000000 (the disp_all.py LUT page) + 0x2100.
        assert_eq!(NATIVE_OLUT_SURFACE, 0x3DE002100);
        assert_eq!(lut_surface(true, 0), Some(0x3DE002100));
        // The legacy path needs the scratch allocator past 0xFF90000.
        assert_eq!(lut_surface(false, 0xFF90000), Some(0x1FF1_0000));
        assert_eq!(lut_surface(false, 0xFF8FFFF), None);
        assert_eq!(LEGACY_LUT_SCRATCH_OFFSET, 0xFF80000);
        assert_eq!(OLUT_CTX_DMA, 0xc0d0d006);
        assert_eq!(ILUT_CTX_DMA, 0xc0d0d007);
        assert_eq!(CURSOR_CTX_DMA, 0xc0d0d002);
        assert_eq!(OLUT_RAMIN_OFFSET, 0x20C0);
        assert_eq!(ILUT_RAMIN_OFFSET, 0x20E0);
        assert_eq!(ILUT_CHID, 1);
        assert_eq!(CTXDMA_END_BIAS, 0x2FFF);
    }
}
