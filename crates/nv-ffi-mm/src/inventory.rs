//! Machine-readable inventory of the three headers wired in this pass.
//!
//! `tests/header_agreement.rs` scans `shims/include/` for `NV_API` declarations
//! and compares that set, name for name, with this list.  The same test
//! compares the inventory's implemented entries with the generated
//! symbol-address table in `tests/support`, so a declaration that lost its
//! export fails here and an extra undocumented export fails too.
//!
//! This is deliberately *not* the `function_count` table: `nv_*_function_count`
//! reports the number of declarations the header contains, exactly as its
//! comment says.  The export ledger is this module plus the tests.

/// Header file an entry belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Header {
    /// `shims/include/nv_gsp_mem.h`.
    GspMem,
    /// `shims/include/nv_gsp_va.h`.
    GspVa,
    /// `shims/include/nv_gsp_fifo.h`.
    GspFifo,
}

impl Header {
    /// File name as it appears in `shims/include/`.
    pub const fn file(self) -> &'static str {
        match self {
            Self::GspMem => "nv_gsp_mem.h",
            Self::GspVa => "nv_gsp_va.h",
            Self::GspFifo => "nv_gsp_fifo.h",
        }
    }

    /// Number of `NV_API` declarations in this header.
    pub const fn declared(self) -> usize {
        match self {
            Self::GspMem => GSP_MEM_DECLARED,
            Self::GspVa => GSP_VA_DECLARED,
            Self::GspFifo => GSP_FIFO_DECLARED,
        }
    }
}

/// Whether the declaration has an exported implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryStatus {
    /// Exported and implemented exactly as declared.
    Implemented,
    /// Exported, but the header declaration is ambiguous or misnamed and the
    /// wrapper had to choose an interpretation. The note says which.
    ImplementedWithCaveat,
    /// Declared but not exported. The note says why and what would unblock it.
    Missing,
}

/// One `NV_API` declaration.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Exported symbol name (`nv_*`).
    pub name: &'static str,
    /// Header it is declared in.
    pub header: Header,
    /// Implementation status.
    pub status: EntryStatus,
    /// Caveat or missing reason; empty for a plain implementation.
    pub note: &'static str,
}

const fn done(name: &'static str, header: Header) -> Entry {
    Entry {
        name,
        header,
        status: EntryStatus::Implemented,
        note: "",
    }
}

const fn caveat(name: &'static str, header: Header, note: &'static str) -> Entry {
    Entry {
        name,
        header,
        status: EntryStatus::ImplementedWithCaveat,
        note,
    }
}

const fn missing(name: &'static str, header: Header, note: &'static str) -> Entry {
    Entry {
        name,
        header,
        status: EntryStatus::Missing,
        note,
    }
}

/// Every declaration from the three headers, in header order.
pub const INVENTORY: &[Entry] = &[
    // ----- nv_gsp_mem.h (30) ------------------------------------------------
    done("nv_gsp_mem_abi_info", Header::GspMem),
    done("nv_gsp_mem_function_count", Header::GspMem),
    done("nv_gsp_mem_heap_create", Header::GspMem),
    done("nv_gsp_mem_heap_destroy", Header::GspMem),
    done("nv_gsp_mem_heap_insert", Header::GspMem),
    done("nv_gsp_mem_heap_remove", Header::GspMem),
    done("nv_gsp_mem_heap_fit", Header::GspMem),
    done("nv_gsp_mem_heap_dump", Header::GspMem),
    done("nv_gsp_mem_plan_alloc", Header::GspMem),
    done("nv_gsp_mem_plan_user_mem", Header::GspMem),
    done("nv_gsp_mem_heap_end", Header::GspMem),
    done("nv_gsp_mem_heap_bytes", Header::GspMem),
    done("nv_gsp_mem_window_end", Header::GspMem),
    done("nv_gsp_mem_placement_order", Header::GspMem),
    done("nv_gsp_mem_handle_for_slot", Header::GspMem),
    done("nv_gsp_mem_first_free_slot", Header::GspMem),
    done("nv_gsp_mem_clock_create", Header::GspMem),
    done("nv_gsp_mem_clock_destroy", Header::GspMem),
    done("nv_gsp_mem_clock_tick", Header::GspMem),
    done("nv_gsp_mem_owners_create", Header::GspMem),
    done("nv_gsp_mem_owners_destroy", Header::GspMem),
    done("nv_gsp_mem_owner_note", Header::GspMem),
    done("nv_gsp_mem_owner_stamp", Header::GspMem),
    done("nv_gsp_mem_select_victim", Header::GspMem),
    done("nv_gsp_mem_evict_one", Header::GspMem),
    done("nv_gsp_mem_plan_save", Header::GspMem),
    done("nv_gsp_mem_clear_saved", Header::GspMem),
    done("nv_gsp_mem_plan_restore", Header::GspMem),
    done("nv_gsp_mem_diagnostic_size", Header::GspMem),
    done("nv_gsp_mem_diagnostic_bounds", Header::GspMem),
    // ----- nv_gsp_va.h (27) -------------------------------------------------
    done("nv_gsp_va_abi_info", Header::GspVa),
    done("nv_gsp_va_function_count", Header::GspVa),
    done("nv_gsp_va_arena_create", Header::GspVa),
    done("nv_gsp_va_arena_destroy", Header::GspVa),
    done("nv_gsp_va_arena_init", Header::GspVa),
    done("nv_gsp_va_arena_release", Header::GspVa),
    done("nv_gsp_va_arena_bind", Header::GspVa),
    done("nv_gsp_va_arena_unbind", Header::GspVa),
    caveat(
        "nv_gsp_va_arena_unbind_owner",
        Header::GspVa,
        "the header is range-scoped (va, bytes, owner) while ArenaMap::unbind_owner \
         unmaps the owner's whole arena. The wrapper implements the declared \
         operation by walking 64 KiB pages and calling unbind() for the pages \
         whose owner tag matches.",
    ),
    done("nv_gsp_va_arena_owner", Header::GspVa),
    done("nv_gsp_va_arena_stats", Header::GspVa),
    done("nv_gsp_va_arena_lpt_slot", Header::GspVa),
    done("nv_gsp_va_arena_pd0", Header::GspVa),
    done("nv_gsp_va_arena_chunk", Header::GspVa),
    done("nv_gsp_va_plan_owner_remap", Header::GspVa),
    done("nv_gsp_va_apply_remap", Header::GspVa),
    missing(
        "nv_gsp_va_owns_range",
        Header::GspVa,
        "arena_owns_range() needs the arena handle (to read each page's owner tag) \
         and an object-tag -> owner table; the declaration passes neither, only \
         (owner, va, bytes). Any answer would require inventing process-global \
         state that is wrong for every second client, so the symbol is not \
         exported (docs/PORT-nv-ffi-mm.md section 4.3).",
    ),
    done("nv_gsp_va_region_of", Header::GspVa),
    done("nv_gsp_va_entry_index", Header::GspVa),
    done("nv_gsp_va_region_va", Header::GspVa),
    done("nv_gsp_va_pd0_address", Header::GspVa),
    done("nv_gsp_va_pd1_pde", Header::GspVa),
    done("nv_gsp_va_pte_address", Header::GspVa),
    done("nv_gsp_va_vram_window", Header::GspVa),
    done("nv_gsp_va_shared_window", Header::GspVa),
    done("nv_gsp_va_shared_pte", Header::GspVa),
    done("nv_gsp_va_shared_pde", Header::GspVa),
    // ----- nv_gsp_fifo.h (31) -----------------------------------------------
    done("nv_gsp_fifo_abi_info", Header::GspFifo),
    done("nv_gsp_fifo_function_count", Header::GspFifo),
    done("nv_gsp_fifo_entry_encode", Header::GspFifo),
    done("nv_gsp_fifo_entry_decode", Header::GspFifo),
    done("nv_gsp_fifo_segment_valid", Header::GspFifo),
    done("nv_gsp_fifo_tail_sem", Header::GspFifo),
    done("nv_gsp_fifo_tail_stamp", Header::GspFifo),
    done("nv_gsp_fifo_tail_segment", Header::GspFifo),
    done("nv_gsp_fifo_ring_create", Header::GspFifo),
    done("nv_gsp_fifo_ring_destroy", Header::GspFifo),
    done("nv_gsp_fifo_ring_plan_host", Header::GspFifo),
    done("nv_gsp_fifo_ring_begin_host", Header::GspFifo),
    done("nv_gsp_fifo_ring_commit_host", Header::GspFifo),
    done("nv_gsp_fifo_ring_build_host", Header::GspFifo),
    done("nv_gsp_fifo_ring_plan_segments", Header::GspFifo),
    done("nv_gsp_fifo_ring_commit_segments", Header::GspFifo),
    done("nv_gsp_fifo_ring_build_segments", Header::GspFifo),
    done("nv_gsp_fifo_fence_reached", Header::GspFifo),
    done("nv_gsp_fifo_scheduler_create", Header::GspFifo),
    done("nv_gsp_fifo_scheduler_destroy", Header::GspFifo),
    done("nv_gsp_fifo_scheduler_reset", Header::GspFifo),
    done("nv_gsp_fifo_scheduler_wait", Header::GspFifo),
    done("nv_gsp_fifo_scheduler_recoveries", Header::GspFifo),
    done("nv_gsp_fifo_scheduler_sync", Header::GspFifo),
    done("nv_gsp_fifo_stamp_queue_create", Header::GspFifo),
    done("nv_gsp_fifo_stamp_queue_destroy", Header::GspFifo),
    done("nv_gsp_fifo_stamp_push", Header::GspFifo),
    done("nv_gsp_fifo_stamp_entry", Header::GspFifo),
    done("nv_gsp_fifo_stamp_reset", Header::GspFifo),
    done("nv_gsp_fifo_stamp_advance", Header::GspFifo),
    done("nv_gsp_fifo_stamp_mode", Header::GspFifo),
];

/// Declarations in `nv_gsp_mem.h` (the value `nv_gsp_mem_function_count` returns).
pub const GSP_MEM_DECLARED: usize = 30;
/// Declarations in `nv_gsp_va.h`.
pub const GSP_VA_DECLARED: usize = 27;
/// Declarations in `nv_gsp_fifo.h`.
pub const GSP_FIFO_DECLARED: usize = 31;
/// Declarations across the three headers.
pub const DECLARED_TOTAL: usize = GSP_MEM_DECLARED + GSP_VA_DECLARED + GSP_FIFO_DECLARED;
/// Exported symbols (implemented plus caveats).
pub const EXPORTED_TOTAL: usize = DECLARED_TOTAL - MISSING.len();
/// Exported symbols whose behaviour carries a documented header caveat.
pub const CAVEAT_TOTAL: usize = 1;

/// The declarations that have no export, with the reason recorded in
/// [`INVENTORY`].
pub const MISSING: &[&str] = &["nv_gsp_va_owns_range"];

/// Iterates the entries of one header.
pub fn for_header(header: Header) -> impl Iterator<Item = &'static Entry> {
    INVENTORY.iter().filter(move |entry| entry.header == header)
}
