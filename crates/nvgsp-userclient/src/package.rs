//! Package staging: what `commit` accepts and what `NVGspControl::stagePackage`
//! does with it (`NVGspControl.cpp:16259-16448`, `NVGspCore/NVGspPackage.hpp`).
//!
//! The container validation is ported one-to-one from `nvgsp::parsePackage`.
//! The single non-pure step inside it, `nvgsp::parseBooterLoad` (which owns the
//! Booter Load header format and lives with the firmware port), is taken as a
//! caller-supplied boolean so this crate never claims a parse it did not do.
//!
//! Two behaviours worth calling out, both real in the source:
//!
//! * a version-1 package parses but can never be staged: the `ucodes` view
//!   stays `nullptr`, and `stagePackage` rejects it with `kIOReturnBadMedia`;
//! * staging is one-shot per boot: a second `stagePackage` returns
//!   `kIOReturnExclusiveAccess` (`if (staged_) ...`).

use crate::error::IoReturn;

/// `nvgsp::kPackageMagic`.
pub const PACKAGE_MAGIC: [u8; 8] = *b"NVGSPKG\0";
/// `nvgsp::kPackageVersion`.
pub const PACKAGE_VERSION: u32 = 2;
/// `nvgsp::kPackageEntries`.
pub const PACKAGE_ENTRIES: u32 = 6;
/// `nvgsp::kPackageCapacity` (128 MiB).
pub const PACKAGE_CAPACITY: u64 = 128 << 20;
/// `sizeof(nvgsp::PackageHeader)`.
pub const HEADER_BYTES: u64 = 32;
/// `sizeof(nvgsp::PackageEntry)`.
pub const ENTRY_BYTES: u64 = 32;
/// Smallest parseable package (header + five v1 entries).
pub const MIN_PACKAGE_BYTES: u64 = HEADER_BYTES + 5 * ENTRY_BYTES;
/// `kPackageFwImage`.
pub const TYPE_FW_IMAGE: u32 = 1;
/// `kPackageSignature`.
pub const TYPE_SIGNATURE: u32 = 2;
/// `kPackageBootImage`.
pub const TYPE_BOOT_IMAGE: u32 = 3;
/// `kPackageBootDescriptor`.
pub const TYPE_BOOT_DESCRIPTOR: u32 = 4;
/// `kPackageBooterLoad`.
pub const TYPE_BOOTER_LOAD: u32 = 5;
/// `kPackageUcodes`.
pub const TYPE_UCODES: u32 = 6;

/// 1 MiB.
pub const FW_MIN_BYTES: u64 = 1 << 20;
/// 256 MiB.
pub const FW_MAX_BYTES: u64 = 256 << 20;
/// The signature entry must be exactly one page.
pub const SIGNATURE_BYTES: u64 = 4096;
/// Boot image minimum.
pub const BOOT_IMAGE_MIN_BYTES: u64 = 0x1000;
/// Boot image maximum.
pub const BOOT_IMAGE_MAX_BYTES: u64 = 1 << 20;
/// `sizeof(nvgsp::BootUcodeDesc)`.
pub const BOOT_DESCRIPTOR_BYTES: u64 = 84;
/// Booter Load maximum.
pub const BOOTER_LOAD_MAX_BYTES: u64 = 1 << 20;
/// Ucodes minimum (v2 only).
pub const UCODES_MIN_BYTES: u64 = 4096;
/// Ucodes maximum (v2 only).
pub const UCODES_MAX_BYTES: u64 = 96 << 20;

/// The six-entry header.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Header {
    /// `magic[8]`.
    pub magic: [u8; 8],
    /// `version`.
    pub version: u32,
    /// `entryCount`.
    pub entry_count: u32,
    /// `totalBytes`.
    pub total_bytes: u64,
    /// `reserved`, must be zero.
    pub reserved: u64,
}

/// One directory entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    /// Package type (`1..=count`).
    pub type_: u32,
    /// Must be zero.
    pub flags: u32,
    /// Payload offset.
    pub offset: u64,
    /// Payload size.
    pub size: u64,
    /// Must be zero.
    pub reserved: u64,
}

/// Successful parse: payload size per type, indexed by `type - 1`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PackageLayout {
    /// Version that decided the entry count (1 or 2).
    pub version: u32,
    /// Payload size for types 1..=6; index 5 is 0 for a v1 package.
    pub sizes: [u64; PACKAGE_ENTRIES as usize],
}

impl PackageLayout {
    /// Payload size of `type_`, if that entry exists.
    pub const fn size_of(&self, type_: u32) -> Option<u64> {
        if type_ == 0 || type_ > PACKAGE_ENTRIES {
            return None;
        }
        let size = self.sizes[(type_ - 1) as usize];
        if size == 0 { None } else { Some(size) }
    }

    /// Whether the package carries a `ucodes` entry (v2 only).
    pub const fn has_ucodes(&self) -> bool {
        self.sizes[(TYPE_UCODES - 1) as usize] != 0
    }
}

/// Everything `parsePackage` can reject.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PackageError {
    /// Shorter than header + five entries.
    TooShort,
    /// Longer than [`PACKAGE_CAPACITY`].
    TooLong,
    /// `magic` mismatch.
    Magic,
    /// `version` is neither 1 nor 2.
    Version,
    /// `entryCount` does not match the version.
    EntryCount,
    /// `totalBytes` differs from the supplied length.
    TotalBytes,
    /// `header.reserved` is non-zero.
    HeaderReserved,
    /// Entry type outside `1..=count`.
    TypeOutOfRange,
    /// `entry.flags` is non-zero.
    EntryFlags,
    /// `entry.reserved` is non-zero.
    EntryReserved,
    /// Entry payloads are not in increasing offset order.
    EntryOrder,
    /// `entry.offset` is not 8-byte aligned.
    EntryAlignment,
    /// `entry.offset`/`entry.size` leave the buffer.
    EntryOutOfBounds,
    /// `entry.size` is zero.
    EntryEmpty,
    /// Two entries claim the same type.
    DuplicateType,
    /// A type in `1..=count` has no entry.
    MissingEntry,
    /// `ucodes` size outside `[4096, 96 MiB]` (v2).
    UcodesSize,
    /// Firmware image size outside `[1 MiB, 256 MiB]`.
    FwImageSize,
    /// Signature entry is not 4096 bytes.
    SignatureSize,
    /// Boot image size outside `[0x1000, 1 MiB]`.
    BootImageSize,
    /// Boot descriptor is not 84 bytes.
    BootDescriptorSize,
    /// Booter Load is 1 MiB or larger.
    BooterLoadSize,
    /// `parseBooterLoad` rejected the Booter Load payload.
    BooterLoadInvalid,
}

impl PackageError {
    /// Stable identifier for tests and logs.
    pub const fn as_str(self) -> &'static str {
        match self {
            PackageError::TooShort => "package-too-short",
            PackageError::TooLong => "package-too-long",
            PackageError::Magic => "package-magic",
            PackageError::Version => "package-version",
            PackageError::EntryCount => "package-entry-count",
            PackageError::TotalBytes => "package-total-bytes",
            PackageError::HeaderReserved => "package-header-reserved",
            PackageError::TypeOutOfRange => "package-type",
            PackageError::EntryFlags => "package-entry-flags",
            PackageError::EntryReserved => "package-entry-reserved",
            PackageError::EntryOrder => "package-entry-order",
            PackageError::EntryAlignment => "package-entry-alignment",
            PackageError::EntryOutOfBounds => "package-entry-bounds",
            PackageError::EntryEmpty => "package-entry-empty",
            PackageError::DuplicateType => "package-duplicate-type",
            PackageError::MissingEntry => "package-missing-entry",
            PackageError::UcodesSize => "package-ucodes-size",
            PackageError::FwImageSize => "package-fw-size",
            PackageError::SignatureSize => "package-signature-size",
            PackageError::BootImageSize => "package-boot-image-size",
            PackageError::BootDescriptorSize => "package-boot-descriptor-size",
            PackageError::BooterLoadSize => "package-booter-load-size",
            PackageError::BooterLoadInvalid => "package-booter-load-invalid",
        }
    }
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn read_u64(bytes: &[u8], offset: usize) -> u64 {
    let mut word = [0u8; 8];
    word.copy_from_slice(&bytes[offset..offset + 8]);
    u64::from_le_bytes(word)
}

/// Read the fixed header. Requires at least [`HEADER_BYTES`].
pub fn read_header(bytes: &[u8]) -> Result<Header, PackageError> {
    if (bytes.len() as u64) < HEADER_BYTES {
        return Err(PackageError::TooShort);
    }
    let mut magic = [0u8; 8];
    magic.copy_from_slice(&bytes[0..8]);
    Ok(Header {
        magic,
        version: read_u32(bytes, 8),
        entry_count: read_u32(bytes, 12),
        total_bytes: read_u64(bytes, 16),
        reserved: read_u64(bytes, 24),
    })
}

fn read_entry(bytes: &[u8], offset: usize) -> Entry {
    Entry {
        type_: read_u32(bytes, offset),
        flags: read_u32(bytes, offset + 4),
        offset: read_u64(bytes, offset + 8),
        size: read_u64(bytes, offset + 16),
        reserved: read_u64(bytes, offset + 24),
    }
}

/// Port of `nvgsp::parsePackage` for the six-entry compile-time view.
///
/// `booter_load_valid` is the result of `nvgsp::parseBooterLoad` on the
/// `kPackageBooterLoad` payload; it is the only check this crate does not
/// perform itself.
pub fn parse(bytes: &[u8], booter_load_valid: bool) -> Result<PackageLayout, PackageError> {
    let length = bytes.len() as u64;
    if length < MIN_PACKAGE_BYTES {
        return Err(PackageError::TooShort);
    }
    if length > PACKAGE_CAPACITY {
        return Err(PackageError::TooLong);
    }
    let header = read_header(bytes)?;
    if header.magic != PACKAGE_MAGIC {
        return Err(PackageError::Magic);
    }
    let count: u32 = match header.version {
        1 => 5,
        PACKAGE_VERSION => PACKAGE_ENTRIES,
        _ => return Err(PackageError::Version),
    };
    if header.entry_count != count {
        return Err(PackageError::EntryCount);
    }
    if header.total_bytes != length {
        return Err(PackageError::TotalBytes);
    }
    if header.reserved != 0 {
        return Err(PackageError::HeaderReserved);
    }

    let payload_start = HEADER_BYTES + u64::from(count) * ENTRY_BYTES;
    let mut views: [Option<(u64, u64)>; PACKAGE_ENTRIES as usize] =
        [None; PACKAGE_ENTRIES as usize];
    let mut previous_end = payload_start;

    for index in 0..count {
        let at = (HEADER_BYTES + u64::from(index) * ENTRY_BYTES) as usize;
        let entry = read_entry(bytes, at);
        if entry.type_ < TYPE_FW_IMAGE || entry.type_ > count {
            return Err(PackageError::TypeOutOfRange);
        }
        if entry.flags != 0 {
            return Err(PackageError::EntryFlags);
        }
        if entry.reserved != 0 {
            return Err(PackageError::EntryReserved);
        }
        if entry.offset < previous_end {
            return Err(PackageError::EntryOrder);
        }
        if entry.offset & 7 != 0 {
            return Err(PackageError::EntryAlignment);
        }
        if entry.offset > length {
            return Err(PackageError::EntryOutOfBounds);
        }
        if entry.size > length - entry.offset {
            return Err(PackageError::EntryOutOfBounds);
        }
        if entry.size == 0 {
            return Err(PackageError::EntryEmpty);
        }
        let slot = (entry.type_ - 1) as usize;
        if views[slot].is_some() {
            return Err(PackageError::DuplicateType);
        }
        views[slot] = Some((entry.offset, entry.size));
        previous_end = entry.offset + entry.size;
    }

    if views[..count as usize].iter().any(Option::is_none) {
        return Err(PackageError::MissingEntry);
    }

    let mut sizes = [0u64; PACKAGE_ENTRIES as usize];
    for (index, view) in views.iter().enumerate() {
        if let Some((_, size)) = view {
            sizes[index] = *size;
        }
    }

    if count == PACKAGE_ENTRIES && !(UCODES_MIN_BYTES..=UCODES_MAX_BYTES).contains(&sizes[5]) {
        return Err(PackageError::UcodesSize);
    }
    if !(FW_MIN_BYTES..=FW_MAX_BYTES).contains(&sizes[0]) {
        return Err(PackageError::FwImageSize);
    }
    if sizes[1] != SIGNATURE_BYTES {
        return Err(PackageError::SignatureSize);
    }
    if !(BOOT_IMAGE_MIN_BYTES..=BOOT_IMAGE_MAX_BYTES).contains(&sizes[2]) {
        return Err(PackageError::BootImageSize);
    }
    if sizes[3] != BOOT_DESCRIPTOR_BYTES {
        return Err(PackageError::BootDescriptorSize);
    }
    if sizes[4] >= BOOTER_LOAD_MAX_BYTES {
        return Err(PackageError::BooterLoadSize);
    }
    if !booter_load_valid {
        return Err(PackageError::BooterLoadInvalid);
    }

    Ok(PackageLayout {
        version: header.version,
        sizes,
    })
}

/// Driver state `stagePackage` reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StageEnv {
    /// `pci_ != nullptr`.
    pub pci_present: bool,
    /// `staged_` - a package was already staged this boot.
    pub already_staged: bool,
    /// BAR0 register reads (`kUsableFbSizeMb`/`kVgaWorkspaceBase`/fuse) worked.
    pub registers_ok: bool,
    /// `kVgaWorkspaceBase`'s usable-framebuffer-size field.
    pub fb_size_mb: u32,
    /// `booter_.stage(...)` plus the Booter Unload stage succeeded.
    pub booter_staged: bool,
    /// `gsp_.stagePackage(...)` succeeded.
    pub gsp_staged: bool,
    /// `init_.stage(...)` succeeded.
    pub init_staged: bool,
}

impl Default for StageEnv {
    fn default() -> Self {
        StageEnv {
            pci_present: true,
            already_staged: false,
            registers_ok: true,
            fb_size_mb: 16384,
            booter_staged: true,
            gsp_staged: true,
            init_staged: true,
        }
    }
}

/// Result of `stagePackage`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StageOutcome {
    /// `kIOReturnSuccess` and `staged_ = true`.
    Staged,
    /// `kIOReturnBadArgument`.
    BadArgument,
    /// `kIOReturnExclusiveAccess`.
    ExclusiveAccess,
    /// `kIOReturnBadMedia`.
    BadMedia,
    /// `kIOReturnNotReady`.
    NotReady,
    /// `kIOReturnNoMemory`, the code used when a staging stage fails.
    NoMemory,
}

impl StageOutcome {
    /// The `IOReturn` value.
    pub const fn code(self) -> IoReturn {
        match self {
            StageOutcome::Staged => IoReturn::Success,
            StageOutcome::BadArgument => IoReturn::BadArgument,
            StageOutcome::ExclusiveAccess => IoReturn::ExclusiveAccess,
            StageOutcome::BadMedia => IoReturn::BadMedia,
            StageOutcome::NotReady => IoReturn::NotReady,
            StageOutcome::NoMemory => IoReturn::NoMemory,
        }
    }
}

/// Port of the decision sequence in `NVGspControl::stagePackage`.
///
/// `parsed` is [`parse`]'s result for the same `length` bytes.
pub fn stage(
    length: u64,
    parsed: Result<PackageLayout, PackageError>,
    env: &StageEnv,
) -> StageOutcome {
    if !env.pci_present || length == 0 || length > PACKAGE_CAPACITY {
        return StageOutcome::BadArgument;
    }
    if env.already_staged {
        return StageOutcome::ExclusiveAccess;
    }
    let layout = match parsed {
        Ok(layout) => layout,
        Err(_) => return StageOutcome::BadMedia,
    };
    if !layout.has_ucodes() {
        return StageOutcome::BadMedia;
    }
    if !env.registers_ok || env.fb_size_mb == 0 {
        return StageOutcome::NotReady;
    }
    if !(env.gsp_staged && env.booter_staged && env.init_staged) {
        return StageOutcome::NoMemory;
    }
    StageOutcome::Staged
}
