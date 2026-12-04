//! `GspStaging::stage` validation and allocation plan.
//!
//! Source: `NVGspCore/NVGspStaging.hpp` (whole file, 102 lines). The DMA
//! allocations, writes and `syncToDevice` calls (`:26-48`) are hardware
//! operations and stay at the driver boundary; everything up to them — the
//! parameter validation, the radix layout and the exact allocation sizes — is
//! reproduced here.

use crate::wpr::{
    BootUcodeDesc, BootUcodeDescError, RadixError, RadixLayout, radix_layout, valid_boot_ucode_desc,
};

/// `metadata_.allocate(4096, true, ...)` (`NVGspStaging.hpp:30`).
pub const METADATA_BYTES: u64 = 4096;
/// `signatureBytes != 4096` (`NVGspStaging.hpp:22`).
pub const SIGNATURE_BYTES: u64 = 4096;
/// `fwBytes & 4095` / `bootBytes & 4095` (`NVGspStaging.hpp:21-22`).
pub const PAGE_ALIGN: u64 = 4096;

/// Failure kinds of [`gsp_staging_checks`], one per rejection in
/// `NVGspStaging.hpp:20-24`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GspStageError {
    /// `ready_` — the C++ refuses to stage twice.
    AlreadyReady,
    /// `!fwImage`.
    MissingFwImage,
    /// `!signature`.
    MissingSignature,
    /// `!bootImage`.
    MissingBootImage,
    /// `!fwBytes`.
    FwBytesZero,
    /// `(fwBytes & 4095)`.
    FwNotPageAligned { bytes: u64 },
    /// `signatureBytes != 4096`.
    SignatureSize { bytes: u64 },
    /// `!bootBytes`.
    BootBytesZero,
    /// `(bootBytes & 4095)`.
    BootNotPageAligned { bytes: u64 },
    /// `validBootUcodeDesc` rejected the descriptor.
    UcodeDesc(BootUcodeDescError),
    /// `radixLayout(fwBytes, ...)` rejected the image size.
    Radix(RadixError),
}

impl core::fmt::Display for GspStageError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for GspStageError {}

/// Allocation sizes of a staging run (`NVGspStaging.hpp:25-33`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GspStagingPlan {
    pub firmware_bytes: u64,
    pub signature_bytes: u64,
    pub bootloader_bytes: u64,
    pub metadata_bytes: u64,
    pub radix: RadixLayout,
}

/// Validation half of `GspStaging::stage` (`NVGspStaging.hpp:20-40`).
///
/// `has_*` stand in for the C++ null-pointer checks; the sizes are the
/// `fwBytes` / `signatureBytes` / `bootBytes` arguments.
#[allow(clippy::too_many_arguments)]
pub fn gsp_staging_checks(
    ready: bool,
    has_fw_image: bool,
    fw_bytes: u64,
    has_signature: bool,
    signature_bytes: u64,
    has_boot_image: bool,
    boot_bytes: u64,
    desc: &BootUcodeDesc,
) -> Result<GspStagingPlan, GspStageError> {
    if ready {
        return Err(GspStageError::AlreadyReady);
    }
    if !has_fw_image {
        return Err(GspStageError::MissingFwImage);
    }
    if !has_signature {
        return Err(GspStageError::MissingSignature);
    }
    if !has_boot_image {
        return Err(GspStageError::MissingBootImage);
    }
    if fw_bytes == 0 {
        return Err(GspStageError::FwBytesZero);
    }
    if fw_bytes & (PAGE_ALIGN - 1) != 0 {
        return Err(GspStageError::FwNotPageAligned { bytes: fw_bytes });
    }
    if signature_bytes != SIGNATURE_BYTES {
        return Err(GspStageError::SignatureSize {
            bytes: signature_bytes,
        });
    }
    if boot_bytes == 0 {
        return Err(GspStageError::BootBytesZero);
    }
    if boot_bytes & (PAGE_ALIGN - 1) != 0 {
        return Err(GspStageError::BootNotPageAligned { bytes: boot_bytes });
    }
    valid_boot_ucode_desc(desc, boot_bytes).map_err(GspStageError::UcodeDesc)?;
    let radix = radix_layout(fw_bytes).map_err(GspStageError::Radix)?;
    Ok(GspStagingPlan {
        firmware_bytes: fw_bytes,
        signature_bytes,
        bootloader_bytes: boot_bytes,
        metadata_bytes: METADATA_BYTES,
        radix,
    })
}
