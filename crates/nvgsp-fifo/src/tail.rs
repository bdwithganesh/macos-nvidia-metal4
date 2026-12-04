//! Exact host-tail word sequences written by `submitRing` and
//! `submitSegments`.
//!
//! Sources:
//!
//! * `submitRing` tail (`NVGspControl.cpp:7267-7270`):
//!   `{0x20050017, semVa_low, semVa_high, seq, 0, 0x00100001, 0x20010008, 0}`
//! * `submitSegments` fence (`NVGspControl.cpp:4792-4795`), which differs only in
//!   the release word: `noWfi ? 0x00000001 : 0x00100001`.
//! * Optional GPU stamp release (`4792-4791`, emitted only when the CPU queue
//!   is not used): `{0x20050017, stampVa_low, stampVa_high, value, 0, 0x00100001}`.
//! * Optional coherence prologue word at the head of the tail (`4781`) plus the
//!   three-word prologue written immediately after the tail (`4777`).
//!
//! Every word order below is a golden vector in the tests, not a reconstruction.

use alloc::vec::Vec;

/// `0x20050017`: SEM_EXECUTE on the host push (subchannel 5, method 0x017).
pub const SEM_EXECUTE: u32 = 0x2005_0017;
/// `0x20010008`: NON_STALL_INTERRUPT after the release.
pub const NON_STALL_INTERRUPT: u32 = 0x2001_0008;
/// `0x00100001`: release with WFI (the default tail).
pub const SEM_RELEASE_WFI: u32 = 0x0010_0001;
/// `0x00000001`: release without WFI, from `engine & 0x100` (admin diagnostic).
pub const SEM_RELEASE_NO_WFI: u32 = 0x0000_0001;
/// `0x80000014`: IMMD `SET_REFERENCE 0`, head of the coherence tail.
pub const IMMD_SET_REFERENCE: u32 = 0x8000_0014;
/// `0x2001000d`: MEM_OP_D `L2_SYSMEM_INVALIDATE`.
pub const MEM_OP_D_L2_INVALIDATE: u32 = 0x2001_000d;
/// `0x70000000`: MEM_OP_D operand word.
pub const MEM_OP_D_OPERAND: u32 = 0x7000_0000;

/// The three-word prologue written after the tail when GPU-cacheable sysmem
/// was ever bound (`NVGspControl.cpp:4777`). It is queued *first* in the
/// GPFIFO even though it occupies the bytes following the tail.
pub const COHERENCE_PROLOGUE: [u32; 3] =
    [IMMD_SET_REFERENCE, MEM_OP_D_L2_INVALIDATE, MEM_OP_D_OPERAND];

/// Dwords in one semaphore release tail.
pub const FENCE_TAIL_WORDS: usize = 8;
/// Dwords in one GPU stamp release.
pub const STAMP_RELEASE_WORDS: usize = 6;
/// Maximum tail: coherence word + stamp release + fence.
pub const MAX_SEGMENT_TAIL_WORDS: usize = 1 + STAMP_RELEASE_WORDS + FENCE_TAIL_WORDS;

/// One `SEM_EXECUTE` release of `seq` into `sem_va`, followed by the non-stall
/// interrupt. `no_wfi` selects the `0x00000001` release word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemRelease {
    pub sem_va: u64,
    pub seq: u32,
    pub no_wfi: bool,
}

impl SemRelease {
    pub const WORDS: usize = FENCE_TAIL_WORDS;

    #[must_use]
    pub const fn wfi(sem_va: u64, seq: u32) -> Self {
        Self {
            sem_va,
            seq,
            no_wfi: false,
        }
    }

    #[must_use]
    pub const fn no_wfi(sem_va: u64, seq: u32) -> Self {
        Self {
            sem_va,
            seq,
            no_wfi: true,
        }
    }

    /// The eight dwords, in write order.
    #[must_use]
    pub fn words(self) -> [u32; Self::WORDS] {
        [
            SEM_EXECUTE,
            (self.sem_va & 0xffff_fffc) as u32,
            ((self.sem_va >> 32) & 0xff) as u32,
            self.seq,
            0,
            if self.no_wfi {
                SEM_RELEASE_NO_WFI
            } else {
                SEM_RELEASE_WFI
            },
            NON_STALL_INTERRUPT,
            0,
        ]
    }
}

/// One GPU-side IOAccel stamp release (`stampVa`, value).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuStamp {
    pub va: u64,
    pub value: u32,
}

impl GpuStamp {
    pub const WORDS: usize = STAMP_RELEASE_WORDS;

    #[must_use]
    pub const fn new(va: u64, value: u32) -> Self {
        Self { va, value }
    }

    /// The six dwords, in write order.
    #[must_use]
    pub fn words(self) -> [u32; Self::WORDS] {
        [
            SEM_EXECUTE,
            (self.va & 0xffff_fffc) as u32,
            ((self.va >> 32) & 0xff) as u32,
            self.value,
            0,
            SEM_RELEASE_WFI,
        ]
    }
}

/// Build the `submitSegments` tail.
///
/// Order: optional coherence head word, optional GPU stamp release, then the
/// ring's own fence. Length is `coherent as usize + 6 * stamp + 8`.
#[must_use]
pub fn segment_tail(coherent: bool, stamp: Option<GpuStamp>, fence: SemRelease) -> Vec<u32> {
    let mut tail = Vec::with_capacity(MAX_SEGMENT_TAIL_WORDS);
    if coherent {
        tail.push(IMMD_SET_REFERENCE);
    }
    if let Some(stamp) = stamp {
        tail.extend_from_slice(&stamp.words());
    }
    tail.extend_from_slice(&fence.words());
    tail
}

#[cfg(test)]
mod tests {
    use super::*;

    const GR_SEM_VA: u64 = 0x1_0400_0000 + 0x29FF_000;

    #[test]
    fn golden_gr_fence_tail() {
        // 0x104000000 + 0x29FF000 = 0x1069FF000
        assert_eq!(GR_SEM_VA, 0x1069_ff000);
        assert_eq!(
            SemRelease::wfi(GR_SEM_VA, 1).words(),
            [
                0x2005_0017,
                0x069f_f000,
                0x0000_0001,
                0x0000_0001,
                0,
                0x0010_0001,
                0x2001_0008,
                0
            ]
        );
    }

    #[test]
    fn golden_ce_fence_tail() {
        // CE ring semaphore: kCeVa + 0x1F0000, kCeVa = 0x108E00000.
        let sem = 0x108E_00000u64 + 0x1F_0000;
        assert_eq!(sem, 0x108f_f0000);
        assert_eq!(
            SemRelease::wfi(sem, 0xdead_beef).words(),
            [
                0x2005_0017,
                0x08ff_0000,
                0x0000_0001,
                0xdead_beef,
                0,
                0x0010_0001,
                0x2001_0008,
                0
            ]
        );
    }

    #[test]
    fn golden_no_wfi_variant_changes_only_word_5() {
        let wfi = SemRelease::wfi(GR_SEM_VA, 7).words();
        let nowfi = SemRelease::no_wfi(GR_SEM_VA, 7).words();
        assert_eq!(nowfi[5], 0x0000_0001);
        for i in [0, 1, 2, 3, 4, 6, 7] {
            assert_eq!(wfi[i], nowfi[i], "word {i}");
        }
        // Clearing WFI must not clear the RELEASE bit 0.
        assert_eq!(nowfi[5] & 1, 1);
    }

    #[test]
    fn golden_stamp_release() {
        // Stamp region base: 0x104000000 + 0x29F0000, stamp at +0x40.
        let va = 0x1040_00000u64 + 0x29F_0000 + 0x40;
        assert_eq!(va, 0x1069_f0040);
        assert_eq!(
            GpuStamp::new(va, 7).words(),
            [0x2005_0017, 0x069f_0040, 0x0000_0001, 7, 0, 0x0010_0001]
        );
    }

    #[test]
    fn stamp_release_always_uses_wfi() {
        // submitSegments never applies the engine's no-WFI bit to a stamp.
        let words = GpuStamp::new(GR_SEM_VA, 3).words();
        assert_eq!(words[5], SEM_RELEASE_WFI);
    }

    #[test]
    fn golden_segment_tail_full() {
        let fence = SemRelease::wfi(GR_SEM_VA, 2);
        let stamp = GpuStamp::new(0x1069_f0040, 7);
        let tail = segment_tail(true, Some(stamp), fence);
        assert_eq!(tail.len(), 15);
        assert_eq!(
            tail,
            [
                0x8000_0014, // coherence head
                0x2005_0017,
                0x069f_0040,
                0x0000_0001,
                7,
                0,
                0x0010_0001, // stamp
                0x2005_0017,
                0x069f_f000,
                0x0000_0001,
                2,
                0,
                0x0010_0001, // fence
                0x2001_0008,
                0
            ]
        );
    }

    #[test]
    fn golden_segment_tail_fence_only() {
        let tail = segment_tail(false, None, SemRelease::wfi(GR_SEM_VA, 3));
        assert_eq!(tail, SemRelease::wfi(GR_SEM_VA, 3).words());
        assert_eq!(tail.len(), FENCE_TAIL_WORDS);
    }

    #[test]
    fn golden_segment_tail_stamp_no_coherence() {
        let tail = segment_tail(
            false,
            Some(GpuStamp::new(0x1069_f0040, 9)),
            SemRelease::wfi(GR_SEM_VA, 4),
        );
        assert_eq!(tail.len(), 14);
        assert_eq!(&tail[..6], &GpuStamp::new(0x1069_f0040, 9).words());
        assert_eq!(&tail[6..], &SemRelease::wfi(GR_SEM_VA, 4).words());
    }

    #[test]
    fn golden_coherence_prologue() {
        assert_eq!(COHERENCE_PROLOGUE, [0x8000_0014, 0x2001_000d, 0x7000_0000]);
        assert_eq!(COHERENCE_PROLOGUE.len(), 3);
        // The head word is the same IMMD write that starts the tail.
        assert_eq!(COHERENCE_PROLOGUE[0], IMMD_SET_REFERENCE);
    }

    #[test]
    fn va_low_bits_are_dropped_from_release_addresses() {
        let tail = SemRelease::wfi(GR_SEM_VA | 3, 1).words();
        assert_eq!(tail[1], 0x069f_f000);
        let stamp = GpuStamp::new(0x1069_f0043, 1).words();
        assert_eq!(stamp[1], 0x069f_0040);
    }
}
