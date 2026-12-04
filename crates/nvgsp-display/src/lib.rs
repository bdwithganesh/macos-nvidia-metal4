//! Deterministic display logic ported from the macOS NVIDIA driver tree in
//! `C:\hw\src\drivers\nvidia-metal-drivers-macos`.
//!
//! Scope is deliberately narrow: this crate contains pure functions and typed
//! value builders. It never touches MMIO, VRAM, RAMIN, AUX hardware or the GSP
//! RPC transport - those stay in the kernel shim. Everything here is derived
//! from the following sources (line ranges are in `docs/PORT-nvgsp-display.md`):
//!
//! * `NVGspControl/NVGspControl.cpp` - `setMode`, `modesetHead0` (method values),
//!   `impCheckHead0`, `dpAuxRead`, `dpLaneBytes`/`dpLaneCount`/`dpTrainingData`,
//!   `dpReadEdid`, `dpSetPower`, `olutSetup`/`gammaSet`/`ilutSetup`,
//!   `cursorSetup`/`cursorImage`/`cursorShow`/`cursorMove`.
//! * `NVDisplay/NVDisplayEdid.hpp` and `NVDisplay/NVDisplay.cpp` - the EDID
//!   parser and the timing-to-mode policy.
//! * `NVGspCore/NVGspWindowSurface.hpp` - scan-out surface validation.
//!
//! Nothing in this crate proves a hardware behaviour. The register-side effects
//! of the ported formulas (VPLL writes, OLUT/ILUT ctxdma entries, cursor PIO)
//! remain unverified until they are driven on the real GPU by the shim.

#![cfg_attr(not(test), no_std)]
#![deny(unsafe_code)]
#![warn(missing_docs)]

pub mod cursor;
pub mod dp;
pub mod edid;
pub mod gamma;
pub mod mode;
pub mod params;
pub mod ramht;
