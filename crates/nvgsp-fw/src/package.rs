//! Version-paired GSP firmware package parsing (v1: 5 components, v2: 6).
//!
//! Source: `NVGspCore/NVGspPackage.hpp` (whole file, 89 lines), consumed at
//! `NVGspControl/NVGspControl.cpp:16259-16307`.

use core::mem::{offset_of, size_of};

use crate::booter::{BooterParseError, parse_booter_load};
use crate::util::{put_u32, u32_at};

/// `kPackageMagic` (`NVGspPackage.hpp:10`), spelled as the C++ character list.
pub const PACKAGE_MAGIC: [u8; 8] = [b'N', b'V', b'G', b'S', b'P', b'K', b'G', 0];
/// `kPackageVersion` (`NVGspPackage.hpp:11`).
pub const PACKAGE_VERSION: u32 = 2;
/// `kPackageEntries` (`NVGspPackage.hpp:12`).
pub const PACKAGE_ENTRIES: u32 = 6;
/// Legacy v1 package component count (`NVGspPackage.hpp:48`).
pub const PACKAGE_ENTRIES_V1: u32 = 5;
/// `kPackageCapacity` = 128 MiB (`NVGspPackage.hpp:13`).
pub const PACKAGE_CAPACITY: u64 = 128 << 20;
/// `sizeof(PackageHeader)` (`NVGspPackage.hpp:34`).
pub const PACKAGE_HEADER_BYTES: usize = 32;
/// `sizeof(PackageEntry)` (`NVGspPackage.hpp:35`).
pub const PACKAGE_ENTRY_BYTES: usize = 32;
/// `kPackageFwImage` (`NVGspPackage.hpp:15`).
pub const PACKAGE_TYPE_FW_IMAGE: u32 = 1;
/// `kPackageSignature` (`NVGspPackage.hpp:15`).
pub const PACKAGE_TYPE_SIGNATURE: u32 = 2;
/// `kPackageBootImage` (`NVGspPackage.hpp:15`).
pub const PACKAGE_TYPE_BOOT_IMAGE: u32 = 3;
/// `kPackageBootDescriptor` (`NVGspPackage.hpp:16`).
pub const PACKAGE_TYPE_BOOT_DESCRIPTOR: u32 = 4;
/// `kPackageBooterLoad` (`NVGspPackage.hpp:16`).
pub const PACKAGE_TYPE_BOOTER_LOAD: u32 = 5;
/// `kPackageUcodes` (`NVGspPackage.hpp:16`).
pub const PACKAGE_TYPE_UCODES: u32 = 6;
/// `bootDescriptor` size check (`NVGspPackage.hpp:83`), `sizeof(BootUcodeDesc)`.
pub const BOOT_DESCRIPTOR_BYTES: usize = 84;
/// Ucodes lower bound (`NVGspPackage.hpp:72`).
pub const UCODES_MIN_BYTES: u64 = 4096;
/// Ucodes upper bound, 96 MiB (`NVGspPackage.hpp:73`).
pub const UCODES_MAX_BYTES: u64 = 96 << 20;
/// Firmware image lower bound, 1 MiB (`NVGspPackage.hpp:78`).
pub const FW_IMAGE_MIN_BYTES: u64 = 1 << 20;
/// Firmware image upper bound, 256 MiB (`NVGspPackage.hpp:79`).
pub const FW_IMAGE_MAX_BYTES: u64 = 256 << 20;
/// Signature is exactly 4096 bytes (`NVGspPackage.hpp:80`).
pub const SIGNATURE_BYTES: u64 = 4096;
/// Boot image lower bound (`NVGspPackage.hpp:81`).
pub const BOOT_IMAGE_MIN_BYTES: u64 = 0x1000;
/// Boot image upper bound, 1 MiB (`NVGspPackage.hpp:82`).
pub const BOOT_IMAGE_MAX_BYTES: u64 = 1 << 20;
/// BooterLoad upper bound, 1 MiB (`NVGspPackage.hpp:84`).
pub const BOOTER_LOAD_MAX_BYTES: u64 = 1 << 20;

/// `struct PackageHeader` (`NVGspPackage.hpp:19-25`), 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PackageHeader {
    pub magic: [u8; 8],
    pub version: u32,
    pub entry_count: u32,
    pub total_bytes: u64,
    pub reserved: u64,
}

/// `struct PackageEntry` (`NVGspPackage.hpp:26-32`), 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PackageEntry {
    pub entry_type: u32,
    pub flags: u32,
    pub offset: u64,
    pub size: u64,
    pub reserved: u64,
}

const _: () = assert!(size_of::<PackageHeader>() == PACKAGE_HEADER_BYTES);
const _: () = assert!(size_of::<PackageEntry>() == PACKAGE_ENTRY_BYTES);
const _: () = assert!(offset_of!(PackageHeader, total_bytes) == 16);
const _: () = assert!(offset_of!(PackageEntry, offset) == 8);

impl PackageHeader {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..PACKAGE_HEADER_BYTES)?;
        let mut magic = [0u8; 8];
        magic.copy_from_slice(b.get(..8)?);
        Some(Self {
            magic,
            version: u32_at(b, 8)?,
            entry_count: u32_at(b, 12)?,
            total_bytes: crate::util::u64_at(b, 16)?,
            reserved: crate::util::u64_at(b, 24)?,
        })
    }

    /// Encode for fixtures/tests, mirroring the field order.
    pub fn encode(&self, out: &mut [u8]) -> bool {
        match out.get_mut(..PACKAGE_HEADER_BYTES) {
            Some(b) => {
                b[..8].copy_from_slice(&self.magic);
                put_u32(b, 8, self.version)
                    && put_u32(b, 12, self.entry_count)
                    && crate::util::put_u64(b, 16, self.total_bytes)
                    && crate::util::put_u64(b, 24, self.reserved)
            }
            None => false,
        }
    }
}

impl PackageEntry {
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let b = bytes.get(..PACKAGE_ENTRY_BYTES)?;
        Some(Self {
            entry_type: u32_at(b, 0)?,
            flags: u32_at(b, 4)?,
            offset: crate::util::u64_at(b, 8)?,
            size: crate::util::u64_at(b, 16)?,
            reserved: crate::util::u64_at(b, 24)?,
        })
    }

    /// Encode for fixtures/tests, mirroring the field order.
    pub fn encode(&self, out: &mut [u8]) -> bool {
        put_u32(out, 0, self.entry_type)
            && put_u32(out, 4, self.flags)
            && crate::util::put_u64(out, 8, self.offset)
            && crate::util::put_u64(out, 16, self.size)
            && crate::util::put_u64(out, 24, self.reserved)
    }
}

/// Parsed component views, indexed like the C++ `PackageView (&views)[N]`.
#[derive(Clone, Copy, Debug)]
pub struct Package<'a> {
    pub version: u32,
    pub total_bytes: u64,
    pub fw_image: &'a [u8],
    pub signature: &'a [u8],
    pub boot_image: &'a [u8],
    pub boot_descriptor: &'a [u8],
    pub booter_load: &'a [u8],
    /// Only present in a v2 package (`kPackageUcodes`).
    pub ucodes: Option<&'a [u8]>,
}

impl<'a> Package<'a> {
    /// `views[type - 1]` lookup (`NVGspPackage.hpp:65`).
    pub fn get(&self, component_type: u32) -> Option<&'a [u8]> {
        match component_type {
            PACKAGE_TYPE_FW_IMAGE => Some(self.fw_image),
            PACKAGE_TYPE_SIGNATURE => Some(self.signature),
            PACKAGE_TYPE_BOOT_IMAGE => Some(self.boot_image),
            PACKAGE_TYPE_BOOT_DESCRIPTOR => Some(self.boot_descriptor),
            PACKAGE_TYPE_BOOTER_LOAD => Some(self.booter_load),
            PACKAGE_TYPE_UCODES => self.ucodes,
            _ => None,
        }
    }
}

/// Failure kinds of [`parse_package`], one per `return false` in
/// `NVGspPackage.hpp:40-86`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageError {
    /// `length > kPackageCapacity`.
    TooLarge { bytes: u64, capacity: u64 },
    /// `length < sizeof(PackageHeader) + 5 * sizeof(PackageEntry)`.
    TooShort { bytes: usize, need: usize },
    /// Magic mismatch.
    BadMagic { magic: [u8; 8] },
    /// `version` not 1 or 2 (`count == 0`).
    UnsupportedVersion { version: u32 },
    /// `header.entryCount != count`.
    EntryCountMismatch { declared: u32, expected: u32 },
    /// `length < sizeof(PackageHeader) + count * sizeof(PackageEntry)`.
    TooShortForEntries { bytes: usize, need: u64 },
    /// `header.totalBytes != length`.
    TotalBytesMismatch { declared: u64, actual: u64 },
    /// `header.reserved != 0`.
    HeaderReservedNotZero { reserved: u64 },
    /// `entry.type < 1 || entry.type > count`.
    EntryTypeOutOfRange {
        index: u32,
        entry_type: u32,
        count: u32,
    },
    /// `entry.flags != 0`.
    EntryFlagsNotZero { index: u32, flags: u32 },
    /// `entry.reserved != 0`.
    EntryReservedNotZero { index: u32, reserved: u64 },
    /// `entry.offset & 7`.
    EntryOffsetUnaligned { index: u32, offset: u64 },
    /// `entry.offset < previousEnd` — overlapping components.
    EntryOverlapsPrevious {
        index: u32,
        offset: u64,
        previous_end: u64,
    },
    /// `entry.offset > length`.
    EntryOffsetBeyondLength {
        index: u32,
        offset: u64,
        length: u64,
    },
    /// `entry.size == 0`.
    EntrySizeZero { index: u32 },
    /// `entry.size > length - entry.offset`.
    EntrySizeBeyondLength {
        index: u32,
        size: u64,
        offset: u64,
        length: u64,
    },
    /// `view.data` was already set for this type.
    DuplicateComponent { entry_type: u32 },
    /// A required component view stayed null.
    MissingComponent { entry_type: u32 },
    /// v2 ucodes size outside `[4096, 96 MiB]`.
    UcodesSizeOutOfRange { size: u64 },
    /// Firmware image size outside `[1 MiB, 256 MiB]`.
    FwImageSizeOutOfRange { size: u64 },
    /// Signature is not exactly 4096 bytes.
    SignatureSizeMismatch { size: u64 },
    /// Boot image size outside `[0x1000, 1 MiB]`.
    BootImageSizeOutOfRange { size: u64 },
    /// Boot descriptor is not exactly 84 bytes.
    BootDescriptorSizeMismatch { size: u64 },
    /// BooterLoad is not below 1 MiB.
    BooterLoadTooLarge { size: u64 },
    /// `parseBooterLoad` rejected the BooterLoad component.
    BooterLoadInvalid(BooterParseError),
}

impl core::fmt::Display for PackageError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for PackageError {}

/// `parsePackage` (`NVGspPackage.hpp:37-87`) with `N = kPackageEntries`.
pub fn parse_package(bytes: &[u8]) -> Result<Package<'_>, PackageError> {
    let length = bytes.len() as u64;
    if length > PACKAGE_CAPACITY {
        return Err(PackageError::TooLarge {
            bytes: length,
            capacity: PACKAGE_CAPACITY,
        });
    }
    let min_header = PACKAGE_HEADER_BYTES + PACKAGE_ENTRIES_V1 as usize * PACKAGE_ENTRY_BYTES;
    if bytes.len() < min_header {
        return Err(PackageError::TooShort {
            bytes: bytes.len(),
            need: min_header,
        });
    }
    let header = PackageHeader::decode(bytes).ok_or(PackageError::TooShort {
        bytes: bytes.len(),
        need: PACKAGE_HEADER_BYTES,
    })?;
    if header.magic != PACKAGE_MAGIC {
        return Err(PackageError::BadMagic {
            magic: header.magic,
        });
    }
    let count = match header.version {
        1 => PACKAGE_ENTRIES_V1,
        PACKAGE_VERSION => PACKAGE_ENTRIES,
        _ => 0,
    };
    if count == 0 {
        return Err(PackageError::UnsupportedVersion {
            version: header.version,
        });
    }
    if header.entry_count != count {
        return Err(PackageError::EntryCountMismatch {
            declared: header.entry_count,
            expected: count,
        });
    }
    let payload_start = PACKAGE_HEADER_BYTES as u64 + u64::from(count) * PACKAGE_ENTRY_BYTES as u64;
    if length < payload_start {
        return Err(PackageError::TooShortForEntries {
            bytes: bytes.len(),
            need: payload_start,
        });
    }
    if header.total_bytes != length {
        return Err(PackageError::TotalBytesMismatch {
            declared: header.total_bytes,
            actual: length,
        });
    }
    if header.reserved != 0 {
        return Err(PackageError::HeaderReservedNotZero {
            reserved: header.reserved,
        });
    }

    let mut views: [Option<&[u8]>; PACKAGE_ENTRIES as usize] = [None; PACKAGE_ENTRIES as usize];
    let mut previous_end = payload_start;
    for index in 0..count {
        let base = PACKAGE_HEADER_BYTES + index as usize * PACKAGE_ENTRY_BYTES;
        let entry =
            PackageEntry::decode(&bytes[base..]).ok_or(PackageError::TooShortForEntries {
                bytes: bytes.len(),
                need: payload_start,
            })?;
        if entry.entry_type < PACKAGE_TYPE_FW_IMAGE || entry.entry_type > count {
            return Err(PackageError::EntryTypeOutOfRange {
                index,
                entry_type: entry.entry_type,
                count,
            });
        }
        if entry.flags != 0 {
            return Err(PackageError::EntryFlagsNotZero {
                index,
                flags: entry.flags,
            });
        }
        if entry.reserved != 0 {
            return Err(PackageError::EntryReservedNotZero {
                index,
                reserved: entry.reserved,
            });
        }
        if entry.offset < previous_end {
            return Err(PackageError::EntryOverlapsPrevious {
                index,
                offset: entry.offset,
                previous_end,
            });
        }
        if entry.offset & 7 != 0 {
            return Err(PackageError::EntryOffsetUnaligned {
                index,
                offset: entry.offset,
            });
        }
        if entry.offset > length {
            return Err(PackageError::EntryOffsetBeyondLength {
                index,
                offset: entry.offset,
                length,
            });
        }
        if entry.size == 0 {
            return Err(PackageError::EntrySizeZero { index });
        }
        if entry.size > length - entry.offset {
            return Err(PackageError::EntrySizeBeyondLength {
                index,
                size: entry.size,
                offset: entry.offset,
                length,
            });
        }
        let slot = entry.entry_type as usize - 1;
        if views[slot].is_some() {
            return Err(PackageError::DuplicateComponent {
                entry_type: entry.entry_type,
            });
        }
        views[slot] = Some(&bytes[entry.offset as usize..(entry.offset + entry.size) as usize]);
        previous_end = entry.offset + entry.size;
    }
    let view = |component_type: u32| -> Result<&[u8], PackageError> {
        views[component_type as usize - 1].ok_or(PackageError::MissingComponent {
            entry_type: component_type,
        })
    };
    let fw_image = view(PACKAGE_TYPE_FW_IMAGE)?;
    let signature = view(PACKAGE_TYPE_SIGNATURE)?;
    let boot_image = view(PACKAGE_TYPE_BOOT_IMAGE)?;
    let boot_descriptor = view(PACKAGE_TYPE_BOOT_DESCRIPTOR)?;
    let booter_load = view(PACKAGE_TYPE_BOOTER_LOAD)?;
    let ucodes = if count == PACKAGE_ENTRIES {
        let ucodes = view(PACKAGE_TYPE_UCODES)?;
        if !(UCODES_MIN_BYTES..=UCODES_MAX_BYTES).contains(&(ucodes.len() as u64)) {
            return Err(PackageError::UcodesSizeOutOfRange {
                size: ucodes.len() as u64,
            });
        }
        Some(ucodes)
    } else {
        None
    };

    if !(FW_IMAGE_MIN_BYTES..=FW_IMAGE_MAX_BYTES).contains(&(fw_image.len() as u64)) {
        return Err(PackageError::FwImageSizeOutOfRange {
            size: fw_image.len() as u64,
        });
    }
    if signature.len() as u64 != SIGNATURE_BYTES {
        return Err(PackageError::SignatureSizeMismatch {
            size: signature.len() as u64,
        });
    }
    if !(BOOT_IMAGE_MIN_BYTES..=BOOT_IMAGE_MAX_BYTES).contains(&(boot_image.len() as u64)) {
        return Err(PackageError::BootImageSizeOutOfRange {
            size: boot_image.len() as u64,
        });
    }
    if boot_descriptor.len() != BOOT_DESCRIPTOR_BYTES {
        return Err(PackageError::BootDescriptorSizeMismatch {
            size: boot_descriptor.len() as u64,
        });
    }
    if booter_load.len() as u64 >= BOOTER_LOAD_MAX_BYTES {
        return Err(PackageError::BooterLoadTooLarge {
            size: booter_load.len() as u64,
        });
    }
    parse_booter_load(booter_load).map_err(PackageError::BooterLoadInvalid)?;

    Ok(Package {
        version: header.version,
        total_bytes: header.total_bytes,
        fw_image,
        signature,
        boot_image,
        boot_descriptor,
        booter_load,
        ucodes,
    })
}
