//! GPFIFO entry encoding, exactly as `nvgsp::execEntryHigh` builds it.
//!
//! Source: `NVGspCore/NVGspExec.hpp:12-23`
//!
//! ```c
//! inline bool execSegmentValid(uint64_t va, uint32_t dwords, uint32_t flags) {
//!     return !(va & 3) && va < (1ull << 40) && dwords && dwords < (1u << 21) &&
//!            uint64_t(dwords) * 4 <= (1ull << 40) - va &&
//!            !(flags & ~kExecSupportedFlags);
//! }
//!
//! inline uint32_t execEntryHigh(uint64_t va, uint32_t dwords, uint32_t flags) {
//!     return uint32_t((va >> 32) & 0xff) | (dwords << 10) |
//!            ((flags & kExecNoPrefetch) ? 0x80000000u : 0);
//! }
//! ```
//!
//! A GPFIFO entry is two dwords:
//!
//! * dword 0: bits 31:2 = VA bits 31:2, bits 1:0 = 0 (the low VA two bits are
//!   dropped, the entry only addresses 4-byte aligned pushes),
//! * dword 1: bits 7:0 = VA bits 39:32, bits 30:10 = push length in dwords
//!   (21 bits), bit 31 = `NVC56F_GP_ENTRY1_SYNC_WAIT` (the source calls this
//!   `NO_PREFETCH`), bits 9:8 = 0.

use core::fmt;

/// `kExecNoPrefetch`, the only flag bit the source accepts.
pub const EXEC_NO_PREFETCH: u32 = 1 << 0;
/// `kExecSupportedFlags`.
pub const EXEC_SUPPORTED_FLAGS: u32 = EXEC_NO_PREFETCH;
/// `kExecMaxSegments`: the selector-21 path accepts at most this many segments.
pub const EXEC_MAX_SEGMENTS: u32 = 64;

/// Shift of the 21-bit push-length field inside the high dword.
pub const GP_ENTRY_LEN_SHIFT: u32 = 10;
/// Mask of the 21-bit push-length field before shifting.
pub const GP_ENTRY_LEN_MASK: u32 = (1 << 21) - 1;
/// Highest representable push length in dwords (`dwords < 1 << 21`).
pub const GP_ENTRY_MAX_DWORDS: u32 = GP_ENTRY_LEN_MASK;
/// Mask of the high VA byte in the entry high dword.
pub const GP_ENTRY_VA_HIGH_MASK: u32 = 0xff;
/// `NVC56F_GP_ENTRY1_SYNC_WAIT` (bit 31 of the high dword).
pub const GP_ENTRY_SYNC_WAIT: u32 = 1 << 31;
/// The source VA limit: `va < 1 << 40`.
pub const GP_ENTRY_VA_LIMIT: u64 = 1 << 40;
/// Alignment required of every push VA.
pub const GP_ENTRY_ALIGN: u64 = 4;

/// Reasons a [`Segment`] fails the source's `execSegmentValid` check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentError {
    /// `va & 3 != 0`.
    UnalignedVa,
    /// `va >= 1 << 40`.
    VaOutOfRange,
    /// `dwords == 0`.
    Empty,
    /// `dwords >= 1 << 21`.
    TooLong,
    /// `dwords * 4` runs past the 40-bit VA window.
    BeyondVaWindow,
    /// A flag other than [`EXEC_NO_PREFETCH`] was requested.
    UnsupportedFlags(u32),
}

impl fmt::Display for SegmentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnalignedVa => f.write_str("push VA is not 4-byte aligned"),
            Self::VaOutOfRange => f.write_str("push VA is outside the 40-bit window"),
            Self::Empty => f.write_str("push length is zero"),
            Self::TooLong => f.write_str("push length exceeds 21 bits of dwords"),
            Self::BeyondVaWindow => f.write_str("push length crosses the 40-bit VA window"),
            Self::UnsupportedFlags(flags) => write!(f, "unsupported exec flags {flags:#x}"),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for SegmentError {}

/// One host-visible push segment: VA, length in dwords and flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub va: u64,
    pub dwords: u32,
    pub flags: u32,
}

impl Segment {
    #[must_use]
    pub const fn new(va: u64, dwords: u32, flags: u32) -> Self {
        Self { va, dwords, flags }
    }

    /// Port of `nvgsp::execSegmentValid`.
    ///
    /// # Errors
    ///
    /// Returns the first failing precondition in source order.
    pub fn validate(&self) -> Result<(), SegmentError> {
        if self.va & (GP_ENTRY_ALIGN - 1) != 0 {
            return Err(SegmentError::UnalignedVa);
        }
        if self.va >= GP_ENTRY_VA_LIMIT {
            return Err(SegmentError::VaOutOfRange);
        }
        if self.dwords == 0 {
            return Err(SegmentError::Empty);
        }
        if self.dwords >= (1 << 21) {
            return Err(SegmentError::TooLong);
        }
        if u64::from(self.dwords) * 4 > GP_ENTRY_VA_LIMIT - self.va {
            return Err(SegmentError::BeyondVaWindow);
        }
        if self.flags & !EXEC_SUPPORTED_FLAGS != 0 {
            return Err(SegmentError::UnsupportedFlags(self.flags));
        }
        Ok(())
    }

    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.validate().is_ok()
    }
}

/// Port of `nvgsp::execSegmentValid`.
#[must_use]
pub fn exec_segment_valid(va: u64, dwords: u32, flags: u32) -> bool {
    Segment::new(va, dwords, flags).is_valid()
}

/// The low dword of a GPFIFO entry (`pbVa & 0xfffffffc`).
#[must_use]
pub fn entry_low(va: u64) -> u32 {
    (va & 0xffff_fffc) as u32
}

/// Port of `nvgsp::execEntryHigh`.
///
/// The caller is responsible for validating the segment with
/// [`exec_segment_valid`] first, exactly like the C call sites which call it
/// in `submitSegments` before any entry is built. Bits above the 21-bit length
/// field are truncated the same way the C `uint32_t` shift truncates them.
#[must_use]
pub fn entry_high(va: u64, dwords: u32, flags: u32) -> u32 {
    ((va >> 32) as u32 & GP_ENTRY_VA_HIGH_MASK)
        | (dwords << GP_ENTRY_LEN_SHIFT)
        | if flags & EXEC_NO_PREFETCH != 0 {
            GP_ENTRY_SYNC_WAIT
        } else {
            0
        }
}

/// A decoded GPFIFO entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpEntry {
    /// Push VA with the low two bits cleared.
    pub va: u64,
    /// Push length in dwords.
    pub dwords: u32,
    /// Only [`EXEC_NO_PREFETCH`] can be encoded; everything else is zero.
    pub flags: u32,
}

impl GpEntry {
    /// Number of dwords of one GPFIFO entry.
    pub const WORDS: usize = 2;

    #[must_use]
    pub const fn new(va: u64, dwords: u32, flags: u32) -> Self {
        Self { va, dwords, flags }
    }

    /// Encode into the two GPFIFO dwords.
    #[must_use]
    pub fn encode(self) -> [u32; Self::WORDS] {
        [
            entry_low(self.va),
            entry_high(self.va, self.dwords, self.flags),
        ]
    }

    /// Decode the two GPFIFO dwords.
    ///
    /// The reserved low two bits of `words[0]` and bits 9:8 of `words[1]` are
    /// zero in every host-built entry and are ignored here.
    #[must_use]
    pub fn decode(words: [u32; Self::WORDS]) -> Self {
        let lo = words[0];
        let hi = words[1];
        Self {
            va: u64::from(lo & 0xffff_fffc) | (u64::from(hi & GP_ENTRY_VA_HIGH_MASK) << 32),
            dwords: (hi >> GP_ENTRY_LEN_SHIFT) & GP_ENTRY_LEN_MASK,
            flags: (hi >> 31) & 1,
        }
    }

    /// Bit 31 of the high dword: PBDMA waits for the preceding sync.
    #[must_use]
    pub const fn sync_wait(self) -> bool {
        self.flags & EXEC_NO_PREFETCH != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_entry_words() {
        // GR pushbuffer at VRAM 0x104000000 + 0x2990000, 10 dwords.
        let e = GpEntry::new(0x10699_0000, 10, 0);
        assert_eq!(e.encode(), [0x0699_0000, 0x0000_2801]);

        // A 3-word prologue at the tail's next slot boundary.
        let e = GpEntry::new(0x10699_013c, 3, 0);
        assert_eq!(e.encode(), [0x0699_013c, 0x0000_0c01]);

        // CE ring at 0x108E10000.
        let e = GpEntry::new(0x108e_10000, 0x1f, 0);
        assert_eq!(e.encode(), [0x08e1_0000, 0x0000_7c01]);
    }

    #[test]
    fn no_prefetch_sets_bit_31() {
        assert_eq!(entry_high(0x10699_0000, 10, EXEC_NO_PREFETCH), 0x8000_2801);
        assert!(GpEntry::new(0x10699_0000, 10, EXEC_NO_PREFETCH).sync_wait());
        assert!(!GpEntry::new(0x10699_0000, 10, 0).sync_wait());
    }

    #[test]
    fn high_va_byte_and_masks() {
        // Highest valid VA: 2^40 - 4.
        assert_eq!(entry_low(GP_ENTRY_VA_LIMIT - 4), 0xffff_fffc);
        assert_eq!(entry_high(GP_ENTRY_VA_LIMIT - 4, 1, 0), 0x0000_0400 | 0xff);
        // VA bits 31:2 are kept, bits 1:0 dropped.
        assert_eq!(entry_low(0x1234_567f), 0x1234_567c);
        assert_eq!(entry_high(0x1234_567f, 1, 0), 0x0000_0400);
    }

    #[test]
    fn roundtrip_boundaries() {
        for va in [
            0u64,
            0x1040_0000,
            0x1069_ff00,
            0xff_ffff_fffcu64,
            GP_ENTRY_VA_LIMIT - 4,
        ] {
            for dwords in [1u32, 2, 0x1f, 0x100, GP_ENTRY_LEN_MASK] {
                for flags in [0u32, EXEC_NO_PREFETCH] {
                    let e = GpEntry::new(va, dwords, flags);
                    assert_eq!(GpEntry::decode(e.encode()), e, "va={va:#x} len={dwords}");
                }
            }
        }
    }

    #[test]
    fn decode_ignores_reserved_bits() {
        // Host entries never set bits 1:0 of the low word or bits 9:8 of the high word.
        let e = GpEntry::decode([0x0699_0003, 0x0000_2b01]);
        assert_eq!(e.va, 0x10699_0000);
        assert_eq!(e.dwords, 10);
        assert_eq!(e.flags, 0);
    }

    #[test]
    fn length_field_is_21_bits_below_bit_31() {
        let hi = entry_high(0, GP_ENTRY_LEN_MASK, 0);
        assert_eq!(hi, 0x7fff_fc00);
        assert_eq!((hi >> 10) & GP_ENTRY_LEN_MASK, GP_ENTRY_LEN_MASK);
        let hi = entry_high(0, GP_ENTRY_LEN_MASK, EXEC_NO_PREFETCH);
        assert_eq!(hi, 0xffff_fc00);
    }

    #[test]
    fn segment_valid_matches_source_boundaries() {
        assert!(exec_segment_valid(0, 1, 0));
        assert!(!exec_segment_valid(1, 1, 0));
        assert!(!exec_segment_valid(2, 1, 0));
        assert!(!exec_segment_valid(0, 0, 0));
        assert!(exec_segment_valid(0, (1 << 21) - 1, 0));
        assert!(!exec_segment_valid(0, 1 << 21, 0));
        assert!(!exec_segment_valid(1 << 40, 1, 0));
        assert!(exec_segment_valid((1 << 40) - 4, 1, 0));
        assert!(!exec_segment_valid(0, 1, 2));
        assert!(!exec_segment_valid(0, 1, 0xffff_fffe));
        assert!(exec_segment_valid(0, 1, EXEC_NO_PREFETCH));
    }

    #[test]
    fn segment_valid_rejects_length_past_va_window() {
        // (1 << 40) - 64 can hold at most 15 dwords.
        let va = (1u64 << 40) - 64;
        assert!(exec_segment_valid(va, 16, 0));
        assert!(!exec_segment_valid(va, 17, 0));
        // 2^21 dwords is 8 MiB; only one dword fits before the window end.
        assert!(exec_segment_valid((1u64 << 40) - 4, 1, 0));
        assert!(!exec_segment_valid((1u64 << 40) - 4, 2, 0));
    }

    #[test]
    fn segment_errors_are_ordered_like_the_source() {
        assert_eq!(
            Segment::new(1, 0, 0).validate(),
            Err(SegmentError::UnalignedVa)
        );
        assert_eq!(
            Segment::new(1 << 40, 1, 0).validate(),
            Err(SegmentError::VaOutOfRange)
        );
        assert_eq!(Segment::new(0, 0, 0).validate(), Err(SegmentError::Empty));
        assert_eq!(
            Segment::new(0, 1 << 21, 0).validate(),
            Err(SegmentError::TooLong)
        );
        assert_eq!(
            Segment::new((1 << 40) - 4, 2, 0).validate(),
            Err(SegmentError::BeyondVaWindow)
        );
        assert_eq!(
            Segment::new(0, 1, 4).validate(),
            Err(SegmentError::UnsupportedFlags(4))
        );
        assert_eq!(Segment::new(0, 1, 0).validate(), Ok(()));
    }
}
