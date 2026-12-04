//! Pure, host-testable logic carved out of the NVIDIA Metal driver
//! (`NVMTLDriver`).
//!
//! The ObjC driver splits into an object graph that must talk to Metal /
//! IOSurface / IOKit and a large amount of arithmetic and bit packing that
//! does not. This crate is the second half:
//!
//! * [`cache`] — compiler cache keys, the `.nak` header/manifest rules, the
//!   `.abi` reflection parser, and the `NAK1` layout validation
//!   (`NVMTLCompiler.m`).
//! * [`limits`] — dispatch, texture, buffer, sample-count, index-range and
//!   copy-span validation (`NVMTLDevice.m`).
//! * [`method`] — copy-engine and compute method streams (`mthd`, IMMD),
//!   QMD construction and shared-memory packing (`NVMTLGsp.m`).
//! * [`texhw`] — TIC/TSC descriptor bitfields, format tables, sampler
//!   conversion, and the tile / block-linear layout math
//!   (`NVMTLTexHw.m`, plus the native615 GOB math in `NVMTLGsp.m`).
//! * [`push`] — the constant-buffer layouts the compiler declares
//!   (`NVMTLDevice.m`).
//! * [`state`] — the fixed 3D state tables: color-target formats, vertex
//!   formats, blend factors/ops, topology and threadgroup sizing
//!   (`NVMTLDevice.m`).
//! * [`gsp`] — `NVGspControl` selectors, typed request layouts, handle flags
//!   and the error/recovery classification (`NVMTLGsp.m`).
//! * [`nv4`] — Metal 4 argument-table capacity, address/index validation,
//!   counter record rules and archive manifests (`NVMTL4.m`,
//!   `NVMTLDevice.m`).
//! * [`sha256`] — SHA-256 for the cache keys (no external dependencies).
//!
//! Everything here is safe Rust and touches no framework, no filesystem and
//! no environment. Boundaries that stay shim-side are listed in
//! `docs/PORT-nvmtl-core.md`.
//!
//! # Example
//!
//! ```
//! use nvmtl_core::cache::{CacheStamp, glsl_cache_key};
//! use nvmtl_core::method::{mthd, CE_SUBCH};
//!
//! let stamp = CacheStamp { size: 1234, mtime_sec: 1_700_000_000 };
//! let key = glsl_cache_key(stamp, "kernel void k() {}");
//! assert_eq!(key.len(), 32);
//! assert_eq!(mthd(CE_SUBCH, 0x400, 4), 0x2004_8100);
//! ```

#![forbid(unsafe_code)]

pub mod cache;
pub mod error;
pub mod gsp;
pub mod limits;
pub mod method;
pub mod nv4;
pub mod push;
pub mod sha256;
pub mod state;
pub mod texhw;

pub use cache::{
    AbiRecord, CacheError, CacheStamp, NAK_MAGIC, NV_AIR_CACHE_SCHEMA, NakHeader, air_cache_key,
    bundled_cache_key, glsl_cache_key,
};
pub use error::{Error, ErrorSpec};
pub use limits::{LimitError, Size3};
pub use method::{MethodError, Qmd};
pub use state::{
    BlendFactor, BlendOperation, VertexAttr, VertexFormat, VertexType, blend_factor, blend_op,
    color_target_format, topology, vertex_format,
};
pub use texhw::{PixelFormat, TexLayout, TicFormat, TscDesc};
