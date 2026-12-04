//! `IOAccelNVGspUserClient::clientMemoryForType` (`NVGspControlUserClient.cpp:74-121`).
//!
//! The type word is overloaded:
//!
//! | type | meaning | owner gate |
//! |---|---|---|
//! | `0x40000000 \| handle` | sysmem/VRAM object, wide handle form | this client |
//! | `0x1000 \| handle` (`handle <= 0xfff`) | the same object, narrow form | this client |
//! | `0x80615000` | the owned native615 caller buffer | this client |
//! | `0x80615001 + slot` (64 slots) | owned native615 allocation `slot` | this client |
//! | `1` | the CPU/GPU shared window (GPU VA `0x30_0000_0000`) | administrator |
//! | `0` | the lazily allocated 128 MiB package buffer | administrator |
//!
//! The per-client forms are checked *before* the admin gate, so a normal client
//! can map its own objects and its own native615 buffers; only the shared
//! window and the package need root.
//!
//! Return codes: `kIOReturnBadArgument` when `memUserDescriptor` yields nothing
//! (including handle 0 and handles above `kMaxMem`), `kIOReturnNotFound` when
//! no native615 object exists, `kIOReturnNotPrivileged` for a normal client
//! asking for type 0/1 (or any unrecognised type), and `kIOReturnBadArgument`
//! for an unrecognised type from an administrator.

use crate::error::IoReturn;

/// `kMaxMem`, the highest handle `memUserDescriptor` accepts.
pub const MAX_MEM_HANDLE: u32 = 65534;
/// `nvgsp::kClientAllocs615`.
pub const NATIVE_ALLOC_SLOTS: u32 = 64;
/// Native615 caller-buffer type.
pub const NATIVE_CALLER_BUFFER_TYPE: u32 = 0x8061_5000;
/// First native615 allocation slot type.
pub const NATIVE_ALLOC_BASE_TYPE: u32 = 0x8061_5001;
/// Wide user-handle tag: `(type & 0xc0000000) == 0x40000000`.
pub const WIDE_HANDLE_MASK: u32 = 0xc000_0000;
/// Wide user-handle tag value.
pub const WIDE_HANDLE_TAG: u32 = 0x4000_0000;
/// Wide handle field mask.
pub const WIDE_HANDLE_MASK_BITS: u32 = 0x3fff_ffff;
/// Narrow user-handle tag: `(type & 0xfffff000) == 0x1000`.
pub const NARROW_HANDLE_MASK: u32 = 0xffff_f000;
/// Narrow user-handle tag value.
pub const NARROW_HANDLE_TAG: u32 = 0x1000;
/// Narrow handle field mask.
pub const NARROW_HANDLE_BITS: u32 = 0xfff;
/// `kIOMapAnywhere`.
pub const MAP_ANYWHERE: u32 = 0x0000_0001;
/// `kIOMapWriteCombineCache`.
pub const MAP_WRITE_COMBINE: u32 = 0x0000_0400;

/// What `type` selects.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemoryClass {
    /// A memory object owned by this client (`memUserDescriptor`).
    UserHandle {
        /// Wide (`0x40000000|h`) or narrow (`0x1000|h`) form.
        wide: bool,
        /// Handle field.
        handle: u32,
    },
    /// `0x80615000`, the owned native615 caller buffer.
    NativeCallerBuffer,
    /// `0x80615001 + slot`.
    NativeAlloc {
        /// Slot index 0..63.
        slot: u32,
    },
    /// Type 1, the CPU/GPU shared window.
    SharedWindow,
    /// Type 0, the staged GSP package buffer.
    Package,
    /// Anything else.
    Unknown,
}

/// Classify a `clientMemoryForType` type word. Pure bit tests, no state.
pub const fn classify(type_word: u32) -> MemoryClass {
    if type_word & WIDE_HANDLE_MASK == WIDE_HANDLE_TAG {
        return MemoryClass::UserHandle {
            wide: true,
            handle: type_word & WIDE_HANDLE_MASK_BITS,
        };
    }
    if type_word & NARROW_HANDLE_MASK == NARROW_HANDLE_TAG {
        return MemoryClass::UserHandle {
            wide: false,
            handle: type_word & NARROW_HANDLE_BITS,
        };
    }
    if type_word > NATIVE_CALLER_BUFFER_TYPE
        && type_word <= NATIVE_CALLER_BUFFER_TYPE + NATIVE_ALLOC_SLOTS
    {
        return MemoryClass::NativeAlloc {
            slot: type_word - NATIVE_ALLOC_BASE_TYPE,
        };
    }
    if type_word == NATIVE_CALLER_BUFFER_TYPE {
        return MemoryClass::NativeCallerBuffer;
    }
    if type_word == 1 {
        return MemoryClass::SharedWindow;
    }
    if type_word == 0 {
        return MemoryClass::Package;
    }
    MemoryClass::Unknown
}

/// The object `memUserDescriptor` would hand back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct UserObject {
    /// `memAlloc` domain 2: CPU-visible VRAM behind BAR1, map write-combined.
    pub cpu_visible_vram: bool,
}

/// What the driver would answer for the per-client lookups.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MemoryEnv {
    /// `driver_ != nullptr`.
    pub driver_present: bool,
    /// Administrator client.
    pub admin: bool,
    /// `memUserDescriptor(owner, handle)` result; `None` = not this client's.
    pub user_object: Option<UserObject>,
    /// `client615UserMemory(owner) != nullptr`.
    pub native_caller_buffer: bool,
    /// `client615AllocMemory(owner, slot) != nullptr`, bit per slot.
    pub native_allocs: u64,
    /// `sharedWindowDescriptor() != nullptr`.
    pub shared_window: bool,
    /// `ensurePackage()` would succeed.
    pub package_alloc_ok: bool,
}

impl Default for MemoryEnv {
    fn default() -> Self {
        MemoryEnv {
            driver_present: true,
            admin: false,
            user_object: None,
            native_caller_buffer: false,
            native_allocs: 0,
            shared_window: false,
            package_alloc_ok: false,
        }
    }
}

impl MemoryEnv {
    /// Administrator with every backing object present.
    pub const fn administrator() -> Self {
        MemoryEnv {
            driver_present: true,
            admin: true,
            user_object: None,
            native_caller_buffer: true,
            native_allocs: u64::MAX,
            shared_window: true,
            package_alloc_ok: true,
        }
    }
}

/// Which object was mapped.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MappedObject {
    /// A client-owned memory object.
    UserObject,
    /// The owned native615 caller buffer.
    NativeCallerBuffer,
    /// A native615 allocation slot.
    NativeAlloc {
        /// Slot that was mapped.
        slot: u32,
    },
    /// The shared window.
    SharedWindow,
    /// The package buffer.
    Package,
}

/// `*options` value the client installs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MapOptions {
    /// `kIOMapAnywhere` (always set on success).
    pub anywhere: bool,
    /// `kIOMapWriteCombineCache` (CPU-visible VRAM only).
    pub write_combine: bool,
}

/// A successful mapping.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Mapping {
    /// Class derived from the type word.
    pub class: MemoryClass,
    /// Object handed to IOKit.
    pub object: MappedObject,
    /// `*options`.
    pub options: MapOptions,
}

/// Why a mapping was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MemoryDeny {
    /// Value to return.
    pub code: IoReturn,
    /// First failing rule.
    pub rule: MemoryRule,
}

/// Mapping rejection points, in source order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemoryRule {
    /// `driver_` is gone.
    DriverAbsent,
    /// `memUserDescriptor` returned nothing (no such handle, or not ours).
    UserObjectMissing,
    /// No native615 caller buffer for this client.
    CallerBufferMissing,
    /// No native615 allocation in that slot.
    AllocSlotMissing,
    /// Normal client asked for the shared window / package / unknown type.
    NotAdministrator,
    /// `sharedWindowDescriptor()` is null.
    SharedWindowMissing,
    /// `ensurePackage()` failed.
    PackageUnavailable,
    /// Administrator asked for an unregistered type.
    UnsupportedType,
}

/// Apply `clientMemoryForType`.
pub fn map(type_word: u32, env: &MemoryEnv) -> Result<Mapping, MemoryDeny> {
    let class = classify(type_word);
    let options = |write_combine: bool| MapOptions {
        anywhere: true,
        write_combine,
    };
    match class {
        MemoryClass::UserHandle { handle, .. } => {
            if !env.driver_present {
                return Err(deny(IoReturn::BadArgument, MemoryRule::DriverAbsent));
            }
            // memUserDescriptor() also rejects handle 0 and handle > kMaxMem.
            if handle == 0 || handle > MAX_MEM_HANDLE {
                return Err(deny(IoReturn::BadArgument, MemoryRule::UserObjectMissing));
            }
            let Some(object) = env.user_object else {
                return Err(deny(IoReturn::BadArgument, MemoryRule::UserObjectMissing));
            };
            Ok(Mapping {
                class,
                object: MappedObject::UserObject,
                options: options(object.cpu_visible_vram),
            })
        }
        MemoryClass::NativeCallerBuffer => {
            if !env.driver_present {
                return Err(deny(IoReturn::BadArgument, MemoryRule::DriverAbsent));
            }
            if !env.native_caller_buffer {
                return Err(deny(IoReturn::NotFound, MemoryRule::CallerBufferMissing));
            }
            Ok(Mapping {
                class,
                object: MappedObject::NativeCallerBuffer,
                options: options(false),
            })
        }
        MemoryClass::NativeAlloc { slot } => {
            if !env.driver_present {
                return Err(deny(IoReturn::BadArgument, MemoryRule::DriverAbsent));
            }
            if slot >= NATIVE_ALLOC_SLOTS || env.native_allocs & (1u64 << slot) == 0 {
                return Err(deny(IoReturn::NotFound, MemoryRule::AllocSlotMissing));
            }
            Ok(Mapping {
                class,
                object: MappedObject::NativeAlloc { slot },
                options: options(false),
            })
        }
        MemoryClass::SharedWindow => {
            if !env.admin {
                return Err(deny(IoReturn::NotPrivileged, MemoryRule::NotAdministrator));
            }
            if !env.driver_present {
                return Err(deny(IoReturn::BadArgument, MemoryRule::DriverAbsent));
            }
            if !env.shared_window {
                return Err(deny(IoReturn::BadArgument, MemoryRule::SharedWindowMissing));
            }
            Ok(Mapping {
                class,
                object: MappedObject::SharedWindow,
                options: options(false),
            })
        }
        MemoryClass::Package => {
            if !env.admin {
                return Err(deny(IoReturn::NotPrivileged, MemoryRule::NotAdministrator));
            }
            if !env.package_alloc_ok {
                return Err(deny(IoReturn::BadArgument, MemoryRule::PackageUnavailable));
            }
            Ok(Mapping {
                class,
                object: MappedObject::Package,
                options: options(false),
            })
        }
        MemoryClass::Unknown => {
            if !env.admin {
                return Err(deny(IoReturn::NotPrivileged, MemoryRule::NotAdministrator));
            }
            Err(deny(IoReturn::BadArgument, MemoryRule::UnsupportedType))
        }
    }
}

const fn deny(code: IoReturn, rule: MemoryRule) -> MemoryDeny {
    MemoryDeny { code, rule }
}
