/*
 * nv_mtl_air.h - nvmtl-air: AIR / .metallib container parser.
 *
 * Rust crate:  crates/nvmtl-air  (#![no_std] + alloc, #![forbid(unsafe_code)])
 * Source of truth: NVMTLDriver/air/{metallib.c,metallib.h}, the bitcode wrapper
 *                  prologue of bitstream.c, NVMTLCompiler.m (nvSaveMetallib,
 *                  nvSaveAir, nvExtractLinkedAir), NVMTLDevice.m (nvNoteMetallib,
 *                  nvAirFor:)
 * Shim entry points: NVMTLCompiler.m's metallib save/lookup path and
 *                  NVMTLDevice.m's per-function AIR cache.
 *
 * The container is borrowed, but the function table is a Vec<String> inside the
 * crate, so the handle owns it and copies names out.  `module` spans are
 * relative to the container the handle was created from; the caller must keep
 * those bytes alive for the handle's lifetime.
 */

#ifndef NV_MTL_AIR_H
#define NV_MTL_AIR_H

#include "nv_common.h"

#ifdef __cplusplus
extern "C" {
#endif

#define NV_MTL_AIR_ABI_VERSION 1u

#define NV_MTL_AIR_MAX_NAME_BYTES 256u
#define NV_MTL_AIR_HASH_BYTES 32u

/* One function-list entry, mirroring mtllib_function plus MDSZ/OFFT. */
typedef struct nv_mtl_air_function {
    nv_abi hdr;
    char name[NV_MTL_AIR_MAX_NAME_BYTES]; /* NUL-terminated, UTF-8 lossy */
    uint8_t function_type;   /* 0 vertex, 1 fragment, 2 kernel, 3 unqualified,
                                4 visible, 5 extern, 6 intersection, other */
    uint8_t reserved0[3];
    uint8_t hash[NV_MTL_AIR_HASH_BYTES];
    uint64_t module_offset;  /* from the bitcode section base */
    uint64_t module_size;
    nv_range module;         /* relative to the container */
} nv_mtl_air_function;

typedef struct nv_mtl_air_metallib nv_mtl_air_metallib;

/* Container classification, for the compiler's cache gates. */
typedef struct nv_mtl_air_cacheable {
    nv_abi hdr;
    uint32_t metallib;
    uint32_t air;
    uint32_t function_bitcode;
    uint32_t reserved;
} nv_mtl_air_kind;

/* `defines` callback for find_linked_module(): non-zero when the module
 * defines the requested symbol (the LLVM bitstream + air_read half). */
typedef int32_t (*nv_mtl_air_defines_fn)(void *ctx, const uint8_t *module,
                                         size_t len);

/* ------------------------------------------------------------------------- */
/* Functions */
/* ------------------------------------------------------------------------- */

NV_API int32_t nv_mtl_air_abi_info(nv_abi *out);
NV_API int32_t nv_mtl_air_function_count(void);

/* is_bitcode()/unwrap_bitcode(): the wrapper header, not the container. */
NV_API int32_t nv_mtl_air_is_bitcode(nv_cbuf bytes, uint32_t *out_is);
NV_API int32_t nv_mtl_air_unwrap_bitcode(nv_cbuf bytes, nv_range *out_module);

/* is_cacheable_metallib()/is_cacheable_air()/is_function_bitcode(). */
NV_API int32_t nv_mtl_air_cacheable(nv_cbuf bytes,
                                    nv_mtl_air_kind *out);

/* Metallib::parse(): plain MTLB or a universal 0xcafebabe file.  `container`
 * must outlive the handle. */
NV_API int32_t nv_mtl_air_metallib_create(nv_cbuf container,
                                          nv_mtl_air_metallib **out);
NV_API int32_t nv_mtl_air_metallib_destroy(nv_mtl_air_metallib *lib);

/* Metallib::functions().len(). */
NV_API int32_t nv_mtl_air_metallib_count(const nv_mtl_air_metallib *lib,
                                         uint32_t *out_count);

/* Metallib::functions()[index]: name/type/hash/module. */
NV_API int32_t nv_mtl_air_metallib_function(const nv_mtl_air_metallib *lib,
                                            uint32_t index,
                                            nv_mtl_air_function *out);

/* find_linked_module(): the fast reject, the parse, and the caller-supplied
 * inner-symbol predicate, in the C order. */
NV_API int32_t nv_mtl_air_find_linked(nv_cbuf container,
                                      const char *name,
                                      nv_mtl_air_defines_fn defines,
                                      void *ctx,
                                      nv_range *out_module);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_MTL_AIR_H */
