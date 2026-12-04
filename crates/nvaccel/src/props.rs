//! Property keys, values and their exact types.
//!
//! Every string `NVAccelerator.cpp` uses as a property key, NVRAM key, platform
//! function name, resource name, personality key or service class is listed here
//! with its disposition, so the port cannot silently drop one. The completeness
//! test at the bottom asserts that [`SOURCE_KEYS`] (hand-extracted from the file)
//! and [`KEYS`] describe the same set, and `tests/source_keys.rs` re-extracts the
//! keys from the C++ file when it is present.

use crate::ports::Property;

/// Type of a published value, mirroring the `setProperty` overload used.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PropType {
    /// `OSBoolean`.
    Bool,
    /// `OSNumber` with a 32-bit width.
    U32,
    /// `OSNumber` with a 64-bit width.
    U64,
    /// `OSData`.
    Data,
    /// C string.
    Text,
    /// `OSDictionary`.
    Dict,
    /// `void (*)(void)` platform-function pointer.
    Func,
    /// Name of a service class, resource or registry path (not a property).
    Opaque,
}

/// Where the key lives.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyKind {
    /// `IOService` property.
    Property,
    /// `/options` NVRAM entry (read as `OSData`).
    Nvram,
    /// `IOService::callPlatformFunction` name.
    PlatformCall,
    /// `IOService::publishResource` / resource lookup name.
    Resource,
    /// `IOService::serviceMatching` / `metaCast` class name.
    ServiceClass,
    /// Personality dictionary key (`NVAcceleratorPCIID`, `NVAcceleratorProperties`).
    Personality,
}

/// Ported, consumed, or knowingly left to the shim.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Disposition {
    /// This crate acts on it through [`crate::ports::AcceleratorPort`] - written
    /// with `publish`, or removed with `remove` in the case of
    /// `IOCFPlugInTypes`.
    Published,
    /// Ported logic reads it.
    Consumed,
    /// Key identified, transfer of the value not ported here.
    Deferred(&'static str),
}

/// One row of the table.
#[derive(Clone, Copy, Debug)]
pub struct KeyDef {
    /// Exact key string.
    pub key: &'static str,
    /// Where it lives.
    pub kind: KeyKind,
    /// Value type.
    pub ty: PropType,
    /// Disposition.
    pub disposition: Disposition,
}

const fn k(key: &'static str, kind: KeyKind, ty: PropType, disposition: Disposition) -> KeyDef {
    KeyDef {
        key,
        kind,
        ty,
        disposition,
    }
}

// ---------------------------------------------------------------- flip keys
/// `NVAccelerator-flip-copies-foreign`
pub const FLIP_COPIES_FOREIGN: &str = "NVAccelerator-flip-copies-foreign";
/// `NVAccelerator-flip-submits`
pub const FLIP_SUBMITS: &str = "NVAccelerator-flip-submits";
/// `NVAccelerator-flip-copies`
pub const FLIP_COPIES: &str = "NVAccelerator-flip-copies";
/// `NVAccelerator-flip-skipped`
pub const FLIP_SKIPPED: &str = "NVAccelerator-flip-skipped";
/// `NVAccelerator-flip-render-waits`
pub const FLIP_RENDER_WAITS: &str = "NVAccelerator-flip-render-waits";
/// `NVAccelerator-flip-async`
pub const FLIP_ASYNC: &str = "NVAccelerator-flip-async";
/// `NVAccelerator-flip-ce`
pub const FLIP_CE: &str = "NVAccelerator-flip-ce";
/// `NVAccelerator-flip-ce-fails`
pub const FLIP_CE_FAILS: &str = "NVAccelerator-flip-ce-fails";
/// `NVAccelerator-flip-ce-retry-at`
pub const FLIP_CE_RETRY_AT: &str = "NVAccelerator-flip-ce-retry-at";
/// `NVAccelerator-flip-ce-last-err`
pub const FLIP_CE_LAST_ERR: &str = "NVAccelerator-flip-ce-last-err";
/// `NVAccelerator-flip-apbus`
pub const FLIP_APBUS: &str = "NVAccelerator-flip-apbus";
/// `NVAccelerator-flip-fb-rowbytes`
pub const FLIP_FB_ROWBYTES: &str = "NVAccelerator-flip-fb-rowbytes";
/// `NVAccelerator-flip-fb-widthbytes`
pub const FLIP_FB_WIDTHBYTES: &str = "NVAccelerator-flip-fb-widthbytes";
/// `NVAccelerator-flip-fb-height`
pub const FLIP_FB_HEIGHT: &str = "NVAccelerator-flip-fb-height";
/// `NVAccelerator-flip-empty`
pub const FLIP_EMPTY: &str = "NVAccelerator-flip-empty";
/// `NVAccelerator-gamma-sets`
pub const GAMMA_SETS: &str = "NVAccelerator-gamma-sets";
/// `NVAccelerator-gamma-fails`
pub const GAMMA_FAILS: &str = "NVAccelerator-gamma-fails";
/// `NVAccelerator-gamma-last`
pub const GAMMA_LAST: &str = "NVAccelerator-gamma-last";
/// `NVAccelerator-color-other`
pub const COLOR_OTHER: &str = "NVAccelerator-color-other";
/// `NVAccelerator-flip-submit-avg-ns`
pub const FLIP_SUBMIT_AVG_NS: &str = "NVAccelerator-flip-submit-avg-ns";
/// `NVAccelerator-flip-submit-max-ns`
pub const FLIP_SUBMIT_MAX_NS: &str = "NVAccelerator-flip-submit-max-ns";
/// `NVAccelerator-flip-interval-avg-ns`
pub const FLIP_INTERVAL_AVG_NS: &str = "NVAccelerator-flip-interval-avg-ns";
/// `NVAccelerator-flip-interval-max-ns`
pub const FLIP_INTERVAL_MAX_NS: &str = "NVAccelerator-flip-interval-max-ns";
/// `NVAccelerator-flip-late20`
pub const FLIP_LATE20: &str = "NVAccelerator-flip-late20";
/// `NVAccelerator-flip-late33`
pub const FLIP_LATE33: &str = "NVAccelerator-flip-late33";
/// `NVAccelerator-flip-latency-avg-ns`
pub const FLIP_LATENCY_AVG_NS: &str = "NVAccelerator-flip-latency-avg-ns";
/// `NVAccelerator-flip-latency-max-ns`
pub const FLIP_LATENCY_MAX_NS: &str = "NVAccelerator-flip-latency-max-ns";
/// `NVAccelerator-flip-vbl-waits`
pub const FLIP_VBL_WAITS: &str = "NVAccelerator-flip-vbl-waits";
/// `NVAccelerator-flip-vbl-timeouts`
pub const FLIP_VBL_TIMEOUTS: &str = "NVAccelerator-flip-vbl-timeouts";
/// `NVAccelerator-flip-intervals`
pub const FLIP_INTERVALS: &str = "NVAccelerator-flip-intervals";
/// `NVAccelerator-flip-latencies`
pub const FLIP_LATENCIES: &str = "NVAccelerator-flip-latencies";

// ---------------------------------------------------------------- other keys
/// `NVAccelerator-version`
pub const VERSION: &str = "NVAccelerator-version";
/// `NVAccelerator-enabled-at-start`
pub const ENABLED_AT_START: &str = "NVAccelerator-enabled-at-start";
/// `NVAccelerator-launcher`
pub const LAUNCHER: &str = "NVAccelerator-launcher";
/// `IOAccelDisplayPipeCapabilities`
pub const PIPE_CAPABILITIES: &str = "IOAccelDisplayPipeCapabilities";
/// `DisplayPipeSupported`
pub const DISPLAY_PIPE_SUPPORTED: &str = "DisplayPipeSupported";
/// `TransactionsSupported`
pub const TRANSACTIONS_SUPPORTED: &str = "TransactionsSupported";
/// `IOCFPlugInTypes` (removed by `start()`)
pub const CF_PLUGIN_TYPES: &str = "IOCFPlugInTypes";
/// `PerformanceStatistics`
pub const PERFORMANCE_STATISTICS: &str = "PerformanceStatistics";
/// `NVAccelerator-alive-60s`
pub const ALIVE_60S: &str = "NVAccelerator-alive-60s";
/// `NVAccelerator-native`
pub const NATIVE: &str = "NVAccelerator-native";
/// `NVAccelerator-em-missing`
pub const EM_MISSING: &str = "NVAccelerator-em-missing";
/// `NVAccelerator-em-stampbase-ptrs-count`
pub const EM_STAMPBASE: &str = "NVAccelerator-em-stampbase-ptrs-count";

// ---------------------------------------------------------------- consumed
/// `NVGspControl-gpu-vendor`
pub const GSP_GPU_VENDOR: &str = "NVGspControl-gpu-vendor";
/// `NVGspControl-gpu-device`
pub const GSP_GPU_DEVICE: &str = "NVGspControl-gpu-device";
/// `NVGspControl-display615-fb-phys`
pub const GSP_FB_PHYS: &str = "NVGspControl-display615-fb-phys";
/// `NVGspControl-display615-scanout-phys`
pub const GSP_SCANOUT_PHYS: &str = "NVGspControl-display615-scanout-phys";
/// `NVGspControl-flipcopy-native615`
pub const GSP_FLIPCOPY_NATIVE615: &str = "NVGspControl-flipcopy-native615";
/// `NVGspControl-gr-persistent`
pub const GSP_GR_PERSISTENT: &str = "NVGspControl-gr-persistent";
/// `NVGspControl-reset-busy`
pub const GSP_RESET_BUSY: &str = "NVGspControl-reset-busy";
/// `NVGspControl-sleeping`
pub const GSP_SLEEPING: &str = "NVGspControl-sleeping";
/// `NVGspControl-mem-vram-bytes`
pub const GSP_MEM_VRAM_BYTES: &str = "NVGspControl-mem-vram-bytes";
/// `NVGspControl-mem-sys-bytes`
pub const GSP_MEM_SYS_BYTES: &str = "NVGspControl-mem-sys-bytes";
/// `NVGspControl-agdc-711`
pub const GSP_AGDC_711: &str = "NVGspControl-agdc-711";
/// `NVAGDC-711-override`
pub const AGDC_OVERRIDE: &str = "NVAGDC-711-override";
/// `VRAM,totalMB`
pub const VRAM_TOTAL_MB: &str = "VRAM,totalMB";
/// `NVAcceleratorPCIID` (launcher personality)
pub const LAUNCHER_PCI_ID: &str = "NVAcceleratorPCIID";
/// `NVAcceleratorProperties` (launcher personality)
pub const LAUNCHER_PROPERTIES: &str = "NVAcceleratorProperties";

/// The complete table.
pub const KEYS: &[KeyDef] = &[
    // ---- published by flip::Presenter::publish (statsPublish)
    k(
        FLIP_COPIES_FOREIGN,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_SUBMITS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_COPIES,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_SKIPPED,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_RENDER_WAITS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_ASYNC,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_CE,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_CE_FAILS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_CE_RETRY_AT,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_CE_LAST_ERR,
        KeyKind::Property,
        PropType::U32,
        Disposition::Published,
    ),
    k(
        FLIP_APBUS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_FB_ROWBYTES,
        KeyKind::Property,
        PropType::U32,
        Disposition::Published,
    ),
    k(
        FLIP_FB_WIDTHBYTES,
        KeyKind::Property,
        PropType::U32,
        Disposition::Published,
    ),
    k(
        FLIP_FB_HEIGHT,
        KeyKind::Property,
        PropType::U32,
        Disposition::Published,
    ),
    k(
        FLIP_EMPTY,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        GAMMA_SETS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        GAMMA_FAILS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        GAMMA_LAST,
        KeyKind::Property,
        PropType::U32,
        Disposition::Published,
    ),
    k(
        COLOR_OTHER,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_SUBMIT_AVG_NS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_SUBMIT_MAX_NS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_INTERVAL_AVG_NS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_INTERVAL_MAX_NS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_LATE20,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_LATE33,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_LATENCY_AVG_NS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_LATENCY_MAX_NS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_VBL_WAITS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_VBL_TIMEOUTS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Published,
    ),
    k(
        FLIP_INTERVALS,
        KeyKind::Property,
        PropType::Data,
        Disposition::Published,
    ),
    k(
        FLIP_LATENCIES,
        KeyKind::Property,
        PropType::Data,
        Disposition::Published,
    ),
    // ---- published by gate::publish_start_properties / LauncherGate::publish
    k(
        VERSION,
        KeyKind::Property,
        PropType::Text,
        Disposition::Published,
    ),
    k(
        ENABLED_AT_START,
        KeyKind::Property,
        PropType::Bool,
        Disposition::Published,
    ),
    k(
        LAUNCHER,
        KeyKind::Property,
        PropType::Text,
        Disposition::Published,
    ),
    k(
        PIPE_CAPABILITIES,
        KeyKind::Property,
        PropType::Dict,
        Disposition::Published,
    ),
    k(
        DISPLAY_PIPE_SUPPORTED,
        KeyKind::Property,
        PropType::Bool,
        Disposition::Published,
    ),
    k(
        TRANSACTIONS_SUPPORTED,
        KeyKind::Property,
        PropType::Bool,
        Disposition::Published,
    ),
    k(
        CF_PLUGIN_TYPES,
        KeyKind::Property,
        PropType::Dict,
        Disposition::Published,
    ),
    // ---- deferred publications
    k(
        PERFORMANCE_STATISTICS,
        KeyKind::Property,
        PropType::Dict,
        Disposition::Deferred(
            "merged from the family's own dictionary every second by statCallout; the merge and \
             the 1 s timer are IOKit-side",
        ),
    ),
    k(
        "Device Utilization %",
        KeyKind::Property,
        PropType::U32,
        Disposition::Deferred("member of PerformanceStatistics"),
    ),
    k(
        "Renderer Utilization %",
        KeyKind::Property,
        PropType::U32,
        Disposition::Deferred("member of PerformanceStatistics"),
    ),
    k(
        "Tiler Utilization %",
        KeyKind::Property,
        PropType::U32,
        Disposition::Deferred("member of PerformanceStatistics"),
    ),
    k(
        "vramUsedBytes",
        KeyKind::Property,
        PropType::U64,
        Disposition::Deferred("member of PerformanceStatistics, needs NVGspControl-mem-vram-bytes"),
    ),
    k(
        "vramFreeBytes",
        KeyKind::Property,
        PropType::U64,
        Disposition::Deferred("member of PerformanceStatistics, needs VRAM,totalMB"),
    ),
    k(
        "In use system memory",
        KeyKind::Property,
        PropType::U64,
        Disposition::Deferred("member of PerformanceStatistics"),
    ),
    k(
        "Temperature(C)",
        KeyKind::Property,
        PropType::U32,
        Disposition::Deferred("member of PerformanceStatistics, fed by nvgsp-gpu-temp"),
    ),
    k(
        ALIVE_60S,
        KeyKind::Property,
        PropType::Bool,
        Disposition::Deferred(
            "the 60 s okCallout also runs probeAccelerator/requestProbe, which are family calls",
        ),
    ),
    k(
        NATIVE,
        KeyKind::Property,
        PropType::Bool,
        Disposition::Deferred("set by nativeStart; NVAccelChannel/NVGspKernelSubmit path"),
    ),
    k(
        EM_MISSING,
        KeyKind::Property,
        PropType::Bool,
        Disposition::Deferred("set from the family's event-machine pointer at +0x380"),
    ),
    k(
        EM_STAMPBASE,
        KeyKind::Property,
        PropType::Data,
        Disposition::Deferred("value is four family-internal words at +0x20/+0x28/+0x30"),
    ),
    // ---- consumed from NVGspControl
    k(
        GSP_GPU_VENDOR,
        KeyKind::Property,
        PropType::U32,
        Disposition::Consumed,
    ),
    k(
        GSP_GPU_DEVICE,
        KeyKind::Property,
        PropType::U32,
        Disposition::Consumed,
    ),
    k(
        GSP_FB_PHYS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Consumed,
    ),
    k(
        GSP_SCANOUT_PHYS,
        KeyKind::Property,
        PropType::U64,
        Disposition::Consumed,
    ),
    k(
        GSP_FLIPCOPY_NATIVE615,
        KeyKind::Property,
        PropType::U32,
        Disposition::Consumed,
    ),
    k(
        GSP_GR_PERSISTENT,
        KeyKind::Property,
        PropType::Bool,
        Disposition::Consumed,
    ),
    k(
        GSP_RESET_BUSY,
        KeyKind::Property,
        PropType::Bool,
        Disposition::Consumed,
    ),
    k(
        GSP_SLEEPING,
        KeyKind::Property,
        PropType::Bool,
        Disposition::Consumed,
    ),
    k(
        GSP_MEM_VRAM_BYTES,
        KeyKind::Property,
        PropType::U64,
        Disposition::Consumed,
    ),
    k(
        GSP_MEM_SYS_BYTES,
        KeyKind::Property,
        PropType::U64,
        Disposition::Consumed,
    ),
    k(
        GSP_AGDC_711,
        KeyKind::Property,
        PropType::Dict,
        Disposition::Consumed,
    ),
    k(
        AGDC_OVERRIDE,
        KeyKind::Property,
        PropType::Dict,
        Disposition::Consumed,
    ),
    k(
        VRAM_TOTAL_MB,
        KeyKind::Property,
        PropType::U64,
        Disposition::Consumed,
    ),
    k(
        LAUNCHER_PCI_ID,
        KeyKind::Personality,
        PropType::U32,
        Disposition::Consumed,
    ),
    k(
        LAUNCHER_PROPERTIES,
        KeyKind::Personality,
        PropType::Dict,
        Disposition::Consumed,
    ),
    k(
        "NVAcceleratorGo",
        KeyKind::Resource,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    k(
        "/options",
        KeyKind::Property,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    k(
        "IOClass",
        KeyKind::ServiceClass,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    k(
        "AppleGraphicsDevicePolicy",
        KeyKind::ServiceClass,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    // ---- NVRAM switches (NVRAM key, first byte '0' = off)
    k(
        "nvaccel-vsync",
        KeyKind::Nvram,
        PropType::Bool,
        Disposition::Consumed,
    ),
    k(
        "nvaccel-ceflip",
        KeyKind::Nvram,
        PropType::Bool,
        Disposition::Consumed,
    ),
    k(
        "nvaccel-asyncflip",
        KeyKind::Nvram,
        PropType::Bool,
        Disposition::Consumed,
    ),
    k(
        "nvaccel-native",
        KeyKind::Nvram,
        PropType::Bool,
        Disposition::Consumed,
    ),
    k(
        "nvaccel-pipe",
        KeyKind::Nvram,
        PropType::Bool,
        Disposition::Consumed,
    ),
    k(
        "nvaccel-agdc",
        KeyKind::Nvram,
        PropType::Bool,
        Disposition::Consumed,
    ),
    k(
        "nvaccel-reprobe",
        KeyKind::Nvram,
        PropType::Bool,
        Disposition::Consumed,
    ),
    // ---- platform functions
    k(
        "nvgsp-boot-hold-release",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-stamp-region",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-stamp-register",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-stamp-poll",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-submit-stamp",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-gr-busy",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-gpu-temp",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-ring-progress",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-flip-copy",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-gamma-set",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-reset-register",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-vblank-register",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    k(
        "nvgsp-vblank-unregister",
        KeyKind::PlatformCall,
        PropType::Func,
        Disposition::Consumed,
    ),
    // ---- service classes the accelerator matches or allocates
    k(
        "NVGspControl",
        KeyKind::ServiceClass,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    k(
        "NVDisplay",
        KeyKind::ServiceClass,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    k(
        "IOFramebuffer",
        KeyKind::ServiceClass,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    k(
        "IOPCIDevice",
        KeyKind::ServiceClass,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    k(
        "IOAccelerator",
        KeyKind::ServiceClass,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    k(
        "IOAccelDisplayPipe",
        KeyKind::ServiceClass,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    k(
        "IOAccelNVGspUserClient",
        KeyKind::ServiceClass,
        PropType::Opaque,
        Disposition::Consumed,
    ),
    k(
        "IOAccelSegmentResourceList",
        KeyKind::ServiceClass,
        PropType::Opaque,
        Disposition::Consumed,
    ),
];

/// Look up a key.
#[must_use]
pub fn lookup(key: &str) -> Option<&'static KeyDef> {
    KEYS.iter().find(|d| d.key == key)
}

/// All keys with a given disposition class.
pub fn published() -> impl Iterator<Item = &'static KeyDef> {
    KEYS.iter()
        .filter(|d| matches!(d.disposition, Disposition::Published))
}

/// Deferred keys, with the reason.
pub fn deferred() -> impl Iterator<Item = (&'static str, &'static str)> {
    KEYS.iter().filter_map(|d| match d.disposition {
        Disposition::Deferred(why) => Some((d.key, why)),
        _ => None,
    })
}

/// Emit the properties `start()` publishes, in source order
/// (`NVAccelerator.cpp:1614-1641`).
///
/// `version` is `KEXT_BUNDLE_VERSION` from Info.plist.
pub fn publish_start_properties(port: &mut impl crate::ports::AcceleratorPort, version: &str) {
    port.publish(Property::text(VERSION, version));
    // 0.5.25: do not advertise IOAccelerator2D.plugin to WindowServer.
    port.remove(CF_PLUGIN_TYPES);
    port.publish(Property::bool(ENABLED_AT_START, true));
    // 0.2.3: as the NVIDIA web driver: a display pipe exists and transactions are
    // supported, or CoreDisplay reports "Unable to find display pipe for IOFB".
    port.publish(Property {
        key: PIPE_CAPABILITIES,
        value: crate::ports::PropertyValue::DictBools(&[
            (DISPLAY_PIPE_SUPPORTED, true),
            (TRANSACTIONS_SUPPORTED, true),
        ]),
    });
}

/// Every key string this crate knows about, hand-extracted from
/// `NVAccelerator.cpp` (all `setProperty`/`getProperty`/`copyProperty`/
/// `callPlatformFunction`/`serviceMatching`/`metaCast`/`isEqualTo`/`getObject`/
/// `setObject`/`withCString`/`allocClassWithName`/`fromPath` arguments, plus the
/// two personality keys and the `/options` NVRAM path).
///
/// `tests/source_keys.rs` re-derives this list from the file when it is present.
pub const SOURCE_KEYS: &[&str] = &[
    "/options",
    "AppleGraphicsDevicePolicy",
    "Device Utilization %",
    "DisplayPipeSupported",
    "IOAccelDisplayPipe",
    "IOAccelDisplayPipeCapabilities",
    "IOAccelNVGspUserClient",
    "IOAccelSegmentResourceList",
    "IOAccelerator",
    "IOCFPlugInTypes",
    "IOClass",
    "IOFramebuffer",
    "IOPCIDevice",
    "In use system memory",
    "NVAGDC-711-override",
    "NVAccelerator-alive-60s",
    "NVAccelerator-color-other",
    "NVAccelerator-em-missing",
    "NVAccelerator-em-stampbase-ptrs-count",
    "NVAccelerator-enabled-at-start",
    "NVAccelerator-flip-apbus",
    "NVAccelerator-flip-async",
    "NVAccelerator-flip-ce",
    "NVAccelerator-flip-ce-fails",
    "NVAccelerator-flip-ce-last-err",
    "NVAccelerator-flip-ce-retry-at",
    "NVAccelerator-flip-copies",
    "NVAccelerator-flip-copies-foreign",
    "NVAccelerator-flip-empty",
    "NVAccelerator-flip-fb-height",
    "NVAccelerator-flip-fb-rowbytes",
    "NVAccelerator-flip-fb-widthbytes",
    "NVAccelerator-flip-interval-avg-ns",
    "NVAccelerator-flip-interval-max-ns",
    "NVAccelerator-flip-intervals",
    "NVAccelerator-flip-late20",
    "NVAccelerator-flip-late33",
    "NVAccelerator-flip-latencies",
    "NVAccelerator-flip-latency-avg-ns",
    "NVAccelerator-flip-latency-max-ns",
    "NVAccelerator-flip-render-waits",
    "NVAccelerator-flip-skipped",
    "NVAccelerator-flip-submit-avg-ns",
    "NVAccelerator-flip-submit-max-ns",
    "NVAccelerator-flip-submits",
    "NVAccelerator-flip-vbl-timeouts",
    "NVAccelerator-flip-vbl-waits",
    "NVAccelerator-gamma-fails",
    "NVAccelerator-gamma-last",
    "NVAccelerator-gamma-sets",
    "NVAccelerator-launcher",
    "NVAccelerator-native",
    "NVAccelerator-version",
    "NVAcceleratorGo",
    "NVAcceleratorPCIID",
    "NVAcceleratorProperties",
    "NVDisplay",
    "NVGspControl",
    "NVGspControl-agdc-711",
    "NVGspControl-display615-fb-phys",
    "NVGspControl-display615-scanout-phys",
    "NVGspControl-flipcopy-native615",
    "NVGspControl-gpu-device",
    "NVGspControl-gpu-vendor",
    "NVGspControl-gr-persistent",
    "NVGspControl-mem-sys-bytes",
    "NVGspControl-mem-vram-bytes",
    "NVGspControl-reset-busy",
    "NVGspControl-sleeping",
    "PerformanceStatistics",
    "Renderer Utilization %",
    "Temperature(C)",
    "Tiler Utilization %",
    "TransactionsSupported",
    "VRAM,totalMB",
    "nvaccel-agdc",
    "nvaccel-asyncflip",
    "nvaccel-ceflip",
    "nvaccel-native",
    "nvaccel-pipe",
    "nvaccel-reprobe",
    "nvaccel-vsync",
    "nvgsp-boot-hold-release",
    "nvgsp-flip-copy",
    "nvgsp-gamma-set",
    "nvgsp-gpu-temp",
    "nvgsp-gr-busy",
    "nvgsp-reset-register",
    "nvgsp-ring-progress",
    "nvgsp-stamp-poll",
    "nvgsp-stamp-region",
    "nvgsp-stamp-register",
    "nvgsp-submit-stamp",
    "nvgsp-vblank-register",
    "nvgsp-vblank-unregister",
    "vramFreeBytes",
    "vramUsedBytes",
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn table_has_no_duplicates() {
        let mut seen = BTreeSet::new();
        for d in KEYS {
            assert!(seen.insert(d.key), "duplicate key {}", d.key);
        }
    }

    #[test]
    fn source_keys_all_have_a_row() {
        let rows: BTreeSet<&str> = KEYS.iter().map(|d| d.key).collect();
        let mut missing: Vec<&str> = SOURCE_KEYS
            .iter()
            .copied()
            .filter(|k| !rows.contains(k))
            .collect();
        missing.sort_unstable();
        assert!(missing.is_empty(), "keys without a row: {missing:?}");
    }

    #[test]
    fn every_row_is_in_the_source_list() {
        // Nothing invented: a row must correspond to a string in the C++ file.
        let src: BTreeSet<&str> = SOURCE_KEYS.iter().copied().collect();
        let mut extra: Vec<&str> = KEYS
            .iter()
            .map(|d| d.key)
            .filter(|k| !src.contains(k))
            .collect();
        extra.sort_unstable();
        assert!(
            extra.is_empty(),
            "rows not present in the source: {extra:?}"
        );
    }

    #[test]
    fn source_list_has_no_duplicates() {
        let set: BTreeSet<&str> = SOURCE_KEYS.iter().copied().collect();
        assert_eq!(set.len(), SOURCE_KEYS.len());
    }

    #[test]
    fn published_and_deferred_are_disjoint() {
        for d in KEYS {
            if matches!(d.disposition, Disposition::Deferred(_)) {
                assert!(
                    !published().any(|p| p.key == d.key),
                    "{} is both published and deferred",
                    d.key
                );
                // A deferred row must say why.
                if let Disposition::Deferred(why) = d.disposition {
                    assert!(!why.is_empty(), "empty reason for {}", d.key);
                }
            }
        }
    }

    #[test]
    fn publish_start_properties_emits_the_documented_set() {
        let mut port = crate::mock::MockPort::new();
        publish_start_properties(&mut port, "0.5.37");
        let keys: Vec<&str> = port.published_keys();
        assert_eq!(
            keys,
            vec![
                VERSION,
                ENABLED_AT_START,
                PIPE_CAPABILITIES,
                // removeProperty is recorded separately
            ]
        );
        assert_eq!(port.removed_keys(), vec![CF_PLUGIN_TYPES]);
        let caps = port.property(PIPE_CAPABILITIES).expect("caps");
        match &caps.value {
            crate::mock::Recorded::DictBools(members) => {
                assert_eq!(members.len(), 2);
                assert!(members[0].1 && members[1].1);
                assert_eq!(members[0].0, DISPLAY_PIPE_SUPPORTED);
                assert_eq!(members[1].0, TRANSACTIONS_SUPPORTED);
            }
            other => panic!("unexpected value {other:?}"),
        }
    }

    #[test]
    fn published_types_match_the_setproperty_arity() {
        // statsPublish passes 64 for the counters unless the constant is 32.
        assert_eq![lookup(FLIP_SUBMITS).unwrap().ty, PropType::U64,];
        assert_eq!(lookup(FLIP_CE_LAST_ERR).unwrap().ty, PropType::U32);
        assert_eq!(lookup(FLIP_FB_HEIGHT).unwrap().ty, PropType::U32);
        assert_eq!(lookup(GAMMA_LAST).unwrap().ty, PropType::U32);
        assert_eq!(lookup(FLIP_INTERVALS).unwrap().ty, PropType::Data);
        assert_eq!(lookup(VERSION).unwrap().ty, PropType::Text);
    }
}
