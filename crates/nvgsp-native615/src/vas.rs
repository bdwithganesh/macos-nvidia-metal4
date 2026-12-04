//! Typed VAS / page-table plans for one client.
//!
//! The client's address space is fixed by `NVGspClientGr615.hpp`:
//!
//! ```text
//! gr_va                root's GR VA (the client mirrors root's layout)
//! gr_va - 0x1000       client ring page
//! gr_va - 0x2000       maintenance ring page (external clients only)
//! ...                  root's global GR buffers + client context/scratch
//! user_va (2 MiB up)   64 KiB caller buffer
//! user_va + 64 KiB     first-fit allocation window (16 GiB)
//! ...                  wrap window (12 GiB)
//! ```
//!
//! An externally-owned VAS gets a private tree of PD3/PD2/PD1/PD0/SPT pages
//! (`NVGspExternalVas615.hpp`); the tree region sits at
//! `client_physical + layout.clientBytes` inside a 72 MiB reservation tail.
//!
//! Everything here is pure integer validation. [`external_layout`] returns the
//! whole plan or the first failing rule; [`encode_vid`]/[`encode_sys`] encode
//! the two page kinds; [`alloc_plan`] is the first-fit VA scan of
//! `nativeClientMemory615`.

use crate::Return;

/// `kClientUserBytes615`.
pub const CLIENT_USER_BYTES: u64 = 64 * 1024;

/// `kClientUserWindow615` (0.180.193: 16 GiB).
pub const CLIENT_USER_WINDOW: u64 = 16_384 << 20;

/// `kClientWrapWindow615` (0.180.168: 12 GiB).
pub const CLIENT_WRAP_WINDOW: u64 = 12_288 << 20;

/// `kClientAllocMax615`.
pub const CLIENT_ALLOC_MAX: u64 = 512 << 20;

/// `kClientAllocs615`.
pub const CLIENT_ALLOCS: usize = 64;

/// `kClientLeafChunks615`.
pub const CLIENT_LEAF_CHUNKS: u32 = 10_240;

/// `kClientTreeReserve615` (0.180.193: 72 MiB).
pub const CLIENT_TREE_RESERVE: u64 = 72 << 20;

/// `kClientGrScratchBytes615`.
pub const CLIENT_GR_SCRATCH_BYTES: u64 = 0xb000;

/// `kExternalFaultVasFlags615` (`IS_EXTERNALLY_OWNED | ENABLE_PAGE_FAULTING`).
pub const EXTERNAL_FAULT_VAS_FLAGS: u32 = 0x48;

/// `kLifecycleClient615`, the owner every client allocation must name.
pub const CLIENT_OWNER: u32 = 0xc0d0_0001;

/// `kExternalTreeMaxSlots615` (PD1 slots inside one PD2 entry).
pub const EXTERNAL_TREE_MAX_SLOTS: u64 = 64;

/// `kExternalTreeMaxTables615`.
pub const EXTERNAL_TREE_MAX_TABLES: u64 = 256 * EXTERNAL_TREE_MAX_SLOTS;

/// A rejected layout, window or mapping plan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LayoutError {
    /// A base+size addition overflowed.
    Overflow,
    /// The range starts at zero or has zero length.
    NullRange,
    /// The VAS window is not 4 KiB aligned.
    Unaligned,
    /// The range is outside the VAS.
    OutOfVas,
    /// The range crosses the 40-bit client VA bound.
    Above40Bit,
    /// The 49-bit external-tree hierarchy rejects the range (PD2 crossing or
    /// more than 64 PD1 slots).
    TableSpan,
    /// `externalTreeTables615` returned zero.
    BadTables,
    /// The tree does not fit the 72 MiB reservation tail.
    TreeTooLarge,
    /// The tree physical address is zero, misaligned or reaches 2^37.
    BadTreePhysical,
    /// The allocation owner is not the lifecycle client.
    BadOwner,
    /// The allocation type is not `NVOS32_TYPE_DMA` (6).
    BadType,
    /// `p.size` differs from the requested size.
    BadSize,
    /// `p.limit` is not `size - 1`.
    BadLimit,
    /// The alignment is zero or not a power of two.
    BadAlignment,
    /// The returned VA is not alignment-aligned.
    Misaligned,
    /// The query's page-size entry is not a 4 KiB level-8 leaf.
    BadQueryEntry,
    /// The query matched zero or more than one page-size entry.
    BadQueryMatch,
    /// The query coverage is zero, below 4 KiB or not a power of two.
    BadCoverage,
    /// The page-table byte range is outside the local-memory heap.
    BadHeap,
    /// The map run's page count is zero.
    EmptyRun,
    /// `g.leafChunks` reached `kClientLeafChunks615`.
    LeafExhausted,
}

/// The eight non-compressible page kinds (`KIND63:56`, `NVGspMmu615.hpp`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum PageKind {
    Pitch = 0,
    Z16 = 1,
    S8 = 2,
    S8Z24 = 3,
    Zf32X24s8 = 4,
    Z24s8 = 5,
    Generic = 6,
    Zf32 = 7,
}

impl PageKind {
    /// Decode the low three bits of the kind argument. Kinds above 7 are
    /// refused (`kind>7` in `vidPte615`/`sysPte615`).
    pub const fn from_code(code: u8) -> Option<PageKind> {
        match code {
            0 => Some(PageKind::Pitch),
            1 => Some(PageKind::Z16),
            2 => Some(PageKind::S8),
            3 => Some(PageKind::S8Z24),
            4 => Some(PageKind::Zf32X24s8),
            5 => Some(PageKind::Z24s8),
            6 => Some(PageKind::Generic),
            7 => Some(PageKind::Zf32),
            _ => None,
        }
    }

    /// The `KIND63:56` value.
    pub const fn code(self) -> u8 {
        self as u8
    }
}

/// One PTE's policy bits, independent of the address.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PteSpec {
    pub kind: PageKind,
    /// `READ_ONLY` bit 6.
    pub read_only: bool,
    /// `PRIVILEGE` bit 5 (VID only).
    pub privileged: bool,
    /// SYS only: L2-cacheable (VOL clear). The client must then carry the host
    /// access barrier on every submission (`g.sysCached`).
    pub cached: bool,
}

impl PteSpec {
    /// A user, writable, uncached PTE of `Generic` kind.
    pub const fn user(kind: PageKind) -> PteSpec {
        PteSpec {
            kind,
            read_only: false,
            privileged: false,
            cached: false,
        }
    }
}

/// The address half of a PTE.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PteTarget {
    /// VRAM: `ADDRESS_VID32:8` carries physical bits 36:12.
    Vid { physical: u64 },
    /// Coherent sysmem: `ADDRESS_SYS53:8` carries bus address bits.
    Sys { bus: u64 },
}

/// Encode a VID PTE (`nvgsp::vidPte615`).
///
/// `VER2 VALID0`, aperture 2:1 = 0, privilege bit 5, read-only bit 6, address
/// bits 36:12 at 32:8, kind at 63:56.
pub fn encode_vid(spec: PteSpec, physical: u64) -> Option<u64> {
    if physical == 0 || physical & 4095 != 0 || physical >= 1 << 37 {
        return None;
    }
    Some(
        ((physical >> 12) << 8)
            | 1
            | if spec.privileged { 1 << 5 } else { 0 }
            | if spec.read_only { 1 << 6 } else { 0 }
            | (u64::from(spec.kind.code()) << 56),
    )
}

/// Encode a SYS PTE (`nvgsp::sysPte615`).
///
/// Aperture 2:1 = 2 (coherent memory), VOL bit 3 clear when cached, read-only
/// bit 6, address bits 53:8 at 53:8.
pub fn encode_sys(spec: PteSpec, bus: u64) -> Option<u64> {
    if bus == 0 || bus & 4095 != 0 || bus >= 1 << 54 {
        return None;
    }
    Some(
        ((bus >> 12) << 8)
            | 1
            | (2 << 1)
            | if spec.cached { 0 } else { 1 << 3 }
            | if spec.read_only { 1 << 6 } else { 0 }
            | (u64::from(spec.kind.code()) << 56),
    )
}

/// Encode whichever target the PTE names.
pub fn encode_pte(spec: PteSpec, target: PteTarget) -> Option<u64> {
    match target {
        PteTarget::Vid { physical } => encode_vid(spec, physical),
        PteTarget::Sys { bus } => encode_sys(spec, bus),
    }
}

/// `KIND63:56` of an encoded PTE.
pub const fn decode_kind(word: u64) -> u8 {
    (word >> 56) as u8
}

/// Aperture 2:1 (0 VID, 2 SYS).
pub const fn decode_aperture(word: u64) -> u32 {
    ((word >> 1) & 3) as u32
}

/// `VALID` bit 0.
pub const fn decode_valid(word: u64) -> bool {
    word & 1 != 0
}

/// `PRIVILEGE` bit 5.
pub const fn decode_privileged(word: u64) -> bool {
    word & (1 << 5) != 0
}

/// `READ_ONLY` bit 6.
pub const fn decode_read_only(word: u64) -> bool {
    word & (1 << 6) != 0
}

/// The `NVOS32` allocation params the `window()` helper validates.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WindowParams {
    /// `p.owner`.
    pub owner: u32,
    /// `p.type`.
    pub ty: u32,
    /// `p.size` as returned by RM.
    pub size: u64,
    /// The size the caller requested.
    pub requested: u64,
    /// `p.limit`, relative to offset: must be `size - 1`.
    pub limit: u64,
    /// `p.offset`, the returned VA.
    pub offset: u64,
    /// `p.alignment`.
    pub alignment: u64,
    /// `g.vas` bounds.
    pub va_base: u64,
    pub va_size: u64,
}

/// A validated window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WindowPlan {
    pub offset: u64,
    pub end: u64,
    /// Bytes the allocation may occupy (`requested`).
    pub bytes: u64,
}

/// `runClientGr615`'s `window()` predicate.
///
/// Checks, in the source's order: lifecycle owner, DMA type, the exact size,
/// `limit == size - 1`, the VA inside `[base, base+size)`, the range fitting
/// the remaining VAS, the alignment and the 40-bit client VA bound.
pub fn validate_window(params: &WindowParams) -> Result<WindowPlan, LayoutError> {
    if params.owner != CLIENT_OWNER {
        return Err(LayoutError::BadOwner);
    }
    if params.ty != 6 {
        return Err(LayoutError::BadType);
    }
    let requested = params.requested;
    if requested == 0 || params.size != requested {
        return Err(LayoutError::BadSize);
    }
    if params.limit != requested - 1 {
        return Err(LayoutError::BadLimit);
    }
    if params.alignment == 0 || params.alignment & (params.alignment - 1) != 0 {
        return Err(LayoutError::BadAlignment);
    }
    let Some(vas_end) = params.va_base.checked_add(params.va_size) else {
        return Err(LayoutError::Overflow);
    };
    if params.offset < params.va_base || params.offset >= vas_end {
        return Err(LayoutError::OutOfVas);
    }
    if requested > vas_end - params.offset {
        return Err(LayoutError::OutOfVas);
    }
    if params.offset & (params.alignment - 1) != 0 {
        return Err(LayoutError::Misaligned);
    }
    if params.offset >= 1 << 40 {
        return Err(LayoutError::Above40Bit);
    }
    let Some(end) = params.offset.checked_add(requested) else {
        return Err(LayoutError::Overflow);
    };
    Ok(WindowPlan {
        offset: params.offset,
        end,
        bytes: requested,
    })
}

/// The GR layout fields [`external_layout`] needs (`ClientGrLayout615`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GrLayoutInput {
    /// `layout.scratchVaOffset`: first byte after root's logical GR backing.
    pub scratch_va_offset: u64,
    /// `layout.clientBytes`: client context/scratch, 2 MiB aligned.
    pub client_bytes: u64,
}

/// Inputs to the external client layout.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ExternalLayoutEnv {
    /// Root's GR VA; the client mirrors it.
    pub gr_va: u64,
    pub layout: GrLayoutInput,
    /// The client's pinned VRAM reservation base (2 MiB aligned).
    pub client_physical: u64,
    pub vas_base: u64,
    pub vas_size: u64,
    /// Whether the client owns a 64 KiB caller window.
    pub user_buffer: bool,
}

/// A complete, validated external client layout.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ExternalLayout {
    /// Client GR window VA (equals root's GR VA).
    pub gr_va: u64,
    /// Ring page just below `gr_va`.
    pub ring_va: u64,
    /// Maintenance ring page below the client ring.
    pub maint_va: u64,
    /// Caller buffer VA, 2 MiB aligned, when present.
    pub user_va: Option<u64>,
    /// `user_va + 64 KiB`: first-fit base for caller allocations.
    pub user_next_va: Option<u64>,
    /// First covered VA of the owned tree.
    pub tree_lo: u64,
    /// One past the last covered VA.
    pub tree_hi: u64,
    pub tree_bytes: u64,
    /// `tree + 4096`: PD2 page.
    pub tree_pd2: u64,
    /// `tree + 8192`: PD1 page.
    pub tree_pd1: u64,
    /// `tree + 12288`: first PD0 page.
    pub tree_pd0: u64,
    /// First small-page table.
    pub table_base: u64,
    /// `(tree_lo >> 21)`, subtracted from `va >> 21` to index a table.
    pub first_chunk: u32,
    /// Number of 4 KiB small-page tables.
    pub tables: u32,
    /// Number of PD1 slots covered.
    pub slots: u32,
    /// `client_physical + layout.client_bytes`.
    pub tree_physical: u64,
    /// `layout.client_bytes + 72 MiB`.
    pub reservation_bytes: u64,
}

/// `nvgsp::externalTreeTables615`.
pub fn external_tree_tables(lo: u64, hi: u64) -> Option<u32> {
    if lo == 0 || hi <= lo || lo & 4095 != 0 || hi & 4095 != 0 || hi > (1 << 49) {
        return None;
    }
    if lo >> 38 != (hi - 1) >> 38 {
        return None;
    }
    if ((hi - 1) >> 29) - (lo >> 29) >= EXTERNAL_TREE_MAX_SLOTS {
        return None;
    }
    let tables = ((hi - 1) >> 21) - (lo >> 21) + 1;
    if tables > EXTERNAL_TREE_MAX_TABLES {
        None
    } else {
        Some(tables as u32)
    }
}

/// `nvgsp::externalTreeBytes615`.
pub fn external_tree_bytes(lo: u64, hi: u64) -> Option<u64> {
    let tables = external_tree_tables(lo, hi)?;
    let slots = ((hi - 1) >> 29) - (lo >> 29) + 1;
    Some((3 + slots + u64::from(tables)) * 4096)
}

const fn align_up(value: u64, alignment: u64) -> Option<u64> {
    match value.checked_add(alignment - 1) {
        Some(sum) => Some(sum & !(alignment - 1)),
        None => None,
    }
}

/// Build the fixed external layout and validate every bound the source checks.
pub fn external_layout(env: &ExternalLayoutEnv) -> Result<ExternalLayout, LayoutError> {
    if env.gr_va == 0 || env.gr_va & 4095 != 0 {
        return Err(LayoutError::Unaligned);
    }
    if env.layout.client_bytes == 0 || env.layout.client_bytes & ((2 << 20) - 1) != 0 {
        return Err(LayoutError::BadTreePhysical);
    }
    let ring_va = env.gr_va.checked_sub(4096).ok_or(LayoutError::Overflow)?;
    let maint_va = ring_va.checked_sub(4096).ok_or(LayoutError::Overflow)?;
    let scratch_end = env
        .gr_va
        .checked_add(env.layout.scratch_va_offset)
        .and_then(|v| v.checked_add(CLIENT_GR_SCRATCH_BYTES))
        .ok_or(LayoutError::Overflow)?;
    let (user_va, user_next_va, hi) = if env.user_buffer {
        let user_va = align_up(scratch_end, 2 << 20).ok_or(LayoutError::Overflow)?;
        let hi = user_va
            .checked_add(CLIENT_USER_WINDOW)
            .and_then(|v| v.checked_add(CLIENT_WRAP_WINDOW))
            .ok_or(LayoutError::Overflow)?;
        (
            Some(user_va),
            Some(
                user_va
                    .checked_add(CLIENT_USER_BYTES)
                    .ok_or(LayoutError::Overflow)?,
            ),
            hi,
        )
    } else {
        (None, None, scratch_end)
    };
    let lo = maint_va;
    let tables = external_tree_tables(lo, hi).ok_or(LayoutError::BadTables)?;
    let vas_end = env
        .vas_base
        .checked_add(env.vas_size)
        .ok_or(LayoutError::Overflow)?;
    if lo < env.vas_base || hi > vas_end {
        return Err(LayoutError::OutOfVas);
    }
    let slots = (((hi - 1) >> 29) - (lo >> 29) + 1) as u32;
    let tree_bytes = external_tree_bytes(lo, hi).ok_or(LayoutError::BadTables)?;
    if tree_bytes > CLIENT_TREE_RESERVE {
        return Err(LayoutError::TreeTooLarge);
    }
    let tree_physical = env
        .client_physical
        .checked_add(env.layout.client_bytes)
        .ok_or(LayoutError::Overflow)?;
    if tree_physical == 0 || tree_physical & 4095 != 0 || tree_physical >= 1 << 37 {
        return Err(LayoutError::BadTreePhysical);
    }
    if tree_bytes > (1 << 37) - tree_physical {
        return Err(LayoutError::BadTreePhysical);
    }
    let reservation_bytes = env
        .layout
        .client_bytes
        .checked_add(CLIENT_TREE_RESERVE)
        .ok_or(LayoutError::Overflow)?;
    Ok(ExternalLayout {
        gr_va: env.gr_va,
        ring_va,
        maint_va,
        user_va,
        user_next_va,
        tree_lo: lo,
        tree_hi: hi,
        tree_bytes,
        tree_pd2: tree_physical + 4096,
        tree_pd1: tree_physical + 8192,
        tree_pd0: tree_physical + 12288,
        table_base: tree_physical + 12288 + u64::from(slots) * 4096,
        first_chunk: (lo >> 21) as u32,
        tables,
        slots,
        tree_physical,
        reservation_bytes,
    })
}

/// One bounded leaf run of the owned tree.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MapRun {
    /// First VA of the run (page aligned).
    pub at: u64,
    /// Pages in the run (<= 256 and <= the rest of the 512-entry leaf).
    pub pages: u32,
    /// Leaf address to write.
    pub leaf: u64,
}

/// Plan `mapOwned`'s next run: at most 256 pages, never crossing a leaf, and
/// only while the recorded-leaf budget has room.
pub fn plan_map_run(
    layout: &ExternalLayout,
    at: u64,
    remaining: u64,
    chunks_used: u32,
) -> Result<MapRun, LayoutError> {
    if at & 4095 != 0 {
        return Err(LayoutError::Unaligned);
    }
    if at < layout.tree_lo || at >= layout.tree_hi {
        return Err(LayoutError::OutOfVas);
    }
    if chunks_used >= CLIENT_LEAF_CHUNKS {
        return Err(LayoutError::LeafExhausted);
    }
    let chunk = (at >> 21) - u64::from(layout.first_chunk);
    if chunk >= u64::from(layout.tables) {
        return Err(LayoutError::BadTables);
    }
    let leaf = layout.table_base + chunk * 4096 + ((at >> 12) & 511) * 8;
    let room = 512 - ((at >> 12) & 511);
    let pages = (remaining / 4096).min(room).min(256);
    if pages == 0 {
        return Err(LayoutError::EmptyRun);
    }
    Ok(MapRun {
        at,
        pages: pages as u32,
        leaf,
    })
}

/// One 32-byte page-size query entry from the `0x801809` reply.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct QueryEntry {
    pub base: u64,
    /// `q + 16`: must be 4096 for the entry to describe a small page.
    pub page_size: u32,
    /// `q + 12`: must be 8 (level/depth).
    pub level: u32,
    /// `q + 20`: must be 0.
    pub count: u32,
    /// `q + 24`: bytes covered by this table.
    pub coverage: u32,
}

/// A validated query region.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct QueryRegion {
    /// Physical address of the page table.
    pub base: u64,
    /// Coverage in bytes (power of two, >= 4096).
    pub coverage: u32,
    /// Bytes the table occupies: `coverage / 4096 * 8`.
    pub table_bytes: u64,
    /// `mapOwned`/`map` leaf address for `at`, plus the page count this run may
    /// consume.
    pub leaf: u64,
    /// Pages the caller may map starting at `at` (<= 256, <= leaf remainder,
    /// <= the region's remaining bytes).
    pub pages: u32,
}

/// The query failure `map()` returns as `kIOReturnBadArgument`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum QueryError {
    BadEntry,
    BadMatch,
    BadCoverage,
    BadHeap,
    Unaligned,
    EmptyRun,
}

impl From<QueryError> for LayoutError {
    fn from(value: QueryError) -> Self {
        match value {
            QueryError::BadEntry => LayoutError::BadQueryEntry,
            QueryError::BadMatch => LayoutError::BadQueryMatch,
            QueryError::BadCoverage => LayoutError::BadCoverage,
            QueryError::BadHeap => LayoutError::BadHeap,
            QueryError::Unaligned => LayoutError::Unaligned,
            QueryError::EmptyRun => LayoutError::EmptyRun,
        }
    }
}

/// Validate a `0x801809` query reply and compute the leaf and page count for
/// the next mapping run starting at `at`.
pub fn plan_query_region(
    entries: &[QueryEntry],
    at: u64,
    remaining: u64,
    heap_base: u64,
    heap_limit: u64,
) -> Result<QueryRegion, QueryError> {
    if at & 4095 != 0 {
        return Err(QueryError::Unaligned);
    }
    let mut base = 0;
    let mut coverage = 0;
    let mut matches = 0;
    for entry in entries {
        if entry.page_size != 4096 {
            continue;
        }
        if entry.level != 8 || entry.count != 0 {
            return Err(QueryError::BadEntry);
        }
        base = entry.base;
        coverage = entry.coverage;
        matches += 1;
    }
    if matches != 1 {
        return Err(QueryError::BadMatch);
    }
    if coverage < 4096 || coverage & (coverage - 1) != 0 {
        return Err(QueryError::BadCoverage);
    }
    let table_bytes = u64::from(coverage) / 4096 * 8;
    if base < heap_base || base > heap_limit || table_bytes - 1 > heap_limit - base {
        return Err(QueryError::BadHeap);
    }
    let coverage = u64::from(coverage);
    let pages = (remaining / 4096)
        .min(256)
        .min((coverage - at % coverage) / 4096);
    if pages == 0 {
        return Err(QueryError::EmptyRun);
    }
    let leaf = base + (at % coverage) / 4096 * 8;
    Ok(QueryRegion {
        base,
        coverage: coverage as u32,
        table_bytes,
        leaf,
        pages: pages as u32,
    })
}

/// The caller-buffer/window state `nativeClientMemory615` reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AllocEnv {
    /// `g.userVa`.
    pub user_va: u64,
    /// `nvgsp::kClientUserWindow615`.
    pub user_window: u64,
    /// `g.userNextVa`.
    pub user_next_va: u64,
    /// `g.nvdecRingVa`, 0 when the client has no video channel.
    pub nvdec_ring_va: u64,
    /// `g.allocLive` bitmap.
    pub alloc_live: u64,
    /// `g.allocVa[64]`.
    pub alloc_va: [u64; CLIENT_ALLOCS],
    /// `g.allocBytes[64]`.
    pub alloc_bytes: [u64; CLIENT_ALLOCS],
    /// `g.leafChunks`.
    pub leaf_chunks: u32,
    /// `nvgsp::kClientLeafChunks615`.
    pub leaf_chunk_max: u32,
}

impl Default for AllocEnv {
    fn default() -> Self {
        AllocEnv {
            user_va: 0,
            user_window: CLIENT_USER_WINDOW,
            user_next_va: 0,
            nvdec_ring_va: 0,
            alloc_live: 0,
            alloc_va: [0; CLIENT_ALLOCS],
            alloc_bytes: [0; CLIENT_ALLOCS],
            leaf_chunks: 0,
            leaf_chunk_max: CLIENT_LEAF_CHUNKS,
        }
    }
}

/// A validated first-fit allocation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct AllocPlan {
    pub slot: usize,
    pub kind: PageKind,
    /// `kind & 0x10`: L2-cacheable sysmem (`g.sysCached`).
    pub cached: bool,
    /// Page-rounded size.
    pub bytes: u64,
    /// First-fit VA (64 KiB aligned).
    pub va: u64,
    /// Pages to map.
    pub pages: u64,
    /// For a VRAM allocation: 2 MiB-rounded byte count.
    pub vram_bytes: u64,
}

fn ranges_overlap(a: u64, a_len: u64, b: u64, b_len: u64) -> bool {
    a < b.saturating_add(b_len) && b < a.saturating_add(a_len)
}

/// `nativeClientMemory615` operation 0: choose the slot, PTE kind, size and VA.
///
/// `argument` is the user-client's `bytes | kind << 56`; bit 4 of the kind is
/// the cacheable flag. The scan mirrors the source: skip live slots, resolve
/// overlaps in ascending slot order, avoid the NVDEC ring, then apply the leaf
/// budget and window bound.
pub fn alloc_plan(argument: u64, vram: bool, env: &AllocEnv) -> Result<AllocPlan, Return> {
    let mut kind_code = (argument >> 56) as u8;
    let cached = kind_code & 0x10 != 0;
    kind_code &= !0x10;
    let kind = PageKind::from_code(kind_code).ok_or(Return::BadArgument)?;
    let requested = argument & ((1 << 56) - 1);
    if requested == 0 {
        return Err(Return::BadArgument);
    }
    let bytes = align_up(requested, 4096).ok_or(Return::BadArgument)?;
    if bytes > CLIENT_ALLOC_MAX {
        return Err(Return::BadArgument);
    }
    let slot = (0..CLIENT_ALLOCS)
        .find(|slot| env.alloc_live >> *slot & 1 == 0)
        .ok_or(Return::NoSpace)?;
    let rounded = if vram {
        align_up(bytes, 2 << 20).ok_or(Return::NoSpace)?
    } else {
        align_up(bytes, 64 * 1024).ok_or(Return::NoSpace)?
    };
    let window_start = env.user_va;
    let window_end = window_start
        .checked_add(env.user_window)
        .ok_or(Return::NoSpace)?;
    let mut va = align_up(
        env.user_va
            .checked_add(CLIENT_USER_BYTES)
            .ok_or(Return::NoSpace)?,
        64 * 1024,
    )
    .ok_or(Return::NoSpace)?;
    let mut moved = true;
    while moved && va.checked_add(rounded).is_some_and(|end| end <= window_end) {
        moved = false;
        for other in 0..CLIENT_ALLOCS {
            if env.alloc_live >> other & 1 == 0 {
                continue;
            }
            if ranges_overlap(va, rounded, env.alloc_va[other], env.alloc_bytes[other]) {
                va = align_up(
                    env.alloc_va[other]
                        .checked_add(env.alloc_bytes[other])
                        .ok_or(Return::NoSpace)?,
                    64 * 1024,
                )
                .ok_or(Return::NoSpace)?;
                moved = true;
            }
        }
        if env.nvdec_ring_va != 0 && ranges_overlap(va, rounded, env.nvdec_ring_va, 64 * 1024) {
            va = env
                .nvdec_ring_va
                .checked_add(64 * 1024)
                .ok_or(Return::NoSpace)?;
            moved = true;
        }
    }
    let pages = bytes / 4096;
    if env.leaf_chunks + (bytes >> 21) as u32 + 2 > env.leaf_chunk_max {
        return Err(Return::NoSpace);
    }
    if va.checked_add(bytes).is_none_or(|end| end > window_end) {
        return Err(Return::NoSpace);
    }
    let vram_bytes = if vram {
        let rounded = align_up(bytes, 2 << 20).ok_or(Return::NoSpace)?;
        if va.checked_add(rounded).is_none_or(|end| end > window_end) {
            return Err(Return::NoSpace);
        }
        rounded
    } else {
        0
    };
    Ok(AllocPlan {
        slot,
        kind,
        cached,
        bytes,
        va,
        pages,
        vram_bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pte_encoding_round_trips() {
        let spec = PteSpec {
            kind: PageKind::Generic,
            read_only: false,
            privileged: true,
            cached: false,
        };
        let word = encode_vid(spec, 0x1234_5000).unwrap();
        assert!(decode_valid(word));
        assert_eq!(decode_aperture(word), 0);
        assert!(decode_privileged(word));
        assert_eq!(decode_kind(word), 6);
        let sys = encode_sys(
            PteSpec {
                kind: PageKind::Pitch,
                read_only: true,
                privileged: false,
                cached: true,
            },
            0x1_0000_0000,
        )
        .unwrap();
        assert_eq!(decode_aperture(sys), 2);
        assert!(decode_read_only(sys));
        assert_eq!(decode_kind(sys), 0);
    }

    #[test]
    fn tree_sizing_matches_the_header() {
        assert_eq!(
            external_tree_tables(1 << 30, (1 << 30) + (1 << 21)),
            Some(1)
        );
        assert_eq!(
            external_tree_bytes(1 << 30, (1 << 30) + (1 << 21)),
            Some(5 * 4096)
        );
        assert_eq!(external_tree_tables(4096, 0), None);
        assert_eq!(external_tree_tables(0, 1 << 21), None);
    }

    #[test]
    fn alloc_first_fit_avoids_the_video_ring() {
        let mut env = AllocEnv {
            user_va: 1 << 32,
            ..AllocEnv::default()
        };
        env.nvdec_ring_va = env.user_va + CLIENT_USER_BYTES;
        let plan = alloc_plan(0x0000_0000_0001_0000 | (6 << 56), false, &env).unwrap();
        assert_eq!(plan.va, env.user_va + CLIENT_USER_BYTES + 64 * 1024);
        assert!(plan.va >= env.nvdec_ring_va + 64 * 1024);
        assert_eq!(plan.kind, PageKind::Generic);
    }
}
