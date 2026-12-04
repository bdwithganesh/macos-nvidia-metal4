//! The external-method selector table, exactly as `IOAccelNVGspUserClient`
//! registers it at `NVGspControlUserClient.cpp:403-455`.
//!
//! Each row mirrors one `IOExternalMethodDispatch` initialiser:
//! `{ handler, scalarInputCount, structureInputSize, scalarOutputCount,
//! structureOutputSize }`. `kIOUCVariableStructureSize` becomes
//! [`Count::Variable`] / [`Size::Variable`] (IOKit then skips that check; the
//! handler does its own).
//!
//! Two policy columns are *not* part of the IOKit dispatch structure but are
//! part of the same boundary and are recorded here so the table is the single
//! source of truth:
//!
//! * `access` - the `if (!admin_)` allowlist at lines 458-467. A selector that
//!   is not listed there returns `kIOReturnNotPrivileged` for a normal client
//!   before any handler or dispatch-size check runs.
//! * `generation_gate` - the `switch (selector)` at lines 472-484. These
//!   selectors run [`crate::gate::ClientState::generation_status`] first and
//!   fail with `kIOReturnNotReady` (reset running) or `kIOReturnOffline`
//!   (client opened before a reset).
//!
//! `auto_channel` is the `ownTries_ < 3 && driver_ && (selector == 5 || 6 || 17
//! || 21 || 22)` pre-dispatch block at lines 489-493.

/// Number of registered selectors (0..=50 inclusive).
pub const SELECTOR_COUNT: usize = 51;

/// How many scalars a dispatch entry declares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Count {
    /// `IOExternalMethodDispatch` demands exactly this many.
    Exact(u32),
    /// `kIOUCVariableStructureSize` (0xffffffff): IOKit does not check.
    Variable,
}

impl Count {
    /// Whether a call with `got` scalars passes the IOKit dispatch check.
    pub const fn accepts(self, got: u32) -> bool {
        match self {
            Count::Exact(want) => want == got,
            Count::Variable => true,
        }
    }
}

/// How large a structure argument must be per the dispatch entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    /// Exact byte count.
    Exact(u32),
    /// `kIOUCVariableStructureSize` (0xffffffff): IOKit does not check.
    Variable,
}

impl Size {
    /// Whether a declared size of `got` bytes passes the dispatch check.
    pub const fn accepts(self, got: u32) -> bool {
        match self {
            Size::Exact(want) => want == got,
            Size::Variable => true,
        }
    }
}

/// Who may call a selector.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    /// Only `clientHasPrivilege(securityID, kIOClientPrivilegeAdministrator)`.
    Administrator,
    /// Also allowed to a normal (non-root) client, subject to handler rules.
    Normal,
}

/// One registered selector.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    /// Selector number handed to `externalMethod`.
    pub selector: u32,
    /// One variant per registered selector (selectors 5 and 6 differ).
    pub dispatch: Dispatch,
    /// Declared scalar input count.
    pub scalar_input: Count,
    /// Declared structure input size.
    pub structure_input: Size,
    /// Declared scalar output count.
    pub scalar_output: Count,
    /// Declared structure output size.
    pub structure_output: Size,
    /// Admin gate classification.
    pub access: Access,
    /// Runs `generationStatus()` before the dispatch check.
    pub generation_gate: bool,
    /// May be preceded by an automatic own-GR-channel open attempt.
    pub auto_channel: bool,
    /// The handler itself repeats an `admin_` check (`NotPrivileged`).
    pub handler_admin_recheck: bool,
    /// The handler itself repeats `generationStatus()` even though the
    /// dispatcher does not gate it (`rpc`).
    pub handler_generation_recheck: bool,
}

/// Every handler named by the dispatch table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handler {
    /// `commit` - stage the version-paired GSP package.
    Commit,
    /// `boot`.
    Boot,
    /// `status`.
    Status,
    /// `setFlags`.
    SetFlags,
    /// `flip`.
    Flip,
    /// `submit` - selector 5 (GR) and 6 (CE) share it.
    Submit,
    /// `ping`.
    Ping,
    /// `peek`.
    Peek,
    /// `poke`.
    Poke,
    /// `rpc`.
    Rpc,
    /// `vram`.
    Vram,
    /// `core`.
    Core,
    /// `gsplog`.
    Gsplog,
    /// `modeset`.
    Modeset,
    /// `srcycle`.
    Srcycle,
    /// `modesetLight`.
    ModesetLight,
    /// `submitAsync`.
    SubmitAsync,
    /// `fenceWait`.
    FenceWait,
    /// `gpuReset`.
    GpuReset,
    /// `vaBind`.
    VaBind,
    /// `execSegments`.
    ExecSegments,
    /// `memAlloc`.
    MemAlloc,
    /// `memFree`.
    MemFree,
    /// `vaBindObject`.
    VaBindObject,
    /// `vaUnbind`.
    VaUnbind,
    /// `memInfo`.
    MemInfo,
    /// `present`.
    Present,
    /// `presentStop`.
    PresentStop,
    /// `ceFenceWait`.
    CeFenceWait,
    /// `videoOpen`.
    VideoOpen,
    /// `engineFenceWait`.
    EngineFenceWait,
    /// `accelGo`.
    AccelGo,
    /// `userMemBind`.
    UserMemBind,
    /// `setMode`.
    SetMode,
    /// `cursorTest`.
    CursorTest,
    /// `grStateOwner`.
    GrStateOwner,
    /// Selector 37, handled before the table (null `function` in C++).
    GenerationStatus,
    /// `memAdopt`.
    MemAdopt,
    /// `diagnosticChannelKick`.
    DiagnosticChannelKick,
    /// `clientChannel`.
    ClientChannel,
    /// `diagnosticVramReserve`.
    DiagnosticVramReserve,
    /// `nativeRuntime615`.
    NativeRuntime615,
    /// `nativeCompute615`.
    NativeCompute615,
    /// `nativeIsolation615`.
    NativeIsolation615,
    /// `nativeClient615`.
    NativeClient615,
    /// `nativeClientDispatch615`.
    NativeClientDispatch615,
    /// `nativeClientMemory615`.
    NativeClientMemory615,
    /// `nativeClientSubmit615`.
    NativeClientSubmit615,
    /// `nativeDisplay615`.
    NativeDisplay615,
    /// `nativeDiag615`.
    NativeDiag615,
}

impl Handler {
    /// C++ name as spelled in the dispatch table.
    pub const fn name(self) -> &'static str {
        match self {
            Handler::Commit => "commit",
            Handler::Boot => "boot",
            Handler::Status => "status",
            Handler::SetFlags => "setFlags",
            Handler::Flip => "flip",
            Handler::Submit => "submit",
            Handler::Ping => "ping",
            Handler::Peek => "peek",
            Handler::Poke => "poke",
            Handler::Rpc => "rpc",
            Handler::Vram => "vram",
            Handler::Core => "core",
            Handler::Gsplog => "gsplog",
            Handler::Modeset => "modeset",
            Handler::Srcycle => "srcycle",
            Handler::ModesetLight => "modesetLight",
            Handler::SubmitAsync => "submitAsync",
            Handler::FenceWait => "fenceWait",
            Handler::GpuReset => "gpuReset",
            Handler::VaBind => "vaBind",
            Handler::ExecSegments => "execSegments",
            Handler::MemAlloc => "memAlloc",
            Handler::MemFree => "memFree",
            Handler::VaBindObject => "vaBindObject",
            Handler::VaUnbind => "vaUnbind",
            Handler::MemInfo => "memInfo",
            Handler::Present => "present",
            Handler::PresentStop => "presentStop",
            Handler::CeFenceWait => "ceFenceWait",
            Handler::VideoOpen => "videoOpen",
            Handler::EngineFenceWait => "engineFenceWait",
            Handler::AccelGo => "accelGo",
            Handler::UserMemBind => "userMemBind",
            Handler::SetMode => "setMode",
            Handler::CursorTest => "cursorTest",
            Handler::GrStateOwner => "grStateOwner",
            Handler::GenerationStatus => "generationStatus",
            Handler::MemAdopt => "memAdopt",
            Handler::DiagnosticChannelKick => "diagnosticChannelKick",
            Handler::ClientChannel => "clientChannel",
            Handler::DiagnosticVramReserve => "diagnosticVramReserve",
            Handler::NativeRuntime615 => "nativeRuntime615",
            Handler::NativeCompute615 => "nativeCompute615",
            Handler::NativeIsolation615 => "nativeIsolation615",
            Handler::NativeClient615 => "nativeClient615",
            Handler::NativeClientDispatch615 => "nativeClientDispatch615",
            Handler::NativeClientMemory615 => "nativeClientMemory615",
            Handler::NativeClientSubmit615 => "nativeClientSubmit615",
            Handler::NativeDisplay615 => "nativeDisplay615",
            Handler::NativeDiag615 => "nativeDiag615",
        }
    }
}

/// One variant per registered selector, in registration order.
///
/// Selector 5 and 6 both point at `submit` but submit to different engines, so
/// they get their own variants; [`Dispatch::handler`] maps back to the single
/// C++ function.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dispatch {
    /// 0: `commit`.
    Commit,
    /// 1: `boot`.
    Boot,
    /// 2: `status`.
    Status,
    /// 3: `setFlags`.
    SetFlags,
    /// 4: `flip`.
    Flip,
    /// 5: `submit` on GR.
    SubmitGr,
    /// 6: `submit` on CE.
    SubmitCe,
    /// 7: `ping`.
    Ping,
    /// 8: `peek`.
    Peek,
    /// 9: `poke`.
    Poke,
    /// 10: `rpc`.
    Rpc,
    /// 11: `vram`.
    Vram,
    /// 12: `core`.
    Core,
    /// 13: `gsplog`.
    Gsplog,
    /// 14: `modeset`.
    Modeset,
    /// 15: `srcycle`.
    Srcycle,
    /// 16: `modesetLight`.
    ModesetLight,
    /// 17: `submitAsync`.
    SubmitAsync,
    /// 18: `fenceWait`.
    FenceWait,
    /// 19: `gpuReset`.
    GpuReset,
    /// 20: `vaBind`.
    VaBind,
    /// 21: `execSegments`.
    ExecSegments,
    /// 22: `memAlloc`.
    MemAlloc,
    /// 23: `memFree`.
    MemFree,
    /// 24: `vaBindObject`.
    VaBindObject,
    /// 25: `vaUnbind`.
    VaUnbind,
    /// 26: `memInfo`.
    MemInfo,
    /// 27: `present`.
    Present,
    /// 28: `presentStop`.
    PresentStop,
    /// 29: `ceFenceWait`.
    CeFenceWait,
    /// 30: `videoOpen`.
    VideoOpen,
    /// 31: `engineFenceWait`.
    EngineFenceWait,
    /// 32: `accelGo`.
    AccelGo,
    /// 33: `userMemBind`.
    UserMemBind,
    /// 34: `setMode`.
    SetMode,
    /// 35: `cursorTest`.
    CursorTest,
    /// 36: `grStateOwner`.
    GrStateOwner,
    /// 37: the pre-table generation query.
    GenerationStatus,
    /// 38: `memAdopt`.
    MemAdopt,
    /// 39: `diagnosticChannelKick`.
    DiagnosticChannelKick,
    /// 40: `clientChannel`.
    ClientChannel,
    /// 41: `diagnosticVramReserve`.
    DiagnosticVramReserve,
    /// 42: `nativeRuntime615`.
    NativeRuntime615,
    /// 43: `nativeCompute615`.
    NativeCompute615,
    /// 44: `nativeIsolation615`.
    NativeIsolation615,
    /// 45: `nativeClient615`.
    NativeClient615,
    /// 46: `nativeClientDispatch615`.
    NativeClientDispatch615,
    /// 47: `nativeClientMemory615`.
    NativeClientMemory615,
    /// 48: `nativeClientSubmit615`.
    NativeClientSubmit615,
    /// 49: `nativeDisplay615`.
    NativeDisplay615,
    /// 50: `nativeDiag615`.
    NativeDiag615,
}

impl Dispatch {
    /// Number of registered selectors.
    pub const COUNT: usize = SELECTOR_COUNT;

    /// Every variant in selector order.
    pub const ALL: [Dispatch; SELECTOR_COUNT] = [
        Dispatch::Commit,
        Dispatch::Boot,
        Dispatch::Status,
        Dispatch::SetFlags,
        Dispatch::Flip,
        Dispatch::SubmitGr,
        Dispatch::SubmitCe,
        Dispatch::Ping,
        Dispatch::Peek,
        Dispatch::Poke,
        Dispatch::Rpc,
        Dispatch::Vram,
        Dispatch::Core,
        Dispatch::Gsplog,
        Dispatch::Modeset,
        Dispatch::Srcycle,
        Dispatch::ModesetLight,
        Dispatch::SubmitAsync,
        Dispatch::FenceWait,
        Dispatch::GpuReset,
        Dispatch::VaBind,
        Dispatch::ExecSegments,
        Dispatch::MemAlloc,
        Dispatch::MemFree,
        Dispatch::VaBindObject,
        Dispatch::VaUnbind,
        Dispatch::MemInfo,
        Dispatch::Present,
        Dispatch::PresentStop,
        Dispatch::CeFenceWait,
        Dispatch::VideoOpen,
        Dispatch::EngineFenceWait,
        Dispatch::AccelGo,
        Dispatch::UserMemBind,
        Dispatch::SetMode,
        Dispatch::CursorTest,
        Dispatch::GrStateOwner,
        Dispatch::GenerationStatus,
        Dispatch::MemAdopt,
        Dispatch::DiagnosticChannelKick,
        Dispatch::ClientChannel,
        Dispatch::DiagnosticVramReserve,
        Dispatch::NativeRuntime615,
        Dispatch::NativeCompute615,
        Dispatch::NativeIsolation615,
        Dispatch::NativeClient615,
        Dispatch::NativeClientDispatch615,
        Dispatch::NativeClientMemory615,
        Dispatch::NativeClientSubmit615,
        Dispatch::NativeDisplay615,
        Dispatch::NativeDiag615,
    ];

    /// The selector number this variant is registered at.
    pub const fn selector(self) -> u32 {
        match self {
            Dispatch::Commit => 0,
            Dispatch::Boot => 1,
            Dispatch::Status => 2,
            Dispatch::SetFlags => 3,
            Dispatch::Flip => 4,
            Dispatch::SubmitGr => 5,
            Dispatch::SubmitCe => 6,
            Dispatch::Ping => 7,
            Dispatch::Peek => 8,
            Dispatch::Poke => 9,
            Dispatch::Rpc => 10,
            Dispatch::Vram => 11,
            Dispatch::Core => 12,
            Dispatch::Gsplog => 13,
            Dispatch::Modeset => 14,
            Dispatch::Srcycle => 15,
            Dispatch::ModesetLight => 16,
            Dispatch::SubmitAsync => 17,
            Dispatch::FenceWait => 18,
            Dispatch::GpuReset => 19,
            Dispatch::VaBind => 20,
            Dispatch::ExecSegments => 21,
            Dispatch::MemAlloc => 22,
            Dispatch::MemFree => 23,
            Dispatch::VaBindObject => 24,
            Dispatch::VaUnbind => 25,
            Dispatch::MemInfo => 26,
            Dispatch::Present => 27,
            Dispatch::PresentStop => 28,
            Dispatch::CeFenceWait => 29,
            Dispatch::VideoOpen => 30,
            Dispatch::EngineFenceWait => 31,
            Dispatch::AccelGo => 32,
            Dispatch::UserMemBind => 33,
            Dispatch::SetMode => 34,
            Dispatch::CursorTest => 35,
            Dispatch::GrStateOwner => 36,
            Dispatch::GenerationStatus => 37,
            Dispatch::MemAdopt => 38,
            Dispatch::DiagnosticChannelKick => 39,
            Dispatch::ClientChannel => 40,
            Dispatch::DiagnosticVramReserve => 41,
            Dispatch::NativeRuntime615 => 42,
            Dispatch::NativeCompute615 => 43,
            Dispatch::NativeIsolation615 => 44,
            Dispatch::NativeClient615 => 45,
            Dispatch::NativeClientDispatch615 => 46,
            Dispatch::NativeClientMemory615 => 47,
            Dispatch::NativeClientSubmit615 => 48,
            Dispatch::NativeDisplay615 => 49,
            Dispatch::NativeDiag615 => 50,
        }
    }

    /// The C++ function the selector dispatches to.
    pub const fn handler(self) -> Handler {
        match self {
            Dispatch::Commit => Handler::Commit,
            Dispatch::Boot => Handler::Boot,
            Dispatch::Status => Handler::Status,
            Dispatch::SetFlags => Handler::SetFlags,
            Dispatch::Flip => Handler::Flip,
            Dispatch::SubmitGr | Dispatch::SubmitCe => Handler::Submit,
            Dispatch::Ping => Handler::Ping,
            Dispatch::Peek => Handler::Peek,
            Dispatch::Poke => Handler::Poke,
            Dispatch::Rpc => Handler::Rpc,
            Dispatch::Vram => Handler::Vram,
            Dispatch::Core => Handler::Core,
            Dispatch::Gsplog => Handler::Gsplog,
            Dispatch::Modeset => Handler::Modeset,
            Dispatch::Srcycle => Handler::Srcycle,
            Dispatch::ModesetLight => Handler::ModesetLight,
            Dispatch::SubmitAsync => Handler::SubmitAsync,
            Dispatch::FenceWait => Handler::FenceWait,
            Dispatch::GpuReset => Handler::GpuReset,
            Dispatch::VaBind => Handler::VaBind,
            Dispatch::ExecSegments => Handler::ExecSegments,
            Dispatch::MemAlloc => Handler::MemAlloc,
            Dispatch::MemFree => Handler::MemFree,
            Dispatch::VaBindObject => Handler::VaBindObject,
            Dispatch::VaUnbind => Handler::VaUnbind,
            Dispatch::MemInfo => Handler::MemInfo,
            Dispatch::Present => Handler::Present,
            Dispatch::PresentStop => Handler::PresentStop,
            Dispatch::CeFenceWait => Handler::CeFenceWait,
            Dispatch::VideoOpen => Handler::VideoOpen,
            Dispatch::EngineFenceWait => Handler::EngineFenceWait,
            Dispatch::AccelGo => Handler::AccelGo,
            Dispatch::UserMemBind => Handler::UserMemBind,
            Dispatch::SetMode => Handler::SetMode,
            Dispatch::CursorTest => Handler::CursorTest,
            Dispatch::GrStateOwner => Handler::GrStateOwner,
            Dispatch::GenerationStatus => Handler::GenerationStatus,
            Dispatch::MemAdopt => Handler::MemAdopt,
            Dispatch::DiagnosticChannelKick => Handler::DiagnosticChannelKick,
            Dispatch::ClientChannel => Handler::ClientChannel,
            Dispatch::DiagnosticVramReserve => Handler::DiagnosticVramReserve,
            Dispatch::NativeRuntime615 => Handler::NativeRuntime615,
            Dispatch::NativeCompute615 => Handler::NativeCompute615,
            Dispatch::NativeIsolation615 => Handler::NativeIsolation615,
            Dispatch::NativeClient615 => Handler::NativeClient615,
            Dispatch::NativeClientDispatch615 => Handler::NativeClientDispatch615,
            Dispatch::NativeClientMemory615 => Handler::NativeClientMemory615,
            Dispatch::NativeClientSubmit615 => Handler::NativeClientSubmit615,
            Dispatch::NativeDisplay615 => Handler::NativeDisplay615,
            Dispatch::NativeDiag615 => Handler::NativeDiag615,
        }
    }

    /// Look a selector up; `None` past the table.
    pub const fn from_selector(selector: u32) -> Option<Self> {
        Some(match selector {
            0 => Dispatch::Commit,
            1 => Dispatch::Boot,
            2 => Dispatch::Status,
            3 => Dispatch::SetFlags,
            4 => Dispatch::Flip,
            5 => Dispatch::SubmitGr,
            6 => Dispatch::SubmitCe,
            7 => Dispatch::Ping,
            8 => Dispatch::Peek,
            9 => Dispatch::Poke,
            10 => Dispatch::Rpc,
            11 => Dispatch::Vram,
            12 => Dispatch::Core,
            13 => Dispatch::Gsplog,
            14 => Dispatch::Modeset,
            15 => Dispatch::Srcycle,
            16 => Dispatch::ModesetLight,
            17 => Dispatch::SubmitAsync,
            18 => Dispatch::FenceWait,
            19 => Dispatch::GpuReset,
            20 => Dispatch::VaBind,
            21 => Dispatch::ExecSegments,
            22 => Dispatch::MemAlloc,
            23 => Dispatch::MemFree,
            24 => Dispatch::VaBindObject,
            25 => Dispatch::VaUnbind,
            26 => Dispatch::MemInfo,
            27 => Dispatch::Present,
            28 => Dispatch::PresentStop,
            29 => Dispatch::CeFenceWait,
            30 => Dispatch::VideoOpen,
            31 => Dispatch::EngineFenceWait,
            32 => Dispatch::AccelGo,
            33 => Dispatch::UserMemBind,
            34 => Dispatch::SetMode,
            35 => Dispatch::CursorTest,
            36 => Dispatch::GrStateOwner,
            37 => Dispatch::GenerationStatus,
            38 => Dispatch::MemAdopt,
            39 => Dispatch::DiagnosticChannelKick,
            40 => Dispatch::ClientChannel,
            41 => Dispatch::DiagnosticVramReserve,
            42 => Dispatch::NativeRuntime615,
            43 => Dispatch::NativeCompute615,
            44 => Dispatch::NativeIsolation615,
            45 => Dispatch::NativeClient615,
            46 => Dispatch::NativeClientDispatch615,
            47 => Dispatch::NativeClientMemory615,
            48 => Dispatch::NativeClientSubmit615,
            49 => Dispatch::NativeDisplay615,
            50 => Dispatch::NativeDiag615,
            _ => return None,
        })
    }
}

impl Entry {
    /// C++ function this selector dispatches to.
    pub const fn handler(&self) -> Handler {
        self.dispatch.handler()
    }
}

const A: Access = Access::Administrator;
const N: Access = Access::Normal;
const X0: Count = Count::Exact(0);
const X1: Count = Count::Exact(1);
const X2: Count = Count::Exact(2);
const X3: Count = Count::Exact(3);
const X6: Count = Count::Exact(6);
const X10: Count = Count::Exact(10);
const V: Count = Count::Variable;
const S0: Size = Size::Exact(0);
const S8: Size = Size::Exact(8);
const S24: Size = Size::Exact(24);
const S288: Size = Size::Exact(288);
const SV: Size = Size::Variable;

/// The 51 registered selectors, in registration order.
pub const TABLE: [Entry; SELECTOR_COUNT] = [
    Entry {
        selector: 0,
        dispatch: Dispatch::Commit,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 1,
        dispatch: Dispatch::Boot,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 2,
        dispatch: Dispatch::Status,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 3,
        dispatch: Dispatch::SetFlags,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 4,
        dispatch: Dispatch::Flip,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 5,
        dispatch: Dispatch::SubmitGr,
        scalar_input: X0,
        structure_input: SV,
        scalar_output: X1,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: true,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 6,
        dispatch: Dispatch::SubmitCe,
        scalar_input: X0,
        structure_input: SV,
        scalar_output: X1,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: true,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 7,
        dispatch: Dispatch::Ping,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X2,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 8,
        dispatch: Dispatch::Peek,
        scalar_input: X2,
        structure_input: S0,
        scalar_output: X0,
        structure_output: SV,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 9,
        dispatch: Dispatch::Poke,
        scalar_input: X2,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 10,
        dispatch: Dispatch::Rpc,
        scalar_input: X0,
        structure_input: SV,
        scalar_output: X0,
        structure_output: SV,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: true,
        handler_generation_recheck: true,
    },
    Entry {
        selector: 11,
        dispatch: Dispatch::Vram,
        scalar_input: X3,
        structure_input: SV,
        scalar_output: X0,
        structure_output: SV,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 12,
        dispatch: Dispatch::Core,
        scalar_input: X0,
        structure_input: SV,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 13,
        dispatch: Dispatch::Gsplog,
        scalar_input: X2,
        structure_input: S0,
        scalar_output: X0,
        structure_output: SV,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 14,
        dispatch: Dispatch::Modeset,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X1,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 15,
        dispatch: Dispatch::Srcycle,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 16,
        dispatch: Dispatch::ModesetLight,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X1,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 17,
        dispatch: Dispatch::SubmitAsync,
        scalar_input: X0,
        structure_input: SV,
        scalar_output: X1,
        structure_output: S0,
        access: A,
        generation_gate: true,
        auto_channel: true,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 18,
        dispatch: Dispatch::FenceWait,
        scalar_input: X2,
        structure_input: S0,
        scalar_output: X1,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 19,
        dispatch: Dispatch::GpuReset,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 20,
        dispatch: Dispatch::VaBind,
        scalar_input: Count::Exact(4),
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 21,
        dispatch: Dispatch::ExecSegments,
        scalar_input: X1,
        structure_input: SV,
        scalar_output: X1,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: true,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 22,
        dispatch: Dispatch::MemAlloc,
        scalar_input: X2,
        structure_input: S0,
        scalar_output: X2,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: true,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 23,
        dispatch: Dispatch::MemFree,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: N,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 24,
        dispatch: Dispatch::VaBindObject,
        scalar_input: V,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 25,
        dispatch: Dispatch::VaUnbind,
        scalar_input: X2,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 26,
        dispatch: Dispatch::MemInfo,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X3,
        structure_output: S0,
        access: N,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 27,
        dispatch: Dispatch::Present,
        scalar_input: X6,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 28,
        dispatch: Dispatch::PresentStop,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 29,
        dispatch: Dispatch::CeFenceWait,
        scalar_input: X2,
        structure_input: S0,
        scalar_output: X1,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 30,
        dispatch: Dispatch::VideoOpen,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X2,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 31,
        dispatch: Dispatch::EngineFenceWait,
        scalar_input: X3,
        structure_input: S0,
        scalar_output: X1,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 32,
        dispatch: Dispatch::AccelGo,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 33,
        dispatch: Dispatch::UserMemBind,
        scalar_input: Count::Exact(4),
        structure_input: S0,
        scalar_output: X1,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 34,
        dispatch: Dispatch::SetMode,
        scalar_input: X10,
        structure_input: S0,
        scalar_output: X1,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 35,
        dispatch: Dispatch::CursorTest,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 36,
        dispatch: Dispatch::GrStateOwner,
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X1,
        structure_output: S0,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 37,
        dispatch: Dispatch::GenerationStatus,
        // The C++ row is `{nullptr, 0, 0, 0, 0}`: selector 37 is answered
        // before the table, so these counts are never used. The real contract
        // (no scalar input, no structure input, exactly one scalar output) is
        // enforced in `gate::ClientState::evaluate_generation_query`.
        scalar_input: X0,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: N,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: true,
    },
    Entry {
        selector: 38,
        dispatch: Dispatch::MemAdopt,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X2,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 39,
        dispatch: Dispatch::DiagnosticChannelKick,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X0,
        structure_output: S0,
        access: A,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 40,
        dispatch: Dispatch::ClientChannel,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X1,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 41,
        dispatch: Dispatch::DiagnosticVramReserve,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X3,
        structure_output: S0,
        access: A,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: true,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 42,
        dispatch: Dispatch::NativeRuntime615,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X3,
        structure_output: S0,
        access: A,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: true,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 43,
        dispatch: Dispatch::NativeCompute615,
        scalar_input: X0,
        structure_input: SV,
        scalar_output: X0,
        structure_output: S288,
        access: A,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: true,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 44,
        dispatch: Dispatch::NativeIsolation615,
        scalar_input: X1,
        structure_input: S0,
        scalar_output: X3,
        structure_output: S0,
        access: A,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: true,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 45,
        dispatch: Dispatch::NativeClient615,
        scalar_input: V,
        structure_input: S0,
        scalar_output: X3,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 46,
        dispatch: Dispatch::NativeClientDispatch615,
        scalar_input: X0,
        structure_input: SV,
        scalar_output: X3,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 47,
        dispatch: Dispatch::NativeClientMemory615,
        scalar_input: V,
        structure_input: S0,
        scalar_output: X3,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 48,
        dispatch: Dispatch::NativeClientSubmit615,
        scalar_input: V,
        structure_input: S0,
        scalar_output: X3,
        structure_output: S0,
        access: N,
        generation_gate: true,
        auto_channel: false,
        handler_admin_recheck: false,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 49,
        dispatch: Dispatch::NativeDisplay615,
        scalar_input: X0,
        structure_input: SV,
        scalar_output: X0,
        structure_output: SV,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: true,
        handler_generation_recheck: false,
    },
    Entry {
        selector: 50,
        dispatch: Dispatch::NativeDiag615,
        scalar_input: X0,
        structure_input: S8,
        scalar_output: X0,
        structure_output: S24,
        access: A,
        generation_gate: false,
        auto_channel: false,
        handler_admin_recheck: true,
        handler_generation_recheck: false,
    },
];

/// Selectors a non-administrator may call: the allowlist at lines 460-463 plus
/// 37, which is answered before the admin check.
pub const NON_ADMIN_ALLOWED: [u32; 18] = [
    18, 21, 22, 23, 24, 25, 26, 29, 30, 31, 33, 37, 38, 40, 45, 46, 47, 48,
];

/// The literal `case` list of the `if (!admin_)` block (lines 460-462).
///
/// Selector 37 is not in it because it returns from the special path at lines
/// 395-402 before the gate is reached.
pub const ADMIN_ALLOWLIST_CASES: [u32; 17] = [
    18, 21, 22, 23, 24, 25, 26, 29, 30, 31, 33, 38, 40, 45, 46, 47, 48,
];

/// Selectors that run the reset-generation gate before dispatch.
pub const GENERATION_GATED: [u32; 23] = [
    17, 18, 20, 21, 22, 24, 25, 27, 29, 30, 31, 33, 38, 39, 40, 41, 42, 43, 44, 45, 46, 47, 48,
];

/// Selectors that may open the client's own GR channel first.
pub const AUTO_CHANNEL: [u32; 5] = [5, 6, 17, 21, 22];

/// Table row for `selector`, or `None` when userspace asked for a selector the
/// client never registered (`kIOReturnUnsupported`).
pub fn lookup(selector: u32) -> Option<Entry> {
    TABLE
        .get(selector as usize)
        .copied()
        .filter(|entry| entry.selector == selector)
}

/// `true` when `selector` is in [`NON_ADMIN_ALLOWED`].
pub fn is_non_admin_allowed(selector: u32) -> bool {
    NON_ADMIN_ALLOWED.contains(&selector)
}
