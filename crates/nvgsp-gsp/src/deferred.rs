//! Explicitly deferred entry points.
//!
//! Each function exists so callers fail with a named [`Error::Unsupported`]
//! instead of silently approximating a wire format. See
//! `docs/PORT-nvgsp-gsp.md` for the source lines and the reason.

use alloc::vec::Vec;

use crate::abi::{Error, GMC_INIT_COMMAND};

/// A standalone `SET_REGISTRY` RM RPC (rpc 73).
///
/// `NVGspRegistry.hpp:7` names rpc 73, but no caller exists in
/// `NVGspControl.cpp`: the packed table is embedded in the GMCAPI init NVKV
/// (`NVGspGmcInit.hpp:100-123`). Building an RPC 73 record here would invent a
/// wire format that no C++ path exercises.
pub fn set_registry_rpc_73(_table: &[u8]) -> Result<Vec<u8>, Error> {
    Err(Error::Unsupported(
        "SET_REGISTRY rpc 73: no caller in NVGspControl.cpp; use registry::encode_nvkv",
    ))
}

// The GMCAPI init request envelope (`buildGmcInit`, `NVGspGmcInit.hpp:125-170`)
// lives in `nvgsp-fw::build_gmc_init`, which owns the typed
// `GspSystemInfoParameters` and the NVKV registry encoding. It is not
// duplicated here: the earlier opaque-bytes stub ignored both arguments.

/// The retired 24-byte control envelope.
///
/// `dpSetPower` (`NVGspControl.cpp:5315-5325`) and the phase-0..33 builders
/// still use `{client, object, command, 0, paramsBytes, 0}`. The 615 ABI marks
/// it incompatible (`NVGspControlAbi615.hpp:20`) and the native runtime's
/// `diagnosticRequest615` requires the 40-byte header, so it is not emitted.
pub fn legacy_control_envelope() -> Result<Vec<u8>, Error> {
    Err(Error::Unsupported(
        "24-byte legacy control envelope: refused at the native615 phase-27 runtime",
    ))
}

/// The GMCAPI init command word, exposed for tests that assert the deferred
/// envelope's constants without building it.
#[must_use]
pub const fn gmcapi_init_command() -> u32 {
    GMC_INIT_COMMAND
}
