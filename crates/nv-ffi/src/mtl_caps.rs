//! `shims/include/nv_mtl_caps.h` — the `nvmtl-caps` C ABI.
//!
//! The crate is pure policy: the ObjC shim reads `getenv`/NVRAM/stat and
//! passes the values in. The wrapper does the same: it never touches the
//! environment, and the two `const char *` entry points only parse the string
//! the caller already has.
//!
//! `AdvertisedFamilies` deliberately exposes no mask constructor, so
//! [`mask_of`] rebuilds the 8-bit mask from the public `contains` +
//! `advertised_index` accessors, and [`supports_family`] decodes it with the
//! same `GpuFamily::from_raw` rules as `AdvertisedFamilies::supports_family_raw`.
//! Both directions use only public API and are exact.

use core::mem::size_of;

use nvmtl_caps::{
    ADVERTISABLE_FAMILIES, AdvertisedFamilies, Capabilities, DEFAULT_FEATURE_PROFILE, DeviceTraits,
    GpuFamily, MeshOptIn, NvramReceipts, PerProcessFlags, ReceiptState, decide, decide_per_process,
    env_flag, family_name, parse_feature_profile, receipt_file_honored,
    recommended_max_working_set,
};

use crate::common::{
    NV_CRATE_MTL_CAPS, NV_ERR_ABI, NV_ERR_BAD_ARGUMENT, NV_ERR_NO_SPACE, NV_ERR_RANGE, NV_OK,
    NvAbi, abi_info, hdr_for, input_covers, output_fits,
};

/// `NV_MTL_MESH_DEFAULT`.
pub const NV_MTL_MESH_DEFAULT: u32 = 0;
/// `NV_MTL_MESH_OFF`.
pub const NV_MTL_MESH_OFF: u32 = 1;
/// `NV_MTL_MESH_ON`.
pub const NV_MTL_MESH_ON: u32 = 2;

/// `NV_MTL_RECEIPT_ABSENT`.
pub const NV_MTL_RECEIPT_ABSENT: u32 = 0;
/// `NV_MTL_RECEIPT_OFF`.
pub const NV_MTL_RECEIPT_OFF: u32 = 1;
/// `NV_MTL_RECEIPT_ON`.
pub const NV_MTL_RECEIPT_ON: u32 = 2;

// ---------------------------------------------------------------------------
// ABI images
// ---------------------------------------------------------------------------

/// `nv_mtl_caps_flags` (44 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvMtlCapsFlags {
    /// Const input header.
    pub hdr: NvAbi,
    /// `NVMTL_METAL3` via the first-byte rule.
    pub metal3: u32,
    /// `NVMTL_METAL4`.
    pub metal4: u32,
    /// `NVMTL_METAL4_FAMILY`.
    pub metal4_family: u32,
    /// `NVMTL_MESH` tri-state (`nv_mtl_mesh`).
    pub mesh: u32,
    /// `NVMTL_UNIFIED` presence.
    pub unified_memory: u32,
    /// `NVMTL_OPENGL != "0"`.
    pub opengl: u32,
    /// `NVMTL_FEATURE_PROFILE`, default `0x2711`.
    pub feature_profile: u32,
}

/// `nv_mtl_caps_receipts` (24 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvMtlCapsReceipts {
    /// Const input header.
    pub hdr: NvAbi,
    /// `nvmtl-metal3` (`nv_mtl_receipt`).
    pub metal3: u32,
    /// `nvmtl-metal4`.
    pub metal4: u32,
}

/// `nv_mtl_caps_families` (24 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvMtlCapsFamilies {
    /// ABI header.
    pub hdr: NvAbi,
    /// 8-bit mask over `ADVERTISABLE_FAMILIES`.
    pub mask: u32,
    /// Number of advertised families.
    pub count: u32,
}

/// `nv_mtl_caps_capabilities` (176 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NvMtlCapsCapabilities {
    /// ABI header.
    pub hdr: NvAbi,
    /// Advertised family mask.
    pub families_mask: u32,
    /// `supportsFamily:MTLGPUFamilyMetal3`.
    pub metal3_family: u32,
    /// `supportsFamily:MTLGPUFamilyMetal4`.
    pub metal4_family: u32,
    /// MTL4 object graph.
    pub metal4_objects: u32,
    /// `supportsMeshShaders`.
    pub mesh_shaders: u32,
    /// Mesh pipelines can be built under `NVMTL_MESH`.
    pub mesh_pipeline: u32,
    /// Tessellation.
    pub tessellation: u32,
    /// Refused.
    pub sparse_resources: u32,
    /// Refused.
    pub ray_tracing: u32,
    /// Refused.
    pub ray_tracing_from_render: u32,
    /// Refused.
    pub primitive_motion_blur: u32,
    /// Refused.
    pub tile_shading: u32,
    /// Refused.
    pub machine_learning: u32,
    /// `supportsBinaryArchives`.
    pub binary_archives: u32,
    /// `hasUnifiedMemory` A/B hook.
    pub unified_memory: u32,
    /// `supportsResourceHeaps`.
    pub resource_heaps: u32,
    /// `supportsArgumentBuffers`.
    pub argument_buffers: u32,
    /// `argumentBuffersSupport` (1 or 2).
    pub argument_buffers_tier: u32,
    /// `supportsFunctionPointers`.
    pub function_pointers: u32,
    /// Refused.
    pub function_pointers_from_render: u32,
    /// Refused.
    pub dynamic_libraries: u32,
    /// Refused.
    pub stateful_dynamic_libraries: u32,
    /// Refused.
    pub render_dynamic_libraries: u32,
    /// `readWriteTextureSupport` (0, 1, 2).
    pub read_write_texture_tier: u32,
    /// Refused.
    pub shared_texture_handles: u32,
    /// Refused.
    pub programmable_sample_positions: u32,
    /// `supportsPullModelInterpolation`.
    pub pull_model_interpolation: u32,
    /// `supportsShaderBarycentricCoordinates`.
    pub shader_barycentric_coordinates: u32,
    /// Refused.
    pub magic_mipmap: u32,
    /// `!nvGspNative615()`.
    pub depth24_stencil8: u32,
    /// `supportsOpenGL`.
    pub opengl: u32,
    /// `maxThreadsPerThreadgroup`.
    pub max_threads_per_threadgroup: [u32; 3],
    /// `maxThreadgroupMemoryLength`.
    pub max_threadgroup_memory_length: u32,
    /// `maxSampleCount`.
    pub max_sample_count: u32,
    /// Reserved, zero.
    pub reserved: u32,
    /// `maxBufferLength`.
    pub max_buffer_length: u64,
}

// ---------------------------------------------------------------------------
// Conversions
// ---------------------------------------------------------------------------

/// Rebuilds the 8-bit family mask from the crate's public accessors.
fn mask_of(families: AdvertisedFamilies) -> u32 {
    let mut mask = 0u32;
    for family in ADVERTISABLE_FAMILIES {
        if families.contains(family) {
            if let Some(index) = family.advertised_index() {
                mask |= 1 << index;
            }
        }
    }
    mask
}

fn flags_of(value: &NvMtlCapsFlags) -> Result<PerProcessFlags, i32> {
    let mesh = match value.mesh {
        NV_MTL_MESH_DEFAULT => MeshOptIn::Default,
        NV_MTL_MESH_OFF => MeshOptIn::ForceOff,
        NV_MTL_MESH_ON => MeshOptIn::ForceOn,
        _ => return Err(NV_ERR_BAD_ARGUMENT),
    };
    Ok(PerProcessFlags {
        metal3: value.metal3 != 0,
        metal4: value.metal4 != 0,
        metal4_family: value.metal4_family != 0,
        mesh,
        unified_memory: value.unified_memory != 0,
        opengl: value.opengl != 0,
        feature_profile: value.feature_profile,
    })
}

fn receipts_of(value: &NvMtlCapsReceipts) -> Result<NvramReceipts, i32> {
    let metal3 = match value.metal3 {
        NV_MTL_RECEIPT_ABSENT => ReceiptState::Absent,
        NV_MTL_RECEIPT_OFF => ReceiptState::Off,
        NV_MTL_RECEIPT_ON => ReceiptState::On,
        _ => return Err(NV_ERR_BAD_ARGUMENT),
    };
    let metal4 = match value.metal4 {
        NV_MTL_RECEIPT_ABSENT => ReceiptState::Absent,
        NV_MTL_RECEIPT_OFF => ReceiptState::Off,
        NV_MTL_RECEIPT_ON => ReceiptState::On,
        _ => return Err(NV_ERR_BAD_ARGUMENT),
    };
    Ok(NvramReceipts { metal3, metal4 })
}

fn capabilities_of(capabilities: &Capabilities) -> NvMtlCapsCapabilities {
    NvMtlCapsCapabilities {
        hdr: hdr_for::<NvMtlCapsCapabilities>(NV_CRATE_MTL_CAPS),
        families_mask: mask_of(capabilities.families()),
        metal3_family: capabilities.metal3_family as u32,
        metal4_family: capabilities.metal4_family as u32,
        metal4_objects: capabilities.metal4_objects as u32,
        mesh_shaders: capabilities.mesh_shaders as u32,
        mesh_pipeline: capabilities.mesh_pipeline as u32,
        tessellation: capabilities.tessellation as u32,
        sparse_resources: capabilities.sparse_resources as u32,
        ray_tracing: capabilities.ray_tracing as u32,
        ray_tracing_from_render: capabilities.ray_tracing_from_render as u32,
        primitive_motion_blur: capabilities.primitive_motion_blur as u32,
        tile_shading: capabilities.tile_shading as u32,
        machine_learning: capabilities.machine_learning as u32,
        binary_archives: capabilities.binary_archives as u32,
        unified_memory: capabilities.unified_memory as u32,
        resource_heaps: capabilities.resource_heaps as u32,
        argument_buffers: capabilities.argument_buffers as u32,
        argument_buffers_tier: capabilities.argument_buffers_tier.value() as u32,
        function_pointers: capabilities.function_pointers as u32,
        function_pointers_from_render: capabilities.function_pointers_from_render as u32,
        dynamic_libraries: capabilities.dynamic_libraries as u32,
        stateful_dynamic_libraries: capabilities.stateful_dynamic_libraries as u32,
        render_dynamic_libraries: capabilities.render_dynamic_libraries as u32,
        read_write_texture_tier: capabilities.read_write_texture_tier.value() as u32,
        shared_texture_handles: capabilities.shared_texture_handles as u32,
        programmable_sample_positions: capabilities.programmable_sample_positions as u32,
        pull_model_interpolation: capabilities.pull_model_interpolation as u32,
        shader_barycentric_coordinates: capabilities.shader_barycentric_coordinates as u32,
        magic_mipmap: capabilities.magic_mipmap as u32,
        depth24_stencil8: capabilities.depth24_stencil8 as u32,
        opengl: capabilities.opengl as u32,
        max_threads_per_threadgroup: capabilities.max_threads_per_threadgroup,
        max_threadgroup_memory_length: capabilities.max_threadgroup_memory_length,
        max_sample_count: capabilities.max_sample_count,
        reserved: 0,
        max_buffer_length: capabilities.max_buffer_length,
    }
}

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

/// Fills `out` with `NV_CRATE_MTL_CAPS` and this build's version.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_abi_info(out: *mut NvAbi) -> i32 {
    abi_info(out, NV_CRATE_MTL_CAPS)
}

/// Number of functions declared in `nv_mtl_caps.h` (11).
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_function_count() -> i32 {
    11
}

/// `decide()`: device present, flags and NVRAM receipts.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_decide(
    device_present: u32,
    flags: *const NvMtlCapsFlags,
    receipts: *const NvMtlCapsReceipts,
    out: *mut NvMtlCapsFamilies,
) -> i32 {
    if flags.is_null() || receipts.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: all pointers are non-null; the two const inputs have their
    // headers checked before any field is read, `out` is writable.
    let (flags, receipts, out) = unsafe { (&*flags, &*receipts, &mut *out) };
    if !input_covers::<NvMtlCapsFlags>(&flags.hdr)
        || !input_covers::<NvMtlCapsReceipts>(&receipts.hdr)
    {
        return NV_ERR_ABI;
    }
    if !output_fits(&out.hdr, size_of::<NvMtlCapsFamilies>()) {
        return NV_ERR_ABI;
    }
    let flags = match flags_of(flags) {
        Ok(flags) => flags,
        Err(status) => return status,
    };
    let receipts = match receipts_of(receipts) {
        Ok(receipts) => receipts,
        Err(status) => return status,
    };
    let families = decide(device_present != 0, &flags, &receipts);
    *out = NvMtlCapsFamilies {
        hdr: hdr_for::<NvMtlCapsFamilies>(NV_CRATE_MTL_CAPS),
        mask: mask_of(families),
        count: families.len() as u32,
    };
    NV_OK
}

/// `decide_per_process()`: no receipt input.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_decide_process(
    device_present: u32,
    flags: *const NvMtlCapsFlags,
    out: *mut NvMtlCapsFamilies,
) -> i32 {
    if flags.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both pointers are non-null; `flags` is a const input with a
    // checked header, `out` is writable.
    let (flags, out) = unsafe { (&*flags, &mut *out) };
    if !input_covers::<NvMtlCapsFlags>(&flags.hdr) {
        return NV_ERR_ABI;
    }
    if !output_fits(&out.hdr, size_of::<NvMtlCapsFamilies>()) {
        return NV_ERR_ABI;
    }
    let flags = match flags_of(flags) {
        Ok(flags) => flags,
        Err(status) => return status,
    };
    let families = decide_per_process(device_present != 0, &flags);
    *out = NvMtlCapsFamilies {
        hdr: hdr_for::<NvMtlCapsFamilies>(NV_CRATE_MTL_CAPS),
        mask: mask_of(families),
        count: families.len() as u32,
    };
    NV_OK
}

/// `AdvertisedFamilies::supports_family_raw()` decoded from the mask.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_supports_family(
    set: *const NvMtlCapsFamilies,
    raw_family: u32,
    out_supported: *mut u32,
) -> i32 {
    if set.is_null() || out_supported.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: both pointers are non-null; `set` is a const input with a
    // checked header, `out_supported` is writable.
    let (set, out_supported) = unsafe { (&*set, &mut *out_supported) };
    if !input_covers::<NvMtlCapsFamilies>(&set.hdr) {
        return NV_ERR_ABI;
    }
    let supported = match GpuFamily::from_raw(raw_family) {
        Some(family) => match family.advertised_index() {
            Some(index) => set.mask & (1 << index) != 0,
            None => false,
        },
        None => false,
    };
    *out_supported = supported as u32;
    NV_OK
}

/// `Capabilities::resolve()`: the full record behind `nvCapabilityRecord`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_resolve(
    device_present: u32,
    flags: *const NvMtlCapsFlags,
    receipts: *const NvMtlCapsReceipts,
    native_gsp_615: u32,
    out: *mut NvMtlCapsCapabilities,
) -> i32 {
    if flags.is_null() || receipts.is_null() || out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    // SAFETY: all pointers are non-null; the const inputs have checked
    // headers, `out` is writable.
    let (flags, receipts, out) = unsafe { (&*flags, &*receipts, &mut *out) };
    if !input_covers::<NvMtlCapsFlags>(&flags.hdr)
        || !input_covers::<NvMtlCapsReceipts>(&receipts.hdr)
    {
        return NV_ERR_ABI;
    }
    if !output_fits(&out.hdr, size_of::<NvMtlCapsCapabilities>()) {
        return NV_ERR_ABI;
    }
    let flags = match flags_of(flags) {
        Ok(flags) => flags,
        Err(status) => return status,
    };
    let receipts = match receipts_of(receipts) {
        Ok(receipts) => receipts,
        Err(status) => return status,
    };
    let device = DeviceTraits {
        native_gsp_615: native_gsp_615 != 0,
    };
    let capabilities = Capabilities::resolve(device_present != 0, &flags, &receipts, device);
    *out = capabilities_of(&capabilities);
    NV_OK
}

/// `recommended_max_working_set()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_working_set(
    has_total: u32,
    vram_total_mb: i64,
    out_bytes: *mut u64,
) -> i32 {
    if out_bytes.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let total = if has_total != 0 {
        Some(vram_total_mb)
    } else {
        None
    };
    // SAFETY: `out_bytes` was checked non-null.
    unsafe { *out_bytes = recommended_max_working_set(total) };
    NV_OK
}

/// `family_name()`: NUL-terminated copy into the caller's buffer.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_family_name(raw_family: u32, out: *mut u8, cap: usize) -> i32 {
    if out.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let name = family_name(raw_family).as_bytes();
    let Some(required) = name.len().checked_add(1) else {
        return NV_ERR_RANGE;
    };
    if cap < required {
        return NV_ERR_NO_SPACE;
    }
    // SAFETY: `out` is non-null and `cap` was checked to hold the name plus its
    // NUL terminator; the C contract says the buffer is `cap` bytes.
    unsafe {
        core::ptr::copy_nonoverlapping(name.as_ptr(), out, name.len());
        *out.add(name.len()) = 0;
    }
    NV_OK
}

/// `env_flag()`.
///
/// `value == NULL` is the unset variable. Values are C byte strings; when the
/// bytes are valid UTF-8 the crate predicate is called, otherwise the same
/// first-byte rule is applied directly (`non-empty && first != '0'`) so a
/// non-UTF-8 environment value is not misreported.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_env_flag(value: *const core::ffi::c_char, out_on: *mut u32) -> i32 {
    if out_on.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let on = if value.is_null() {
        false
    } else {
        // SAFETY: non-null `value` is the C contract's NUL-terminated string.
        let bytes = unsafe { core::ffi::CStr::from_ptr(value) }.to_bytes();
        match core::str::from_utf8(bytes) {
            Ok(text) => env_flag(Some(text)),
            Err(_) => !bytes.is_empty() && bytes[0] != b'0',
        }
    };
    // SAFETY: `out_on` was checked non-null.
    unsafe { *out_on = on as u32 };
    NV_OK
}

/// `parse_feature_profile()`, with the header's unset default.
///
/// The header documents "base-0 strtoul semantics, default 0x2711"; the crate
/// helper returns 0 for `None`, and the default is chosen by its caller
/// (`PerProcessFlags::from_lookup`). This entry point is that caller: `NULL`
/// yields `DEFAULT_FEATURE_PROFILE`, a present but unparsable value yields 0.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_feature_profile(
    value: *const core::ffi::c_char,
    out_profile: *mut u32,
) -> i32 {
    if out_profile.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let profile = if value.is_null() {
        DEFAULT_FEATURE_PROFILE
    } else {
        // SAFETY: non-null `value` is the C contract's NUL-terminated string.
        let bytes = unsafe { core::ffi::CStr::from_ptr(value) }.to_bytes();
        match core::str::from_utf8(bytes) {
            Ok(text) => parse_feature_profile(Some(text)),
            Err(_) => 0,
        }
    };
    // SAFETY: `out_profile` was checked non-null.
    unsafe { *out_profile = profile };
    NV_OK
}

/// `receipt_file_honored()`.
#[unsafe(no_mangle)]
pub extern "C" fn nv_mtl_caps_receipt_honored(
    is_regular_file: u32,
    owner_uid: u32,
    mode: u32,
    out_honored: *mut u32,
) -> i32 {
    if out_honored.is_null() {
        return NV_ERR_BAD_ARGUMENT;
    }
    let honored = receipt_file_honored(is_regular_file != 0, owner_uid, mode);
    // SAFETY: `out_honored` was checked non-null.
    unsafe { *out_honored = honored as u32 };
    NV_OK
}
