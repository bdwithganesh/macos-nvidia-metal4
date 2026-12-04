//! Platform/extension selection and feature gating for NVK on macOS.
//!
//! Source: the `__APPLE__` hunks in `mesa-26.0.8-macos-nvk.patch`
//! (`nvk_instance.c`, `nvk_physical_device.c`, `nvk_physical_device.h`,
//! `nvk_image.c`, `nvk_mem_arena.h`, `wsi_common_headless.c`,
//! `wsi_common.c`, `nvk_device.c`) plus the capability decisions in
//! `nvkmd_macos.c` that feed them (`NVK_MACOS_DGC`, `NVK_MACOS_CE`, the
//! `NVGspControl-exec-segment-flags` property).
//!
//! The table below is the complete delta this port advertises: every extension
//! whose advertised state differs from the Linux NVK table, with the exact
//! source hunk and reason. Extensions the patch does not touch (KHR_surface,
//! KHR_swapchain, portability enumeration, …) stay runtime defaults and are
//! listed in `docs/PORT-nvk-macos-glue.md`, not here.

use crate::abi::{EXEC_NO_PREFETCH, KextAbi};
use crate::vk::{ImageCreateFlags, MemoryPropertyFlags, QueueFamily, QueueFlags};

/// Instance- or device-level extension.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ExtensionLevel {
    Instance,
    Device,
}

/// How the macOS port decides the extension.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GateKind {
    /// Always enabled on macOS.
    Enabled,
    /// Never enabled on macOS.
    Disabled,
    /// Enabled only under a condition checked at run time.
    Conditional,
}

/// One extension whose macOS policy is set by this port.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ExtensionGate {
    pub name: &'static str,
    pub level: ExtensionLevel,
    pub kind: GateKind,
    /// Patch hunk that decides it.
    pub source: &'static str,
    /// Why the macOS backend cannot (or can) support it.
    pub reason: &'static str,
}

/// Every extension the macOS port changes, in source order.
pub const MACOS_EXTENSION_GATES: &[ExtensionGate] = &[
    ExtensionGate {
        name: "VK_KHR_display",
        level: ExtensionLevel::Instance,
        kind: GateKind::Enabled,
        source: "patch:nvk_instance.c @@ -53,6 +57,12 @@ (__APPLE__ block)",
        reason: "nvk_macos_wsi.c owns the VK_ICD_WSI_PLATFORM_DISPLAY slot",
    },
    ExtensionGate {
        name: "VK_EXT_metal_surface",
        level: ExtensionLevel::Instance,
        kind: GateKind::Conditional,
        source: "patch:nvk_instance.c @@ -53,6 +57,12 @@ (VK_USE_PLATFORM_METAL_EXT)",
        reason: "nvk_macos_layer_wsi.c replaces Mesa's Metal WSI (IOSurface contents, no MTLDevice)",
    },
    ExtensionGate {
        name: "VK_EXT_headless_surface",
        level: ExtensionLevel::Instance,
        kind: GateKind::Enabled,
        source: "patch:nvk_instance.c #ifndef VK_USE_PLATFORM_WIN32_KHR + wsi_common_headless.c @@ -427,7 +427,13 @@",
        reason: "headless swapchains are forced to CPU images on Apple (no dma-buf)",
    },
    ExtensionGate {
        name: "VK_KHR_external_memory_fd",
        level: ExtensionLevel::Device,
        kind: GateKind::Disabled,
        source: "patch:nvk_physical_device.c NVK_HAS_DMA_BUF (device_extensions)",
        reason: "nvkmd_macos has no fd-backed GPU memory import/export",
    },
    ExtensionGate {
        name: "VK_EXT_external_memory_dma_buf",
        level: ExtensionLevel::Device,
        kind: GateKind::Disabled,
        source: "patch:nvk_physical_device.c NVK_HAS_DMA_BUF (device_extensions)",
        reason: "no dma-buf or fd-backed GPU memory on macOS",
    },
    ExtensionGate {
        name: "VK_EXT_device_generated_commands",
        level: ExtensionLevel::Device,
        kind: GateKind::Conditional,
        source: "patch:nvk_physical_device.c NVK_HAS_DGC(info) + supported_extensions.EXT_device_generated_commands &= nvkmd_macos_has_dgc(nvkmd)",
        reason: "needs selector-21 NO_PREFETCH support and NVK_MACOS_DGC=1",
    },
];

/// Compile-time choices (meson/macOS build flags).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PlatformConfig {
    /// `VK_USE_PLATFORM_METAL_EXT` was defined for the build.
    pub metal_surface: bool,
    /// `#ifndef VK_USE_PLATFORM_WIN32_KHR` headless arm applies.
    pub headless_surface: bool,
}

impl PlatformConfig {
    pub const MACOS: Self = Self {
        metal_surface: true,
        headless_surface: true,
    };
    pub const MACOS_WITHOUT_METAL_SURFACE: Self = Self {
        metal_surface: false,
        headless_surface: true,
    };
}

/// Run-time kext and environment inputs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KextEnv {
    pub abi: KextAbi,
    pub exec_segment_flags: u32,
    /// `NVK_MACOS_DGC=1`.
    pub dgc_requested: bool,
    /// `NVK_MACOS_CE=1`.
    pub ce_requested: bool,
}

impl KextEnv {
    /// ABI 0.123-era kext with no opt-in environment.
    pub const fn baseline() -> Self {
        Self {
            abi: KextAbi::new(123),
            exec_segment_flags: 0,
            dgc_requested: false,
            ce_requested: false,
        }
    }
}

impl Default for KextEnv {
    fn default() -> Self {
        Self::baseline()
    }
}

/// `NVK_HAS_DGC(info) && nvkmd_macos_has_dgc()`.
///
/// `nvkmd_macos_has_dgc` requires the NO_PREFETCH segment flag *and*
/// `NVK_MACOS_DGC=1`; `NVK_HAS_DGC` is the AD103 class check, passed in so the
/// caller keeps the device table authoritative.
pub const fn dgc_available(env: &KextEnv, cls_eng3d_supports_dgc: bool) -> bool {
    cls_eng3d_supports_dgc && (env.exec_segment_flags & EXEC_NO_PREFETCH) != 0 && env.dgc_requested
}

/// Evaluate one gate.
pub fn gate_enabled(gate: &ExtensionGate, config: &PlatformConfig, env: &KextEnv) -> bool {
    match gate.name {
        "VK_KHR_display" => true,
        "VK_EXT_metal_surface" => config.metal_surface,
        "VK_EXT_headless_surface" => config.headless_surface,
        "VK_KHR_external_memory_fd" | "VK_EXT_external_memory_dma_buf" => false,
        "VK_EXT_device_generated_commands" => dgc_available(env, true),
        _ => matches!(gate.kind, GateKind::Enabled),
    }
}

/// Enabled instance extensions caused by this port, sorted.
pub fn enabled_instance_extensions(config: &PlatformConfig) -> Vec<&'static str> {
    let env = KextEnv::baseline();
    let mut names: Vec<&'static str> = MACOS_EXTENSION_GATES
        .iter()
        .filter(|gate| gate.level == ExtensionLevel::Instance)
        .filter(|gate| gate_enabled(gate, config, &env))
        .map(|gate| gate.name)
        .collect();
    names.sort_unstable();
    names
}

/// Instance extensions the port suppresses, sorted.
pub fn disabled_instance_extensions(config: &PlatformConfig) -> Vec<&'static str> {
    let env = KextEnv::baseline();
    let mut names: Vec<&'static str> = MACOS_EXTENSION_GATES
        .iter()
        .filter(|gate| gate.level == ExtensionLevel::Instance)
        .filter(|gate| !gate_enabled(gate, config, &env))
        .map(|gate| gate.name)
        .collect();
    names.sort_unstable();
    names
}

pub fn enabled_device_extensions(env: &KextEnv) -> Vec<&'static str> {
    let config = PlatformConfig::MACOS;
    let mut names: Vec<&'static str> = MACOS_EXTENSION_GATES
        .iter()
        .filter(|gate| gate.level == ExtensionLevel::Device)
        .filter(|gate| gate_enabled(gate, &config, env))
        .map(|gate| gate.name)
        .collect();
    names.sort_unstable();
    names
}

pub fn disabled_device_extensions(env: &KextEnv) -> Vec<&'static str> {
    let config = PlatformConfig::MACOS;
    let mut names: Vec<&'static str> = MACOS_EXTENSION_GATES
        .iter()
        .filter(|gate| gate.level == ExtensionLevel::Device)
        .filter(|gate| !gate_enabled(gate, &config, env))
        .map(|gate| gate.name)
        .collect();
    names.sort_unstable();
    names
}

/// Sparse features are core Vulkan 1.0, not an extension, but they are gated by
/// the same `NVK_HAS_SPARSE` decision (`patch:nvk_physical_device.c`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MacOsFeatures {
    pub sparse_binding: bool,
    pub sparse_residency_2_samples: bool,
    pub sparse_residency_4_samples: bool,
    pub sparse_residency_8_samples: bool,
    pub sparse_residency_aliased: bool,
    pub sparse_residency_buffer: bool,
    pub sparse_residency_image_2d: bool,
    pub sparse_residency_image_3d: bool,
    pub shader_resource_residency: bool,
    pub sparse_image_int64_atomics: bool,
    pub sparse_address_space_size: u64,
    pub device_generated_commands: bool,
    pub dynamic_generated_pipeline_layout: bool,
}

/// The macOS feature answer: every sparse feature is off because nvkmd_macos
/// maps 2 MiB kernel PTEs and has no soft-faulting sparse PTE.
pub const fn macos_features(env: &KextEnv, cls_eng3d_supports_dgc: bool) -> MacOsFeatures {
    let dgc = dgc_available(env, cls_eng3d_supports_dgc);
    MacOsFeatures {
        sparse_binding: false,
        sparse_residency_2_samples: false,
        sparse_residency_4_samples: false,
        sparse_residency_8_samples: false,
        sparse_residency_aliased: false,
        sparse_residency_buffer: false,
        sparse_residency_image_2d: false,
        sparse_residency_image_3d: false,
        shader_resource_residency: false,
        sparse_image_int64_atomics: false,
        sparse_address_space_size: 0,
        device_generated_commands: dgc,
        // Follows the supported extension, not the raw class check.
        dynamic_generated_pipeline_layout: dgc,
    }
}

/// `nvk_GetPhysicalDeviceImageFormatProperties2`: sparse image creation flags
/// are rejected outright (`patch:nvk_image.c @@ -388,7 +388,15 @@`).
pub const fn image_format_rejected(flags: ImageCreateFlags) -> bool {
    flags.any_sparse()
}

/// Queue families of the macOS device (`patch:nvk_physical_device.c` table with
/// `NVK_HAS_SPARSE(info) == false`).
pub fn queue_families(env: &KextEnv) -> Vec<QueueFamily> {
    let graphics = QueueFlags(
        QueueFlags::GRAPHICS.bits() | QueueFlags::COMPUTE.bits() | QueueFlags::TRANSFER.bits(),
    );
    let mut families = vec![QueueFamily {
        flags: graphics,
        queue_count: 1,
    }];
    if env.ce_requested {
        families.push(QueueFamily {
            flags: QueueFlags::TRANSFER,
            queue_count: 2,
        });
    }
    families
}

/// `nvk_mem_arena.h`: 2 MiB minimum arena chunk on macOS because nvkmd_macos
/// binds 2 MiB kernel PTEs.
pub const NVK_MEM_ARENA_MIN_SIZE_LOG2: u32 = 21;
pub const NVK_MEM_ARENA_MIN_SIZE: u64 = 1 << NVK_MEM_ARENA_MIN_SIZE_LOG2;

/// `wsi_common.c` memory-type request: Apple always adds HOST_CACHED because
/// the layer WSI copies every frame out on the CPU.
pub const fn wsi_requires_host_cached(apple: bool, sw: bool) -> bool {
    apple || sw
}

/// `wsi_common.c` requested memory properties.
pub const fn wsi_memory_properties(apple: bool, sw: bool) -> MemoryPropertyFlags {
    if wsi_requires_host_cached(apple, sw) {
        MemoryPropertyFlags(0).union(MemoryPropertyFlags::HOST_CACHED)
    } else {
        MemoryPropertyFlags(0)
    }
}

/// `nvk_device.c`: macOS has no DRM syncobj, so `copy_sync_payloads` stays
/// null and unordered WSI submits go through the queue.
pub const fn has_drm_syncobj_copy_payloads(apple: bool) -> bool {
    !apple
}

/// `nvk_physical_device.h`: macOS joins the WSI-platform list so
/// `NVK_USE_WSI_PLATFORM` is defined even without the X11/display macros.
pub const fn has_wsi_platform(apple: bool, x11_or_wayland_or_display: bool) -> bool {
    apple || x11_or_wayland_or_display
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dgc_requires_both_conditions() {
        let mut env = KextEnv::baseline();
        assert!(!dgc_available(&env, true));
        env.dgc_requested = true;
        assert!(!dgc_available(&env, true), "no segment flag");
        env.exec_segment_flags = EXEC_NO_PREFETCH;
        assert!(dgc_available(&env, true));
        assert!(!dgc_available(&env, false), "class gate wins");
    }

    #[test]
    fn sparse_is_never_advertised() {
        let env = KextEnv::baseline();
        let features = macos_features(&env, true);
        assert!(!features.sparse_binding);
        assert!(!features.sparse_residency_image_3d);
        assert!(!features.shader_resource_residency);
        assert!(!features.sparse_image_int64_atomics);
        assert_eq!(features.sparse_address_space_size, 0);
    }

    #[test]
    fn queue_table() {
        let mut env = KextEnv::baseline();
        assert_eq!(queue_families(&env).len(), 1);
        assert!(
            !queue_families(&env)[0]
                .flags
                .contains(QueueFlags::SPARSE_BINDING)
        );
        env.ce_requested = true;
        let families = queue_families(&env);
        assert_eq!(families.len(), 2);
        assert_eq!(families[1].queue_count, 2);
        assert_eq!(families[1].flags, QueueFlags::TRANSFER);
    }

    #[test]
    fn memory_and_build_policies() {
        assert!(wsi_requires_host_cached(true, false));
        assert!(wsi_requires_host_cached(false, true));
        assert!(!wsi_requires_host_cached(false, false));
        assert!(!has_drm_syncobj_copy_payloads(true));
        assert!(has_drm_syncobj_copy_payloads(false));
        assert!(has_wsi_platform(true, false));
        assert!(!has_wsi_platform(false, false));
        assert_eq!(NVK_MEM_ARENA_MIN_SIZE, 2 << 20);
    }
}
