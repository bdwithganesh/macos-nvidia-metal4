//! Feature flags derived from the family decision, ported from the
//! capability queries in `NVMTLDevice.m`.
//!
//! Two properties matter here and are easy to get wrong:
//!
//! * The driver advertises a *subset* of Metal. Sparse resources, ray tracing,
//!   tile shading, machine learning, dynamic libraries and several other
//!   queries are explicit refusals in the source; this crate keeps them `false`
//!   and never lets a flag or receipt turn them on.
//! * Some truthy-looking queries are environment hooks, not capabilities:
//!   `hasUnifiedMemory` is `getenv("NVMTL_UNIFIED") != NULL`
//!   (`NVMTLDevice.m:8720`), so `NVMTL_UNIFIED=0` still reports unified memory.
//!   The port mirrors that literally and marks it A/B-only.

use crate::decision::{AdvertisedFamilies, decide};
use crate::family::GpuFamily;
use crate::gates::{FamilyGates, NvramReceipts, PerProcessFlags};

/// Values are `MTLArgumentBuffersTier` (`MTLArgumentBuffersTier1`/`2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArgumentBuffersTier {
    /// `MTLArgumentBuffersTier1`.
    One,
    /// `MTLArgumentBuffersTier2` — what the driver reports
    /// (`NVMTLDevice.m:7943`).
    Two,
}

impl ArgumentBuffersTier {
    /// Numeric `MTLArgumentBuffersTier` value.
    pub const fn value(self) -> u64 {
        match self {
            Self::One => 1,
            Self::Two => 2,
        }
    }
}

/// Values are `MTLReadWriteTextureTier`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReadWriteTextureTier {
    /// `MTLReadWriteTextureTierNone`.
    None,
    /// `MTLReadWriteTextureTier1`.
    One,
    /// `MTLReadWriteTextureTier2` — what the driver reports
    /// (`NVMTLDevice.m:7946`).
    Two,
}

impl ReadWriteTextureTier {
    /// Numeric `MTLReadWriteTextureTier` value.
    pub const fn value(self) -> u64 {
        match self {
            Self::None => 0,
            Self::One => 1,
            Self::Two => 2,
        }
    }
}

/// `maxThreadsPerThreadgroup` (`NVMTLDevice.m:6273`).
pub const MAX_THREADS_PER_THREADGROUP: [u32; 3] = [1024, 1024, 64];
/// `maxThreadgroupMemoryLength` (`NVMTLDevice.m:6274`).
pub const MAX_THREADGROUP_MEMORY_LENGTH: u32 = 32 * 1024;
/// `maxBufferLength`: 4 GiB (`NVMTLDevice.m:8698`).
pub const MAX_BUFFER_LENGTH: u64 = 4 << 30;
/// Fallback `recommendedMaxWorkingSetSize` when VRAM is unknown
/// (`NVMTLDevice.m:8716`): 14 GiB.
pub const FALLBACK_WORKING_SET_BYTES: u64 = 14 << 30;
/// Working set held back from the VRAM total (`NVMTLDevice.m:8710`): 1 GiB.
pub const WORKING_SET_RESERVATION_BYTES: u64 = 1024 << 20;
/// Largest supported sample count (`NVMTLDevice.m:6286`): 1, 2, 4 or 8.
pub const MAX_SAMPLE_COUNT: u32 = 8;

/// Facts about the device that are not gate inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DeviceTraits {
    /// `nvGspNative615()`: the native GSP-615 ownership path is active.
    ///
    /// Selects the mesh-pipeline default and the Depth24Stencil8 refusal
    /// (`NVMTLDevice.m:8290`, `NVMTLDevice.m:6343`).
    pub native_gsp_615: bool,
}

impl DeviceTraits {
    /// Native GSP-615 path (the shipping configuration).
    pub const NATIVE_615: Self = Self {
        native_gsp_615: true,
    };
    /// Pre-native path: mesh pipelines need `NVMTL_MESH=1`, and
    /// Depth24Stencil8 is reported.
    pub const LEGACY: Self = Self {
        native_gsp_615: false,
    };
}

/// `recommendedMaxWorkingSetSize` (`NVMTLDevice.m:8699-8719`).
///
/// The driver reads `VRAM,totalMB`, keeps `total - 1024 MiB` when the total is
/// above 2048 MiB, and otherwise falls back to 14 GiB.
pub fn recommended_max_working_set(vram_total_mb: Option<i64>) -> u64 {
    match vram_total_mb {
        Some(mb) if mb > 2048 => (mb as u64 - 1024) << 20,
        _ => FALLBACK_WORKING_SET_BYTES,
    }
}

/// What the driver will claim for one device and process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    families: AdvertisedFamilies,
    /// `supportsFamily:MTLGPUFamilyMetal3`.
    pub metal3_family: bool,
    /// `supportsFamily:MTLGPUFamilyMetal4`.
    pub metal4_family: bool,
    /// `nvMTLGateObjectsEnabled()`: the MTL4 object graph.
    pub metal4_objects: bool,
    /// `supportsMeshShaders` (`NVMTLDevice.m:6214`): the Metal3 family.
    pub mesh_shaders: bool,
    /// Mesh pipelines can be built under the `NVMTL_MESH` gate.
    /// This is not a claim that the draw output is correct.
    pub mesh_pipeline: bool,
    /// Tessellation (`NVMTLDevice.m:1307-1308, 1714-1728`). Implemented
    /// independently of the Metal3 family bit.
    pub tessellation: bool,
    /// `supportsPlacementSparse` — refused (`NVMTLDevice.m:6329`).
    pub sparse_resources: bool,
    /// `supportsRaytracing` — refused (`NVMTLDevice.m:6334`).
    pub ray_tracing: bool,
    /// `supportsRaytracingFromRender` — refused (`NVMTLDevice.m:6335`).
    pub ray_tracing_from_render: bool,
    /// `supportsPrimitiveMotionBlur` — refused (`NVMTLDevice.m:6336`).
    pub primitive_motion_blur: bool,
    /// Tile shading — refused: `tilePipeline` is `0` in the capability record
    /// (`NVMTLDevice.m:6258`) and `tileWidth`/`tileHeight` are `0`
    /// (`NVMTLDevice.m:8635-8636`).
    pub tile_shading: bool,
    /// Machine learning — refused (`NVMTLDevice.m:6259`).
    pub machine_learning: bool,
    /// `supportsBinaryArchives` (`NVMTLDevice.m:6338`).
    pub binary_archives: bool,
    /// `hasUnifiedMemory` A/B hook (`NVMTLDevice.m:8720`), not a real property
    /// of this device.
    pub unified_memory: bool,
    /// `supportsResourceHeaps` (`NVMTLDevice.m:6289`).
    pub resource_heaps: bool,
    /// `supportsArgumentBuffers` (`NVMTLDevice.m:6288`).
    pub argument_buffers: bool,
    /// `argumentBuffersSupport` (`NVMTLDevice.m:7943`).
    pub argument_buffers_tier: ArgumentBuffersTier,
    /// `supportsFunctionPointers` (`NVMTLDevice.m:6293`).
    pub function_pointers: bool,
    /// `supportsFunctionPointersFromRender` — refused (`NVMTLDevice.m:6337`).
    pub function_pointers_from_render: bool,
    /// `supportsDynamicLibraries` — refused (`NVMTLDevice.m:6290`).
    pub dynamic_libraries: bool,
    /// `supportsStatefulDynamicLibraries` — refused (`NVMTLDevice.m:6291`).
    pub stateful_dynamic_libraries: bool,
    /// `supportsRenderDynamicLibraries` — refused (`NVMTLDevice.m:6292`).
    pub render_dynamic_libraries: bool,
    /// `readWriteTextureSupport` (`NVMTLDevice.m:7946`).
    pub read_write_texture_tier: ReadWriteTextureTier,
    /// `supportsSharedTextureHandles` — refused (`NVMTLDevice.m:6339`).
    pub shared_texture_handles: bool,
    /// `areProgrammableSamplePositionsSupported` — refused
    /// (`NVMTLDevice.m:6340`).
    pub programmable_sample_positions: bool,
    /// `supportsPullModelInterpolation` (`NVMTLDevice.m:6330`).
    pub pull_model_interpolation: bool,
    /// `supportsShaderBarycentricCoordinates` (`NVMTLDevice.m:6331`).
    pub shader_barycentric_coordinates: bool,
    /// `isMagicMipmapSupported` — refused (`NVMTLDevice.m:6287`).
    pub magic_mipmap: bool,
    /// `isDepth24Stencil8PixelFormatSupported` = `!nvGspNative615()`
    /// (`NVMTLDevice.m:6343`).
    pub depth24_stencil8: bool,
    /// `supportsOpenGL` (`NVMTLDevice.m:6275-6285`).
    pub opengl: bool,
    /// `maxThreadsPerThreadgroup`.
    pub max_threads_per_threadgroup: [u32; 3],
    /// `maxThreadgroupMemoryLength`.
    pub max_threadgroup_memory_length: u32,
    /// `maxBufferLength`.
    pub max_buffer_length: u64,
    /// Largest supported sample count.
    pub max_sample_count: u32,
}

impl Capabilities {
    /// Nothing is advertised when there is no device.
    pub const fn absent() -> Self {
        Self {
            families: AdvertisedFamilies::EMPTY,
            metal3_family: false,
            metal4_family: false,
            metal4_objects: false,
            mesh_shaders: false,
            mesh_pipeline: false,
            tessellation: false,
            sparse_resources: false,
            ray_tracing: false,
            ray_tracing_from_render: false,
            primitive_motion_blur: false,
            tile_shading: false,
            machine_learning: false,
            binary_archives: false,
            unified_memory: false,
            resource_heaps: false,
            argument_buffers: false,
            argument_buffers_tier: ArgumentBuffersTier::One,
            function_pointers: false,
            function_pointers_from_render: false,
            dynamic_libraries: false,
            stateful_dynamic_libraries: false,
            render_dynamic_libraries: false,
            read_write_texture_tier: ReadWriteTextureTier::None,
            shared_texture_handles: false,
            programmable_sample_positions: false,
            pull_model_interpolation: false,
            shader_barycentric_coordinates: false,
            magic_mipmap: false,
            depth24_stencil8: false,
            opengl: false,
            max_threads_per_threadgroup: MAX_THREADS_PER_THREADGROUP,
            max_threadgroup_memory_length: MAX_THREADGROUP_MEMORY_LENGTH,
            max_buffer_length: MAX_BUFFER_LENGTH,
            max_sample_count: MAX_SAMPLE_COUNT,
        }
    }

    /// Resolve the capabilities for one process and device.
    ///
    /// Families come from [`decide`], so this cannot disagree with the
    /// advertisement path.
    pub fn resolve(
        device_present: bool,
        flags: &PerProcessFlags,
        receipts: &NvramReceipts,
        device: DeviceTraits,
    ) -> Self {
        if !device_present {
            return Self::absent();
        }
        let families = decide(device_present, flags, receipts);
        let gates = FamilyGates::from_sources(flags, receipts);
        let metal3_family = families.contains(GpuFamily::Metal3);
        let metal4_family = families.contains(GpuFamily::Metal4);
        Self {
            families,
            metal3_family,
            metal4_family,
            metal4_objects: gates.objects_enabled(),
            mesh_shaders: metal3_family,
            mesh_pipeline: flags.mesh.pipeline_enabled(device.native_gsp_615),
            tessellation: true,
            sparse_resources: false,
            ray_tracing: false,
            ray_tracing_from_render: false,
            primitive_motion_blur: false,
            tile_shading: false,
            machine_learning: false,
            binary_archives: true,
            unified_memory: flags.unified_memory,
            resource_heaps: true,
            argument_buffers: true,
            argument_buffers_tier: ArgumentBuffersTier::Two,
            function_pointers: true,
            function_pointers_from_render: false,
            dynamic_libraries: false,
            stateful_dynamic_libraries: false,
            render_dynamic_libraries: false,
            read_write_texture_tier: ReadWriteTextureTier::Two,
            shared_texture_handles: false,
            programmable_sample_positions: false,
            pull_model_interpolation: true,
            shader_barycentric_coordinates: true,
            magic_mipmap: false,
            depth24_stencil8: !device.native_gsp_615,
            opengl: flags.opengl,
            max_threads_per_threadgroup: MAX_THREADS_PER_THREADGROUP,
            max_threadgroup_memory_length: MAX_THREADGROUP_MEMORY_LENGTH,
            max_buffer_length: MAX_BUFFER_LENGTH,
            max_sample_count: MAX_SAMPLE_COUNT,
        }
    }

    /// The advertised family set.
    pub const fn families(&self) -> AdvertisedFamilies {
        self.families
    }

    /// `-[NVMTLDevice supportsFamily:]` for a named family.
    pub const fn supports_family(&self, family: GpuFamily) -> bool {
        self.families.contains(family)
    }

    /// `supportsFamily:` for a raw `MTLGPUFamily` value.
    pub const fn supports_family_raw(&self, raw: u32) -> bool {
        self.families.supports_family_raw(raw)
    }

    /// `supportsSampleCount:` (`NVMTLDevice.m:6286`).
    pub const fn supports_sample_count(&self, count: u32) -> bool {
        matches!(count, 1 | 2 | 4 | 8)
    }
}
