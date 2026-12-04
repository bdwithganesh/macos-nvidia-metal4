//! Hardware-free port of the `NVGspControl` reset, sleep/wake and FBSR
//! ordering.
//!
//! The crate answers *what happens, in which order, and under which
//! preconditions* for the reset/sleep state machines taken from
//! `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVGspControl\NVGspControl.cpp`:
//!
//! | Source | Module |
//! |---|---|
//! | `:17392-17470` `gpuReset` | [`gpu_reset`] |
//! | `:6204-6329` `resumeDriveCallout` | [`resume`] |
//! | `:17472-17526` auto reset policy | [`autoreset`] |
//! | `:723-739`, `:16919-17152` FLR / bus reset | [`flr`] |
//! | `:6059-6089` `quiesceForSleep` | [`s3`] |
//! | `:6096-6198` `resumeFromSleep` | [`s3`] |
//! | `:6336-6439` `resetForResume` | [`s3`] |
//! | `:16484-16908`, `:17528-17540` SR / FBSR | [`sr`] |
//!
//! No IOKit, no `unsafe`, no MMIO. Every driver action is a method on one of the
//! traits in [`hw`]; every register, RPC, DMA allocation, booter run and
//! `thread_call_enter` is performed by the caller. The sequences keep the C++
//! statement order, including the parts that only publish a property, so a
//! recording mock can assert the complete call order
//! (`docs/PORT-nvgsp-reset.md` lists the golden arrays).
//!
//! `nvgsp-fw` is reused rather than duplicated:
//!
//! * [`nvgsp_fw::WprMeta`] is the `gsp_.metadata()` input of
//!   [`sr::sr_stage_plan`];
//! * [`nvgsp_fw::wpr::radix_layout`] sizes the SR data/radix buffers;
//! * [`nvgsp_fw::UNLOAD_AD10X`] + [`nvgsp_fw::parse_booter_load`] are the
//!   user-supplied 570.144 AD10x Booter Unload blob and its parser ([`sr::unload_view`]).
//!
//! Deliberately not modelled (see `docs/PORT-nvgsp-reset.md`):
//!
//! * the register choreography inside `pciFlr`/`pciBusReset` (config space),
//!   `executeFwsecFrts`, `executeBooterLoad`, `resetPulse`, `falconPoll`;
//! * `userRpc`'s continuation-record split, `waitRpcSlotLocked`, the reply
//!   buffers (the trait hands the payload and returns the status/result words);
//! * VBIOS/PCIR/BIT parsing and the FWSEC-SB stage: `nvgsp_fw::vbios` and
//!   `nvgsp_fw::fwsec` already own them and the hardware layer calls them, so
//!   [`hw::Booter::prepare_vbios`] returns the parsed-sized result instead of a
//!   ROM image;
//! * `NVGspCore/NVGspLifecycle615.hpp`: its builders/decoders
//!   (`buildRootClient615`, `decodeAlloc615`, `memoryProbeRange615`) are **not**
//!   in `nvgsp-fw`, and this crate must not duplicate them, so the SR control
//!   RPCs go through [`hw::Rpc::sr_ctrl`] with the handle words taken from
//!   [`state::State`]. See the port doc for the exact list of what is still
//!   missing there.
#![forbid(unsafe_code)]
#![deny(rust_2018_idioms, unused_qualifications)]

pub mod autoreset;
pub mod error;
pub mod event;
pub mod fault;
pub mod flr;
pub mod gpu_reset;
pub mod hw;
pub mod machine;
pub mod mocks;
pub mod resume;
pub mod s3;
pub mod sr;
pub mod state;

pub use error::IoReturn;
pub use event::{CallId, Event, PropValue};
pub use fault::{Fault, FaultRule, Faults, Method};
pub use flr::{FlrSkip, ResetMechanism, mechanism};
pub use gpu_reset::{ResetRejected, gpu_reset, reset_preconditions};
pub use machine::Machine;
pub use state::{Nvram, State};
