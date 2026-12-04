//! Read-only diagnostics ported from the two macOS NVIDIA probe kexts.
//!
//! # Sources
//!
//! * `NVFBProbe/NVFBProbe.cpp` (513 lines) - PCI/storage register survey:
//!   console and BAR enumeration, Falcon/GSP register reads, fuse versions,
//!   the 1 MiB VBIOS aperture with its PCI expansion-ROM chain walk, the
//!   host-memory DMA mapping survey, and the boot-argument request gates.
//! * `NVMSIProbe/NVMSIProbe.cpp` (49 lines) - MSI capability walk plus the
//!   `NVMSIProbe-*` report.
//!
//! Nothing here touches IOKit, hardware or NVRAM. [`probe::run`] takes a
//! [`probe::ProbeHardware`] implementation, and every read goes through
//! [`pci::PciConfig`] or [`pci::BarMap`], so the whole report can be produced
//! from a byte image on a Windows host.
//!
//! # Invariants
//!
//! * A BAR read is bounds-checked with the source's own predicate
//!   (`offset > len || len - offset < 4`), so a short window yields `None`, not
//!   a wrapped offset.
//! * The capability walk cannot spin: 4-byte alignment, a 0x40 floor, a
//!   visited set and a 48-entry cap.
//! * Every published key and its size argument is in [`keys::PROPERTY_KEYS`],
//!   and the table is checked against the C++ string literals by
//!   `tests/keys_scan.rs`.
//! * Mutating paths (Falcon reset, FWSEC, package staging, resource loading)
//!   are reported as deferred, never as success.
//!
//! # Example
//!
//! ```
//! use nvprobe::pci::{ConfigSpace, MemoryBar, PciConfig};
//! use nvprobe::regs;
//!
//! let mut bar = MemoryBar::new(0x2000);
//! bar.set_u32(regs::FWSEC_FRTS_SCRATCH, 0xdead_beef);
//! let values = regs::survey(&bar);
//! assert_eq!(values.len(), 1);
//! assert_eq!(values[0].0.property, "NVFBProbe-GSP-frts-scratch");
//! assert_eq!(values[0].1, 0xdead_beef);
//!
//! let mut config = ConfigSpace::zeroed(256);
//! config.set_ids(0x10de, 0x2704);
//! assert_eq!(config.read32(0), 0x2704_10de);
//! ```

#![forbid(unsafe_code)]

pub mod caps;
pub mod display;
pub mod format;
pub mod keys;
pub mod msi;
pub mod nvram;
pub mod pci;
pub mod probe;
pub mod props;
pub mod regs;
pub mod rom;

pub use caps::{
    CapabilityEntry, CapabilityWalk, MAX_CAPABILITIES, PCI_CAP_FIRST_OFFSET, PCI_CAP_ID_MSI,
    PCI_CAP_ID_MSIX, PCI_CAP_ID_PM, PCI_CAP_ID_VENDOR, WalkEnd, find_capability, walk_capabilities,
};
pub use display::ConsoleInfo;
pub use msi::{
    BirOffset, MAX_PUBLISHED_SPECIFIERS, MsiControl, MsiProbeSnapshot, MsixControl, MsixTableEntry,
    SPECIFIER_KEY_TEMPLATE, decode_bir_offset, decode_specifier, msi_masked_vectors,
    msix_vector_masked,
};
pub use nvram::{
    ALL_VARIABLES, BEAT_MS, BOOT_ARG_DIAG, BOOT_ARG_NVRAM, BOOT_ARG_PROBE, BeatPlan, MAX_BEATS,
    NvramPolicy, QUIET_BEAT_MS, QUIET_MAX_BEATS, STALE_VARIABLES, StartPlan, TraceBudget,
    WriteBudget, event_flush_due, is_dmesg_beat, is_known_variable, is_probe_beat, is_ps_beat,
};
pub use pci::{
    BarInfo, BarMap, ConfigSpace, MemoryBar, PCI_COMMAND_BUS_MASTER, PCI_STATUS_CAPABILITIES,
    PciConfig, read_bar32,
};
pub use probe::{
    DmaBufferInfo, DmaSurvey, GateOutcome, GatedAction, LATCH_FWSEC, LATCH_RESET, LATCH_RESOURCE,
    LATCH_STAGE, NVIDIA_VENDOR_ID, Outcome, ProbeHardware, RTX_4080_DEVICE_ID, RequestGates,
    SurveyReport, run,
};
pub use props::{PropValue, PropertyBag, Width};
pub use regs::{
    BootId, FramebufferGeometry, FuseVersion, GSP_SURVEY, HeadState, SurveyRegister, Wpr2,
    fuse_version, survey,
};
pub use rom::{MAX_IMAGES, PCIR_SIGNATURE, ROM_SIGNATURE, RomChain, read_prom, walk_chain};
