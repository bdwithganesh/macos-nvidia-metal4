//! NVIDIA 615.78.08 GSP control protocol.
//!
//! Pure codecs and typed builders for the control/RPC protocol used by
//! `NVGspControl` on macOS. No IOKit, no DMA and no MMIO: allocation,
//! doorbells and timing stay in the shim.
//!
//! Sources (read-only):
//!
//! * `NVGspCore/NVGspControlAbi615.hpp`
//! * `NVGspCore/NVGspInit.hpp`, `NVGspInitAbi.hpp`, `NVGspInitQueueReset.hpp`
//! * `NVGspCore/NVGspLifecycle615.hpp`, `NVGspDiagnostic615.hpp`,
//!   `NVGspSmRate615.hpp`
//! * `NVGspCore/NVGspRegistry.hpp`, `NVGspGmcInit.hpp`
//! * `NVGspControl/NVGspControl.cpp` (`userRpcImpl`, `pollStatusLocked`, the
//!   command builders), `NVGspControl/NVGspControlUserClient.cpp`,
//!   `NVGspControl/NVGspIsolation615.inc`
//!
//! See `docs/PORT-nvgsp-gsp.md` for the line-by-line mapping and the list of
//! deferred paths.

#![no_std]

extern crate alloc;

pub mod abi;
pub mod commands;
pub mod control;
pub mod deferred;
pub mod diagnostic;
pub mod error;
pub mod init_args;
pub mod msgq;
pub mod registry;

pub use abi::{ControlHeader615, GspQueueElementHeader, RpcMessageHeader};
pub use commands::{
    BoostMode, BoostSet, ConnectStateQuery, DpAuxParams, DpAuxReply, DpSetPower, PstateQuery,
    SmIssueRateQuery, SmIssueRateReply,
};
pub use control::{
    ExpectedControl, build_control, decode_control_reply, decode_control_reply_exact,
};
pub use diagnostic::{AllocHeader615, FreeParams615, diagnostic_request_615};
pub use error::{Error, Status};
pub use msgq::{
    CommandQueue, EnqueuePlan, MsgqV2Header, RpcSequencer, StatusHeaderView, build_control_record,
    build_rpc_record, plan_enqueue,
};
pub use registry::{RegistryTable, build_registry, encode_nvkv};

/// Crate version string, independent of the driver version.
pub const CRATE_VERSION: &str = env!("CARGO_PKG_VERSION");
