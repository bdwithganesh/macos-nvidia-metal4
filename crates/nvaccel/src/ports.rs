//! The IOKit / IOAcceleratorFamily2 boundary.
//!
//! Every call `NVAccelerator.cpp` makes into IOKit or into `NVGspControl` is
//! declared here as a trait method. The ported logic never calls IOKit itself;
//! it produces plans, and a kernel shim (or [`crate::mock::MockPort`]) performs
//! them. The trait is the complete list of side effects this crate can cause.
//!
//! What is deliberately *not* modelled (see `docs/PORT-nvaccel.md` §5):
//!
//! * `IOGraphicsAccelerator2` / `IOAccelDisplayMachine` / `IOAccelDisplayPipe`
//!   vtable slots, object sizes and the `+0x380`/`+0x390` field offsets. The
//!   source reaches into those with raw pointer arithmetic; a Rust port cannot
//!   and should not reproduce it.
//! * `thread_call_allocate` / `IOLock` / `IOSleep`. Callers schedule the
//!   [`crate::stamp::PollArm`] and [`crate::gate`] steps themselves.
//! * `IOMemoryDescriptor::prepare`/`createMappingInTask`, `memcpy` into a
//!   mapping, IOSurface accessors. [`FlipCopy`] carries the descriptor as an
//!   opaque handle and [`crate::flip::plan_copy`] only computes row/width counts.

/// `IOReturn` value a shim must supply for a variant whose numeric code this
/// crate does not assert.
///
/// The source publishes the raw `IOReturn` of `nvgsp-flip-copy` and
/// `nvgsp-gamma-set`. Two values are stated by the source (`0` and
/// `0xe00002c7`); for the rest the crate has no number to report and publishes
/// this sentinel unless the shim sets the real code with
/// [`crate::flip::CopyEnginePolicy::set_last_error_raw`] or
/// [`crate::flip::Presenter::set_gamma_last_raw`].
pub const UNKNOWN_IORETURN: u32 = 0xffff_ffff;

/// IOKit return codes that the ported logic produces or compares.
///
/// Only two numeric values are stated by the source: `kIOReturnSuccess` (0) and
/// `kIOReturnUnsupported` ("0xe00002c7, what Paravirt answers for the rest",
/// `NVAccelerator.cpp:1247`). The remaining variants are used symbolically; a
/// kernel shim maps them to the real `kIOReturn*` constants. This crate does not
/// invent numeric values for them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IoReturn {
    /// `kIOReturnSuccess`.
    Success,
    /// `kIOReturnUnsupported` (0xe00002c7).
    Unsupported,
    /// `kIOReturnBadArgument`.
    BadArgument,
    /// `kIOReturnNotReady`.
    NotReady,
    /// `kIOReturnNotPrivileged`.
    NotPrivileged,
    /// `kIOReturnNoMemory`.
    NoMemory,
    /// `kIOReturnNoResources`.
    NoResources,
    /// `kIOReturnIOError`.
    IoError,
    /// `kIOReturnOffline`.
    Offline,
    /// `kIOReturnNotAttached`.
    NotAttached,
    /// `kIOReturnTimeout`.
    Timeout,
    /// `kIOReturnError`.
    Error,
}

impl IoReturn {
    /// Success check, as the source's `r == kIOReturnSuccess`.
    #[must_use]
    pub const fn is_success(self) -> bool {
        matches!(self, Self::Success)
    }

    /// Numeric code, only for the values the source states.
    #[must_use]
    pub const fn raw(self) -> Option<u32> {
        match self {
            Self::Success => Some(0),
            Self::Unsupported => Some(0xe000_02c7),
            _ => None,
        }
    }
}

/// Opaque IOService identity (a retained `IOService *` in the kernel).
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub struct ServiceToken(pub u64);

/// Registry services the accelerator reads properties from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Service {
    /// `NVGspControl` (the GPU owner: stamps, flip copy, vblank, boot hold).
    GspControl,
    /// The accelerator's own provider (`IOPCIDevice`), used for `VRAM,totalMB`.
    Pci,
}

/// A value published with `setProperty`.
#[derive(Clone, Copy, Debug)]
pub enum PropertyValue<'a> {
    /// `OSNumber` with the bit width the source passes (`32` or `64`).
    Number { value: u64, bits: u8 },
    /// `OSBoolean`.
    Bool(bool),
    /// `OSData` with the raw bytes.
    Data(&'a [u8]),
    /// C string (`setProperty(key, "text")`).
    Text(&'a str),
    /// `OSDictionary` whose members are all boolean
    /// (`IOAccelDisplayPipeCapabilities` is the only one in the source).
    DictBools(&'a [(&'static str, bool)]),
}

/// One `setProperty` call.
#[derive(Clone, Copy, Debug)]
pub struct Property<'a> {
    /// Exact key string.
    pub key: &'static str,
    /// Typed value.
    pub value: PropertyValue<'a>,
}

impl<'a> Property<'a> {
    /// 64-bit `OSNumber`.
    #[must_use]
    pub const fn u64(key: &'static str, value: u64) -> Self {
        Self {
            key,
            value: PropertyValue::Number { value, bits: 64 },
        }
    }

    /// 32-bit `OSNumber`.
    #[must_use]
    pub const fn u32(key: &'static str, value: u32) -> Self {
        Self {
            key,
            value: PropertyValue::Number {
                value: value as u64,
                bits: 32,
            },
        }
    }

    /// `OSBoolean`.
    #[must_use]
    pub const fn bool(key: &'static str, value: bool) -> Self {
        Self {
            key,
            value: PropertyValue::Bool(value),
        }
    }

    /// `OSData`.
    #[must_use]
    pub const fn data(key: &'static str, bytes: &'a [u8]) -> Self {
        Self {
            key,
            value: PropertyValue::Data(bytes),
        }
    }

    /// C string.
    #[must_use]
    pub const fn text(key: &'static str, text: &'a str) -> Self {
        Self {
            key,
            value: PropertyValue::Text(text),
        }
    }
}

/// Failure of [`AcceleratorPort::start`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PortError {
    /// `IOGraphicsAccelerator2::start` returned false.
    FamilyStartFailed,
    /// The stamp memory descriptor could not be allocated.
    NoStampMemory,
    /// `nvgsp-stamp-register` was refused, so the native path is switched off.
    StampInterruptRefused(IoReturn),
}

/// `NVGspFlipCopy` (`NVGspControl.hpp`), the `nvgsp-flip-copy` argument.
///
/// `src` is an opaque `IOMemoryDescriptor *`; this crate never dereferences it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipCopy {
    /// Struct version; the only accepted value is 1.
    pub version: u32,
    /// Rows to copy.
    pub rows: u32,
    /// Source descriptor handle (0 = none).
    pub src: u64,
    /// Byte offset into the source.
    pub src_offset: u64,
    /// Source row pitch.
    pub src_row_bytes: u32,
    /// Bytes per row to copy.
    pub width_bytes: u32,
    /// Destination bus address (scan-out VRAM or the BAR1 window).
    pub dst_bus: u64,
    /// Destination row pitch.
    pub dst_row_bytes: u32,
}

/// Result of `nvgsp-ring-progress`: `{GR submitted, GR done, CE submitted, CE done}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RingProgress {
    /// GR fence sequence submitted so far.
    pub gr_submitted: u32,
    /// GR fence sequence the GPU has reached.
    pub gr_done: u32,
    /// CE fence sequence submitted so far.
    pub ce_submitted: u32,
    /// CE fence sequence the GPU has reached.
    pub ce_done: u32,
}

/// Result of `nvgsp-stamp-region`: `{BAR1 offset, GPU VA, bytes}`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StampRegion {
    /// BAR1 physical offset of the region.
    pub bar1_offset: u64,
    /// GPU virtual address of the region.
    pub gpu_va: u64,
    /// Region length in bytes (`>= 0x1000` is required by `start()`).
    pub bytes: u64,
}

/// A registered vblank client, identified as the source's `(fn, ref)` pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VblankClient {
    /// Identity of the callback function.
    pub function: u64,
    /// Opaque `ref` pointer.
    pub reference: u64,
}

/// A registered stamp client (`StampFn` + `ref`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StampClient {
    /// Identity of the callback function.
    pub function: u64,
    /// Opaque `ref` pointer.
    pub reference: u64,
}

/// `callPlatformFunction` targets the accelerator uses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlatformCall {
    /// `nvgsp-boot-hold-release`
    BootHoldRelease,
    /// `nvgsp-stamp-region`
    StampRegion,
    /// `nvgsp-stamp-register` (`p1 == 0` unregisters)
    StampRegister,
    /// `nvgsp-stamp-poll`
    StampPoll,
    /// `nvgsp-submit-stamp`
    SubmitStamp,
    /// `nvgsp-gr-busy`
    GrBusy,
    /// `nvgsp-gpu-temp`
    GpuTemp,
    /// `nvgsp-ring-progress`
    RingProgress,
    /// `nvgsp-flip-copy`
    FlipCopy,
    /// `nvgsp-gamma-set`
    GammaSet,
    /// `nvgsp-reset-register` (`p1 == 0` unregisters)
    ResetRegister,
    /// `nvgsp-vblank-register`
    VblankRegister,
    /// `nvgsp-vblank-unregister`
    VblankUnregister,
}

/// The IOKit / IOAcceleratorFamily2 surface of `NVAccelerator`.
///
/// Every method maps to one call site in `NVAccelerator.cpp`; the order in which
/// the ported code calls them is the ported behaviour.
pub trait AcceleratorPort {
    /// `IOGraphicsAccelerator2::start` plus the family object allocation.
    fn start(&mut self, provider: ServiceToken) -> Result<(), PortError>;
    /// `IOGraphicsAccelerator2::stop`.
    fn stop(&mut self);
    /// `setProperty`.
    fn publish(&mut self, property: Property<'_>);
    /// `removeProperty`.
    fn remove(&mut self, key: &'static str);
    /// Register a vblank callback; `IOReturn` as the source's slot search.
    fn register_vblank(&mut self, client: VblankClient) -> IoReturn;
    /// Unregister a vblank callback.
    fn unregister_vblank(&mut self, client: VblankClient) -> IoReturn;
    /// `nvgsp-stamp-register`.
    fn register_stamp(&mut self, client: StampClient) -> IoReturn;
    /// `nvgsp-flip-copy` (`submitFlip`).
    fn submit_flip(&mut self, flip: &FlipCopy) -> IoReturn;
    /// `copyProperty` cast to `OSNumber`.
    fn read_number(&mut self, service: Service, key: &'static str) -> Option<u64>;
    /// `copyProperty` cast to `OSBoolean`.
    fn read_flag(&mut self, service: Service, key: &'static str) -> Option<bool>;
    /// `/options` NVRAM value: true unless the first byte is `'0'`.
    fn read_nvram_flag(&mut self, key: &'static str) -> Option<bool>;
    /// `nvgsp-ring-progress`, `None` when the call fails.
    fn ring_progress(&mut self) -> Option<RingProgress>;
    /// `nvgsp-stamp-region`, `None` when the call fails or returns no descriptor.
    fn stamp_region(&mut self) -> Option<StampRegion>;
    /// `nvgsp-boot-hold-release`.
    fn boot_hold_release(&mut self) -> IoReturn;
    /// `nvgsp-gamma-set` with `3 * 1024` UNORM16 entries (R, G, B planes).
    fn gamma_set(&mut self, table: &[u16]) -> IoReturn;
    /// `NVGspControl-agdc-711` dictionary entry for `sub` (decimal key).
    fn agdc_711_override(&mut self, sub: u32) -> Option<Vec<u8>>;
}
