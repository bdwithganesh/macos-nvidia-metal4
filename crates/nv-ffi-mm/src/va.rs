//! `shims/include/nv_gsp_va.h` over `crates/nvgsp-va`.
//!
//! 27 declarations: 26 exports, 1 deferred (`nv_gsp_va_owns_range`, see
//! `docs/PORT-nv-ffi-mm.md` §4).  The arena handle is a `Box<ArenaMap>`; the
//! PRAMIN side is the header's `nv_gsp_va_backend` callback table, adapted to
//! the crate's [`PageTableBackend`] trait.
//!
//! # Backend validation
//!
//! Every call that takes a backend requires all five callbacks to be non-NULL.
//! A partially filled table would otherwise return `false` from a method that
//! has no way to say "not configured", and the wrapper would report a hardware
//! (`NV_ERR_IO`) failure for a caller mistake.  Validating up front keeps the
//! `NV_ERR_BAD_ARGUMENT`/`NV_ERR_IO` split honest.
//!
//! # Unbind owner
//!
//! The header declares a range (`va`, `bytes`) but the crate's `unbind_owner`
//! unmaps every mapping of the owner in the whole arena.  The wrapper implements
//! the declared, range-scoped operation by walking 64 KiB pages and calling the
//! crate's `unbind` for the pages whose owner tag matches.  See the caveat in
//! `docs/PORT-nv-ffi-mm.md` §4.2.

use core::ffi::c_void;
use core::mem::size_of;

use nvgsp_va::{
    ARENA_END, ARENA_PAGES, ArenaMap, ArenaRemapEntry, ArenaRemapResult, BIG_PAGE_BYTES,
    LPT_CHUNKS, LPT_ENTRIES, MAX_OBJECT_TAGS, PageTableBackend, RAW_OWNER, RESIDENCY_ADDRESS_END,
    RESIDENCY_CHUNK_BYTES, ResidencyBacking, ResidencyTranslation, apply_arena_remap, entry_index,
    pd0_address, pd1_pde, pte_address, range_ok, region_of, region_va, shared_window_pde,
    shared_window_plan, shared_window_pte, vram_window_plan,
};

use crate::common::{
    NV_CRATE_GSP_VA, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_IO, NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND,
    NV_ERR_RANGE, NV_OK, NvAbi, hdr_for, output_fits,
};

// ---------------------------------------------------------------------------
// Struct mirrors
// ---------------------------------------------------------------------------

/// `nv_gsp_va_read64`.
pub type NvGspVaRead64 = unsafe extern "C" fn(*mut c_void, u64, *mut u64) -> i32;
/// `nv_gsp_va_write64`.
pub type NvGspVaWrite64 = unsafe extern "C" fn(*mut c_void, u64, u64) -> i32;
/// `nv_gsp_va_zero`.
pub type NvGspVaZero = unsafe extern "C" fn(*mut c_void, u64, u64) -> i32;
/// `nv_gsp_va_fill16`.
pub type NvGspVaFill16 = unsafe extern "C" fn(*mut c_void, u64, u64, u64, u64) -> i32;
/// `nv_gsp_va_alloc_chunk`.
pub type NvGspVaAllocChunk = unsafe extern "C" fn(*mut c_void, *mut u64) -> i32;

/// `nv_gsp_va_backend`: the PRAMIN callback table.
///
/// A C function pointer is `Option<unsafe extern "C" fn(..)>` here so a NULL
/// field can be detected instead of being called (the null-pointer
/// optimization keeps the field pointer-sized).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspVaBackend {
    /// The caller's PRAMIN accessor.
    pub ctx: *mut c_void,
    /// Read one 8-byte word; non-zero on success.
    pub read64: Option<NvGspVaRead64>,
    /// Write one 8-byte word; non-zero on success.
    pub write64: Option<NvGspVaWrite64>,
    /// Zero `bytes` at `addr`; non-zero on success.
    pub zero: Option<NvGspVaZero>,
    /// Repeat `{q0, q1}` over `bytes`; non-zero on success.
    pub fill16: Option<NvGspVaFill16>,
    /// Allocate one 2 MiB LPT chunk; non-zero on success.
    pub alloc_chunk: Option<NvGspVaAllocChunk>,
}

/// `nv_gsp_va_remap_entry`: one 8-byte PTE/PDE journal entry.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspVaRemapEntry {
    /// Page-table address written.
    pub address: u64,
    /// Value the entry must still hold.
    pub before: u64,
    /// Value to write.
    pub after: u64,
}

/// `nv_gsp_va_backing`: a contiguous base or a list of 2 MiB chunks.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspVaBacking {
    /// Contiguous base (ignored when `chunks` is used).
    pub base: u64,
    /// Byte length, a multiple of 2 MiB.
    pub bytes: u64,
    /// Chunk list, NULL when contiguous.
    pub chunks: *const u64,
    /// Number of `chunks` entries.
    pub chunk_count: u32,
    /// Reserved, 0.
    pub reserved: u32,
}

/// `nv_gsp_va_translation`: same length, old backing -> new backing.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct NvGspVaTranslation {
    /// Source backing.
    pub from: NvGspVaBacking,
    /// Destination backing.
    pub to: NvGspVaBacking,
}

/// `nv_gsp_va_window_plan`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvGspVaWindowPlan {
    /// ABI header (filled by the callee).
    pub hdr: NvAbi,
    /// GPU VA base of the window.
    pub va_base: u64,
    /// Physical base of the PD0 table block.
    pub table_base: u64,
    /// Bytes of PD0 tables.
    pub table_bytes: u64,
    /// 2 MiB pages covered (VRAM window only).
    pub pages: u64,
    /// First PD1 index.
    pub pd1_first: u32,
    /// Number of PD0 tables (VRAM window only).
    pub tables: u32,
    /// Number of 2 MiB chunks (shared window only).
    pub chunks: u32,
    /// Reserved, 0.
    pub reserved: u32,
}

// ---------------------------------------------------------------------------
// Opaque handle
// ---------------------------------------------------------------------------

/// `nv_gsp_va_arena`.
pub struct NvGspVaArena {
    arena: ArenaMap,
}

// ---------------------------------------------------------------------------
// Backend adapter
// ---------------------------------------------------------------------------

struct CBackend {
    ctx: *mut c_void,
    read64: NvGspVaRead64,
    write64: NvGspVaWrite64,
    zero: NvGspVaZero,
    fill16: NvGspVaFill16,
    alloc_chunk: NvGspVaAllocChunk,
}

impl CBackend {
    fn new(table: &NvGspVaBackend) -> Option<Self> {
        Some(Self {
            ctx: table.ctx,
            read64: table.read64?,
            write64: table.write64?,
            zero: table.zero?,
            fill16: table.fill16?,
            alloc_chunk: table.alloc_chunk?,
        })
    }
}

impl PageTableBackend for CBackend {
    fn read64(&mut self, addr: u64, out: &mut u64) -> bool {
        // SAFETY: the callbacks were validated non-null in `CBackend::new`;
        // `ctx` is the caller's PRAMIN accessor, passed back unchanged, and
        // `out` points at a stack local owned by the crate for this call.
        unsafe { (self.read64)(self.ctx, addr, out) != 0 }
    }

    fn write64(&mut self, addr: u64, value: u64) -> bool {
        // SAFETY: as in `read64`; all arguments are values.
        unsafe { (self.write64)(self.ctx, addr, value) != 0 }
    }

    fn zero(&mut self, addr: u64, bytes: u64) -> bool {
        // SAFETY: as in `read64`; the caller's callback owns the address
        // space and the header requires it to zero exactly `bytes`.
        unsafe { (self.zero)(self.ctx, addr, bytes) != 0 }
    }

    fn fill16(&mut self, addr: u64, bytes: u64, q0: u64, q1: u64) -> bool {
        // SAFETY: as in `read64`; all arguments are values.
        unsafe { (self.fill16)(self.ctx, addr, bytes, q0, q1) != 0 }
    }

    fn alloc_chunk(&mut self, phys: &mut u64) -> bool {
        // SAFETY: as in `read64`; `phys` points at a stack local owned by the
        // crate for this call.
        unsafe { (self.alloc_chunk)(self.ctx, phys) != 0 }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Upper bound on one owner's remap journal: one entry per 64 KiB page of the
/// arena (`ARENA_PAGES * LPT_ENTRIES`).
const MAX_JOURNAL_ENTRIES: usize = ARENA_PAGES as usize * LPT_ENTRIES as usize;

/// # Safety
///
/// `backend` must be null or point to a readable `nv_gsp_va_backend` whose
/// callbacks stay valid for the whole call.
unsafe fn backend_new<'a>(backend: *const NvGspVaBackend) -> Result<CBackend, i32> {
    if backend.is_null() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: the caller guarantees a readable table for the call.
    let table = unsafe { &*backend };
    CBackend::new(table).ok_or(NV_ERR_BAD_ARGUMENT)
}

/// # Safety
///
/// `arena` must be null or a valid handle created by
/// `nv_gsp_va_arena_create`.
unsafe fn arena_mut<'a>(arena: *mut NvGspVaArena) -> Result<&'a mut ArenaMap, i32> {
    if arena.is_null() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: the caller guarantees a live, exclusively used handle.
    let handle: &'a mut NvGspVaArena = unsafe { &mut *arena };
    Ok(&mut handle.arena)
}

/// # Safety
///
/// `arena` must be null or a valid handle created by
/// `nv_gsp_va_arena_create`.
unsafe fn arena_ref<'a>(arena: *const NvGspVaArena) -> Result<&'a ArenaMap, i32> {
    if arena.is_null() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: the caller guarantees a live, shared handle.
    let handle: &'a NvGspVaArena = unsafe { &*arena };
    Ok(&handle.arena)
}

fn backing_from_c(backing: &NvGspVaBacking) -> Result<ResidencyBacking<'_>, i32> {
    if backing.bytes == 0 || (backing.bytes & (RESIDENCY_CHUNK_BYTES - 1)) != 0 {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    if backing.chunk_count == 0 {
        return Ok(ResidencyBacking {
            base: backing.base,
            bytes: backing.bytes,
            chunks: None,
        });
    }
    if backing.chunks.is_null()
        || u64::from(backing.chunk_count) != backing.bytes / RESIDENCY_CHUNK_BYTES
    {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    let count = backing.chunk_count as usize;
    if count > isize::MAX as usize / size_of::<u64>() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    // SAFETY: the caller guarantees `chunk_count` readable u64 values for the
    // call (`nv_common.h` rule 5); the bound above keeps the slice well formed.
    let chunks = unsafe { core::slice::from_raw_parts(backing.chunks, count) };
    Ok(ResidencyBacking {
        base: backing.base,
        bytes: backing.bytes,
        chunks: Some(chunks),
    })
}

fn translation_from_c(translation: &NvGspVaTranslation) -> Result<ResidencyTranslation<'_>, i32> {
    let from = backing_from_c(&translation.from)?;
    let to = backing_from_c(&translation.to)?;
    let translation = ResidencyTranslation { from, to };
    if !translation.valid() {
        return Err(NV_ERR_BAD_ARGUMENT);
    }
    Ok(translation)
}

// ---------------------------------------------------------------------------
// Version / count
// ---------------------------------------------------------------------------

/// `nv_gsp_va_abi_info`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_abi_info(out: *mut NvAbi) -> i32 {
    crate::common::abi_info(out, NV_CRATE_GSP_VA)
}

/// Number of functions declared in `nv_gsp_va.h` (27).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_function_count() -> i32 {
    27
}

// ---------------------------------------------------------------------------
// Arena lifecycle
// ---------------------------------------------------------------------------

/// `nv_gsp_va_arena_create`: `ArenaMap::new()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_create(out: *mut *mut NvGspVaArena) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let arena = Box::new(NvGspVaArena {
        arena: ArenaMap::new(),
    });
    // SAFETY: `out` is non-null and writable.
    unsafe { *out = Box::into_raw(arena) };
    NV_OK
}

/// `nv_gsp_va_arena_destroy`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_destroy(arena: *mut NvGspVaArena) -> i32 {
    if arena.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the handle came from `nv_gsp_va_arena_create` and is destroyed
    // exactly once.
    unsafe { drop(Box::from_raw(arena)) };
    NV_OK
}

/// `nv_gsp_va_arena_init`: `init(tables_phys)`; `false` is a backend failure.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_init(
    arena: *mut NvGspVaArena,
    backend: *mut NvGspVaBackend,
    tables_phys: u64,
) -> i32 {
    // SAFETY: both pointers are validated by the helpers below.
    let arena = match unsafe { arena_mut(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    // SAFETY: the caller guarantees a readable callback table for the call.
    let mut backend = match unsafe { backend_new(backend) } {
        Ok(backend) => backend,
        Err(status) => return status,
    };
    if arena.init(&mut backend, tables_phys) {
        NV_OK
    } else {
        NV_ERR_IO
    }
}

/// `nv_gsp_va_arena_release`: drops every software mapping.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_release(arena: *mut NvGspVaArena) -> i32 {
    // SAFETY: validated by `arena_mut`.
    let arena = match unsafe { arena_mut(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    arena.release();
    NV_OK
}

// ---------------------------------------------------------------------------
// Mapping
// ---------------------------------------------------------------------------

/// `nv_gsp_va_arena_bind`: `bind()`; argument checks mirror its preconditions.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn nv_gsp_va_arena_bind(
    arena: *mut NvGspVaArena,
    backend: *mut NvGspVaBackend,
    va: u64,
    bytes: u64,
    phys: u64,
    flags: u64,
    owner: u16,
) -> i32 {
    if !range_ok(va, bytes)
        || (phys & (BIG_PAGE_BYTES - 1)) != 0
        || owner == 0
        || phys == 0
        || phys >= RESIDENCY_ADDRESS_END
        || bytes > RESIDENCY_ADDRESS_END - phys
    {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated by `arena_mut` / `backend_new`.
    let arena = match unsafe { arena_mut(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    // SAFETY: the caller guarantees a readable callback table for the call.
    let mut backend = match unsafe { backend_new(backend) } {
        Ok(backend) => backend,
        Err(status) => return status,
    };
    if arena.bind(&mut backend, va, bytes, phys, flags, owner) {
        NV_OK
    } else {
        NV_ERR_IO
    }
}

/// `nv_gsp_va_arena_unbind`: `unbind()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_unbind(
    arena: *mut NvGspVaArena,
    backend: *mut NvGspVaBackend,
    va: u64,
    bytes: u64,
) -> i32 {
    if !range_ok(va, bytes) {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated by `arena_mut` / `backend_new`.
    let arena = match unsafe { arena_mut(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    // SAFETY: the caller guarantees a readable callback table for the call.
    let mut backend = match unsafe { backend_new(backend) } {
        Ok(backend) => backend,
        Err(status) => return status,
    };
    if arena.unbind(&mut backend, va, bytes) {
        NV_OK
    } else {
        NV_ERR_IO
    }
}

/// `nv_gsp_va_arena_unbind_owner`: unmaps `owner`'s pages inside the range.
///
/// The header's signature is range-scoped while `ArenaMap::unbind_owner` is
/// arena-wide; walking the 64 KiB pages and calling `unbind` for the matching
/// owner tags implements exactly the declared operation.  Owner 0 is a
/// successful no-op (the crate's "no tag" sentinel).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_unbind_owner(
    arena: *mut NvGspVaArena,
    backend: *mut NvGspVaBackend,
    va: u64,
    bytes: u64,
    owner: u16,
) -> i32 {
    if !range_ok(va, bytes) {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated by `arena_mut` / `backend_new`.
    let arena = match unsafe { arena_mut(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    // SAFETY: the caller guarantees a readable callback table for the call.
    let mut backend = match unsafe { backend_new(backend) } {
        Ok(backend) => backend,
        Err(status) => return status,
    };
    if owner == 0 {
        return NV_OK;
    }
    // `range_ok` guarantees `bytes <= ARENA_END - va`, so `end` cannot overflow.
    let end = va + bytes;
    let mut page = va;
    while page < end {
        if arena.owner_at(page) == owner && !arena.unbind(&mut backend, page, BIG_PAGE_BYTES) {
            return NV_ERR_IO;
        }
        page += BIG_PAGE_BYTES;
    }
    NV_OK
}

/// `nv_gsp_va_arena_owner`: owner tag plus page kind (0 none, 1 PD0, 2 LPT).
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_owner(
    arena: *const NvGspVaArena,
    va: u64,
    out_owner: *mut u16,
    out_how: *mut u8,
) -> i32 {
    if out_owner.is_null() || out_how.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated by `arena_ref`; outputs are non-null and writable.
    let arena = match unsafe { arena_ref(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    if region_of(va).is_none() {
        return NV_ERR_RANGE;
    }
    let (owner, how) = arena.owner_at_how(va);
    // SAFETY: both outputs were checked non-null.
    unsafe {
        *out_owner = owner;
        *out_how = how;
    }
    NV_OK
}

// ---------------------------------------------------------------------------
// Geometry accessors
// ---------------------------------------------------------------------------

/// `nv_gsp_va_arena_stats`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_stats(
    arena: *const NvGspVaArena,
    out_tables: *mut u64,
    out_lpt_count: *mut u32,
    out_lpt_used: *mut u32,
    out_sparse: *mut u32,
) -> i32 {
    if out_tables.is_null()
        || out_lpt_count.is_null()
        || out_lpt_used.is_null()
        || out_sparse.is_null()
    {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: validated by `arena_ref`; all outputs are non-null and writable.
    let arena = match unsafe { arena_ref(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    // SAFETY: the four outputs were checked non-null.
    unsafe {
        *out_tables = arena.tables();
        *out_lpt_count = arena.lpt_count();
        *out_lpt_used = arena.lpt_slots_used();
        *out_sparse = u32::from(arena.sparse());
    }
    NV_OK
}

/// `nv_gsp_va_arena_lpt_slot`: the LPT slot backing a region, when in LPT mode.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_lpt_slot(
    arena: *const NvGspVaArena,
    region: u32,
    out_slot: *mut u32,
) -> i32 {
    if out_slot.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if region >= ARENA_PAGES {
        return NV_ERR_RANGE;
    }
    // SAFETY: validated by `arena_ref`; `out_slot` is non-null and writable.
    let arena = match unsafe { arena_ref(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    match arena.lpt_slot(region) {
        Some(slot) => {
            // SAFETY: `out_slot` was checked non-null.
            unsafe { *out_slot = slot };
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}

/// `nv_gsp_va_arena_pd0`: physical address of a region's dual PD0 entry.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_pd0(
    arena: *const NvGspVaArena,
    region: u32,
    out_phys: *mut u64,
) -> i32 {
    if out_phys.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if region >= ARENA_PAGES {
        return NV_ERR_RANGE;
    }
    // SAFETY: validated by `arena_ref`; `out_phys` is non-null and writable.
    let arena = match unsafe { arena_ref(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    match arena.own_pd0_address(region) {
        Some(phys) => {
            // SAFETY: `out_phys` was checked non-null.
            unsafe { *out_phys = phys };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `nv_gsp_va_arena_chunk`: physical address of an allocated LPT chunk.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_arena_chunk(
    arena: *const NvGspVaArena,
    chunk: u32,
    out_phys: *mut u64,
) -> i32 {
    if out_phys.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if chunk as usize >= LPT_CHUNKS {
        return NV_ERR_RANGE;
    }
    // SAFETY: validated by `arena_ref`; `out_phys` is non-null and writable.
    let arena = match unsafe { arena_ref(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    match arena.chunk_phys(chunk as usize) {
        Some(phys) => {
            // SAFETY: `out_phys` was checked non-null.
            unsafe { *out_phys = phys };
            NV_OK
        }
        None => NV_ERR_NOT_FOUND,
    }
}

// ---------------------------------------------------------------------------
// Remap journal
// ---------------------------------------------------------------------------

/// `nv_gsp_va_plan_owner_remap`: builds the journal for one owner's pages.
///
/// Two-call protocol: `out = NULL, cap = 0` returns `NV_ERR_NO_SPACE` with
/// `*out_count` set; calling again with that many entries returns `NV_OK`.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub extern "C" fn nv_gsp_va_plan_owner_remap(
    arena: *mut NvGspVaArena,
    backend: *mut NvGspVaBackend,
    owner: u16,
    translation: *const NvGspVaTranslation,
    memory_flags: u64,
    out: *mut NvGspVaRemapEntry,
    cap: u32,
    out_count: *mut u32,
) -> i32 {
    if translation.is_null() || out_count.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if out.is_null() && cap != 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    if owner == 0 || owner == RAW_OWNER || owner > MAX_OBJECT_TAGS || (memory_flags & !0xE) != 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: the translation is a const input of the header's fixed layout.
    let translation = match translation_from_c(unsafe { &*translation }) {
        Ok(translation) => translation,
        Err(status) => return status,
    };
    // SAFETY: validated by `arena_ref` / `backend_new`; the arena method only
    // reads the page tables.
    let arena = match unsafe { arena_ref(arena) } {
        Ok(arena) => arena,
        Err(status) => return status,
    };
    // SAFETY: the caller guarantees a readable callback table for the call.
    let mut backend = match unsafe { backend_new(backend) } {
        Ok(backend) => backend,
        Err(status) => return status,
    };
    // SAFETY: `out_count` was checked non-null.
    let out_count = unsafe { &mut *out_count };
    let mut total = 0u32;
    if !arena.plan_owner_remap(
        &mut backend,
        owner,
        &translation,
        memory_flags,
        None,
        &mut total,
    ) {
        *out_count = total;
        return NV_ERR_IO;
    }
    if total == 0 && out.is_null() {
        *out_count = 0;
        return NV_OK;
    }
    if out.is_null() || cap < total {
        *out_count = total;
        return NV_ERR_NO_SPACE;
    }
    let len = total as usize;
    if len > isize::MAX as usize / size_of::<NvGspVaRemapEntry>() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // One entry per 64 KiB page at most; a larger count could only come from a
    // corrupted page table and would size an allocation.
    if len > MAX_JOURNAL_ENTRIES {
        return NV_ERR_RANGE;
    }
    let mut journal = vec![
        ArenaRemapEntry {
            address: 0,
            before: 0,
            after: 0,
        };
        len
    ];
    let mut written = 0u32;
    if !arena.plan_owner_remap(
        &mut backend,
        owner,
        &translation,
        memory_flags,
        Some(&mut journal),
        &mut written,
    ) {
        *out_count = written;
        return NV_ERR_IO;
    }
    // SAFETY: the caller guarantees `cap >= total` writable entries and
    // `written <= total`.
    let dst = unsafe { core::slice::from_raw_parts_mut(out, written as usize) };
    for (slot, entry) in dst.iter_mut().zip(journal.iter()) {
        *slot = NvGspVaRemapEntry {
            address: entry.address,
            before: entry.before,
            after: entry.after,
        };
    }
    *out_count = written;
    NV_OK
}

/// `nv_gsp_va_apply_remap`: 0 = success, 1 = stale, 2 = rolled back,
/// 3 = rollback failed.
///
/// All four outcomes are *completed* operations, so the status is `NV_OK` and
/// the result code is the header's own enum.  A backend failure inside the
/// rollback is still reported as `RollbackFailed` (3), not as `NV_ERR_IO`,
/// because that is the information the caller needs to keep both backings alive.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_apply_remap(
    backend: *mut NvGspVaBackend,
    entries: *const NvGspVaRemapEntry,
    count: u32,
    out_result: *mut u32,
) -> i32 {
    if out_result.is_null() || (entries.is_null() && count != 0) {
        return NV_ERR_BAD_ARGUMENT;
    }
    let len = count as usize;
    if len > isize::MAX as usize / size_of::<NvGspVaRemapEntry>() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // The journal produced for one arena can never exceed one entry per 64 KiB
    // page; a larger array is a caller error, and the copy below is sized by it.
    if len > MAX_JOURNAL_ENTRIES {
        return NV_ERR_RANGE;
    }
    // SAFETY: the caller guarantees `count` readable entries; a zero-length
    // journal never forms a slice from the (allowed) null pointer.
    let input: &[NvGspVaRemapEntry] = if len == 0 {
        &[]
    } else {
        unsafe { core::slice::from_raw_parts(entries, len) }
    };
    let mut journal: Vec<ArenaRemapEntry> = Vec::with_capacity(len);
    for entry in input {
        journal.push(ArenaRemapEntry {
            address: entry.address,
            before: entry.before,
            after: entry.after,
        });
    }
    // SAFETY: the caller guarantees a readable callback table for the call.
    let mut backend = match unsafe { backend_new(backend) } {
        Ok(backend) => backend,
        Err(status) => return status,
    };
    let result = apply_arena_remap(&mut backend, &journal);
    // SAFETY: `out_result` was checked non-null.
    unsafe {
        *out_result = match result {
            ArenaRemapResult::Success => 0,
            ArenaRemapResult::Stale => 1,
            ArenaRemapResult::RolledBack => 2,
            ArenaRemapResult::RollbackFailed => 3,
        };
    }
    NV_OK
}

// `nv_gsp_va_owns_range` is deferred: the header passes no arena handle and no
// object-owner table, and `arena_owns_range()` needs both.  Inventing a global
// "current arena" would make the answer wrong for every second client, so the
// symbol is not exported.  See `docs/PORT-nv-ffi-mm.md` §4.3.

// ---------------------------------------------------------------------------
// Pure geometry
// ---------------------------------------------------------------------------

/// `nv_gsp_va_region_of`: the 2 MiB region containing `va`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_region_of(va: u64, out_region: *mut u32) -> i32 {
    if out_region.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match region_of(va) {
        Some(region) => {
            // SAFETY: `out_region` was checked non-null.
            unsafe { *out_region = region };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `nv_gsp_va_entry_index`: the 64 KiB LPT entry index inside the region.
///
/// This is pure bit math (`(va >> 16) & 31`) and has no arena precondition,
/// exactly like the C++ `entry()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_entry_index(va: u64, out_index: *mut u32) -> i32 {
    if out_index.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_index` was checked non-null.
    unsafe { *out_index = entry_index(va) };
    NV_OK
}

/// `nv_gsp_va_region_va`: base VA of a 2 MiB region.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_region_va(region: u32, out_va: *mut u64) -> i32 {
    if out_va.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    if region >= ARENA_PAGES {
        return NV_ERR_RANGE;
    }
    // SAFETY: `out_va` was checked non-null.
    unsafe { *out_va = region_va(region) };
    NV_OK
}

/// `nv_gsp_va_pd0_address`: address of a region's dual PD0 entry.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_pd0_address(tables: u64, region: u32, out_phys: *mut u64) -> i32 {
    if out_phys.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match pd0_address(tables, region) {
        Some(phys) => {
            // SAFETY: `out_phys` was checked non-null.
            unsafe { *out_phys = phys };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `nv_gsp_va_pd1_pde`: the PD1 PDE for one of the 64 PD0 tables.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_pd1_pde(tables: u64, slot: u32, out_pde: *mut u64) -> i32 {
    if out_pde.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match pd1_pde(tables, slot) {
        Some(pde) => {
            // SAFETY: `out_pde` was checked non-null.
            unsafe { *out_pde = pde };
            NV_OK
        }
        None => NV_ERR_RANGE,
    }
}

/// `nv_gsp_va_pte_address`: the physical address encoded in a PTE/PDE.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_pte_address(pte: u64, out_phys: *mut u64) -> i32 {
    if out_phys.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: `out_phys` was checked non-null.
    unsafe { *out_phys = pte_address(pte) };
    NV_OK
}

// ---------------------------------------------------------------------------
// Windows
// ---------------------------------------------------------------------------

/// `nv_gsp_va_vram_window`: PD1 + table geometry for the 1:1 VRAM window.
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
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspVaWindowPlan>()) {
        return NV_ERR_ABI;
    }
    match vram_window_plan(fb_free_limit, scratch_offset, scratch_try) {
        Some(plan) => {
            *out = NvGspVaWindowPlan {
                hdr: hdr_for::<NvGspVaWindowPlan>(NV_CRATE_GSP_VA),
                va_base: plan.va_base,
                table_base: plan.table_base,
                table_bytes: plan.table_bytes,
                pages: plan.pages,
                pd1_first: plan.pd1_first,
                tables: plan.tables,
                chunks: 0,
                reserved: 0,
            };
            NV_OK
        }
        None => {
            // Re-derive the reason so the caller gets the header's own split
            // between a bad framebuffer, the 64-table limit and a scratch
            // object that is too small.
            let top = match fb_free_limit.checked_add(1) {
                Some(top) => top,
                None => return NV_ERR_BAD_ARGUMENT,
            };
            let pages = (top & !(RESIDENCY_CHUNK_BYTES - 1)) >> 21;
            if pages == 0 {
                return NV_ERR_BAD_ARGUMENT;
            }
            let tables = pages.div_ceil(256);
            if tables == 0 || tables > u64::from(nvgsp_va::VRAM_WINDOW_MAX_TABLES) {
                return NV_ERR_RANGE;
            }
            NV_ERR_NO_SPACE
        }
    }
}

/// `nv_gsp_va_shared_window`: PD1 + table geometry for the shared window.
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
    if chunks == 0 {
        return NV_ERR_BAD_ARGUMENT;
    }
    if chunks > nvgsp_va::SHARED_WINDOW_MAX_CHUNKS {
        return NV_ERR_RANGE;
    }
    // SAFETY: `out` is non-null and writable.
    let out = unsafe { &mut *out };
    if !output_fits(&out.hdr, size_of::<NvGspVaWindowPlan>()) {
        return NV_ERR_ABI;
    }
    match shared_window_plan(scratch_offset, scratch_try, chunks) {
        Some(plan) => {
            *out = NvGspVaWindowPlan {
                hdr: hdr_for::<NvGspVaWindowPlan>(NV_CRATE_GSP_VA),
                va_base: plan.va_base,
                table_base: plan.table_base,
                table_bytes: plan.table_bytes,
                pages: 0,
                pd1_first: plan.pd1_first,
                tables: 0,
                chunks: plan.chunks,
                reserved: 0,
            };
            NV_OK
        }
        None => NV_ERR_NO_SPACE,
    }
}

/// `nv_gsp_va_shared_pte`: the 0xD coherent-aperture PTE for a 2 MiB chunk.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_shared_pte(phys: u64, out_pte: *mut u64) -> i32 {
    if out_pte.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match shared_window_pte(phys) {
        Some(pte) => {
            // SAFETY: `out_pte` was checked non-null.
            unsafe { *out_pte = pte };
            NV_OK
        }
        None => {
            if phys == 0 || (phys & (RESIDENCY_CHUNK_BYTES - 1)) != 0 {
                NV_ERR_BAD_ARGUMENT
            } else {
                NV_ERR_RANGE
            }
        }
    }
}

/// `nv_gsp_va_shared_pde`: the shared window's PD0 table PDE.
#[unsafe(no_mangle)]
pub extern "C" fn nv_gsp_va_shared_pde(table: u64, out_pde: *mut u64) -> i32 {
    if out_pde.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    match shared_window_pde(table) {
        Some(pde) => {
            // SAFETY: `out_pde` was checked non-null.
            unsafe { *out_pde = pde };
            NV_OK
        }
        None => NV_ERR_BAD_ARGUMENT,
    }
}

// Compile-time guard that the constants this module reports are the crate's.
const _: () = assert!(ARENA_END > nvgsp_va::ARENA_BASE);
