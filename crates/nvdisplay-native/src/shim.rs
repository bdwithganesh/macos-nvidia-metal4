//! The two hardware boundaries, as traits.
//!
//! The real shim is the unwritten kext-side C++/Rust glue:
//!
//! * [`FramebufferHost`] covers the `IOFramebuffer`/`IOGraphicsFamily` calls
//!   NVDisplay makes: `getConsoleInfo`, `getDeviceMemoryWithRegister(BAR1)`,
//!   the `/options` NVRAM dictionary, `setProperty`, the connect interrupt and
//!   `handleEvent`.
//! * [`GspPlatform`] covers `IOService::callPlatformFunction` on NVGspControl:
//!   `nvgsp-hotplug-register`, `nvgsp-cursor-*`, `nvgsp-dpms`,
//!   `nvgsp-gamma-set`, `nvgsp-gamma-status`, `nvgsp-set-mode` and
//!   `nvgsp-scaled-mode`. The argument mapping is listed per method.
//!
//! Nothing here is implemented for the real kernel; the caches below exist only
//! for unit tests.

use crate::PropValue;
use crate::Range;
use crate::Return;
use crate::gamma::{GammaStatus, TABLE_ENTRIES};

/// What `nvgsp-cursor-image` reported after its 2 ms settle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorSubmit {
    /// The platform-function result (`kIOReturn...`).
    pub result: Return,
    /// `coreException()` was true after the submit.
    pub exception: bool,
}

/// `PE_Video` console geometry (`getConsoleInfo`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConsoleInfo {
    /// `v_baseAddr` including its flag bits.
    pub base: u64,
    /// `v_width`.
    pub width: u32,
    /// `v_height`.
    pub height: u32,
    /// `v_rowBytes`.
    pub row_bytes: u32,
    /// `v_depth` (bits per pixel).
    pub depth: u32,
}

/// An `IOFramebuffer::handleEvent` notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramebufferEvent {
    /// `kIOFBNotifyWillPowerOff`.
    WillPowerOff,
    /// `kIOFBNotifyDidPowerOff`.
    DidPowerOff,
    /// `kIOFBNotifyWillPowerOn`.
    WillPowerOn,
    /// `kIOFBNotifyDidPowerOn`.
    DidPowerOn,
    /// `kIOFBNotifyWillSleep`.
    WillSleep,
    /// `kIOFBNotifyDidWake`.
    DidWake,
}

/// The `IOFramebuffer`/IOKit side of NVDisplay.
pub trait FramebufferHost {
    /// `getConsoleInfo` (the GOP's linear surface).
    fn console_info(&mut self) -> Option<ConsoleInfo>;
    /// `getDeviceMemoryWithRegister(kIOPCIConfigBaseAddress1)`.
    fn bar1(&mut self) -> Option<Range>;
    /// `NVGspControl-bar1-phys`/`-bytes`: BAR1 as the kext re-pointed it.
    fn gsp_bar1(&mut self) -> Option<Range>;
    /// `/options` property read; returns the used length.
    fn nvram_get(&mut self, key: &str, out: &mut [u8]) -> Option<usize>;
    /// `/options` property removal (`removeProperty`).
    fn nvram_remove(&mut self, key: &str) -> bool;
    /// `setProperty`.
    fn set_property(&mut self, key: &str, value: PropValue<'_>);
    /// `registerForInterruptType(kIOFBConnectInterruptType, ...)`.
    fn connect_interrupt_register(&mut self, registered: bool) -> bool;
    /// Call the registered connect interrupt.
    fn raise_connect_interrupt(&mut self);
    /// `IOFramebuffer::handleEvent`.
    fn handle_event(&mut self, event: FramebufferEvent);
    /// `IOSleep`.
    fn sleep_ms(&mut self, ms: u32);
}

/// `IOService::callPlatformFunction` on NVGspControl.
///
/// Implementations must not block on a lock held by the display core. The
/// cursor image call includes the driver's 2 ms settle and
/// `coreException()` check; the gamma set includes the read/compare/upload/
/// readback sequence and its diagnostics.
pub trait GspPlatform {
    /// `"nvgsp-hotplug-register"`, `p1 = HotplugFn`, `p2 = ref`.
    fn hotplug_register(&mut self) -> Return;
    /// `"nvgsp-cursor-probe"` (`displayCursor615` op 0).
    fn cursor_probe(&mut self) -> Return;
    /// `"nvgsp-cursor-image"`, `p1 = 256x256 ARGB`, `p2 = w | h << 16`.
    fn cursor_image(&mut self, image: &[u32], size: u32) -> CursorSubmit;
    /// `"nvgsp-cursor-move"`, `p1 = x`, `p2 = y`.
    fn cursor_move(&mut self, x: i32, y: i32) -> Return;
    /// `"nvgsp-cursor-show"`, `p1 != 0` shows.
    fn cursor_show(&mut self, visible: bool) -> Return;
    /// `"nvgsp-dpms"`, `p1 != 0` = D0, null = D3.
    fn dpms(&mut self, on: bool) -> Return;
    /// `"nvgsp-gamma-set"`, `p1 = 3 x 1024 UNORM16`, `p2 = 1024`.
    fn gamma_set(&mut self, planes: &[[u16; TABLE_ENTRIES]; 3]) -> Return;
    /// `"nvgsp-gamma-status"`, `p1 = UInt32[2] {verified, mismatch}`.
    fn gamma_status(&mut self) -> Option<GammaStatus>;
    /// `"nvgsp-set-mode"`, `p1 = UInt32[10]`, `p2 = UInt32 *code`.
    fn set_mode(&mut self, timing: [u32; 10]) -> Result<u32, Return>;
    /// `"nvgsp-scaled-mode"`, `p1 = UInt32[2] {width, height}`.
    fn scaled_mode(&mut self, width: u32, height: u32) -> Return;
    /// `setProperty` on the NVGspControl service (diagnostics only).
    fn set_property(&mut self, key: &str, value: PropValue<'_>);
}

#[cfg(test)]
pub mod mock {
    //! Recording mocks for the two traits.

    use super::*;
    use crate::gamma::{self, GammaLut, GammaStats, GammaStore, GammaTable, LUT_WORDS};
    use std::collections::BTreeMap;
    use std::string::{String, ToString};
    use std::vec::Vec;

    /// Owned copy of [`PropValue`] for the call logs.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum OwnedProp {
        /// Boolean.
        Bool(bool),
        /// 32-bit number.
        U32(u32),
        /// 64-bit number.
        U64(u64),
        /// Bytes.
        Bytes(Vec<u8>),
        /// String.
        Str(String),
    }

    impl From<PropValue<'_>> for OwnedProp {
        fn from(v: PropValue<'_>) -> Self {
            match v {
                PropValue::Bool(b) => OwnedProp::Bool(b),
                PropValue::U32(n) => OwnedProp::U32(n),
                PropValue::U64(n) => OwnedProp::U64(n),
                PropValue::Bytes(b) => OwnedProp::Bytes(b.to_vec()),
                PropValue::Str(s) => OwnedProp::Str(s.to_string()),
            }
        }
    }

    /// In-memory LUT surface with fault injection.
    #[derive(Clone, Debug)]
    pub struct MockGammaStore {
        /// Backing words.
        pub words: [u32; LUT_WORDS],
        /// Fail reads.
        pub read_fail: bool,
        /// Fail writes.
        pub write_fail: bool,
        /// XOR this mask into this dword after a write.
        pub corrupt: Option<(usize, u32)>,
        /// Successful writes.
        pub writes: u32,
    }

    impl Default for MockGammaStore {
        fn default() -> Self {
            Self {
                words: [0; LUT_WORDS],
                read_fail: false,
                write_fail: false,
                corrupt: None,
                writes: 0,
            }
        }
    }

    impl GammaStore for MockGammaStore {
        fn read_lut(&mut self, out: &mut [u32; LUT_WORDS]) -> Return {
            if self.read_fail {
                return Return::NotReady;
            }
            *out = self.words;
            Return::Success
        }

        fn write_lut(&mut self, lut: &[u32; LUT_WORDS]) -> Return {
            if self.write_fail {
                return Return::IoError;
            }
            self.writes += 1;
            self.words = *lut;
            if let Some((i, mask)) = self.corrupt {
                self.words[i] ^= mask;
            }
            Return::Success
        }
    }

    /// A recording `GspPlatform`.
    #[derive(Clone, Debug)]
    pub struct MockGsp {
        /// `nvgsp-hotplug-register` result.
        pub hotplug_register: Return,
        /// `nvgsp-cursor-probe` result.
        pub cursor_probe: Return,
        /// `nvgsp-cursor-image` result.
        pub cursor_image_result: Return,
        /// `nvgsp-cursor-image` core exception.
        pub cursor_exception: bool,
        /// `nvgsp-cursor-move` result.
        pub cursor_move_result: Return,
        /// `nvgsp-cursor-show` result.
        pub cursor_show_result: Return,
        /// Override `gamma_set` instead of programming the mock store.
        pub gamma_set_result: Option<Return>,
        /// Override the status reply; `Some(None)` means the call failed.
        pub gamma_status_override: Option<Option<GammaStatus>>,
        /// The mock LUT surface.
        pub gamma_store: MockGammaStore,
        /// `gammaSet` diagnostics.
        pub gamma_stats: GammaStats,
        /// `nvgsp-set-mode` reply (code or error).
        pub set_mode_result: Result<u32, Return>,
        /// `nvgsp-scaled-mode` reply.
        pub scaled_mode_result: Return,
        /// Probe calls.
        pub probe_calls: u32,
        /// Image calls.
        pub image_calls: u32,
        /// Show calls, in order.
        pub shows: Vec<bool>,
        /// Move calls, in order.
        pub moves: Vec<(i32, i32)>,
        /// Hotplug registrations.
        pub hotplug_calls: u32,
        /// Set-mode timings, in order.
        pub set_modes: Vec<[u32; 10]>,
        /// Scaled-mode requests, in order.
        pub scaled_modes: Vec<(u32, u32)>,
        /// DPMS requests, in order.
        pub dpms_calls: Vec<bool>,
        /// Properties written, in order.
        pub props: Vec<(String, OwnedProp)>,
    }

    impl Default for MockGsp {
        fn default() -> Self {
            Self {
                hotplug_register: Return::Success,
                cursor_probe: Return::Success,
                cursor_image_result: Return::Success,
                cursor_exception: false,
                cursor_move_result: Return::Success,
                cursor_show_result: Return::Success,
                gamma_set_result: None,
                gamma_status_override: None,
                gamma_store: MockGammaStore::default(),
                gamma_stats: GammaStats::default(),
                set_mode_result: Ok(0),
                scaled_mode_result: Return::Success,
                probe_calls: 0,
                image_calls: 0,
                shows: Vec::new(),
                moves: Vec::new(),
                hotplug_calls: 0,
                set_modes: Vec::new(),
                scaled_modes: Vec::new(),
                dpms_calls: Vec::new(),
                props: Vec::new(),
            }
        }
    }

    impl MockGsp {
        /// The property value last written for `key`.
        pub fn prop(&self, key: &str) -> Option<&OwnedProp> {
            self.props
                .iter()
                .rev()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v)
        }
    }

    impl GspPlatform for MockGsp {
        fn hotplug_register(&mut self) -> Return {
            self.hotplug_calls += 1;
            self.hotplug_register
        }

        fn cursor_probe(&mut self) -> Return {
            self.probe_calls += 1;
            self.cursor_probe
        }

        fn cursor_image(&mut self, _image: &[u32], _size: u32) -> CursorSubmit {
            self.image_calls += 1;
            CursorSubmit {
                result: self.cursor_image_result,
                exception: self.cursor_exception,
            }
        }

        fn cursor_move(&mut self, x: i32, y: i32) -> Return {
            self.moves.push((x, y));
            self.cursor_move_result
        }

        fn cursor_show(&mut self, visible: bool) -> Return {
            self.shows.push(visible);
            self.cursor_show_result
        }

        fn dpms(&mut self, on: bool) -> Return {
            self.dpms_calls.push(on);
            Return::Success
        }

        fn gamma_set(&mut self, planes: &[[u16; TABLE_ENTRIES]; 3]) -> Return {
            if let Some(r) = self.gamma_set_result {
                return r;
            }
            let table = GammaTable {
                planes: *planes,
                identity: false,
            };
            gamma::program(&mut self.gamma_store, &table, &mut self.gamma_stats)
        }

        fn gamma_status(&mut self) -> Option<GammaStatus> {
            if let Some(override_value) = self.gamma_status_override {
                return override_value;
            }
            Some(GammaStatus {
                verified: self.gamma_stats.last_verified,
                mismatch: self.gamma_stats.last_mismatch,
            })
        }

        fn set_mode(&mut self, timing: [u32; 10]) -> Result<u32, Return> {
            self.set_modes.push(timing);
            self.set_mode_result
        }

        fn scaled_mode(&mut self, width: u32, height: u32) -> Return {
            self.scaled_modes.push((width, height));
            self.scaled_mode_result
        }

        fn set_property(&mut self, key: &str, value: PropValue<'_>) {
            self.props.push((key.to_string(), value.into()));
        }
    }

    /// The LUT the mock GSP currently holds (for assertions).
    impl MockGsp {
        /// Current LUT.
        pub fn lut(&self) -> GammaLut {
            GammaLut {
                words: self.gamma_store.words,
            }
        }
    }

    /// A recording `FramebufferHost`.
    #[derive(Clone, Debug, Default)]
    pub struct MockHost {
        /// Console geometry.
        pub console: Option<ConsoleInfo>,
        /// PCI BAR1.
        pub bar1: Option<Range>,
        /// NVGspControl's re-pointed BAR1.
        pub gsp_bar1: Option<Range>,
        /// `/options` properties.
        pub nvram: BTreeMap<String, Vec<u8>>,
        /// Keys removed through `nvram_remove`.
        pub removed: Vec<String>,
        /// Properties written.
        pub props: Vec<(String, OwnedProp)>,
        /// Connect interrupt registered.
        pub connect_registered: bool,
        /// Connect interrupts raised.
        pub connect_raised: u32,
        /// Events delivered.
        pub events: Vec<FramebufferEvent>,
        /// Sleeps requested.
        pub sleeps: Vec<u32>,
    }

    impl MockHost {
        /// The last property written for `key`.
        pub fn prop(&self, key: &str) -> Option<&OwnedProp> {
            self.props
                .iter()
                .rev()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v)
        }
    }

    impl FramebufferHost for MockHost {
        fn console_info(&mut self) -> Option<ConsoleInfo> {
            self.console
        }

        fn bar1(&mut self) -> Option<Range> {
            self.bar1
        }

        fn gsp_bar1(&mut self) -> Option<Range> {
            self.gsp_bar1
        }

        fn nvram_get(&mut self, key: &str, out: &mut [u8]) -> Option<usize> {
            let value = self.nvram.get(key)?;
            let n = value.len().min(out.len());
            out[..n].copy_from_slice(&value[..n]);
            Some(n)
        }

        fn nvram_remove(&mut self, key: &str) -> bool {
            self.removed.push(key.to_string());
            self.nvram.remove(key).is_some()
        }

        fn set_property(&mut self, key: &str, value: PropValue<'_>) {
            self.props.push((key.to_string(), value.into()));
        }

        fn connect_interrupt_register(&mut self, registered: bool) -> bool {
            self.connect_registered = registered;
            registered
        }

        fn raise_connect_interrupt(&mut self) {
            self.connect_raised += 1;
        }

        fn handle_event(&mut self, event: FramebufferEvent) {
            self.events.push(event);
        }

        fn sleep_ms(&mut self, ms: u32) {
            self.sleeps.push(ms);
        }
    }
}
