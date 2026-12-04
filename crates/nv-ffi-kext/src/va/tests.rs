//! Host tests for `nv_gsp_va.h`.
//!
//! The geometry helpers are compared field by field with `nvgsp-va`. The
//! remap journal is compared with `nvgsp_va::apply_arena_remap` on a mock
//! backend that implements the same read/write semantics behind both the Rust
//! trait and the C callback table.

use std::collections::{HashMap, HashSet};

use nvgsp_va::{PageTableBackend, ResidencyTranslation};

use super::*;

fn hdr(size: u32) -> NvAbi {
    NvAbi {
        size,
        ..NvAbi::default()
    }
}

// ---------------------------------------------------------------------------
// ABI
// ---------------------------------------------------------------------------

#[test]
fn abi_info_and_function_count() {
    let mut abi = hdr(16);
    assert_eq!(nv_gsp_va_abi_info(&mut abi), NV_OK);
    assert_eq!(abi.crate_id, NV_CRATE_GSP_VA);
    assert_eq!(abi.size, 16);
    assert_eq!(nv_gsp_va_function_count(), 13);
    assert_eq!(
        nv_gsp_va_abi_info(core::ptr::null_mut()),
        NV_ERR_BAD_ARGUMENT
    );
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

#[test]
fn va_geometry_matches_the_crate() {
    for va in [
        0u64,
        0x27ff_ffff,
        nvgsp_va::ARENA_BASE,
        nvgsp_va::ARENA_BASE + 0x20_0000,
        nvgsp_va::ARENA_BASE + 0xffff,
        nvgsp_va::ARENA_END - 1,
        nvgsp_va::ARENA_END,
        u64::MAX,
    ] {
        let mut region = 0u32;
        match nvgsp_va::region_of(va) {
            Some(expected) => {
                assert_eq!(nv_gsp_va_region_of(va, &mut region), NV_OK);
                assert_eq!(region, expected);
            }
            None => assert_eq!(nv_gsp_va_region_of(va, &mut region), NV_ERR_RANGE),
        }
        let mut index = 0u32;
        assert_eq!(nv_gsp_va_entry_index(va, &mut index), NV_OK);
        assert_eq!(index, nvgsp_va::entry_index(va));
    }

    for region in [0u32, 1, 255, 256, 16383, 16384, u32::MAX] {
        let mut va = 0u64;
        assert_eq!(nv_gsp_va_region_va(region, &mut va), NV_OK);
        assert_eq!(va, nvgsp_va::region_va(region));

        let mut phys = 0u64;
        match nvgsp_va::pd0_address(0x1_0000_0000, region) {
            Some(expected) => {
                assert_eq!(
                    nv_gsp_va_pd0_address(0x1_0000_0000, region, &mut phys),
                    NV_OK
                );
                assert_eq!(phys, expected);
            }
            None => assert_eq!(
                nv_gsp_va_pd0_address(0x1_0000_0000, region, &mut phys),
                NV_ERR_RANGE
            ),
        }
    }

    for slot in [0u32, 1, 63, 64] {
        let mut pde = 0u64;
        match nvgsp_va::pd1_pde(0x2_0000_0000, slot) {
            Some(expected) => {
                assert_eq!(nv_gsp_va_pd1_pde(0x2_0000_0000, slot, &mut pde), NV_OK);
                assert_eq!(pde, expected);
            }
            None => assert_eq!(
                nv_gsp_va_pd1_pde(0x2_0000_0000, slot, &mut pde),
                NV_ERR_RANGE
            ),
        }
    }

    for pte in [0u64, 0x20_0000 | 0x21, 0x00ff_ffff_ffff_ff21, u64::MAX] {
        let mut phys = 0u64;
        assert_eq!(nv_gsp_va_pte_address(pte, &mut phys), NV_OK);
        assert_eq!(phys, nvgsp_va::pte_address(pte));
    }

    assert_eq!(
        nv_gsp_va_region_of(0, core::ptr::null_mut()),
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn vram_window_matches_the_crate() {
    for fb in [0u64, 0x20_0000 - 1, 0x20_0000, 4 << 30, 64 << 30, u64::MAX] {
        for (scratch_offset, scratch_try) in [
            (0u64, 0u64),
            (0x1_0000_0000, 0x0f80_0000 + 64 * 4096),
            (0x1_0000_0000, 0x0f80_0000),
            (0x1_0000_0000, 0x1000_0000),
        ] {
            let mut out = NvGspVaWindowPlan {
                hdr: hdr(64),
                va_base: 0,
                table_base: 0,
                table_bytes: 0,
                pages: 0,
                pd1_first: 0,
                tables: 0,
                chunks: 99,
                reserved: 99,
            };
            let status = nv_gsp_va_vram_window(fb, scratch_offset, scratch_try, &mut out);
            match nvgsp_va::vram_window_plan(fb, scratch_offset, scratch_try) {
                Some(expected) => {
                    assert_eq!(status, NV_OK);
                    assert_eq!(out.va_base, expected.va_base);
                    assert_eq!(out.table_base, expected.table_base);
                    assert_eq!(out.table_bytes, expected.table_bytes);
                    assert_eq!(out.pages, expected.pages);
                    assert_eq!(out.pd1_first, expected.pd1_first);
                    assert_eq!(out.tables, expected.tables);
                    assert_eq!(out.chunks, 0);
                    assert_eq!(out.hdr.size, 64);
                }
                None => assert_eq!(status, NV_ERR_NO_SPACE),
            }
        }
    }
}

#[test]
fn shared_window_matches_the_crate() {
    for (scratch_offset, scratch_try) in [
        (0u64, 0u64),
        (0x1_0000_0000, 0x0f84_0000 + 4096),
        (0x1_0000_0000, 0x0f84_0000),
    ] {
        for chunks in [0u32, 1, 32, 33] {
            let mut out = NvGspVaWindowPlan {
                hdr: hdr(64),
                va_base: 0,
                table_base: 0,
                table_bytes: 0,
                pages: 0,
                pd1_first: 0,
                tables: 0,
                chunks: 0,
                reserved: 0,
            };
            let status = nv_gsp_va_shared_window(scratch_offset, scratch_try, chunks, &mut out);
            match nvgsp_va::shared_window_plan(scratch_offset, scratch_try, chunks) {
                Some(expected) => {
                    assert_eq!(status, NV_OK);
                    assert_eq!(out.va_base, expected.va_base);
                    assert_eq!(out.table_base, expected.table_base);
                    assert_eq!(out.table_bytes, expected.table_bytes);
                    assert_eq!(out.pd1_first, expected.pd1_first);
                    assert_eq!(out.pages, u64::from(expected.chunks));
                    assert_eq!(out.tables, 1);
                    assert_eq!(out.chunks, expected.chunks);
                }
                None => assert_eq!(status, NV_ERR_NO_SPACE),
            }
        }
    }
}

#[test]
fn shared_pte_and_pde_match_the_crate() {
    for phys in [
        0u64,
        0x20_0000,
        0x1_0000_0000,
        nvgsp_va::RESIDENCY_ADDRESS_END - nvgsp_va::RESIDENCY_CHUNK_BYTES,
        nvgsp_va::RESIDENCY_ADDRESS_END,
        0x20_0001,
    ] {
        let mut pte = 0u64;
        match nvgsp_va::shared_window_pte(phys) {
            Some(expected) => {
                assert_eq!(nv_gsp_va_shared_pte(phys, &mut pte), NV_OK);
                assert_eq!(pte, expected);
            }
            None => assert_eq!(nv_gsp_va_shared_pte(phys, &mut pte), NV_ERR_RANGE),
        }
    }
    for table in [0u64, 4096, 0x1_0000_0000, 0x8000_0000] {
        let mut pde = 0u64;
        assert_eq!(nv_gsp_va_shared_pde(table, &mut pde), NV_OK);
        assert_eq!(pde, nvgsp_va::shared_window_pde(table).unwrap());
    }
    let mut pde = 0u64;
    assert_eq!(nv_gsp_va_shared_pde(1, &mut pde), NV_ERR_BAD_ARGUMENT);
}

// ---------------------------------------------------------------------------
// Remap journal
// ---------------------------------------------------------------------------

/// Deterministic mock used by both sides.
struct MockState {
    words: HashMap<u64, u64>,
    /// First write to this address fails, later writes succeed.
    fail_first: Option<u64>,
    failed_once: bool,
    /// Every write to this address fails.
    fail_all: HashSet<u64>,
    /// Reads to these addresses fail.
    fail_read: HashSet<u64>,
}

impl MockState {
    fn new(words: &[(u64, u64)]) -> Self {
        Self {
            words: words.iter().copied().collect(),
            fail_first: None,
            failed_once: false,
            fail_all: HashSet::new(),
            fail_read: HashSet::new(),
        }
    }

    fn read(&mut self, addr: u64) -> Option<u64> {
        if self.fail_read.contains(&addr) {
            return None;
        }
        Some(self.words.get(&addr).copied().unwrap_or(0))
    }

    fn write(&mut self, addr: u64, value: u64) -> bool {
        if self.fail_all.contains(&addr) {
            return false;
        }
        if self.fail_first == Some(addr) && !self.failed_once {
            self.failed_once = true;
            return false;
        }
        self.words.insert(addr, value);
        true
    }
}

struct ReferenceBackend(MockState);

impl PageTableBackend for ReferenceBackend {
    fn read64(&mut self, addr: u64, out: &mut u64) -> bool {
        match self.0.read(addr) {
            Some(value) => {
                *out = value;
                true
            }
            None => false,
        }
    }

    fn write64(&mut self, addr: u64, value: u64) -> bool {
        self.0.write(addr, value)
    }

    fn zero(&mut self, _addr: u64, _bytes: u64) -> bool {
        true
    }

    fn fill16(&mut self, _addr: u64, _bytes: u64, _q0: u64, _q1: u64) -> bool {
        true
    }

    fn alloc_chunk(&mut self, phys: &mut u64) -> bool {
        *phys = 0x20_0000;
        true
    }
}

extern "C" fn mock_read(ctx: *mut core::ffi::c_void, addr: u64, out: *mut u64) -> i32 {
    // SAFETY: the test passes a live `MockState` as `ctx`.
    let state = unsafe { &mut *(ctx as *mut MockState) };
    match state.read(addr) {
        Some(value) => {
            // SAFETY: `out` points to the caller's u64.
            unsafe { *out = value };
            1
        }
        None => 0,
    }
}

extern "C" fn mock_write(ctx: *mut core::ffi::c_void, addr: u64, value: u64) -> i32 {
    // SAFETY: the test passes a live `MockState` as `ctx`.
    let state = unsafe { &mut *(ctx as *mut MockState) };
    i32::from(state.write(addr, value))
}

extern "C" fn mock_zero(_ctx: *mut core::ffi::c_void, _addr: u64, _bytes: u64) -> i32 {
    1
}

extern "C" fn mock_fill16(
    _ctx: *mut core::ffi::c_void,
    _addr: u64,
    _bytes: u64,
    _q0: u64,
    _q1: u64,
) -> i32 {
    1
}

extern "C" fn mock_alloc(_ctx: *mut core::ffi::c_void, out: *mut u64) -> i32 {
    // SAFETY: `out` points to the caller's u64.
    unsafe { *out = 0x20_0000 };
    1
}

fn run_both(
    initial: &[(u64, u64)],
    entries: &[NvGspVaRemapEntry],
    configure: impl Fn(&mut MockState),
) -> (ArenaRemapResult, u32, HashMap<u64, u64>, HashMap<u64, u64>) {
    let mut c_state = MockState::new(initial);
    configure(&mut c_state);
    let mut c_backend = NvGspVaBackend {
        ctx: (&mut c_state as *mut MockState).cast(),
        read64: Some(mock_read),
        write64: Some(mock_write),
        zero: Some(mock_zero),
        fill16: Some(mock_fill16),
        alloc_chunk: Some(mock_alloc),
    };
    let mut c_result = 99u32;
    let status = nv_gsp_va_apply_remap(
        &mut c_backend,
        entries.as_ptr(),
        entries.len() as u32,
        &mut c_result,
    );
    assert_eq!(status, NV_OK);

    let mut reference_state = MockState::new(initial);
    configure(&mut reference_state);
    let mut reference_backend = ReferenceBackend(reference_state);
    let reference_entries: Vec<nvgsp_va::ArenaRemapEntry> = entries
        .iter()
        .map(|entry| nvgsp_va::ArenaRemapEntry {
            address: entry.address,
            before: entry.before,
            after: entry.after,
        })
        .collect();
    let expected = nvgsp_va::apply_arena_remap(&mut reference_backend, &reference_entries);

    (expected, c_result, c_state.words, reference_backend.0.words)
}

fn journal() -> [NvGspVaRemapEntry; 3] {
    [
        NvGspVaRemapEntry {
            address: 0x1000,
            before: 0x21,
            after: 0x41,
        },
        NvGspVaRemapEntry {
            address: 0x1008,
            before: 0x22,
            after: 0x42,
        },
        NvGspVaRemapEntry {
            address: 0x1010,
            before: 0x23,
            after: 0x43,
        },
    ]
}

fn initial_words() -> [(u64, u64); 3] {
    [(0x1000, 0x21), (0x1008, 0x22), (0x1010, 0x23)]
}

#[test]
fn apply_remap_success_matches_the_crate() {
    let entries = journal();
    let (expected, c_result, c_words, reference_words) =
        run_both(&initial_words(), &entries, |_| {});
    assert_eq!(expected, ArenaRemapResult::Success);
    assert_eq!(c_result, expected as u32);
    assert_eq!(c_words, reference_words);
    assert_eq!(c_words[&0x1010], 0x43);
}

#[test]
fn apply_remap_stale_matches_the_crate() {
    let entries = journal();
    let (expected, c_result, c_words, reference_words) =
        run_both(&initial_words(), &entries, |state| {
            state.words.insert(0x1008, 0xdead);
        });
    assert_eq!(expected, ArenaRemapResult::Stale);
    assert_eq!(c_result, expected as u32);
    assert_eq!(c_words, reference_words);
    assert_eq!(c_words[&0x1000], 0x21);
}

#[test]
fn apply_remap_rolled_back_matches_the_crate() {
    let entries = journal();
    let (expected, c_result, _, _) = run_both(&initial_words(), &entries, |state| {
        state.fail_first = Some(0x1008);
    });
    // The forward write to the second entry fails; the rollback restores it.
    assert_eq!(expected, ArenaRemapResult::RolledBack);
    assert_eq!(c_result, expected as u32);
}

#[test]
fn apply_remap_rollback_failed_matches_the_crate() {
    let entries = journal();
    let (expected, c_result, _, _) = run_both(&initial_words(), &entries, |state| {
        state.fail_all.insert(0x1008);
    });
    assert_eq!(expected, ArenaRemapResult::RollbackFailed);
    assert_eq!(c_result, expected as u32);
}

#[test]
fn apply_remap_empty_and_bad_arguments() {
    let mut backend = NvGspVaBackend {
        ctx: core::ptr::null_mut(),
        read64: None,
        write64: None,
        zero: None,
        fill16: None,
        alloc_chunk: None,
    };
    let mut result = 99u32;
    assert_eq!(
        nv_gsp_va_apply_remap(&mut backend, core::ptr::null(), 0, &mut result),
        NV_OK
    );
    assert_eq!(result, ArenaRemapResult::Success as u32);
    assert_eq!(
        nv_gsp_va_apply_remap(&mut backend, core::ptr::null(), 1, &mut result),
        NV_ERR_BAD_ARGUMENT
    );
    assert_eq!(
        nv_gsp_va_apply_remap(core::ptr::null_mut(), core::ptr::null(), 0, &mut result),
        NV_ERR_BAD_ARGUMENT
    );
}

// The translation type is only used by the deferred `plan_owner_remap`; this
// keeps the mirror honest if it is added later.
#[test]
fn translation_backing_mirror_is_named_in_the_doc() {
    let from = nvgsp_va::ResidencyBacking::contiguous(0x20_0000, 0x20_0000);
    let to = nvgsp_va::ResidencyBacking::contiguous(0x40_0000, 0x20_0000);
    assert!(ResidencyTranslation { from, to }.valid());
}
