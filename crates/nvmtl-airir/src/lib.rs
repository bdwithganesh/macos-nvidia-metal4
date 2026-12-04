//! AIR IR reader for `NVMTLDriver`.
//!
//! Safe, dependency-free port of the two C files the Metal driver uses to read
//! Apple's AIR:
//!
//! * [`bitstream`] — the LLVM bitstream container under `.air`/`.metallib`
//!   bitcode: wrapper header, block framing, `DEFINE_ABBREV` forms
//!   (`Literal`, `Fixed`, `VBR`, `Array`, `Char6`, `Blob`), BLOCKINFO-inherited
//!   abbreviations, the record/blob expansion and every C bound
//!   (`bitstream.c`, `bitstream.h`);
//! * [`ir`] — the AIR module builder: module version, type table, module
//!   values, globals, functions, the modelled instruction subset, and
//!   metadata strings/nodes/named nodes (`airir.c`, `airir.h`).
//!
//! The only `airir` field the shipped driver actively reads is
//! `m.functions[j].name` inside `nvExtractLinkedAir` (`NVMTLCompiler.m:1245`);
//! the rest of the C API is kept so the shim can migrate without changing
//! semantics. The raw `air.*` metadata (argument names/types, stage markers)
//! is exposed as-is; decoding it into `MTLFunction` bindings is `nakc`'s job
//! and stays out of this crate.
//!
//! Sources (read-only): `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVMTLDriver\air\`.
//! Numeric constants and their LLVM enum names are listed in [`format`] and
//! `docs/PORT-nvmtl-airir.md`.
//!
//! ```
//! use nvmtl_airir::{Error, Module};
//!
//! let err = Module::parse(b"not bitcode").unwrap_err();
//! assert_eq!(err.to_string(), "not LLVM bitcode");
//! assert!(matches!(err, Error::NotBitcode));
//! ```

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod bitstream;
pub mod error;
pub mod format;
pub mod ir;

pub use bitstream::{Block, Order, Record, Root, parse as parse_bitstream};
pub use error::Error;
pub use ir::{
    Function, Global, Inst, InstOp, Metadata, Module, NO_TYPE, NamedMetadata, Type, TypeKind,
    Value, ValueKind,
};

/// Crate version string, independent of the driver version.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");
