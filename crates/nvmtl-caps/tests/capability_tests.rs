//! Feature-flag truth table: what the driver claims, and everything it
//! explicitly refuses. Evidence lines are in `NVMTLDevice.m`.

use nvmtl_caps::{
    ArgumentBuffersTier, Capabilities, DeviceTraits, FALLBACK_WORKING_SET_BYTES, GpuFamily,
    MAX_BUFFER_LENGTH, MAX_SAMPLE_COUNT, MAX_THREADGROUP_MEMORY_LENGTH,
    MAX_THREADS_PER_THREADGROUP, MeshOptIn, NvramReceipts, PerProcessFlags, ReadWriteTextureTier,
    WORKING_SET_RESERVATION_BYTES, recommended_max_working_set,
};

const NATIVE: DeviceTraits = DeviceTraits::NATIVE_615;
const LEGACY: DeviceTraits = DeviceTraits::LEGACY;

fn default_caps(device: DeviceTraits) -> Capabilities {
    Capabilities::resolve(
        true,
        &PerProcessFlags::default(),
        &NvramReceipts::NONE,
        device,
    )
}

#[test]
fn default_capabilities_match_the_device_queries() {
    let caps = default_caps(NATIVE);

    assert!(caps.supports_family(GpuFamily::Mac1));
    assert!(caps.supports_family(GpuFamily::Mac2));
    assert!(caps.supports_family(GpuFamily::Common1));
    assert!(caps.supports_family(GpuFamily::Common2));
    assert!(caps.supports_family(GpuFamily::Common3));
    assert!(!caps.supports_family(GpuFamily::Metal3));
    assert!(!caps.supports_family(GpuFamily::Metal4));

    assert!(!caps.metal3_family);
    assert!(!caps.metal4_family);
    assert!(!caps.metal4_objects);
    assert!(!caps.mesh_shaders);
    assert!(
        caps.mesh_pipeline,
        "native615 builds mesh pipelines by default"
    );
    assert!(caps.tessellation);

    assert!(!caps.sparse_resources);
    assert!(!caps.ray_tracing);
    assert!(!caps.ray_tracing_from_render);
    assert!(!caps.primitive_motion_blur);
    assert!(!caps.tile_shading);
    assert!(!caps.machine_learning);

    assert!(caps.binary_archives);
    assert!(!caps.unified_memory, "NVMTL_UNIFIED is unset");
    assert!(caps.resource_heaps);
    assert!(caps.argument_buffers);
    assert_eq!(caps.argument_buffers_tier, ArgumentBuffersTier::Two);
    assert_eq!(caps.argument_buffers_tier.value(), 2);
    assert!(caps.function_pointers);
    assert!(!caps.function_pointers_from_render);
    assert!(!caps.dynamic_libraries);
    assert!(!caps.stateful_dynamic_libraries);
    assert!(!caps.render_dynamic_libraries);
    assert_eq!(caps.read_write_texture_tier, ReadWriteTextureTier::Two);
    assert!(!caps.shared_texture_handles);
    assert!(!caps.programmable_sample_positions);
    assert!(caps.pull_model_interpolation);
    assert!(caps.shader_barycentric_coordinates);
    assert!(!caps.magic_mipmap);
    assert!(!caps.depth24_stencil8, "native615 does not report D24S8");

    assert!(caps.opengl, "NVMTL_OPENGL unset means on");
    assert_eq!(
        caps.max_threads_per_threadgroup,
        MAX_THREADS_PER_THREADGROUP
    );
    assert_eq!(caps.max_threads_per_threadgroup, [1024, 1024, 64]);
    assert_eq!(
        caps.max_threadgroup_memory_length,
        MAX_THREADGROUP_MEMORY_LENGTH
    );
    assert_eq!(caps.max_threadgroup_memory_length, 32 * 1024);
    assert_eq!(caps.max_buffer_length, MAX_BUFFER_LENGTH);
    assert_eq!(caps.max_buffer_length, 4 << 30);
    assert_eq!(caps.max_sample_count, 8);
    for count in [1, 2, 4, 8] {
        assert!(
            caps.supports_sample_count(count),
            "{count} samples supported"
        );
    }
    for count in [0, 3, 5, 6, 7, 9, 16] {
        assert!(
            !caps.supports_sample_count(count),
            "{count} samples must be refused"
        );
    }
}

#[test]
fn metal3_family_advertises_mesh_shaders_but_not_a_correct_mesh_draw() {
    let flags = PerProcessFlags {
        metal3: true,
        ..PerProcessFlags::default()
    };
    let caps = Capabilities::resolve(true, &flags, &NvramReceipts::NONE, LEGACY);
    assert!(caps.metal3_family);
    assert!(caps.mesh_shaders, "supportsMeshShaders == Metal3 family");
    assert!(
        !caps.mesh_pipeline,
        "legacy path still needs NVMTL_MESH=1 to build mesh pipelines"
    );

    let forced = Capabilities::resolve(
        true,
        &PerProcessFlags {
            metal3: true,
            mesh: MeshOptIn::ForceOn,
            ..PerProcessFlags::default()
        },
        &NvramReceipts::NONE,
        LEGACY,
    );
    assert!(forced.mesh_shaders);
    assert!(forced.mesh_pipeline);
}

#[test]
fn metal4_objects_and_family_are_separate_bits() {
    let objects_only = Capabilities::resolve(
        true,
        &PerProcessFlags {
            metal4: true,
            ..PerProcessFlags::default()
        },
        &NvramReceipts::NONE,
        NATIVE,
    );
    assert!(objects_only.metal4_objects);
    assert!(!objects_only.metal4_family);
    assert!(!objects_only.supports_family(GpuFamily::Metal4));

    let full = Capabilities::resolve(
        true,
        &PerProcessFlags {
            metal4: true,
            metal4_family: true,
            ..PerProcessFlags::default()
        },
        &NvramReceipts::NONE,
        NATIVE,
    );
    assert!(full.metal4_objects);
    assert!(full.metal4_family);
    assert!(full.supports_family(GpuFamily::Metal4));
}

#[test]
fn refusals_survive_every_flag_and_receipt_combination() {
    for bits in 0u8..8 {
        for profile in [
            nvmtl_caps::DEFAULT_FEATURE_PROFILE,
            nvmtl_caps::PARAVIRT_FEATURE_PROFILE,
        ] {
            let flags = PerProcessFlags {
                metal3: bits & 1 != 0,
                metal4: bits & 2 != 0,
                metal4_family: bits & 4 != 0,
                mesh: MeshOptIn::ForceOn,
                unified_memory: true,
                opengl: true,
                feature_profile: profile,
            };
            let caps = Capabilities::resolve(true, &flags, &NvramReceipts::ALL_ON, NATIVE);
            for (name, value) in [
                ("sparseResources", caps.sparse_resources),
                ("rayTracing", caps.ray_tracing),
                ("rayTracingFromRender", caps.ray_tracing_from_render),
                ("primitiveMotionBlur", caps.primitive_motion_blur),
                ("tileShading", caps.tile_shading),
                ("machineLearning", caps.machine_learning),
                (
                    "functionPointersFromRender",
                    caps.function_pointers_from_render,
                ),
                ("dynamicLibraries", caps.dynamic_libraries),
                ("statefulDynamicLibraries", caps.stateful_dynamic_libraries),
                ("renderDynamicLibraries", caps.render_dynamic_libraries),
                ("sharedTextureHandles", caps.shared_texture_handles),
                (
                    "programmableSamplePositions",
                    caps.programmable_sample_positions,
                ),
                ("magicMipmap", caps.magic_mipmap),
            ] {
                assert!(
                    !value,
                    "{name} must stay refused (bits {bits:03b}, profile {profile:#x})"
                );
            }
        }
    }
}

#[test]
fn unified_memory_is_an_env_hook_not_a_capability() {
    let off_value = PerProcessFlags::from_lookup(|key| {
        (key == nvmtl_caps::ENV_UNIFIED).then(|| "0".to_string())
    });
    let caps = Capabilities::resolve(true, &off_value, &NvramReceipts::NONE, NATIVE);
    // getenv(...) != NULL, so even "0" reports unified memory.
    assert!(caps.unified_memory);

    let unset = PerProcessFlags::from_lookup(|_| None);
    let caps = Capabilities::resolve(true, &unset, &NvramReceipts::NONE, NATIVE);
    assert!(!caps.unified_memory);
}

#[test]
fn depth24_stencil8_follows_the_native615_path() {
    assert!(!default_caps(NATIVE).depth24_stencil8);
    assert!(default_caps(LEGACY).depth24_stencil8);
}

#[test]
fn mesh_pipeline_default_tracks_native615() {
    assert!(MeshOptIn::Default.pipeline_enabled(true));
    assert!(!MeshOptIn::Default.pipeline_enabled(false));
    assert!(MeshOptIn::ForceOn.pipeline_enabled(false));
    assert!(MeshOptIn::ForceOn.pipeline_enabled(true));
    assert!(!MeshOptIn::ForceOff.pipeline_enabled(true));
    assert!(!MeshOptIn::ForceOff.pipeline_enabled(false));

    assert!(default_caps(NATIVE).mesh_pipeline);
    assert!(!default_caps(LEGACY).mesh_pipeline);
}

#[test]
fn working_set_reserves_one_gib_and_falls_back_to_fourteen() {
    assert_eq!(
        recommended_max_working_set(None),
        FALLBACK_WORKING_SET_BYTES
    );
    assert_eq!(recommended_max_working_set(Some(0)), 14 << 30);
    assert_eq!(recommended_max_working_set(Some(2048)), 14 << 30);
    assert_eq!(recommended_max_working_set(Some(2049)), (2049 - 1024) << 20);
    // 16 GiB card: 15 GiB working set.
    assert_eq!(recommended_max_working_set(Some(16 * 1024)), 15 << 30);
    assert_eq!(
        recommended_max_working_set(Some(16 * 1024)) + WORKING_SET_RESERVATION_BYTES,
        16 << 30
    );
}

#[test]
fn sample_count_helper_is_the_documented_set() {
    let caps = default_caps(NATIVE);
    assert_eq!(caps.max_sample_count, MAX_SAMPLE_COUNT);
    assert!(caps.supports_sample_count(1));
    assert!(caps.supports_sample_count(8));
}
