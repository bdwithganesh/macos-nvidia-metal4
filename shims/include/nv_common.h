/*
 * nv_common.h - shared ABI types for the Rust driver crates.
 *
 * This header is plain C (also usable from C++ and Objective-C).  It declares no
 * logic: every function in the shim include set is implemented on the Rust side
 * by an `ffi` wrapper over a pure crate (see docs/SHIMS.md).
 *
 * Rules that every header in this directory follows:
 *
 *   1. No Objective-C, no IOKit, no libkern types.  Only <stdint.h>/<stddef.h>.
 *   2. Every config/result struct that can grow starts with `nv_abi hdr`;
 *      fixed value types (`nv_range`, `nv_span`) are frozen and carry none.
 *   3. For a struct with a header, the caller sets `hdr.size` to sizeof its struct
 *      before the first call.  The callee never reads past `hdr.size`, writes the
 *      size it understood back into `hdr.size`, and returns `NV_ERR_ABI` when
 *      the size is smaller than the version-1 prefix.
 *   4. Handles are opaque, owned by Rust, and created/destroyed by the crate's
 *      own `_create`/`_destroy` pair.  NULL is never a valid handle.
 *   5. Buffers are caller-owned.  `nv_buf` is writable output; `nv_cbuf` is
 *      read-only input.  Nothing is allocated on the caller's behalf.
 *   6. Negative returns are nv_status; zero or positive values are counts.
 */

#ifndef NV_COMMON_H
#define NV_COMMON_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ------------------------------------------------------------------------- */
/* Version                                                                   */
/* ------------------------------------------------------------------------- */

/* ABI generation.  Bump only for an incompatible change; additive struct
 * growth is handled by the size field instead. */
#define NV_ABI_VERSION 1u

/* Returned by every crate's `*_abi_info` entry point. */
typedef struct nv_abi {
    uint32_t size;        /* in: sizeof(nv_abi) (or larger struct) */
    uint16_t abi_version; /* out: NV_ABI_VERSION */
    uint16_t flags;       /* out: reserved, 0 */
    uint32_t crate_id;    /* out: nv_crate_id */
    uint32_t crate_version; /* out: crate major<<16 | minor<<8 | patch */
} nv_abi;

typedef enum nv_crate_id {
    NV_CRATE_GSP_FW = 1,
    NV_CRATE_GSP_CONTROL = 2,
    NV_CRATE_GSP_MEM = 3,
    NV_CRATE_GSP_VA = 4,
    NV_CRATE_GSP_FIFO = 5,
    NV_CRATE_GSP_DISPLAY = 6,
    NV_CRATE_GSP_VIDEO = 7,
    NV_CRATE_MTL_AIR = 8,
    NV_CRATE_MTL_CAPS = 9,
    NV_CRATE_ACCEL = 10,
    NV_CRATE_DISPLAY_NATIVE = 11,
    NV_CRATE_NONVIDIA_AUDIO = 12,
    NV_CRATE_NONVIDIA_CPU = 13,
    NV_CRATE_NONVIDIA_NET = 14,
    NV_CRATE_NONVIDIA_USB = 15
} nv_crate_id;

/* ------------------------------------------------------------------------- */
/* Status                                                                    */
/* ------------------------------------------------------------------------- */

/* Stable numeric values.  Never renumber: kexts and user clients built against
 * an older header must keep decoding newer returns.  New codes append. */
typedef enum nv_status {
    NV_OK = 0,
    NV_ERR_BAD_ARGUMENT = -1,
    NV_ERR_TRUNCATED = -2,
    NV_ERR_UNSUPPORTED = -3,
    NV_ERR_NO_SPACE = -4,
    NV_ERR_NOT_READY = -5,
    NV_ERR_BUSY = -6,
    NV_ERR_NO_MEMORY = -7,
    NV_ERR_IO = -8,
    NV_ERR_CHECKSUM = -9,
    NV_ERR_RANGE = -10,
    NV_ERR_NOT_FOUND = -11,
    NV_ERR_STATE = -12,
    NV_ERR_ABI = -13,
    NV_ERR_HW = -14,
    NV_ERR_TIMEOUT = -15,
    NV_ERR_PERMISSION = -16,
    NV_ERR_FULL = -17,
    NV_ERR_AGAIN = -18
} nv_status;

/* ------------------------------------------------------------------------- */
/* Buffers                                                                   */
/* ------------------------------------------------------------------------- */

typedef struct nv_buf {
    uint8_t *data; /* may be NULL only when len == 0 */
    size_t len;
} nv_buf;

typedef struct nv_cbuf {
    const uint8_t *data; /* may be NULL only when len == 0 */
    size_t len;
} nv_cbuf;

/* Half-open byte range.  `offset` is always relative to a base the call
 * documents (a caller buffer for parsers, a GPU VA for the video/arena APIs). */
typedef struct nv_range {
    uint64_t offset;
    uint64_t bytes;
} nv_range;

/* Same, but with the base included, for results that name a physical or GPU
 * address. */
typedef struct nv_span {
    uint64_t addr;
    uint64_t bytes;
} nv_span;

/* A 128-bit identity (UUID-like), used for owner tags where a pointer is not
 * stable across processes. */
typedef struct nv_uuid {
    uint8_t bytes[16];
} nv_uuid;

/* ------------------------------------------------------------------------- */
/* Shared ABI header helpers (macro form: usable from C89 and C++)           */
/* ------------------------------------------------------------------------- */

/* Initialise an ABI header for a struct type. */
#define NV_ABI_INIT(ptr)                 \
    do {                                 \
        (ptr)->hdr.size = (uint32_t)sizeof(*(ptr)); \
        (ptr)->hdr.abi_version = NV_ABI_VERSION;    \
        (ptr)->hdr.flags = 0;            \
        (ptr)->hdr.crate_id = 0;         \
        (ptr)->hdr.crate_version = 0;    \
    } while (0)

/* ------------------------------------------------------------------------- */
/* Exported-symbol convention                                                */
/* ------------------------------------------------------------------------- */

/* Rust exports are `#[no_mangle] pub extern "C" fn nv_<crate>_<object>_<verb>`.
 * The crate prefix is fixed per header; see docs/SHIMS.md section 2. */
#if defined(__cplusplus)
#define NV_EXTERN_C extern "C"
#else
#define NV_EXTERN_C extern
#endif

#define NV_API NV_EXTERN_C

/* Deprecation marker for entry points kept only for an older shim. */
#if defined(__GNUC__) || defined(__clang__)
#define NV_DEPRECATED __attribute__((deprecated))
#else
#define NV_DEPRECATED
#endif

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* NV_COMMON_H */
