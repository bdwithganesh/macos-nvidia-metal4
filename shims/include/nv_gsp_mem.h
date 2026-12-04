/*
 * nv_gsp_mem.h - nvgsp-mem: VRAM heap, quotas, eviction and S3 save policy.
 *
 * Rust crate:  crates/nvgsp-mem  (#![forbid(unsafe_code)]; currently builds with
 *              std because it uses no `no_std` attribute yet - see
 *              docs/SHIMS.md 7.2.  No allocations, no I/O.)
 * Source of truth: NVGspCore/{NVGspVramHeap,NVGspEvict,
 *                  NVGspDiagnosticVram615}.hpp and NVGspControl.cpp
 *                  (memAllocLocked, evictOneLocked, saveVramLocked,
 *                   restoreVramLocked, diagnostic reservations)
 * Shim entry points: NVGspControl::memAlloc/memFree and the VRAM diagnostics
 *                  behind IOAccelNVGspUserClient selectors 22/23/26/38/41.
 *
 * The heap is a compile-time-capacity structure on the Rust side
 * (`VramHeap<CAP>`).  This ABI fixes CAP at NV_GSP_MEM_HEAP_CAP; the wrapper
 * instantiates that one value.  A larger CAP needs a new entry point, because
 * the capacity is part of the type.
 */

#ifndef NV_GSP_MEM_H
#define NV_GSP_MEM_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_GSP_MEM_ABI_VERSION 1u

/* Chosen by the wrapper, not by the crate.  Must be >= the largest free-range
 * count the kext can produce (see docs/SHIMS.md question Q11). */
#define NV_GSP_MEM_HEAP_CAP 512u

#define NV_GSP_MEM_ALIGNMENT 0x200000ull      /* 2 MiB, ALLOC_ALIGNMENT */
#define NV_GSP_MEM_HEAP_BASE 0x40000000ull    /* 1 GiB */
#define NV_GSP_MEM_HEAP_TOP_MARGIN 0x4000000ull /* 64 MiB */
#define NV_GSP_MEM_MAX_OBJECTS 65534u
#define NV_GSP_MEM_MAX_OBJECTS_PER_CLIENT 16384u

/* MemoryDomain (NVGspControl.hpp:761-795). */
typedef enum nv_gsp_mem_domain {
    NV_GSP_MEM_DOMAIN_VRAM = 0,
    NV_GSP_MEM_DOMAIN_SYS = 1,
    NV_GSP_MEM_DOMAIN_WIRED = 2
} nv_gsp_mem_domain;

/* Policy view of one GpuMem slot: policy::VramObject. */
typedef struct nv_gsp_mem_object {
    nv_abi hdr;
    uint64_t owner;          /* 0 = none (OwnerId::NONE) */
    uint64_t bytes;
    uint32_t domain;         /* nv_gsp_mem_domain */
    uint32_t client;         /* allocated through the user memAlloc path */
    uint32_t cpu;            /* domain 2: inside the BAR1 window */
    uint32_t presented;
    uint32_t saved_chunks;   /* 0xFFFFFFFF = none */
    uint32_t reserved;
    uint64_t stamp;          /* last alloc/bind */
} nv_gsp_mem_object;

/* ClientUsage (quota.rs). */
typedef struct nv_gsp_mem_usage {
    uint32_t object_count;
    uint32_t reserved;
    uint64_t vram_bytes;
    uint64_t sys_bytes;
    uint64_t wired_bytes;
} nv_gsp_mem_usage;

/* AllocPlan (quota.rs). */
typedef struct nv_gsp_mem_alloc_plan {
    nv_abi hdr;
    uint64_t aligned_bytes;
    uint32_t chunks;
    uint32_t domain;
    uint32_t cpu;
    uint32_t reserved;
} nv_gsp_mem_alloc_plan;

/* SavePlan (evict.rs): one entry per object to copy. */
typedef struct nv_gsp_mem_saved {
    uint32_t index;
    uint32_t chunks;
} nv_gsp_mem_saved;

typedef struct nv_gsp_mem_save_plan {
    nv_abi hdr;
    uint32_t count;       /* entries written to the caller's array */
    uint32_t reserved;
    uint64_t total_bytes;
} nv_gsp_mem_save_plan;

/* GmcFbRegion / GmcStaticConfig subset read by diagnostic_vram_bounds_615(). */
typedef struct nv_gsp_mem_fb_region {
    uint64_t base;
    uint64_t limit;
    uint64_t reserved;
    uint32_t performance;
    uint32_t flags;
    uint32_t tag;
    uint32_t seen;
} nv_gsp_mem_fb_region;

typedef struct nv_gsp_mem_static_config {
    nv_abi hdr;
    uint64_t fb_bytes;
    uint32_t region_count;
    uint32_t reserved;
    nv_gsp_mem_fb_region regions[16];
} nv_gsp_mem_static_config;

/* A (start,end) placement candidate; not a length. */
typedef struct nv_gsp_mem_pair {
    uint64_t start;
    uint64_t end;
} nv_gsp_mem_pair;

/* Opaque handles. */
typedef struct nv_gsp_mem_heap nv_gsp_mem_heap;
typedef struct nv_gsp_mem_clock nv_gsp_mem_clock;
typedef struct nv_gsp_mem_owners nv_gsp_mem_owners;

/* ------------------------------------------------------------------------- */
/* Functions */
/* ------------------------------------------------------------------------- */

NV_API int32_t nv_gsp_mem_abi_info(nv_abi *out);
NV_API int32_t nv_gsp_mem_function_count(void);

/* VramHeap<NV_GSP_MEM_HEAP_CAP>::new()/clear(). */
NV_API int32_t nv_gsp_mem_heap_create(nv_gsp_mem_heap **out);
NV_API int32_t nv_gsp_mem_heap_destroy(nv_gsp_mem_heap *heap);

/* insert()/remove()/fit(). */
NV_API int32_t nv_gsp_mem_heap_insert(nv_gsp_mem_heap *heap,
                                      uint64_t phys, uint64_t bytes);
NV_API int32_t nv_gsp_mem_heap_remove(nv_gsp_mem_heap *heap, uint64_t phys);
NV_API int32_t nv_gsp_mem_heap_fit(const nv_gsp_mem_heap *heap,
                                   uint64_t start, uint64_t end,
                                   uint64_t bytes, uint64_t align,
                                   uint64_t *out_phys);

/* ranges(): copies up to `cap` free ranges; returns the total count. */
NV_API int32_t nv_gsp_mem_heap_dump(const nv_gsp_mem_heap *heap,
                                    nv_span *out, uint32_t cap,
                                    uint32_t *out_count);

/* plan_alloc(): requested bytes + domain + usage + CPU window end. */
NV_API int32_t nv_gsp_mem_plan_alloc(uint64_t requested, uint32_t domain,
                                     const nv_gsp_mem_usage *usage,
                                     uint64_t cpu_window_end,
                                     nv_gsp_mem_alloc_plan *out);

/* plan_user_mem(): domain-2 user pages, 4 KiB aligned. */
NV_API int32_t nv_gsp_mem_plan_user_mem(uint64_t bytes,
                                        const nv_gsp_mem_usage *usage);

/* heap_end()/heap_bytes()/vram_cpu_window_end(). */
NV_API int32_t nv_gsp_mem_heap_end(uint64_t fb_free_limit, uint64_t *out_end);
NV_API int32_t nv_gsp_mem_heap_bytes(uint64_t fb_free_limit, uint64_t *out_bytes);
NV_API int32_t nv_gsp_mem_window_end(int bar1_live, uint64_t bar1_bytes,
                                     uint64_t fb_free_limit, uint64_t *out_end);

/* placement_order(): writes (start,end) pairs; returns the pair count. */
NV_API int32_t nv_gsp_mem_placement_order(int cpu, uint64_t window,
                                          uint64_t heap_end,
                                          nv_gsp_mem_pair *out, uint32_t cap,
                                          uint32_t *out_count);

/* handle_for_slot()/first_free_slot(). */
NV_API int32_t nv_gsp_mem_handle_for_slot(uint32_t slot, uint32_t *out_handle);
NV_API int32_t nv_gsp_mem_first_free_slot(const uint8_t *occupied,
                                          uint32_t count,
                                          uint32_t *out_slot);

/* EvictionClock tick/now. */
NV_API int32_t nv_gsp_mem_clock_create(nv_gsp_mem_clock **out);
NV_API int32_t nv_gsp_mem_clock_destroy(nv_gsp_mem_clock *clock);
NV_API int32_t nv_gsp_mem_clock_tick(nv_gsp_mem_clock *clock, uint64_t *out_now);

/* OwnerUseTable::note_use()/stamp(): `owners` carries the caller's slot table
 * (OWNER_USE_SLOTS = 32 entries), created/destroyed by these two calls. */
NV_API int32_t nv_gsp_mem_owners_create(nv_gsp_mem_owners **out);
NV_API int32_t nv_gsp_mem_owners_destroy(nv_gsp_mem_owners *owners);
NV_API int32_t nv_gsp_mem_owner_note(nv_gsp_mem_owners *owners, uint64_t owner,
                                     nv_gsp_mem_clock *clock);
NV_API int32_t nv_gsp_mem_owner_stamp(const nv_gsp_mem_owners *owners,
                                      uint64_t owner, uint64_t *out_stamp);

/* select_victim(): returns the slot index or NV_ERR_NOT_FOUND. */
NV_API int32_t nv_gsp_mem_select_victim(const nv_gsp_mem_object *objects,
                                        uint32_t count, uint32_t present_handle,
                                        uint64_t requester,
                                        const nv_gsp_mem_owners *owners,
                                        uint32_t *out_slot);

/* evict_one(): the caller's callback performs the hardware move.  `evict`
 * returns non-zero on success.  out_result is 0 = no candidate, 1 = evicted,
 * 2 = failed; out_slot receives the chosen slot when one was chosen. */
typedef int32_t (*nv_gsp_mem_evict_fn)(void *ctx, uint32_t slot);

NV_API int32_t nv_gsp_mem_evict_one(nv_gsp_mem_object *objects, uint32_t count,
                                    uint32_t present_handle, uint64_t requester,
                                    const nv_gsp_mem_owners *owners,
                                    nv_gsp_mem_evict_fn evict, void *ctx,
                                    uint32_t *out_result, uint32_t *out_slot);

/* plan_save(): fills the caller's SavedObject array. */
NV_API int32_t nv_gsp_mem_plan_save(const nv_gsp_mem_object *objects,
                                    uint32_t count, int client_only,
                                    uint64_t cap_bytes,
                                    nv_gsp_mem_saved *out, uint32_t cap,
                                    nv_gsp_mem_save_plan *out_plan);

/* clear_saved()/plan_restore(): S3 copy bookkeeping. */
NV_API int32_t nv_gsp_mem_clear_saved(nv_gsp_mem_object *objects, uint32_t count);
NV_API int32_t nv_gsp_mem_plan_restore(const nv_gsp_mem_object *objects,
                                       uint32_t count,
                                       uint32_t *out_skipped,
                                       uint32_t *out_ready);

/* diagnostic_vram_size_615()/diagnostic_vram_bounds_615(). */
NV_API int32_t nv_gsp_mem_diagnostic_size(uint64_t requested, uint64_t used,
                                          uint32_t slots, uint64_t *out_bytes);
NV_API int32_t nv_gsp_mem_diagnostic_bounds(const nv_gsp_mem_static_config *config,
                                            uint64_t *out_start,
                                            uint64_t *out_end);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_GSP_MEM_H */
