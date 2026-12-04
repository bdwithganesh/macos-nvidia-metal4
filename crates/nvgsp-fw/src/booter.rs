//! NVIDIA HS Falcon firmware wrapper parsing (`Booter Load` / `Booter Unload`).
//!
//! Source: `NVGspCore/NVGspBooter.hpp` (whole file, 93 lines) and
//! `NVGspCore/NVGspBooterStaging.hpp:9-51`.
//!
//! The 570.144 AD10x unload blob is parsed by the same function
//! (`NVGspControl.cpp:16304-16307`). No NVIDIA firmware is bundled: callers
//! pass bytes read from the user's own `linux-firmware` copy.

use core::mem::{offset_of, size_of};

use crate::util::{put_u32, u32_at};

/// `sizeof(FirmwareWrapperHeader)` (`NVGspBooter.hpp:35`).
pub const WRAPPER_HEADER_BYTES: usize = 24;
/// `sizeof(HsHeaderV2)` (`NVGspBooter.hpp:36`).
pub const HS_HEADER_V2_BYTES: usize = 36;
/// `sizeof(FalconLayout)` (`NVGspBooter.hpp:37`).
pub const FALCON_LAYOUT_BYTES: usize = 36;
/// `wrapper.vendor` (`NVGspBooter.hpp:51`).
pub const WRAPPER_VENDOR_NVIDIA: u32 = 0x10de;
/// `wrapper.version` (`NVGspBooter.hpp:51`).
pub const WRAPPER_VERSION: u32 = 1;
/// `hs.metadataSize` (`NVGspBooter.hpp:55`).
pub const HS_METADATA_BYTES: u32 = 12;
/// Bytes per RSA-3K signature (`NVGspBooter.hpp:72`).
pub const SIGNATURE_BYTES: u32 = 384;

/// `struct FirmwareWrapperHeader` (`NVGspBooter.hpp:10-12`), 24 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FirmwareWrapperHeader {
    pub vendor: u32,
    pub version: u32,
    pub total_size: u32,
    pub descriptor_offset: u32,
    pub image_offset: u32,
    pub image_size: u32,
}

const _: () = assert!(size_of::<FirmwareWrapperHeader>() == WRAPPER_HEADER_BYTES);

/// `struct HsHeaderV2` (`NVGspBooter.hpp:13-18`), 36 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HsHeaderV2 {
    pub signatures_offset: u32,
    pub signatures_size: u32,
    pub patch_location_offset: u32,
    pub patch_signature_offset: u32,
    pub metadata_offset: u32,
    pub metadata_size: u32,
    pub signature_count_offset: u32,
    pub header_offset: u32,
    pub header_size: u32,
}

const _: () = assert!(size_of::<HsHeaderV2>() == HS_HEADER_V2_BYTES);

/// `struct FalconLayout` (`NVGspBooter.hpp:19-22`), 36 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FalconLayout {
    pub os_code_offset: u32,
    pub os_code_size: u32,
    pub os_data_offset: u32,
    pub os_data_size: u32,
    pub app_count: u32,
    pub app_code_offset: u32,
    pub app_code_size: u32,
    pub app_data_offset: u32,
    pub app_data_size: u32,
}

const _: () = assert!(size_of::<FalconLayout>() == FALCON_LAYOUT_BYTES);
const _: () = assert!(offset_of!(FalconLayout, app_code_offset) == 20);

impl FirmwareWrapperHeader {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..WRAPPER_HEADER_BYTES)?;
        Some(Self {
            vendor: u32_at(b, 0)?,
            version: u32_at(b, 4)?,
            total_size: u32_at(b, 8)?,
            descriptor_offset: u32_at(b, 12)?,
            image_offset: u32_at(b, 16)?,
            image_size: u32_at(b, 20)?,
        })
    }

    /// Encode for fixtures/tests, mirroring the field order.
    pub fn encode(&self, out: &mut [u8]) -> bool {
        put_u32(out, 0, self.vendor)
            && put_u32(out, 4, self.version)
            && put_u32(out, 8, self.total_size)
            && put_u32(out, 12, self.descriptor_offset)
            && put_u32(out, 16, self.image_offset)
            && put_u32(out, 20, self.image_size)
    }
}

impl HsHeaderV2 {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..HS_HEADER_V2_BYTES)?;
        Some(Self {
            signatures_offset: u32_at(b, 0)?,
            signatures_size: u32_at(b, 4)?,
            patch_location_offset: u32_at(b, 8)?,
            patch_signature_offset: u32_at(b, 12)?,
            metadata_offset: u32_at(b, 16)?,
            metadata_size: u32_at(b, 20)?,
            signature_count_offset: u32_at(b, 24)?,
            header_offset: u32_at(b, 28)?,
            header_size: u32_at(b, 32)?,
        })
    }

    /// Encode for fixtures/tests, mirroring the field order.
    pub fn encode(&self, out: &mut [u8]) -> bool {
        put_u32(out, 0, self.signatures_offset)
            && put_u32(out, 4, self.signatures_size)
            && put_u32(out, 8, self.patch_location_offset)
            && put_u32(out, 12, self.patch_signature_offset)
            && put_u32(out, 16, self.metadata_offset)
            && put_u32(out, 20, self.metadata_size)
            && put_u32(out, 24, self.signature_count_offset)
            && put_u32(out, 28, self.header_offset)
            && put_u32(out, 32, self.header_size)
    }
}

impl FalconLayout {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..FALCON_LAYOUT_BYTES)?;
        Some(Self {
            os_code_offset: u32_at(b, 0)?,
            os_code_size: u32_at(b, 4)?,
            os_data_offset: u32_at(b, 8)?,
            os_data_size: u32_at(b, 12)?,
            app_count: u32_at(b, 16)?,
            app_code_offset: u32_at(b, 20)?,
            app_code_size: u32_at(b, 24)?,
            app_data_offset: u32_at(b, 28)?,
            app_data_size: u32_at(b, 32)?,
        })
    }

    /// Encode for tests/fixtures. `false` if `out` is shorter than 36 bytes.
    pub fn encode(&self, out: &mut [u8]) -> bool {
        put_u32(out, 0, self.os_code_offset)
            && put_u32(out, 4, self.os_code_size)
            && put_u32(out, 8, self.os_data_offset)
            && put_u32(out, 12, self.os_data_size)
            && put_u32(out, 16, self.app_count)
            && put_u32(out, 20, self.app_code_offset)
            && put_u32(out, 24, self.app_code_size)
            && put_u32(out, 28, self.app_data_offset)
            && put_u32(out, 32, self.app_data_size)
    }
}

/// `struct BooterView` (`NVGspBooter.hpp:23-34`). `image_size` mirrors
/// `wrapper.imageSize`; `image.len()` is equal to it by construction.
#[derive(Clone, Copy, Debug)]
pub struct BooterView<'a> {
    pub image: &'a [u8],
    pub image_size: u32,
    pub signatures: &'a [u8],
    pub signature_size: u32,
    pub signature_count: u32,
    pub patch_location: u32,
    pub fuse_version: u32,
    pub engine_id: u32,
    pub ucode_id: u32,
    pub layout: FalconLayout,
}

/// Failure kinds of [`parse_booter_load`], one per `return false` in
/// `NVGspBooter.hpp:44-78`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BooterParseError {
    /// `bytes < sizeof(FirmwareWrapperHeader) + sizeof(HsHeaderV2)`.
    TooShort { bytes: usize },
    /// `wrapper.vendor != 0x10de`.
    BadVendor { vendor: u32 },
    /// `wrapper.version != 1`.
    BadVersion { version: u32 },
    /// `wrapper.descriptorOffset != sizeof(wrapper)`.
    BadDescriptorOffset { offset: u32 },
    /// `wrapper.totalSize < bytes`.
    TotalSizeTooSmall { declared: u32, actual: u64 },
    /// `!contained(wrapper.imageOffset, wrapper.imageSize, bytes)`.
    ImageOutOfRange { offset: u32, size: u32, bytes: u64 },
    /// `hs.headerSize != sizeof(FalconLayout)`.
    BadLayoutSize { size: u32 },
    /// `hs.metadataSize != 12`.
    BadMetadataSize { size: u32 },
    /// One of the `contained(...)` checks against `wrapper.imageOffset`.
    HeaderFieldOutOfRange {
        field: &'static str,
        offset: u32,
        size: u32,
        limit: u32,
    },
    /// `patchSignature != 0`.
    PatchSignatureNotZero { value: u32 },
    /// `!signatureCount`.
    NoSignatures,
    /// `hs.signaturesSize % signatureCount != 0` or per-signature size != 384.
    BadSignatureSize { size: u32, count: u32 },
    /// `layout.appCount != 1`.
    BadAppCount { count: u32 },
    /// `patchLocation < layout.osDataOffset || patchLocation >= wrapper.imageSize`.
    BadPatchLocation { location: u32, image_size: u32 },
    /// One of the four `contained(layout.*, ..., wrapper.imageSize)` checks.
    LayoutOutOfRange {
        field: &'static str,
        offset: u32,
        size: u32,
        image_size: u32,
    },
}

impl core::fmt::Display for BooterParseError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for BooterParseError {}

/// `contained` (`NVGspBooter.hpp:39-41`): `offset <= bytes && size <= bytes - offset`.
#[inline]
pub fn contained(offset: u32, size: u32, bytes: u64) -> bool {
    u64::from(offset) <= bytes && u64::from(size) <= bytes - u64::from(offset)
}

/// `parseBooterLoad` (`NVGspBooter.hpp:43-84`).
pub fn parse_booter_load(data: &[u8]) -> Result<BooterView<'_>, BooterParseError> {
    let bytes = data.len() as u64;
    if data.len() < WRAPPER_HEADER_BYTES + HS_HEADER_V2_BYTES {
        return Err(BooterParseError::TooShort { bytes: data.len() });
    }
    let wrapper = FirmwareWrapperHeader::decode(data)
        .ok_or(BooterParseError::TooShort { bytes: data.len() })?;
    let hs = HsHeaderV2::decode(&data[WRAPPER_HEADER_BYTES..])
        .ok_or(BooterParseError::TooShort { bytes: data.len() })?;
    if wrapper.vendor != WRAPPER_VENDOR_NVIDIA {
        return Err(BooterParseError::BadVendor {
            vendor: wrapper.vendor,
        });
    }
    if wrapper.version != WRAPPER_VERSION {
        return Err(BooterParseError::BadVersion {
            version: wrapper.version,
        });
    }
    if wrapper.descriptor_offset != WRAPPER_HEADER_BYTES as u32 {
        return Err(BooterParseError::BadDescriptorOffset {
            offset: wrapper.descriptor_offset,
        });
    }
    if u64::from(wrapper.total_size) < bytes {
        return Err(BooterParseError::TotalSizeTooSmall {
            declared: wrapper.total_size,
            actual: bytes,
        });
    }
    if !contained(wrapper.image_offset, wrapper.image_size, bytes) {
        return Err(BooterParseError::ImageOutOfRange {
            offset: wrapper.image_offset,
            size: wrapper.image_size,
            bytes,
        });
    }
    if hs.header_size != FALCON_LAYOUT_BYTES as u32 {
        return Err(BooterParseError::BadLayoutSize {
            size: hs.header_size,
        });
    }
    if hs.metadata_size != HS_METADATA_BYTES {
        return Err(BooterParseError::BadMetadataSize {
            size: hs.metadata_size,
        });
    }
    let limit = wrapper.image_offset;
    for (field, offset, size) in [
        ("signatures", hs.signatures_offset, hs.signatures_size),
        ("patchLocation", hs.patch_location_offset, 4),
        ("patchSignature", hs.patch_signature_offset, 4),
        ("metadata", hs.metadata_offset, HS_METADATA_BYTES),
        ("signatureCount", hs.signature_count_offset, 4),
        ("header", hs.header_offset, hs.header_size),
    ] {
        if !contained(offset, size, u64::from(limit)) {
            return Err(BooterParseError::HeaderFieldOutOfRange {
                field,
                offset,
                size,
                limit,
            });
        }
    }

    let patch_location = u32_at(data, hs.patch_location_offset as usize)
        .ok_or(BooterParseError::TooShort { bytes: data.len() })?;
    let patch_signature = u32_at(data, hs.patch_signature_offset as usize)
        .ok_or(BooterParseError::TooShort { bytes: data.len() })?;
    let fuse_version = u32_at(data, hs.metadata_offset as usize)
        .ok_or(BooterParseError::TooShort { bytes: data.len() })?;
    let engine_id = u32_at(data, hs.metadata_offset as usize + 4)
        .ok_or(BooterParseError::TooShort { bytes: data.len() })?;
    let ucode_id = u32_at(data, hs.metadata_offset as usize + 8)
        .ok_or(BooterParseError::TooShort { bytes: data.len() })?;
    let signature_count = u32_at(data, hs.signature_count_offset as usize)
        .ok_or(BooterParseError::TooShort { bytes: data.len() })?;
    let layout = FalconLayout::decode(&data[hs.header_offset as usize..])
        .ok_or(BooterParseError::TooShort { bytes: data.len() })?;

    if patch_signature != 0 {
        return Err(BooterParseError::PatchSignatureNotZero {
            value: patch_signature,
        });
    }
    if signature_count == 0
        || hs.signatures_size % signature_count != 0
        || hs.signatures_size / signature_count != SIGNATURE_BYTES
    {
        return Err(BooterParseError::BadSignatureSize {
            size: hs.signatures_size,
            count: signature_count,
        });
    }
    if layout.app_count != 1 {
        return Err(BooterParseError::BadAppCount {
            count: layout.app_count,
        });
    }
    if patch_location < layout.os_data_offset || patch_location >= wrapper.image_size {
        return Err(BooterParseError::BadPatchLocation {
            location: patch_location,
            image_size: wrapper.image_size,
        });
    }
    for (field, offset, size) in [
        ("osCode", layout.os_code_offset, layout.os_code_size),
        ("osData", layout.os_data_offset, layout.os_data_size),
        ("appCode", layout.app_code_offset, layout.app_code_size),
        ("appData", layout.app_data_offset, layout.app_data_size),
    ] {
        if !contained(offset, size, u64::from(wrapper.image_size)) {
            return Err(BooterParseError::LayoutOutOfRange {
                field,
                offset,
                size,
                image_size: wrapper.image_size,
            });
        }
    }

    let image_start = wrapper.image_offset as usize;
    let image_end = image_start + wrapper.image_size as usize;
    let sig_start = hs.signatures_offset as usize;
    let sig_end = sig_start + hs.signatures_size as usize;
    Ok(BooterView {
        image: &data[image_start..image_end],
        image_size: wrapper.image_size,
        signatures: &data[sig_start..sig_end],
        signature_size: hs.signatures_size / signature_count,
        signature_count,
        patch_location,
        fuse_version,
        engine_id,
        ucode_id,
        layout,
    })
}

/// `signatureForFuse` (`NVGspBooter.hpp:86-91`): signature `count - 1 - fuse`.
pub fn signature_for_fuse<'a>(view: &BooterView<'a>, fuse_version: u32) -> Option<&'a [u8]> {
    if view.signatures.is_empty() || fuse_version >= view.signature_count {
        return None;
    }
    let index = view.signature_count - 1 - fuse_version;
    let start = index as usize * view.signature_size as usize;
    let end = start.checked_add(view.signature_size as usize)?;
    view.signatures.get(start..end)
}

/// Numeric `lastError_` values of `BooterStaging::stage`
/// (`NVGspBooterStaging.hpp:12-42`). 100 + `DmaBuffer::lastError()` is
/// hardware-specific and is not reproduced; the base value is kept so callers
/// can classify it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum BooterStageFailure {
    /// `lastError_ = 1`: invalid view (`NVGspBooterStaging.hpp:13-18`).
    InvalidView = 1,
    /// `lastError_ = 2`: `signatureForFuse` returned null (`:19-20`).
    NoSignatureForFuse = 2,
    /// `lastError_ = 100 + DmaBuffer::lastError()` (`:24-27`); allocation
    /// itself is deferred to the driver.
    AllocateBase = 100,
    /// `lastError_ = 200`: `image_.bytes()` was null (`:30-33`).
    NullBytes = 200,
    /// `lastError_ = 201`: `syncToDevice` failed (`:38-41`).
    Sync = 201,
}

/// Pure part of `BooterStaging::stage`: the validation and the exact values
/// the C++ computes before touching DMA memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BooterStagingPlan {
    /// `(size_t(view.imageSize) + 4095) & ~size_t(4095)` — promoted to 64-bit
    /// before the addition, the 0.180.12 fix (`NVGspBooterStaging.hpp:20-23`).
    pub allocation: u64,
    pub image_size: u32,
    pub patch_location: u32,
    /// `view.signatureCount - 1 - fuseVersion` (`:48`).
    pub selected_signature: u32,
    pub engine_id: u32,
    pub ucode_id: u32,
    pub layout: FalconLayout,
}

/// `BooterStaging::stage` validation (`NVGspBooterStaging.hpp:12-50`) without
/// the DMA allocation/sync steps.
pub fn stage_checks(
    view: &BooterView<'_>,
    fuse_version: u32,
    ready: bool,
) -> Result<BooterStagingPlan, BooterStageFailure> {
    if ready
        || view.image.is_empty()
        || view.image_size == 0
        || view.signatures.is_empty()
        || view.signature_size == 0
        || view.patch_location > view.image_size
        || view.signature_size > view.image_size - view.patch_location
    {
        return Err(BooterStageFailure::InvalidView);
    }
    if signature_for_fuse(view, fuse_version).is_none() {
        return Err(BooterStageFailure::NoSignatureForFuse);
    }
    Ok(BooterStagingPlan {
        allocation: (u64::from(view.image_size) + 4095) & !4095,
        image_size: view.image_size,
        patch_location: view.patch_location,
        selected_signature: view.signature_count - 1 - fuse_version,
        engine_id: view.engine_id,
        ucode_id: view.ucode_id,
        layout: view.layout,
    })
}
