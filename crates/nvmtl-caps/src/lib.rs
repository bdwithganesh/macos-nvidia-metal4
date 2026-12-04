//! Metal family-advertisement and capability policy for the NVIDIA Metal
//! driver.
//!
//! This is a port of the pure decision logic behind
//! `-[NVMTLDevice supportsFamily:]`: the policy header
//! `NVMTLDriver/NVMTLFamilyGate.h`, the gate source resolution in
//! `NVMTLDriver/NVMTL4.m:103-119`, and the capability queries in
//! `NVMTLDriver/NVMTLDevice.m` that consume them.
//!
//! Nothing here talks to Metal, IOKit or the environment: the caller supplies
//! the per-process flags and the NVRAM receipts and gets a pure value back.
//! See `docs/PORT-nvmtl-caps.md` for the source map, the coverage ledger, and
//! the disagreements between the C sources and the porting brief.
//!
//! Invariants this crate guarantees and tests:
//!
//! * `Apple*` GPU families (raw 1001..=1009) are never in the advertised set.
//!   The set type has no slots for them, so this holds by construction.
//! * `Metal4` is advertised only with the object graph *and* the family
//!   receipt; a per-process `NVMTL_METAL4=1` never advertises it alone.
//! * Baseline (Mac1, Mac2, Common1..3) is advertised without any flag, except
//!   under the deliberate paravirt feature profile `0x2710`.
//! * A receipt is honoured only when its first byte is exactly `'1'`.
//!
//! # Example
//!
//! ```
//! use nvmtl_caps::{decide, GpuFamily, NvramReceipts, PerProcessFlags};
//!
//! let flags = PerProcessFlags::default();
//! let advertised = decide(true, &flags, &NvramReceipts::NONE);
//! assert!(advertised.contains(GpuFamily::Mac2));
//! assert!(!advertised.contains(GpuFamily::Metal3));
//! assert!(!advertised.contains(GpuFamily::Metal4));
//! assert!(!advertised.supports_family_raw(1009));
//! ```

#![forbid(unsafe_code)]

pub mod capabilities;
pub mod decision;
pub mod family;
pub mod gates;

pub use capabilities::{
    ArgumentBuffersTier, Capabilities, DeviceTraits, FALLBACK_WORKING_SET_BYTES, MAX_BUFFER_LENGTH,
    MAX_SAMPLE_COUNT, MAX_THREADGROUP_MEMORY_LENGTH, MAX_THREADS_PER_THREADGROUP,
    ReadWriteTextureTier, WORKING_SET_RESERVATION_BYTES, recommended_max_working_set,
};
pub use decision::{AdvertisedFamilies, decide, decide_per_process, decide_with_gates};
pub use family::{
    ADVERTISABLE_FAMILIES, ALL_FAMILIES, APPLE_FIRST_RAW, APPLE_LAST_RAW, BASELINE_FAMILIES,
    GpuFamily, family_name, is_apple_raw,
};
pub use gates::{
    DEFAULT_FEATURE_PROFILE, ENV_FEATURE_PROFILE, ENV_MESH, ENV_METAL3, ENV_METAL4,
    ENV_METAL4_FAMILY, ENV_OPENGL, ENV_UNIFIED, FamilyGates, MeshOptIn, NvramReceipts,
    PARAVIRT_FEATURE_PROFILE, PerProcessFlags, RECEIPT_FILE_DIR, RECEIPT_METAL3, RECEIPT_METAL4,
    ReceiptState, env_flag, family_allowed, family_allowed_raw, parse_feature_profile,
    receipt_file_honored,
};
