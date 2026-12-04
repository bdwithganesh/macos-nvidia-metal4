/*
 * nv_gsp_va.h - nvgsp-va: GPU VA arena planning and journaled remap.
 *
 * Rust crate:  crates/nvgsp-va   (#![forbid(unsafe_code)]; currently builds with
 *              std - it uses Box and std::array.  See docs/SHIMS.md 7.2.)
 * Source of truth: NVGspCore/{NVGspArenaMap,NVGspArenaPages,NVGspResidency}.hpp
 *                  and NVGspControl.cpp (window geometry, PD1, ownership)
 * Shim entry points: NVGspControl::vaBind/vaBindObject/vaUnbind (user client
 *                  selectors 20/24/25) and the arena table setup in start().
 *
 * PRAMIN access, PD1 programming, TLB flushes and engine drains are the
 * caller's job.  They reach Rust only through nv_gsp_va_backend.
 */

#ifndef NV_GSP_VA_H
#define NV_GSP_VA_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_GSP_VA_ABI_VERSION 1u

#define NV_GSP_VA_BASE 0x2800000000ull
#define NV_GSP_VA_END 0x3000000000ull
#define NV_GSP_VA_PAGE_BYTES 0x200000ull
#define NV_GSP_VA_PAGES 16384u
#define NV_GSP_VA_BIG_PAGE_BYTES 0x10000ull
#define NV_GSP_VA_RAW_OWNER 0xffffu
#define NV_GSP_VA_TABLES_BYTES (64ull * 4096ull)

/* PageTableBackend.  Every callback returns non-zero on success.  `ctx` is the
 * caller's kext object (a PRAMIN accessor).  The four memory callbacks must be
 * safe to call with interrupts disabled and must not allocate. */
typedef struct nv_gsp_va_backend {
    void *ctx;
    int32_t (*read64)(void *ctx, uint64_t addr, uint64_t *out);
    int32_t (*write64)(void *ctx, uint64_t addr, uint64_t value);
    int32_t (*zero)(void *ctx, uint64_t addr, uint64_t bytes);
    int32_t (*fill16)(void *ctx, uint64_t addr, uint64_t bytes,
                      uint64_t q0, uint64_t q1);
    /* Allocates one 2 MiB VRAM chunk for LPTs and returns its physical address. */
    int32_t (*alloc_chunk)(void *ctx, uint64_t *out_phys);
} nv_gsp_va_backend;

typedef struct nv_gsp_va_arena nv_gsp_va_arena;

/* ArenaRemapEntry (NVGspResidency.hpp): one 8-byte PTE/PDE journal entry. */
typedef struct nv_gsp_va_remap_entry {
    uint64_t address;
    uint64_t before;
    uint64_t after;
} nv_gsp_va_remap_entry;

/* ResidencyBacking: contiguous base, or a chunk list. */
typedef struct nv_gsp_va_backing {
    uint64_t base;
    uint64_t bytes;
    const uint64_t *chunks; /* NULL when contiguous */
    uint32_t chunk_count;
    uint32_t reserved;
} nv_gsp_va_backing;

/* ResidencyTranslation: same length, old backing -> new backing. */
typedef struct nv_gsp_va_translation {
    nv_gsp_va_backing from;
    nv_gsp_va_backing to;
} nv_gsp_va_translation;

/* VramWindowPlan / SharedWindowPlan. */
typedef struct nv_gsp_va_window_plan {
    nv_abi hdr;
    uint64_t va_base;
    uint64_t table_base;
    uint64_t table_bytes;
    uint64_t pages;
    uint32_t pd1_first;
    uint32_t tables;
    uint32_t chunks;
    uint32_t reserved;
} nv_gsp_va_window_plan;

/* ------------------------------------------------------------------------- */
/* Functions */
/* ------------------------------------------------------------------------- */

NV_API int32_t nv_gsp_va_abi_info(nv_abi *out);
NV_API int32_t nv_gsp_va_function_count(void);

/* ArenaMap::new().  The handle owns the 16384-entry page/owner arrays. */
NV_API int32_t nv_gsp_va_arena_create(nv_gsp_va_arena **out);
NV_API int32_t nv_gsp_va_arena_destroy(nv_gsp_va_arena *arena);

/* ArenaMap::init(tables_phys) / release(). */
NV_API int32_t nv_gsp_va_arena_init(nv_gsp_va_arena *arena,
                                    nv_gsp_va_backend *backend,
                                    uint64_t tables_phys);
NV_API int32_t nv_gsp_va_arena_release(nv_gsp_va_arena *arena);

/* ArenaMap::bind(): `flags` are the PTE flag bits below the address mask. */
NV_API int32_t nv_gsp_va_arena_bind(nv_gsp_va_arena *arena,
                                    nv_gsp_va_backend *backend,
                                    uint64_t va, uint64_t bytes, uint64_t phys,
                                    uint64_t flags, uint16_t owner);

/* ArenaMap::unbind()/unbind_owner(). */
NV_API int32_t nv_gsp_va_arena_unbind(nv_gsp_va_arena *arena,
                                      nv_gsp_va_backend *backend,
                                      uint64_t va, uint64_t bytes);
NV_API int32_t nv_gsp_va_arena_unbind_owner(nv_gsp_va_arena *arena,
                                            nv_gsp_va_backend *backend,
                                            uint64_t va, uint64_t bytes,
                                            uint16_t owner);

/* ArenaMap::owner_at()/owner_at_how(). `how` is 0 = PD0, 1 = LPT. */
NV_API int32_t nv_gsp_va_arena_owner(const nv_gsp_va_arena *arena, uint64_t va,
                                     uint16_t *out_owner, uint8_t *out_how);

/* ArenaMap geometry accessors, for the PD1/table programming in start(). */
NV_API int32_t nv_gsp_va_arena_stats(const nv_gsp_va_arena *arena,
                                     uint64_t *out_tables,
                                     uint32_t *out_lpt_count,
                                     uint32_t *out_lpt_used,
                                     uint32_t *out_sparse);
NV_API int32_t nv_gsp_va_arena_lpt_slot(const nv_gsp_va_arena *arena,
                                        uint32_t region, uint32_t *out_slot);
NV_API int32_t nv_gsp_va_arena_pd0(const nv_gsp_va_arena *arena,
                                   uint32_t region, uint64_t *out_phys);
NV_API int32_t nv_gsp_va_arena_chunk(const nv_gsp_va_arena *arena,
                                     uint32_t chunk, uint64_t *out_phys);

/* plan_owner_remap(): builds the journal for one owner's pages.  Returns
 * NV_ERR_NO_SPACE with *out_count set when `cap` is too small (call twice). */
NV_API int32_t nv_gsp_va_plan_owner_remap(nv_gsp_va_arena *arena,
                                          nv_gsp_va_backend *backend,
                                          uint16_t owner,
                                          const nv_gsp_va_translation *translation,
                                          uint64_t memory_flags,
                                          nv_gsp_va_remap_entry *out,
                                          uint32_t cap, uint32_t *out_count);

/* apply_arena_remap(): 0 = success, 1 = stale, 2 = rolled back,
 * 3 = rollback failed (ArenaRemapResult). */
NV_API int32_t nv_gsp_va_apply_remap(nv_gsp_va_backend *backend,
                                     const nv_gsp_va_remap_entry *entries,
                                     uint32_t count, uint32_t *out_result);

/* arena_owns_range(): the range-ownership predicate. */
NV_API int32_t nv_gsp_va_owns_range(uint16_t owner, uint64_t va, uint64_t bytes);

/* Geometry helpers used by the caller's PD0/PD1 walk. */
NV_API int32_t nv_gsp_va_region_of(uint64_t va, uint32_t *out_region);
NV_API int32_t nv_gsp_va_entry_index(uint64_t va, uint32_t *out_index);
NV_API int32_t nv_gsp_va_region_va(uint32_t region, uint64_t *out_va);
NV_API int32_t nv_gsp_va_pd0_address(uint64_t tables, uint32_t region,
                                     uint64_t *out_phys);
NV_API int32_t nv_gsp_va_pd1_pde(uint64_t tables, uint32_t slot,
                                  uint64_t *out_pde);
NV_API int32_t nv_gsp_va_pte_address(uint64_t pte, uint64_t *out_phys);

/* vram_window_plan() / shared_window_plan(): PD1 + table geometry. */
NV_API int32_t nv_gsp_va_vram_window(uint64_t fb_free_limit,
                                     uint64_t scratch_offset,
                                     uint64_t scratch_try,
                                     nv_gsp_va_window_plan *out);
NV_API int32_t nv_gsp_va_shared_window(uint64_t scratch_offset,
                                       uint64_t scratch_try,
                                       uint32_t chunks,
                                       nv_gsp_va_window_plan *out);

/* shared_window_pte()/shared_window_pde(): the 0xD PTE / table PDE values. */
NV_API int32_t nv_gsp_va_shared_pte(uint64_t phys, uint64_t *out_pte);
NV_API int32_t nv_gsp_va_shared_pde(uint64_t table, uint64_t *out_pde);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_GSP_VA_H */
