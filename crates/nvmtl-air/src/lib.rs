//! `NVMTLDriver` AIR/.metallib container parsing.
//!
//! Safe, zero-copy port of the container half of the Metal driver's AIR path:
//!
//! * universal (fat) containers with big-endian architecture tables;
//! * the `MTLB` header's 64-bit section table;
//! * the function list: little-endian count prefix plus length-prefixed,
//!   tagged entries, where the declared list length excludes that prefix;
//! * `NAME`/`TYPE`/`HASH`/`MDSZ`/`OFFT` extraction and the module range each
//!   entry describes;
//! * the bitcode wrapper header from `bitstream.c`;
//! * the compiler's linked-module lookup and the driver's cache gates.
//!
//! Sources (read-only, `C:\hw\src\drivers\nvidia-metal-drivers-macos`):
//! `NVMTLDriver/air/metallib.c`, `metallib.h`, the wrapper prologue of
//! `bitstream.c`, `NVMTLDriver/NVMTLCompiler.m` (`nvSaveMetallib`,
//! `nvSaveAir`, `nvExtractLinkedAir`) and `NVMTLDriver/NVMTLDevice.m`
//! (`nvNoteMetallib`, `nvAirFor:`).
//!
//! Not in this crate: the LLVM bitstream block reader and `air_read` IR
//! builder, and the `nakc` `.abi`/`.varg5` text reflection. See
//! `docs/PORT-nvmtl-air.md` for the line-by-line map and the deferred items.
//!
//! ```
//! use nvmtl_air::{is_bitcode, Metallib};
//!
//! let err = Metallib::parse(b"not a container").unwrap_err();
//! assert_eq!(err.to_string(), "not a metallib");
//! assert!(!is_bitcode(b"BC"));
//! ```

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod bitcode;
pub mod device;
pub mod error;
pub mod format;
pub mod lookup;
pub mod metallib;

pub use bitcode::{is_bitcode, unwrap_bitcode};
pub use device::{is_cacheable_air, is_cacheable_metallib, is_function_bitcode};
pub use error::Error;
pub use lookup::find_linked_module;
pub use metallib::{Function, FunctionType, Metallib};

/// Crate version string, independent of the driver version.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");
