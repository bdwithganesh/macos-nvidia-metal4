//! Extension/feature selection: the complete macOS advertisement delta.

use nvk_macos_glue::abi::{EXEC_NO_PREFETCH, GRAN, KextAbi};
use nvk_macos_glue::extensions::{
    KextEnv, MACOS_EXTENSION_GATES, NVK_MEM_ARENA_MIN_SIZE, NVK_MEM_ARENA_MIN_SIZE_LOG2,
    PlatformConfig, dgc_available, disabled_device_extensions, disabled_instance_extensions,
    enabled_device_extensions, enabled_instance_extensions, gate_enabled, image_format_rejected,
    macos_features, queue_families,
};
use nvk_macos_glue::vk::{ImageCreateFlags, QueueFlags};

#[test]
fn instance_extension_list_golden() {
    assert_eq!(
        enabled_instance_extensions(&PlatformConfig::MACOS),
        vec![
            "VK_EXT_headless_surface",
            "VK_EXT_metal_surface",
            "VK_KHR_display"
        ]
    );
    assert_eq!(
        disabled_instance_extensions(&PlatformConfig::MACOS),
        Vec::<&str>::new()
    );
}

#[test]
fn metal_surface_is_compile_time_conditional() {
    let no_metal = PlatformConfig::MACOS_WITHOUT_METAL_SURFACE;
    assert_eq!(
        enabled_instance_extensions(&no_metal),
        vec!["VK_EXT_headless_surface", "VK_KHR_display"]
    );
    assert_eq!(
        disabled_instance_extensions(&no_metal),
        vec!["VK_EXT_metal_surface"]
    );
}

#[test]
fn device_extension_list_golden() {
    let baseline = KextEnv::baseline();
    assert_eq!(enabled_device_extensions(&baseline), Vec::<&str>::new());
    assert_eq!(
        disabled_device_extensions(&baseline),
        vec![
            "VK_EXT_device_generated_commands",
            "VK_EXT_external_memory_dma_buf",
            "VK_KHR_external_memory_fd"
        ],
        "DGC is disabled without the segment flag and NVK_MACOS_DGC=1"
    );

    let dgc = KextEnv {
        exec_segment_flags: EXEC_NO_PREFETCH,
        dgc_requested: true,
        ..KextEnv::baseline()
    };
    assert_eq!(
        enabled_device_extensions(&dgc),
        vec!["VK_EXT_device_generated_commands"]
    );
    assert_eq!(
        disabled_device_extensions(&dgc),
        vec![
            "VK_EXT_external_memory_dma_buf",
            "VK_KHR_external_memory_fd"
        ]
    );
}

#[test]
fn dgc_requires_flag_and_opt_in() {
    let mut env = KextEnv::baseline();
    assert!(!dgc_available(&env, true));
    env.dgc_requested = true;
    assert!(!dgc_available(&env, true), "no NO_PREFETCH flag");
    env.exec_segment_flags = EXEC_NO_PREFETCH;
    assert!(dgc_available(&env, true));
    assert!(!dgc_available(&env, false), "class check still applies");

    let gate = MACOS_EXTENSION_GATES
        .iter()
        .find(|gate| gate.name == "VK_EXT_device_generated_commands")
        .unwrap();
    assert!(!gate_enabled(
        gate,
        &PlatformConfig::MACOS,
        &KextEnv::baseline()
    ));
    assert!(gate_enabled(gate, &PlatformConfig::MACOS, &env));
}

#[test]
fn gate_table_is_complete_and_documented() {
    let names: Vec<&str> = MACOS_EXTENSION_GATES.iter().map(|gate| gate.name).collect();
    assert_eq!(
        names,
        vec![
            "VK_KHR_display",
            "VK_EXT_metal_surface",
            "VK_EXT_headless_surface",
            "VK_KHR_external_memory_fd",
            "VK_EXT_external_memory_dma_buf",
            "VK_EXT_device_generated_commands",
        ]
    );

    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len(), "no duplicate gates");

    for gate in MACOS_EXTENSION_GATES {
        assert!(gate.name.starts_with("VK_"), "{}", gate.name);
        assert!(
            gate.source.contains("patch:"),
            "{} needs a source hunk",
            gate.name
        );
        assert!(gate.reason.len() > 20, "{} needs a reason", gate.name);
        assert!(
            gate.source.contains("nvk_instance.c")
                || gate.source.contains("nvk_physical_device.c")
                || gate.source.contains("wsi_common_headless.c"),
            "{} points at an unexpected file",
            gate.name
        );
    }

    let instance = MACOS_EXTENSION_GATES
        .iter()
        .filter(|gate| {
            matches!(
                gate.level,
                nvk_macos_glue::extensions::ExtensionLevel::Instance
            )
        })
        .count();
    assert_eq!(instance, 3);
}

#[test]
fn every_sparse_feature_is_off() {
    let features = macos_features(&KextEnv::baseline(), true);
    assert!(!features.sparse_binding);
    assert!(!features.sparse_residency_2_samples);
    assert!(!features.sparse_residency_4_samples);
    assert!(!features.sparse_residency_8_samples);
    assert!(!features.sparse_residency_aliased);
    assert!(!features.sparse_residency_buffer);
    assert!(!features.sparse_residency_image_2d);
    assert!(!features.sparse_residency_image_3d);
    assert!(!features.shader_resource_residency);
    assert!(!features.sparse_image_int64_atomics);
    assert_eq!(features.sparse_address_space_size, 0);

    let dgc = macos_features(
        &KextEnv {
            exec_segment_flags: EXEC_NO_PREFETCH,
            dgc_requested: true,
            ..KextEnv::baseline()
        },
        true,
    );
    assert!(dgc.device_generated_commands);
    assert!(dgc.dynamic_generated_pipeline_layout);
    assert!(!dgc.sparse_binding, "DGC says nothing about sparse");
}

#[test]
fn sparse_image_flags_are_rejected() {
    assert!(!image_format_rejected(ImageCreateFlags::default()));
    for flags in [
        ImageCreateFlags::SPARSE_BINDING,
        ImageCreateFlags::SPARSE_RESIDENCY,
        ImageCreateFlags::SPARSE_ALIASED,
        ImageCreateFlags::SPARSE_BINDING
            .union(ImageCreateFlags::SPARSE_RESIDENCY)
            .union(ImageCreateFlags::SPARSE_ALIASED),
    ] {
        assert!(image_format_rejected(flags), "{flags:?}");
    }
}

#[test]
fn queue_families_match_the_macos_table() {
    let baseline = queue_families(&KextEnv::baseline());
    assert_eq!(baseline.len(), 1);
    assert_eq!(baseline[0].queue_count, 1);
    assert!(baseline[0].flags.contains(QueueFlags::GRAPHICS));
    assert!(baseline[0].flags.contains(QueueFlags::COMPUTE));
    assert!(baseline[0].flags.contains(QueueFlags::TRANSFER));
    assert!(!baseline[0].flags.contains(QueueFlags::SPARSE_BINDING));

    let ce = queue_families(&KextEnv {
        ce_requested: true,
        ..KextEnv::baseline()
    });
    assert_eq!(ce.len(), 2);
    assert_eq!(ce[1].flags, QueueFlags::TRANSFER);
    assert_eq!(ce[1].queue_count, 2);
    assert!(!ce[1].flags.contains(QueueFlags::SPARSE_BINDING));
}

#[test]
fn mem_arena_and_wsi_policy_constants() {
    assert_eq!(NVK_MEM_ARENA_MIN_SIZE_LOG2, 21);
    assert_eq!(NVK_MEM_ARENA_MIN_SIZE, 2 * 1024 * 1024);
    assert_eq!(NVK_MEM_ARENA_MIN_SIZE, GRAN);

    assert!(nvk_macos_glue::extensions::wsi_requires_host_cached(
        true, false
    ));
    assert!(nvk_macos_glue::extensions::wsi_requires_host_cached(
        false, true
    ));
    assert!(!nvk_macos_glue::extensions::wsi_requires_host_cached(
        false, false
    ));
    assert!(!nvk_macos_glue::extensions::has_drm_syncobj_copy_payloads(
        true
    ));
    assert!(nvk_macos_glue::extensions::has_wsi_platform(true, false));
}

#[test]
fn abi_levels_are_used_for_optional_properties() {
    // The glue exposes the same thresholds the pdev reads.
    assert!(!KextAbi::new(113).has_cpu_vram());
    assert!(KextAbi::new(123).has_cpu_vram());
    assert_eq!(KextAbi::new(114).bind_granularity(), 0x1_0000);
    assert_eq!(KextAbi::new(113).bind_granularity(), GRAN);
}
