/*
 * nv_mtl_caps.h - nvmtl-caps: Metal family advertisement and capability policy.
 *
 * Rust crate:  crates/nvmtl-caps  (#![forbid(unsafe_code)]; currently builds
 *              with std because it has no `no_std` attribute.  No syscalls, no
 *              environment reads: the caller passes the already-read values.)
 * Source of truth: NVMTLDriver/NVMTLFamilyGate.h, NVMTL4.m:103-119,
 *                  NVMTLDevice.m capability queries
 * Shim entry points: -[NVMTLDevice supportsFamily:], -[NVMTLDevice
 *                  nvCapabilityRecord], -[NVMTLDevice maxBufferLength],
 *                  -[NVMTLDevice recommendedMaxWorkingSetSize],
 *                  -[NVMTLDevice hasUnifiedMemory].
 *
 * The result set is an 8-bit mask over ADVERTISABLE_FAMILIES, so an Apple
 * family can never be represented (that is a crate invariant).
 */

#ifndef NV_MTL_CAPS_H
#define NV_MTL_CAPS_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_MTL_CAPS_ABI_VERSION 1u

/* MTLGPUFamily raw values the driver names (family.rs). */
#define NV_MTL_FAMILY_APPLE1 1001u
#define NV_MTL_FAMILY_APPLE9 1009u
#define NV_MTL_FAMILY_MAC1 2001u
#define NV_MTL_FAMILY_MAC2 2002u
#define NV_MTL_FAMILY_COMMON1 3001u
#define NV_MTL_FAMILY_COMMON2 3002u
#define NV_MTL_FAMILY_COMMON3 3003u
#define NV_MTL_FAMILY_METAL3 5001u
#define NV_MTL_FAMILY_METAL4 5002u

/* NVMTL_MESH tri-state (MeshOptIn). */
typedef enum nv_mtl_mesh {
    NV_MTL_MESH_DEFAULT = 0,
    NV_MTL_MESH_OFF = 1,
    NV_MTL_MESH_ON = 2
} nv_mtl_mesh;

/* NVRAM receipt state (ReceiptState): first byte must be exactly '1'. */
typedef enum nv_mtl_receipt {
    NV_MTL_RECEIPT_ABSENT = 0,
    NV_MTL_RECEIPT_OFF = 1,
    NV_MTL_RECEIPT_ON = 2
} nv_mtl_receipt;

/* PerProcessFlags: the values the ObjC shim already read from the environment
 * (gates::env_flag / parse_feature_profile do the parsing). */
typedef struct nv_mtl_caps_flags {
    nv_abi hdr;
    uint32_t metal3;
    uint32_t metal4;
    uint32_t metal4_family;
    uint32_t mesh;            /* nv_mtl_mesh */
    uint32_t unified_memory;
    uint32_t opengl;
    uint32_t feature_profile; /* default 0x2711 */
} nv_mtl_caps_flags;

/* NvramReceipts. */
typedef struct nv_mtl_caps_receipts {
    nv_abi hdr;
    uint32_t metal3; /* nv_mtl_receipt */
    uint32_t metal4;
} nv_mtl_caps_receipts;

/* AdvertisedFamilies: only the mask is public; `supports_family_raw` decodes. */
typedef struct nv_mtl_caps_families {
    nv_abi hdr;
    uint32_t mask;
    uint32_t count;
} nv_mtl_caps_families;

/* Capabilities (capabilities.rs:111-188), field order preserved. */
typedef struct nv_mtl_caps_capabilities {
    nv_abi hdr;
    uint32_t families_mask;
    uint32_t metal3_family;
    uint32_t metal4_family;
    uint32_t metal4_objects;
    uint32_t mesh_shaders;
    uint32_t mesh_pipeline;
    uint32_t tessellation;
    uint32_t sparse_resources;
    uint32_t ray_tracing;
    uint32_t ray_tracing_from_render;
    uint32_t primitive_motion_blur;
    uint32_t tile_shading;
    uint32_t machine_learning;
    uint32_t binary_archives;
    uint32_t unified_memory;
    uint32_t resource_heaps;
    uint32_t argument_buffers;
    uint32_t argument_buffers_tier;     /* 1 or 2 */
    uint32_t function_pointers;
    uint32_t function_pointers_from_render;
    uint32_t dynamic_libraries;
    uint32_t stateful_dynamic_libraries;
    uint32_t render_dynamic_libraries;
    uint32_t read_write_texture_tier;   /* 0, 1, 2 */
    uint32_t shared_texture_handles;
    uint32_t programmable_sample_positions;
    uint32_t pull_model_interpolation;
    uint32_t shader_barycentric_coordinates;
    uint32_t magic_mipmap;
    uint32_t depth24_stencil8;
    uint32_t opengl;
    uint32_t max_threads_per_threadgroup[3];
    uint32_t max_threadgroup_memory_length;
    uint32_t max_sample_count;
    uint32_t reserved;
    uint64_t max_buffer_length;
} nv_mtl_caps_capabilities;

/* ------------------------------------------------------------------------- */
/* Functions */
/* ------------------------------------------------------------------------- */

NV_API int32_t nv_mtl_caps_abi_info(nv_abi *out);
NV_API int32_t nv_mtl_caps_function_count(void);

/* decide(): device present, per-process flags, NVRAM receipts. */
NV_API int32_t nv_mtl_caps_decide(uint32_t device_present,
                                  const nv_mtl_caps_flags *flags,
                                  const nv_mtl_caps_receipts *receipts,
                                  nv_mtl_caps_families *out);

/* decide_per_process(): no receipt input at all. */
NV_API int32_t nv_mtl_caps_decide_process(uint32_t device_present,
                                          const nv_mtl_caps_flags *flags,
                                          nv_mtl_caps_families *out);

/* AdvertisedFamilies::supports_family_raw(). */
NV_API int32_t nv_mtl_caps_supports_family(const nv_mtl_caps_families *set,
                                           uint32_t raw_family,
                                           uint32_t *out_supported);

/* Capabilities::resolve(): the full record behind nvCapabilityRecord. */
NV_API int32_t nv_mtl_caps_resolve(uint32_t device_present,
                                   const nv_mtl_caps_flags *flags,
                                   const nv_mtl_caps_receipts *receipts,
                                   uint32_t native_gsp_615,
                                   nv_mtl_caps_capabilities *out);

/* recommended_max_working_set(): `has_total` = 0 means "no VRAM,totalMB". */
NV_API int32_t nv_mtl_caps_working_set(uint32_t has_total,
                                       int64_t vram_total_mb,
                                       uint64_t *out_bytes);

/* family_name(): stable spelling, copied into `out` (NUL-terminated). */
NV_API int32_t nv_mtl_caps_family_name(uint32_t raw_family, char *out,
                                       size_t cap);

/* env_flag(): `value` NULL = unset.  Returns 1 for on, 0 for off. */
NV_API int32_t nv_mtl_caps_env_flag(const char *value, uint32_t *out_on);

/* parse_feature_profile(): base-0 strtoul semantics, default 0x2711. */
NV_API int32_t nv_mtl_caps_feature_profile(const char *value,
                                           uint32_t *out_profile);

/* receipt_file_honored(): regular file, root-owned, no group/other write. */
NV_API int32_t nv_mtl_caps_receipt_honored(uint32_t is_regular_file,
                                           uint32_t owner_uid, uint32_t mode,
                                           uint32_t *out_honored);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_MTL_CAPS_H */
