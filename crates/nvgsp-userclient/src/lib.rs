//! Pure ABI-boundary model of the NVGspControl user client.
//!
//! This crate is a hardware-free, IOKit-free port of the *validation and
//! dispatch* half of `IOAccelNVGspUserClient`
//! (`NVGspControl/NVGspControlUserClient.cpp`, 899 lines) together with the
//! parts of `NVGspControl` that decide what those calls mean:
//! `stagePackage`'s front half and `clientMemoryForType`'s type table.
//!
//! Nothing here allocates, maps memory, talks to a GPU or calls a driver. A
//! caller (the kernel side, a shim, or a test) supplies what userspace asked for
//! as a [`Call`] plus the small amount of [`ClientState`] the C++ reads, and
//! gets back either
//!
//! * [`Decision::Allowed`] with a [`Plan`] describing exactly what the handler
//!   will copy and write, or
//! * [`Decision::Denied`] with the `IOReturn` code and the first failing rule.
//!
//! Rejections are always decided *before* a handler runs, which is the property
//! the source cares about: `submit`, `core`, `vram` write, `execSegments`,
//! `nativeClientDispatch615` and `nativeCompute615` all validate the length,
//! alignment and pointer first and only then `IOMalloc`/`bcopy`, so a malformed
//! call never moves user bytes.
//!
//! Ported blocks (line numbers from the 2026-11-20 export in `C:\hw\src`):
//!
//! | Source | Rust |
//! |---|---|
//! | `NVGspControlUserClient.cpp:9-19` privilege capture | [`gate::Privilege`] |
//! | `:21-34` `start` (generation snapshot, noteGpuBusy) | [`gate::ClientState`] |
//! | `:74-121` `clientMemoryForType` | [`memory`] |
//! | `:123-202` `commit`/`submit` | [`rules`] |
//! | `:204-380` scalar handlers | [`rules`] |
//! | `:384-388` `generationStatus` | [`gate::ClientState::generation_status`] |
//! | `:390-497` `externalMethod` (table, admin, generation, auto channel) | [`table`], [`gate`] |
//! | `:502-958` the newer handlers | [`rules`] |
//! | `NVGspControl.cpp:16259-16448` `stagePackage` | [`package`] |
//! | `NVGspCore/NVGspPackage.hpp:13-105` `parsePackage` | [`package::parse`] |
//!
//! Deliberately not modelled: anything after the argument checks (driver
//! bodies, RPC marshalling, IOKit object lifetime, `task_` wiring,
//! `noteGpuBusy`, the `super::externalMethod` call itself). See
//! `docs/PORT-nvgsp-userclient.md` for the coverage table and the open items.
#![forbid(unsafe_code)]

pub mod call;
pub mod error;
pub mod gate;
pub mod memory;
pub mod package;
pub mod rules;
pub mod table;

pub use call::{Call, CallError, MAX_SCALARS, Scalars, StructInput, StructOutput};
pub use error::IoReturn;
pub use gate::{
    ADMIN_PRIVILEGE_KEY, Allowed, ClientState, Decision, Denied, OwnChannelBudget, Privilege, Rule,
};
pub use memory::{
    MapOptions, MappedObject, Mapping, MemoryClass, MemoryDeny, MemoryEnv, MemoryRule, UserObject,
    classify as classify_memory_type, map as map_memory_type,
};
pub use package::{
    Entry as PackageEntry, Header as PackageHeader, PackageError, PackageLayout, StageEnv,
    StageOutcome, parse as parse_package, stage as stage_package,
};
pub use rules::{
    COMMIT_MIN_BYTES, CORE_MAX_BYTES, EXEC_MAX_BYTES, EXEC_MAX_SEGMENTS, Effect,
    FENCE_MAX_TIMEOUT_US, GSPLOG_MAX_BYTES, NATIVE_COMPUTE_RESULT_BYTES, NATIVE_DISPATCH_MAX_BYTES,
    NATIVE_DISPATCH_MIN_BYTES, NATIVE_DISPLAY_MAX_IN, NATIVE_DISPLAY_MIN_IN, PEEK_MAX_WORDS, Plan,
    SUBMIT_ASYNC_MAX_BYTES, SUBMIT_MAX_BYTES, VRAM_MAX_WORDS, validate as validate_arguments,
};
pub use table::{
    AUTO_CHANNEL, Access, Count, Dispatch, GENERATION_GATED, Handler, NON_ADMIN_ALLOWED,
    SELECTOR_COUNT, Size, TABLE, lookup as lookup_selector,
};
