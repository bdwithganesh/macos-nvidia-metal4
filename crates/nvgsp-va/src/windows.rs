//! The two global GPU VA windows installed once per VAS.
//!
//! Port of the pure geometry of `NVGspControl::installVramWindow`
//! (`NVGspControl.cpp:2892-2930`) and `installSharedWindow`
//! (`2933-2986`) plus the per-client PD1 write (`arenaWritePd1Locked`,
//! `3236-3250`).
//!
//! The 1:1 VRAM window's per-table PTE run is produced by
//! `praminWritePteRun` (`NVGspControl.cpp:210-255`) with a 0x200 template; that
//! helper's exact hardware encoding is a PRAMIN detail and is not ported (see
//! the port document). Everything that is unambiguous — table count, table
//! offsets, PD1 indices and the shared-window PTE/PDE values — is here.

use crate::geometry::{
    ARENA_END, PD1_FIRST, PD1_SLOTS, RESIDENCY_ADDRESS_END, RESIDENCY_CHUNK_BYTES,
};

/// GPU VA base of the 1:1 VRAM window (`kVramVa`).
pub const VRAM_WINDOW_VA: u64 = 0x20_0000_0000;
/// Scratch-VRAM offset of its PD0 tables (`kTablesOff`).
pub const VRAM_WINDOW_TABLE_OFFSET: u64 = 0x0F80_0000;
/// Maximum PD0 tables for the VRAM window.
pub const VRAM_WINDOW_MAX_TABLES: u32 = 64;

/// GPU VA of the shared sysmem window (`kShmVa`), immediately after the arena.
pub const SHARED_WINDOW_VA: u64 = 0x30_0000_0000;
/// Scratch-VRAM offset of its single PD0 table (`kTableOff`).
pub const SHARED_WINDOW_TABLE_OFFSET: u64 = 0x0F84_0000;
/// One 4 KiB PD0 table holds 512 dual 16-byte entries.
pub const SHARED_WINDOW_TABLE_BYTES: u64 = 4096;
/// Maximum 2 MiB shared sysmem chunks (`kShmChunks`).
pub const SHARED_WINDOW_MAX_CHUNKS: u32 = 32;
/// Shared-window PTE: `((phys >> 12) << 8) | 0xD` (coherent aperture + VOL +
/// VALID, `NVGspControl.cpp:2970`).
pub const SHARED_WINDOW_PTE_FLAGS: u64 = 0xD;

const _: () = assert!(((VRAM_WINDOW_VA >> 29) & 0x1ff) == 256);
const _: () = assert!(SHARED_WINDOW_VA == ARENA_END);
const _: () = assert!(((SHARED_WINDOW_VA >> 29) & 0x1ff) == 384);
const _: () = assert!(256 + VRAM_WINDOW_MAX_TABLES as u64 == 320);
const _: () = assert!(PD1_FIRST as u64 + PD1_SLOTS as u64 == 384);

/// Geometry of the 1:1 VRAM window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VramWindowPlan {
    pub va_base: u64,
    /// PD1 entry of the first table (256).
    pub pd1_first: u32,
    /// 2 MiB pages covered by the window (`((fbFreeLimit+1) & ~0x1fffff) >> 21`).
    pub pages: u64,
    pub tables: u32,
    pub table_base: u64,
    pub table_bytes: u64,
}

/// `installVramWindow` preconditions and geometry.
///
/// `scratch_offset` is the start of the kext scratch VRAM object and
/// `scratch_try` its length; the tables must fit at `0xF800000`. Returns `None`
/// when there is no framebuffer, more than 64 tables would be needed, or the
/// scratch object is too small.
pub fn vram_window_plan(
    fb_free_limit: u64,
    scratch_offset: u64,
    scratch_try: u64,
) -> Option<VramWindowPlan> {
    let top = fb_free_limit.checked_add(1)? & !(RESIDENCY_CHUNK_BYTES - 1);
    let pages = top >> 21;
    if pages == 0 {
        return None;
    }
    let tables64 = pages.div_ceil(256);
    if tables64 == 0 || tables64 > u64::from(VRAM_WINDOW_MAX_TABLES) {
        return None;
    }
    let need = tables64.checked_mul(4096)?;
    if scratch_try < VRAM_WINDOW_TABLE_OFFSET.checked_add(need)? {
        return None;
    }
    let table_base = scratch_offset.checked_add(VRAM_WINDOW_TABLE_OFFSET)?;
    Some(VramWindowPlan {
        va_base: VRAM_WINDOW_VA,
        pd1_first: ((VRAM_WINDOW_VA >> 29) & 0x1ff) as u32,
        pages,
        tables: tables64 as u32,
        table_base,
        table_bytes: need,
    })
}

/// Geometry of the shared sysmem window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SharedWindowPlan {
    pub va_base: u64,
    /// PD1 entry of the table (384).
    pub pd1_first: u32,
    pub table_base: u64,
    pub table_bytes: u64,
    pub chunks: u32,
}

/// `installSharedWindow` preconditions and geometry: 1..=32 2 MiB chunks and a
/// 4 KiB table at `0xF840000`.
pub fn shared_window_plan(
    scratch_offset: u64,
    scratch_try: u64,
    chunks: u32,
) -> Option<SharedWindowPlan> {
    if chunks == 0 || chunks > SHARED_WINDOW_MAX_CHUNKS {
        return None;
    }
    if scratch_try < SHARED_WINDOW_TABLE_OFFSET.checked_add(SHARED_WINDOW_TABLE_BYTES)? {
        return None;
    }
    let table_base = scratch_offset.checked_add(SHARED_WINDOW_TABLE_OFFSET)?;
    Some(SharedWindowPlan {
        va_base: SHARED_WINDOW_VA,
        pd1_first: ((SHARED_WINDOW_VA >> 29) & 0x1ff) as u32,
        table_base,
        table_bytes: SHARED_WINDOW_TABLE_BYTES,
        chunks,
    })
}

/// One shared-window PTE for a 2 MiB coherent sysmem chunk
/// (`NVGspControl.cpp:2970`).
pub fn shared_window_pte(phys: u64) -> Option<u64> {
    if phys == 0
        || (phys & (RESIDENCY_CHUNK_BYTES - 1)) != 0
        || phys > RESIDENCY_ADDRESS_END - RESIDENCY_CHUNK_BYTES
    {
        return None;
    }
    Some(((phys >> 12) << 8) | SHARED_WINDOW_PTE_FLAGS)
}

/// Shared-window PD0 table PDE (`NVGspControl.cpp:2978`).
pub fn shared_window_pde(table: u64) -> Option<u64> {
    if (table & (SHARED_WINDOW_TABLE_BYTES - 1)) != 0 {
        return None;
    }
    Some(((table >> 12) << 8) | 2)
}

/// PD1 index of the 1:1 VRAM window (256).
pub const fn vram_window_pd1_index() -> u32 {
    ((VRAM_WINDOW_VA >> 29) & 0x1ff) as u32
}

/// PD1 index of the shared window (384).
pub const fn shared_window_pd1_index() -> u32 {
    ((SHARED_WINDOW_VA >> 29) & 0x1ff) as u32
}
