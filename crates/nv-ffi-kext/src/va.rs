//! `nv_gsp_va.h`: the 13 allocator-free declarations.
//!
//! Implemented: the ABI handshake, the page-table encodings and geometry
//! helpers, both window plans, the shared-window PTE/PDE values and the
//! journal application. The arena handle itself needs `Box<[u16; 16384]>`
//! twice per client plus the LPT owner arrays, and every arena entry point
//! takes that handle, so those are deferred; see
//! `docs/PORT-nv-ffi-kext.md` for the exact list.
//!
//! `apply_remap` walks the caller's `nv_gsp_va_remap_entry[]` directly and
//! drives the C backend through a `PageTableBackend` adapter. It does not
//! build an `ArenaRemapEntry` slice: the Rust struct is `repr(Rust)`, so
//! reinterpreting the C array would be undefined behaviour, and copying would
//! need an allocation. The tests compare it with `nvgsp_va::apply_arena_remap`.

use core::ffi::c_void;
use core::mem::size_of;

use nvgsp_va::{
    ArenaRemapResult, PageTableBackend, SharedWindowPlan, VramWindowPlan, entry_index, pd0_address,
    pd1_pde, pte_address, region_of, region_va, shared_window_pde, shared_window_plan,
    shared_window_pte, vram_window_plan,
};

use crate::abi::{
    NV_CRATE_GSP_VA, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_NO_SPACE, NV_ERR_RANGE, NV_OK, NvAbi,
    hdr_for, out_covers,
};

// ---------------------------------------------------------------------------
// ABI mirrors
// ---------------------------------------------------------------------------

/// `nv_gsp_va_remap_entry`: one 8-byte PTE/PDE journal entry.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspVaRemapEntry {
    pub address: u64,
    pub before: u64,
    pub after: u64,
}

/// `nv_gsp_va_backend`: the caller's PRAMIN accessor.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspVaBackend {
    pub ctx: *mut c_void,
    pub read64: Option<extern "C" fn(ctx: *mut c_void, addr: u64, out: *mut u64) -> i32>,
    pub write64: Option<extern "C" fn(ctx: *mut c_void, addr: u64, value: u64) -> i32>,
    pub zero: Option<extern "C" fn(ctx: *mut c_void, addr: u64, bytes: u64) -> i32>,
    pub fill16:
        Option<extern "C" fn(ctx: *mut c_void, addr: u64, bytes: u64, q0: u64, q1: u64) -> i32>,
    pub alloc_chunk: Option<extern "C" fn(ctx: *mut c_void, out_phys: *mut u64) -> i32>,
}

/// `nv_gsp_va_window_plan`: `VramWindowPlan` / `SharedWindowPlan`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NvGspVaWindowPlan {
    pub hdr: NvAbi,
    pub va_base: u64,
    pub table_base: u64,
    pub table_bytes: u64,
    pub pages: u64,
    pub pd1_first: u32,
    pub tables: u32,
    pub chunks: u32,
    pub reserved: u32,
}

/// `struct nv_gsp_va_arena` (opaque; no allocator-free constructor).
#[repr(C)]
pub struct NvGspVaArena {
    _private: [u8; 0],
}

const _: () = assert!(size_of::<NvGspVaRemapEntry>() == 24);
const _: () = assert!(size_of::<NvGspVaBackend>() == 48);
const _: () = assert!(size_of::<NvGspVaWindowPlan>() == 64);

// ---------------------------------------------------------------------------
// ABI / count
// ---------------------------------------------------------------------------

/// `nv_gsp_va_abi_info`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_abi_info(out: *mut NvAbi) -> i32 {
    // SAFETY: forwarded caller contract.
    unsafe { crate::abi::abi_info(out, NV_CRATE_GSP_VA) }
}

/// Declarations in `nv_gsp_va.h` implemented by this build.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_function_count() -> i32 {
    13
}

// ---------------------------------------------------------------------------
// Journaled remap
// ---------------------------------------------------------------------------

/// Adapts the C callback table to the crate's `PageTableBackend`.
struct Backend<'a> {
    callback: &'a NvGspVaBackend,
}

impl PageTableBackend for Backend<'_> {
    fn read64(&mut self, addr: u64, out: &mut u64) -> bool {
        match self.callback.read64 {
            Some(read) => read(self.callback.ctx, addr, out) != 0,
            None => false,
        }
    }

    fn write64(&mut self, addr: u64, value: u64) -> bool {
        match self.callback.write64 {
            Some(write) => write(self.callback.ctx, addr, value) != 0,
            None => false,
        }
    }

    fn zero(&mut self, addr: u64, bytes: u64) -> bool {
        match self.callback.zero {
            Some(zero) => zero(self.callback.ctx, addr, bytes) != 0,
            None => false,
        }
    }

    fn fill16(&mut self, addr: u64, bytes: u64, q0: u64, q1: u64) -> bool {
        match self.callback.fill16 {
            Some(fill) => fill(self.callback.ctx, addr, bytes, q0, q1) != 0,
            None => false,
        }
    }

    fn alloc_chunk(&mut self, phys: &mut u64) -> bool {
        match self.callback.alloc_chunk {
            Some(alloc) => alloc(self.callback.ctx, phys) != 0,
            None => false,
        }
    }
}

/// `apply_arena_remap()`: validate every `before`, then write, then roll back
/// on a failed write.
///
/// `*out_result` receives the crate's `ArenaRemapResult` code:
/// 0 success, 1 stale, 2 rolled back, 3 rollback failed. The return value is
/// only the call status.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_apply_remap(
    backend: *mut NvGspVaBackend,
    entries: *const NvGspVaRemapEntry,
    count: u32,
    out_result: *mut u32,
) -> i32 {
    if backend.is_null() || out_result.is_null() || (count != 0 && entries.is_null()) {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null const input of a frozen value type for this call.
    let mut backend = Backend {
        callback: unsafe { &*backend },
    };
    let count = count as usize;

    for i in 0..count {
        // SAFETY: caller guarantees `count` readable entries.
        let entry = unsafe { &*entries.add(i) };
        let mut value = 0u64;
        if !backend.read64(entry.address, &mut value) || value != entry.before {
            // SAFETY: non-null caller output.
            unsafe { *out_result = ArenaRemapResult::Stale as u32 };
            return NV_OK;
        }
    }

    for i in 0..count {
        // SAFETY: caller guarantees `count` readable entries.
        let entry = unsafe { &*entries.add(i) };
        if backend.write64(entry.address, entry.after) {
            continue;
        }
        // The write may have reached hardware, so every attempted entry
        // (including this one) is restored, newest first.
        let mut restored = true;
        for j in (0..=i).rev() {
            // SAFETY: `j <= i < count`.
            let entry = unsafe { &*entries.add(j) };
            restored = backend.write64(entry.address, entry.before) && restored;
        }
        // SAFETY: non-null caller output.
        unsafe {
            *out_result = if restored {
                ArenaRemapResult::RolledBack as u32
            } else {
                ArenaRemapResult::RollbackFailed as u32
            };
        }
        return NV_OK;
    }

    // SAFETY: non-null caller output.
    unsafe { *out_result = ArenaRemapResult::Success as u32 };
    NV_OK
}

// ---------------------------------------------------------------------------
// Geometry helpers
// ---------------------------------------------------------------------------

/// `region_of()`: 2 MiB region index, `NV_ERR_RANGE` outside the arena.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_region_of(va: u64, out_region: *mut u32) -> i32 {
    if out_region.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match region_of(va) {
        Some(region) => {
            // SAFETY: non-null caller output.
            unsafe { *out_region = region };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `entry_index()`: 64 KiB LPT entry index inside a region (no range check in
/// the crate either).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_entry_index(va: u64, out_index: *mut u32) -> i32 {
    if out_index.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null caller output.
    unsafe { *out_index = entry_index(va) };
    NV_OK
}

/// `region_va()`: base VA of region `region`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_region_va(region: u32, out_va: *mut u64) -> i32 {
    if out_va.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null caller output.
    unsafe { *out_va = region_va(region) };
    NV_OK
}

/// `pd0_address()`: address of the region's dual PD0 entry.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_pd0_address(tables: u64, region: u32, out_phys: *mut u64) -> i32 {
    if out_phys.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match pd0_address(tables, region) {
        Some(phys) => {
            // SAFETY: non-null caller output.
            unsafe { *out_phys = phys };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `pd1_pde()`: `((tables + slot*4096) >> 12) << 8 | 2`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_pd1_pde(tables: u64, slot: u32, out_pde: *mut u64) -> i32 {
    if out_pde.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match pd1_pde(tables, slot) {
        Some(pde) => {
            // SAFETY: non-null caller output.
            unsafe { *out_pde = pde };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `pte_address()`: recover the physical address from a PTE.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_pte_address(pte: u64, out_phys: *mut u64) -> i32 {
    if out_phys.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: non-null caller output.
    unsafe { *out_phys = pte_address(pte) };
    NV_OK
}

// ---------------------------------------------------------------------------
// Window plans and shared-window encodings
// ---------------------------------------------------------------------------

fn write_window_plan(out: *mut NvGspVaWindowPlan, plan: VramWindowPlan) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if !unsafe { out_covers::<NvGspVaWindowPlan>(out.cast::<NvAbi>()) } {
        return NV_ERR_ABI;
    }
    // SAFETY: size checked above; `out` is writable.
    unsafe {
        out.write(NvGspVaWindowPlan {
            hdr: hdr_for::<NvGspVaWindowPlan>(NV_CRATE_GSP_VA),
            va_base: plan.va_base,
            table_base: plan.table_base,
            table_bytes: plan.table_bytes,
            pages: plan.pages,
            pd1_first: plan.pd1_first,
            tables: plan.tables,
            chunks: 0,
            reserved: 0,
        });
    }
    NV_OK
}

/// `vram_window_plan()`: PD1/table geometry of the 1:1 VRAM window.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_vram_window(
    fb_free_limit: u64,
    scratch_offset: u64,
    scratch_try: u64,
    out: *mut NvGspVaWindowPlan,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match vram_window_plan(fb_free_limit, scratch_offset, scratch_try) {
        Some(plan) => write_window_plan(out, plan),
        None => NV_ERR_NO_SPACE,
    }
}

/// `shared_window_plan()`: one 4 KiB table and 1..=32 2 MiB chunks.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_shared_window(
    scratch_offset: u64,
    scratch_try: u64,
    chunks: u32,
    out: *mut NvGspVaWindowPlan,
) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let plan: Option<SharedWindowPlan> = shared_window_plan(scratch_offset, scratch_try, chunks);
    match plan {
        Some(plan) => {
            if !unsafe { out_covers::<NvGspVaWindowPlan>(out.cast::<NvAbi>()) } {
                return NV_ERR_ABI;
            }
            // SAFETY: size checked above; `out` is writable.
            unsafe {
                out.write(NvGspVaWindowPlan {
                    hdr: hdr_for::<NvGspVaWindowPlan>(NV_CRATE_GSP_VA),
                    va_base: plan.va_base,
                    table_base: plan.table_base,
                    table_bytes: plan.table_bytes,
                    pages: u64::from(plan.chunks),
                    pd1_first: plan.pd1_first,
                    tables: 1,
                    chunks: plan.chunks,
                    reserved: 0,
                });
            }
            NV_OK
        }
        None => NV_ERR_NO_SPACE,
    }
}

/// `shared_window_pte()`: `((phys >> 12) << 8) | 0xD`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_shared_pte(phys: u64, out_pte: *mut u64) -> i32 {
    if out_pte.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match shared_window_pte(phys) {
        Some(pte) => {
            // SAFETY: non-null caller output.
            unsafe { *out_pte = pte };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `shared_window_pde()`: `((table >> 12) << 8) | 2`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_shared_pde(table: u64, out_pde: *mut u64) -> i32 {
    if out_pde.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match shared_window_pde(table) {
        Some(pde) => {
            // SAFETY: non-null caller output.
            unsafe { *out_pde = pde };
            NV_OK
        }
        None => NV_ERR_BAD_ARGUMENT,
    }
}

#[cfg(test)]
mod tests;
