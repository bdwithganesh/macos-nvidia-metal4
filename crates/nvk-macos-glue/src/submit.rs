//! Submission-shaping glue: 64-segment batches, chain validation and the GPU
//! semaphore-acquire push slots.
//!
//! Source: `vk-macos/nvkmd_macos_submit.h` (the `macos_exec_*` inline helpers),
//! `nvkmd_macos.c:681-724` (`macos_acquire_words`,
//! `macos_ctx_build_acquires`) and `nvkmd_macos.c:773-807`
//! (`macos_ctx_exec`).

use crate::abi::{ACQ_MAX, ACQ_SLOT_DWORDS, ACQ_WORDS, EXEC_MAX, EXEC_NO_PREFETCH};

/// One pending push, as NVK hands it to `nvkmd_ctx_exec`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ExecEntry {
    pub addr: u64,
    pub size_bytes: u64,
    pub incomplete: bool,
    pub no_prefetch: bool,
}

impl ExecEntry {
    pub const fn complete(addr: u64, size_bytes: u64) -> Self {
        Self {
            addr,
            size_bytes,
            incomplete: false,
            no_prefetch: false,
        }
    }

    pub const fn incomplete(addr: u64, size_bytes: u64) -> Self {
        Self {
            addr,
            size_bytes,
            incomplete: true,
            no_prefetch: false,
        }
    }

    /// Dword count handed to selector 21.
    pub const fn dwords(self) -> u32 {
        (self.size_bytes / 4) as u32
    }

    /// Per-segment flag word: the NO_PREFETCH bit only when the kext advertises
    /// it and the push asked for it (`nvkmd_macos.c:787-792`).
    pub const fn flags(self, kext_supported: u32) -> u32 {
        if self.no_prefetch {
            kext_supported & EXEC_NO_PREFETCH
        } else {
            0
        }
    }
}

/// `macos_exec_chains_valid`.
///
/// No fence may appear inside a split method, so an entry marked `incomplete`
/// must be followed by another entry of the same chain within the batch.
pub fn exec_chains_valid(execs: &[ExecEntry]) -> bool {
    let mut chain = 0usize;
    for entry in execs {
        chain += 1;
        if chain > EXEC_MAX {
            return false;
        }
        if !entry.incomplete {
            chain = 0;
        }
    }
    chain == 0
}

/// `macos_exec_batch_count`: trim trailing entries that would split a chain at
/// the batch boundary. Zero means "caller must submit an acquire prefix first,
/// or supplied an overlong chain" (already rejected by
/// [`exec_chains_valid`]).
pub fn exec_batch_count(remaining: usize, execs: &[ExecEntry], capacity: usize) -> usize {
    let mut count = remaining.min(capacity);
    while count > 0 && execs[count - 1].incomplete {
        count -= 1;
    }
    count
}

/// One pending GPU-side acquire (`ctx->acq`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Acquire {
    pub va: u64,
    pub seq: u32,
}

/// `macos_acquire_words`: the five-method host `SEM_EXECUTE` acquire block the
/// kext's own fence release uses.
pub const fn acquire_words(va: u64, seq: u32) -> [u32; ACQ_WORDS] {
    [
        0x2005_0017,                // SEM_ADDR_LO .. SEM_EXECUTE
        (va & 0xffff_fffc) as u32,  // low address, dword aligned
        ((va >> 32) & 0xff) as u32, // high address byte
        seq,
        0,
        0x3 | (1 << 12),
    ]
}

/// Pack acquires into one 64-byte slot. At most two fit: the C loop stops when
/// fewer than six dwords remain (`n + 6 <= 16`).
pub fn pack_acquires(acquires: &[Acquire]) -> Vec<u32> {
    let mut words = Vec::with_capacity(ACQ_SLOT_DWORDS);
    for acquire in acquires.iter().take(ACQ_MAX) {
        if words.len() + ACQ_WORDS > ACQ_SLOT_DWORDS {
            break;
        }
        words.extend_from_slice(&acquire_words(acquire.va, acquire.seq));
    }
    words
}

/// Number of acquires an empty slot accepts (2 for the 16-dword slot).
pub const fn max_acquires_per_slot() -> usize {
    ACQ_SLOT_DWORDS / ACQ_WORDS
}

/// Slot index for the n-th acquisition (`ctx->acq_next++ % ACQ_SLOTS`).
pub const fn acquire_slot(index: u64, slots: usize) -> usize {
    (index % slots as u64) as usize
}

/// `ctx->gr_state`: a 3D/compute context on GR owns class state on the shared
/// channel (`nvkmd_macos.c:1169-1170`).
pub const fn gr_state_owner(engine_is_gr: bool, engines_3d_or_compute: bool) -> bool {
    engine_is_gr && engines_3d_or_compute
}

/// Cross-engine dependency decision in `macos_ctx_wait`
/// (`nvkmd_macos.c:735-756`): same-engine fences are already ordered by the
/// ring; otherwise a GPU acquire is used when the semaphore VAs exist and the
/// two-slot budget allows, else the CPU waits.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WaitPlacement {
    AlreadyOrdered,
    GpuAcquire,
    CpuWait,
}

pub const fn wait_placement(
    sync_signaled: bool,
    has_seq: bool,
    sync_engine_is_ctx_engine: bool,
    gpu_wait_enabled: bool,
    sem_va_present: bool,
    pending_acquires: usize,
) -> WaitPlacement {
    if sync_signaled || (has_seq && sync_engine_is_ctx_engine) {
        return WaitPlacement::AlreadyOrdered;
    }
    if gpu_wait_enabled && has_seq && sem_va_present && pending_acquires < max_acquires_per_slot() {
        return WaitPlacement::GpuAcquire;
    }
    WaitPlacement::CpuWait
}

/// `seq_before`: fence sequence numbers wrap, so compare the signed distance.
pub const fn seq_before(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) < 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chain_validation_matches_source() {
        // Complete entries reset the chain, so the length alone is not the
        // limit: batching (exec_batch_count) splits at 64 slots.
        let complete = vec![ExecEntry::complete(0, 64); 65];
        assert!(exec_chains_valid(&complete));

        // A run of more than 64 consecutive incomplete entries cannot be
        // submitted without placing a fence inside a split method.
        let overlong_chain = vec![ExecEntry::incomplete(0, 64); 65];
        assert!(!exec_chains_valid(&overlong_chain));

        let mut open_tail = vec![ExecEntry::complete(0, 64); 64];
        open_tail[63].incomplete = true;
        assert!(!exec_chains_valid(&open_tail));

        let mut split = vec![ExecEntry::complete(0, 64); 3];
        split[1].incomplete = true;
        assert!(exec_chains_valid(&split));
    }

    #[test]
    fn batch_count_trims_split_chains() {
        let mut execs = vec![ExecEntry::complete(0, 4); 10];
        assert_eq!(exec_batch_count(10, &execs, 64), 10);
        execs[9].incomplete = true;
        execs[8].incomplete = true;
        assert_eq!(exec_batch_count(10, &execs, 64), 8);
        execs[0].incomplete = true;
        assert_eq!(exec_batch_count(10, &execs, 4), 4);
        assert_eq!(exec_batch_count(10, &execs, 64), 8);
        assert_eq!(exec_batch_count(0, &execs, 64), 0);
    }

    #[test]
    fn acquire_block_golden() {
        assert_eq!(
            acquire_words(0x28_0000_0040, 7),
            [0x2005_0017, 0x0000_0040, 0x28, 7, 0, 0x1003]
        );
    }

    #[test]
    fn acquire_packing_respects_slot_size() {
        let two = [
            Acquire { va: 0x1000, seq: 1 },
            Acquire { va: 0x2000, seq: 2 },
        ];
        assert_eq!(pack_acquires(&two).len(), 12);
        let three = [
            Acquire { va: 0x1000, seq: 1 },
            Acquire { va: 0x2000, seq: 2 },
            Acquire { va: 0x3000, seq: 3 },
        ];
        assert_eq!(pack_acquires(&three).len(), 12);
        assert_eq!(max_acquires_per_slot(), 2);
        assert_eq!(pack_acquires(&[]), Vec::<u32>::new());
    }

    #[test]
    fn acquire_slots_wrap() {
        assert_eq!(acquire_slot(1023, 1024), 1023);
        assert_eq!(acquire_slot(1024, 1024), 0);
    }

    #[test]
    fn segment_flags() {
        let mut e = ExecEntry::complete(0x1000, 64);
        assert_eq!(e.flags(EXEC_NO_PREFETCH), 0);
        e.no_prefetch = true;
        assert_eq!(e.flags(EXEC_NO_PREFETCH), EXEC_NO_PREFETCH);
        assert_eq!(e.flags(0), 0, "kext without the flag never gets bit 0");
        assert_eq!(e.dwords(), 16);
    }

    #[test]
    fn wait_placement_table() {
        assert_eq!(
            wait_placement(true, false, false, true, true, 0),
            WaitPlacement::AlreadyOrdered
        );
        assert_eq!(
            wait_placement(false, true, true, true, true, 0),
            WaitPlacement::AlreadyOrdered
        );
        assert_eq!(
            wait_placement(false, true, false, true, true, 0),
            WaitPlacement::GpuAcquire
        );
        assert_eq!(
            wait_placement(false, true, false, true, true, 2),
            WaitPlacement::CpuWait
        );
        assert_eq!(
            wait_placement(false, true, false, false, true, 0),
            WaitPlacement::CpuWait
        );
        assert_eq!(
            wait_placement(false, true, false, true, false, 0),
            WaitPlacement::CpuWait
        );
    }

    #[test]
    fn sequence_ordering_wraps() {
        assert!(seq_before(1, 2));
        assert!(!seq_before(2, 1));
        assert!(seq_before(u32::MAX, 0));
        assert!(!seq_before(0, u32::MAX));
        assert!(gr_state_owner(true, true));
        assert!(!gr_state_owner(true, false));
        assert!(!gr_state_owner(false, true));
    }
}
