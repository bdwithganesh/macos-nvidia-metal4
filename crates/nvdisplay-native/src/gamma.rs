//! Gamma: OS table -> 1024x UNORM16 -> 1025-entry UNORM16 LUT -> readback.
//!
//! Two layers, matching the C++:
//!
//! * `NVDisplay::setGammaTable` validates the OS table (1 or 3 channels of
//!   1..=16-bit entries, up to 16384 entries), resamples it to 1024 entries,
//!   converts with rounding to 16 bits, records whether it is the identity
//!   ramp (tolerance `65535/512`, one 9-bit step) and keeps the 16.16
//!   per-channel scale attributes.
//! * `NVGspControl::gammaSet` builds the head's 1025-entry UNORM16 output LUT
//!   at `LUT_SURFACE + LUT_OLUT_OFFSET` (4 header dwords + 1025 entries, two
//!   dwords each), reads the LUT first and **skips the upload when VRAM
//!   already holds this table** (`gamma-skips`), otherwise writes and reads
//!   back to count mismatched dwords (`gamma-verified`,
//!   `gamma-readback-mismatch`).
//!
//! The VRAM read/write is the [`GammaStore`] boundary; the real store is
//! `NVGspControl::vramAccess`. `NVDisplay`'s `nvgsp-gamma-set`/`-status` calls
//! are the [`crate::shim::GspPlatform`] boundary.

use crate::Return;
use crate::shim::GspPlatform;

/// Entries in NVDisplay's table (`kGammaCount`).
pub const TABLE_ENTRIES: usize = 1024;
/// Entries in the head's output LUT (identity ramp included, 1025th = last).
pub const LUT_ENTRIES: usize = 1025;
/// Header dwords before the LUT entries (`4` VSS words, two dwords each).
pub const LUT_HEADER_WORDS: usize = 4;
/// Total dwords of the LUT surface: `(4 + 1025) * 2`.
pub const LUT_WORDS: usize = (LUT_HEADER_WORDS + LUT_ENTRIES) * 2;
/// Identity tolerance: `65535 / 512` (127), one 9-bit step.
pub const IDENTITY_TOLERANCE: u32 = 65535 / 512;
/// Native615 display bring-up LUT surface (`disp_all.py`).
pub const LUT_SURFACE: u64 = 0x0003_DE00_0000;
/// Offset of the head OLUT inside that surface (the ILUT is at 0).
pub const LUT_OLUT_OFFSET: u64 = 0x2100;
/// Legacy GR-scratch LUT offset (`scratchOffset_ + 0xFF80000`).
pub const LUT_LEGACY_OFFSET: u64 = 0xFF8_0000;

/// Why an OS gamma table was refused (`kIOReturnBadArgument`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GammaError {
    /// `data == NULL`.
    NoData,
    /// `channelCount` is not 1 or 3.
    ChannelCount,
    /// `dataCount == 0` or above 16384.
    DataCount,
    /// `dataWidth == 0` or above 16.
    DataWidth,
    /// The byte buffer is shorter than the declared table.
    BufferTooShort,
}

/// Resampled OS table: three 1024-entry UNORM16 planes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GammaTable {
    /// R, G, B planes; a single-channel OS table is replicated.
    pub planes: [[u16; TABLE_ENTRIES]; 3],
    /// Off by no more than [`IDENTITY_TOLERANCE`] from the ideal ramp.
    pub identity: bool,
}

/// `gamma_index`: resample entry `i` of 1024 into a `count`-entry table.
///
/// The C++ special-cases `count == kGammaCount`; the formula is identical, the
/// branch is kept so the intent survives.
pub fn gamma_index(i: u32, count: u32) -> u32 {
    if count == TABLE_ENTRIES as u32 {
        i
    } else {
        (i * (count - 1) + (TABLE_ENTRIES as u32 - 1) / 2) / (TABLE_ENTRIES as u32 - 1)
    }
}

fn read_sample(data: &[u8], index: usize, wide: bool) -> u32 {
    if wide {
        u32::from(u16::from_le_bytes([data[index * 2], data[index * 2 + 1]]))
    } else {
        u32::from(data[index])
    }
}

impl GammaTable {
    /// `setGammaTable`: validate and convert an OS table.
    ///
    /// `data_width` is the entry width in bits; `<= 8` means one byte per
    /// entry, otherwise two bytes little-endian. The C++ entry point does not
    /// receive the buffer length; this port takes a slice and adds the bounds
    /// check (a divergence that can only reject, never accept).
    pub fn from_os_table(
        channel_count: u32,
        data_count: u32,
        data_width: u32,
        data: &[u8],
    ) -> Result<Self, GammaError> {
        if data.is_empty() {
            return Err(GammaError::NoData);
        }
        if channel_count != 1 && channel_count != 3 {
            return Err(GammaError::ChannelCount);
        }
        if data_count == 0 || data_count > 16_384 {
            return Err(GammaError::DataCount);
        }
        if data_width == 0 || data_width > 16 {
            return Err(GammaError::DataWidth);
        }
        let wide = data_width > 8;
        let bytes = channel_count as usize * data_count as usize * if wide { 2 } else { 1 };
        if data.len() < bytes {
            return Err(GammaError::BufferTooShort);
        }
        let max_in = (1u32 << data_width) - 1;
        let mut table = Self {
            planes: [[0u16; TABLE_ENTRIES]; 3],
            identity: true,
        };
        for c in 0..3usize {
            let src = if channel_count == 1 { 0 } else { c };
            for i in 0..TABLE_ENTRIES {
                let j = gamma_index(i as u32, data_count) as usize;
                let v = read_sample(data, src * data_count as usize + j, wide);
                let out = ((v * 65535 + max_in / 2) / max_in) as u16;
                table.planes[c][i] = out;
                let ideal = (i as u32 * 65535 + (TABLE_ENTRIES as u32 - 1) / 2)
                    / (TABLE_ENTRIES as u32 - 1);
                let d = u32::from(out).abs_diff(ideal);
                if d > IDENTITY_TOLERANCE {
                    table.identity = false;
                }
            }
        }
        Ok(table)
    }

    /// The identity ramp at the LUT's 16-bit precision (the hardware's own
    /// `olutSetup` table, before quantisation to 10 bits).
    pub fn identity() -> Self {
        let mut t = Self {
            planes: [[0u16; TABLE_ENTRIES]; 3],
            identity: true,
        };
        for plane in t.planes.iter_mut() {
            for (i, slot) in plane.iter_mut().enumerate() {
                *slot = ((i as u32 * 65535 + 511) / 1023) as u16;
            }
        }
        t
    }
}

/// The 2058-dword LUT surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GammaLut {
    /// Header (4 entries) then 1025 entries of `R | G << 16`, `B`.
    pub words: [u32; LUT_WORDS],
}

impl Default for GammaLut {
    fn default() -> Self {
        Self {
            words: [0; LUT_WORDS],
        }
    }
}

impl GammaLut {
    /// Builds the 1025-entry UNORM16 table from the 1024-entry OS table.
    ///
    /// Entry 1024 repeats entry 1023 (`i >= 1024 ? 1023 : ...`), and each entry
    /// is two dwords: `R | G << 16` then `B`.
    pub fn from_table(table: &GammaTable) -> Self {
        let mut lut = Self::default();
        for i in 0..LUT_ENTRIES {
            let j = if i >= TABLE_ENTRIES {
                TABLE_ENTRIES - 1
            } else {
                i
            };
            lut.words[8 + i * 2] =
                u32::from(table.planes[0][j]) | (u32::from(table.planes[1][j]) << 16);
            lut.words[9 + i * 2] = u32::from(table.planes[2][j]);
        }
        lut
    }

    /// Entry `i` as `(R, G, B)`.
    pub fn entry(&self, i: usize) -> (u16, u16, u16) {
        let lo = self.words[8 + i * 2];
        let hi = self.words[9 + i * 2];
        (
            (lo & 0xFFFF) as u16,
            (lo >> 16) as u16,
            (hi & 0xFFFF) as u16,
        )
    }
}

/// Number of dwords that differ.
pub fn diff_words(a: &[u32; LUT_WORDS], b: &[u32; LUT_WORDS]) -> u32 {
    a.iter().zip(b.iter()).filter(|(x, y)| x != y).count() as u32
}

/// The VRAM side of `gammaSet`: read/write the whole LUT surface.
///
/// `NVGspControl::vramAccess` chunks these into 1024-dword transfers; the shim
/// is responsible for that and for the surface address.
pub trait GammaStore {
    /// Read the current LUT.
    fn read_lut(&mut self, out: &mut [u32; LUT_WORDS]) -> Return;
    /// Write the LUT.
    fn write_lut(&mut self, lut: &[u32; LUT_WORDS]) -> Return;
}

/// `gammaSet` diagnostics (`NVGspControl-gamma-*`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GammaStats {
    /// `NVGspControl-gamma-sets`: successful programmings, skips included.
    pub sets: u32,
    /// `NVGspControl-gamma-skips`: identical table, upload skipped.
    pub skips: u32,
    /// Readback failed after a write (port diagnostic, not a C++ property).
    pub readback_failures: u32,
    /// Last `gamma-verified`.
    pub last_verified: bool,
    /// Last `gamma-readback-mismatch` (mismatched dwords).
    pub last_mismatch: u32,
    /// Times a readback differed (port diagnostic).
    pub mismatch_events: u32,
}

/// `NVGspControl::gammaSet`, minus the VRAM access.
///
/// Read first; when VRAM already holds exactly this table, skip the upload and
/// count a skip. Otherwise write, read back and count mismatched dwords.
pub fn program(store: &mut impl GammaStore, table: &GammaTable, stats: &mut GammaStats) -> Return {
    let lut = GammaLut::from_table(table);
    let mut back = GammaLut::default();
    let read_ok = store.read_lut(&mut back.words).is_success();
    let unchanged = read_ok && back == lut;
    let mut result = Return::Success;
    if !unchanged {
        result = store.write_lut(&lut.words);
    }
    if !result.is_success() {
        // A failed write leaves the diagnostics of the previous programming
        // untouched (`r == kIOReturnSuccess` guards every property in C++).
        return result;
    }
    stats.sets += 1;
    if unchanged {
        stats.skips += 1;
        stats.last_verified = true;
        stats.last_mismatch = 0;
        return result;
    }
    back = GammaLut::default();
    if store.read_lut(&mut back.words).is_success() {
        let mismatch = diff_words(&back.words, &lut.words);
        stats.last_mismatch = mismatch;
        stats.last_verified = mismatch == 0;
        if mismatch != 0 {
            stats.mismatch_events += 1;
        }
    } else {
        stats.readback_failures += 1;
        stats.last_verified = false;
        stats.last_mismatch = 0;
    }
    result
}

/// The `nvgsp-gamma-status` reply (`UInt32[2]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GammaStatus {
    /// Readback matched.
    pub verified: bool,
    /// Mismatched dwords.
    pub mismatch: u32,
}

/// NVDisplay's `setGammaTable` bookkeeping and the platform calls it makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GammaSession {
    /// `NVDisplay-gamma-sets`.
    pub sets: u32,
    /// `NVDisplay-gamma-identity`.
    pub identity: bool,
    /// `NVDisplay-gamma-applied` (`nvgsp-gamma-set` returned success).
    pub applied: bool,
    /// `NVDisplay-gamma-verified` (from `nvgsp-gamma-status`).
    pub verified: bool,
    /// `NVDisplay-gamma-readback-mismatch`.
    pub mismatch: u32,
    /// `fGammaScale[3]`: per-channel 16.16 scale, 1.0 = 0x10000.
    pub scale: [u32; 3],
}

impl Default for GammaSession {
    fn default() -> Self {
        Self {
            sets: 0,
            identity: true,
            applied: false,
            verified: false,
            mismatch: 0,
            scale: [0x1_0000; 3],
        }
    }
}

impl GammaSession {
    /// Applies a table through `nvgsp-gamma-set` and reads `nvgsp-gamma-status`.
    ///
    /// The C++ returns success to IOFramebuffer even when the upload fails; it
    /// publishes `gamma-applied` instead. This port returns the hardware
    /// result so a caller can log it, and keeps the property-equivalent flags.
    pub fn apply(&mut self, table: &GammaTable, gsp: &mut impl GspPlatform) -> Return {
        self.identity = table.identity;
        let r = gsp.gamma_set(&table.planes);
        self.applied = r.is_success();
        if self.applied {
            self.sets += 1;
            if let Some(status) = gsp.gamma_status() {
                self.verified = status.verified;
                self.mismatch = status.mismatch;
            } else {
                self.verified = false;
            }
        }
        r
    }

    /// `fGammaScale[c]` (read by CoreDisplay's thermal compensation).
    pub fn scale(&self, channel: usize) -> u32 {
        self.scale[channel.min(2)]
    }

    /// `setAttributeForConnection(kConnection*GammaScale)`.
    pub fn set_scale(&mut self, channel: usize, value: u32) {
        if channel < 3 {
            self.scale[channel] = value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec::Vec;

    /// In-memory LUT surface with optional fault injection.
    #[derive(Clone)]
    struct MemStore {
        words: [u32; LUT_WORDS],
        read_fail: bool,
        write_fail: bool,
        corrupt_on_write: Option<(usize, u32)>,
        writes: u32,
    }

    impl Default for MemStore {
        fn default() -> Self {
            Self {
                words: [0; LUT_WORDS],
                read_fail: false,
                write_fail: false,
                corrupt_on_write: None,
                writes: 0,
            }
        }
    }

    impl GammaStore for MemStore {
        fn read_lut(&mut self, out: &mut [u32; LUT_WORDS]) -> Return {
            if self.read_fail {
                return Return::NotReady;
            }
            *out = self.words;
            Return::Success
        }

        fn write_lut(&mut self, lut: &[u32; LUT_WORDS]) -> Return {
            if self.write_fail {
                return Return::IoError;
            }
            self.writes += 1;
            self.words = *lut;
            if let Some((index, mask)) = self.corrupt_on_write {
                self.words[index] ^= mask;
            }
            Return::Success
        }
    }

    fn u8_table(values: &[u8], channels: u32) -> GammaTable {
        GammaTable::from_os_table(channels, values.len() as u32 / channels, 8, values)
            .expect("valid table")
    }

    #[test]
    fn endpoints_and_identity() {
        // Two-entry 8-bit ramp: 0 for the first half, 0xFFFF for the second.
        let t = u8_table(&[0, 255], 1);
        assert_eq!(t.planes[0][0], 0);
        assert_eq!(t.planes[0][511], 0);
        assert_eq!(t.planes[0][512], 0xFFFF);
        assert_eq!(t.planes[0][1023], 0xFFFF);
        // A two-entry ramp is a step, not the identity ramp.
        assert!(!t.identity);

        let lut = GammaLut::from_table(&t);
        assert_eq!(lut.entry(0), (0, 0, 0));
        assert_eq!(lut.entry(511), (0, 0, 0));
        assert_eq!(lut.entry(512), (0xFFFF, 0xFFFF, 0xFFFF));
        // Entry 1024 repeats entry 1023.
        assert_eq!(lut.entry(1024), lut.entry(1023));
        // Header dwords stay zero.
        assert_eq!(&lut.words[..8], &[0u32; 8]);

        // A 3-channel table: R ramps, G inverted, B flat 0x80.
        let mut bytes = Vec::new();
        for i in 0..=255u8 {
            bytes.push(i);
        }
        for i in 0..=255u8 {
            bytes.push(255 - i);
        }
        bytes.resize(bytes.len() + 256, 0x80);
        let t = GammaTable::from_os_table(3, 256, 8, &bytes).expect("valid");
        assert_eq!(t.planes[0][0], 0);
        assert_eq!(t.planes[0][1023], 0xFFFF);
        assert_eq!(t.planes[1][0], 0xFFFF);
        assert_eq!(t.planes[1][1023], 0);
        assert_eq!(t.planes[2][0], 0x8080);
        // Green is inverted, so the table is not an identity ramp.
        assert!(!t.identity);
    }

    #[test]
    fn identity_detection_rejects_a_tweaked_midpoint() {
        // The identity table is 1024 entries of 16 bits: 1:1, deviation <= 1.
        let mut bytes: Vec<u8> = Vec::new();
        for i in 0..1024u32 {
            let v = ((i * 65535 + 511) / 1023) as u16;
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        let t = GammaTable::from_os_table(1, 1024, 16, &bytes).expect("valid");
        assert!(t.identity);
        // A 300-count deviation at the midpoint exceeds one 9-bit step.
        let mut tweaked = bytes.clone();
        let mid = 512 * 2;
        let v = u16::from_le_bytes([tweaked[mid], tweaked[mid + 1]]) + 300;
        tweaked[mid..mid + 2].copy_from_slice(&v.to_le_bytes());
        let t = GammaTable::from_os_table(1, 1024, 16, &tweaked).expect("valid");
        assert!(!t.identity);
    }

    #[test]
    fn short_8bit_ramp_is_not_identity() {
        // Preserved quirk: the 256 -> 1024 resample puts the ideal at i=2 at
        // 128 while the nearest 8-bit sample is 0, so even a perfect 8-bit
        // ramp deviates by 128 and fails the 127 tolerance. The C++ compares
        // every resampled index the same way.
        let bytes: Vec<u8> = (0..=255u8).collect();
        let t = GammaTable::from_os_table(1, 256, 8, &bytes).expect("valid");
        assert!(!t.identity);
        // A 1024-entry 16-bit ramp is the identity.
        assert!(GammaTable::identity().identity);
    }

    #[test]
    fn sixteen_bit_and_resampling_inputs() {
        // 16-bit entries, 1 channel: 0 and 0xFFFF.
        let data = [0x00u8, 0x00, 0xFF, 0xFF];
        let t = GammaTable::from_os_table(1, 2, 16, &data).expect("valid");
        assert_eq!(t.planes[0][0], 0);
        assert_eq!(t.planes[0][1023], 0xFFFF);

        // A 3-entry table maps i<=255 -> 0, 256..767 -> 1, >=768 -> 2.
        let data = [10u8, 20, 30];
        let t = GammaTable::from_os_table(1, 3, 8, &data).expect("valid");
        assert_eq!(gamma_index(0, 3), 0);
        assert_eq!(gamma_index(255, 3), 0);
        assert_eq!(gamma_index(256, 3), 1);
        assert_eq!(gamma_index(767, 3), 1);
        assert_eq!(gamma_index(768, 3), 2);
        assert_eq!(gamma_index(1023, 3), 2);
        assert_eq!(t.planes[0][0], ((10u32 * 65535 + 127) / 255) as u16);
        assert_eq!(t.planes[0][512], ((20u32 * 65535 + 127) / 255) as u16);
        assert_eq!(t.planes[0][1023], ((30u32 * 65535 + 127) / 255) as u16);

        // 1024 entries map 1:1.
        assert_eq!(gamma_index(513, 1024), 513);
    }

    #[test]
    fn invalid_os_tables_are_rejected() {
        assert_eq!(
            GammaTable::from_os_table(1, 1, 8, &[]),
            Err(GammaError::NoData)
        );
        assert_eq!(
            GammaTable::from_os_table(2, 1, 8, &[0]),
            Err(GammaError::ChannelCount)
        );
        assert_eq!(
            GammaTable::from_os_table(1, 0, 8, &[0]),
            Err(GammaError::DataCount)
        );
        assert_eq!(
            GammaTable::from_os_table(1, 20_000, 8, &[0]),
            Err(GammaError::DataCount)
        );
        assert_eq!(
            GammaTable::from_os_table(1, 1, 0, &[0]),
            Err(GammaError::DataWidth)
        );
        assert_eq!(
            GammaTable::from_os_table(1, 1, 17, &[0]),
            Err(GammaError::DataWidth)
        );
        assert_eq!(
            GammaTable::from_os_table(3, 4, 16, &[0; 4]),
            Err(GammaError::BufferTooShort)
        );
    }

    #[test]
    fn clean_programming_verifies_and_counts_sets() {
        let t = u8_table(&[0, 255], 1);
        let mut store = MemStore::default();
        let mut stats = GammaStats::default();
        assert_eq!(program(&mut store, &t, &mut stats), Return::Success);
        assert_eq!(store.writes, 1);
        assert_eq!(stats.sets, 1);
        assert_eq!(stats.skips, 0);
        assert!(stats.last_verified);
        assert_eq!(stats.last_mismatch, 0);
        assert_eq!(stats.mismatch_events, 0);
        // The store now holds the table.
        assert_eq!(store.words, GammaLut::from_table(&t).words);
    }

    #[test]
    fn identical_table_is_not_re_uploaded() {
        let t = u8_table(&[0, 255], 1);
        let mut store = MemStore::default();
        let mut stats = GammaStats::default();
        program(&mut store, &t, &mut stats);
        program(&mut store, &t, &mut stats);
        assert_eq!(store.writes, 1);
        assert_eq!(stats.sets, 2);
        assert_eq!(stats.skips, 1);
        assert!(stats.last_verified);
    }

    #[test]
    fn readback_mismatch_is_counted() {
        let t = u8_table(&[0, 255], 1);
        // Corrupt one dword after the write, as a wrong LUT surface would.
        let mut store = MemStore {
            corrupt_on_write: Some((8 + 2 * 512, 0x1)),
            ..MemStore::default()
        };
        let mut stats = GammaStats::default();
        assert_eq!(program(&mut store, &t, &mut stats), Return::Success);
        assert!(!stats.last_verified);
        assert_eq!(stats.last_mismatch, 1);
        assert_eq!(stats.mismatch_events, 1);
        assert_eq!(stats.sets, 1);
    }

    #[test]
    fn failed_write_keeps_diagnostics() {
        let t = u8_table(&[0, 255], 1);
        let mut store = MemStore {
            write_fail: true,
            ..MemStore::default()
        };
        let mut stats = GammaStats::default();
        assert_eq!(program(&mut store, &t, &mut stats), Return::IoError);
        assert_eq!(stats.sets, 0);
        assert_eq!(store.writes, 0);
        assert!(!stats.last_verified);
    }

    #[test]
    fn unreadable_lut_still_programs_but_cannot_verify() {
        let t = u8_table(&[0, 255], 1);
        let mut store = MemStore {
            read_fail: true,
            ..MemStore::default()
        };
        let mut stats = GammaStats::default();
        assert_eq!(program(&mut store, &t, &mut stats), Return::Success);
        assert_eq!(store.writes, 1);
        assert_eq!(stats.sets, 1);
        assert!(!stats.last_verified);
        assert_eq!(stats.readback_failures, 1);
    }

    #[test]
    fn session_apply_publishes_and_skips() {
        use crate::shim::mock::MockGsp;
        let mut gsp = MockGsp::default();
        let table = GammaTable::identity();
        let mut session = GammaSession::default();
        assert_eq!(session.apply(&table, &mut gsp), Return::Success);
        assert_eq!(session.sets, 1);
        assert!(session.identity && session.applied && session.verified);
        assert_eq!(session.mismatch, 0);
        assert_eq!(gsp.gamma_store.writes, 1);
        // WindowServer re-sends the same ramp: no second upload.
        assert_eq!(session.apply(&table, &mut gsp), Return::Success);
        assert_eq!(session.sets, 2);
        assert_eq!(gsp.gamma_store.writes, 1);
        assert_eq!(gsp.gamma_stats.skips, 1);
    }

    #[test]
    fn session_apply_failure_and_mismatch() {
        use crate::shim::mock::{MockGammaStore, MockGsp};
        let mut gsp = MockGsp {
            gamma_set_result: Some(Return::NotReady),
            ..MockGsp::default()
        };
        let mut session = GammaSession::default();
        assert_eq!(
            session.apply(&GammaTable::identity(), &mut gsp),
            Return::NotReady
        );
        assert!(!session.applied);
        assert_eq!(session.sets, 0);
        assert!(!session.verified);

        // A corrupt LUT surface makes the readback disagree.
        let mut gsp = MockGsp {
            gamma_store: MockGammaStore {
                corrupt: Some((9, 1)),
                ..MockGammaStore::default()
            },
            ..MockGsp::default()
        };
        let mut session = GammaSession::default();
        assert_eq!(
            session.apply(&GammaTable::identity(), &mut gsp),
            Return::Success
        );
        assert!(session.applied);
        assert!(!session.verified);
        assert_eq!(session.mismatch, 1);

        // Per-channel 16.16 scale attributes.
        let mut session = GammaSession::default();
        assert_eq!(session.scale(0), 0x1_0000);
        session.set_scale(1, 0x8000);
        assert_eq!(session.scale(1), 0x8000);
        session.set_scale(3, 0); // out of range: ignored
        assert_eq!(session.scale(2), 0x1_0000);
    }
}
