//! SET_REGISTRY: packed registry table and its NVKV encoding.
//!
//! Ported from `NVGspCore/NVGspRegistry.hpp:7-107` and
//! `NVGspCore/NVGspGmcInit.hpp:100-123`.
//!
//! Note: despite the comment in `NVGspRegistry.hpp:7`, no code in
//! `NVGspControl.cpp` enqueues RM RPC 73. The packed table is transported
//! inside the GMCAPI init request as NVKV byte entries 0x3070-0x3073
//! (`gmcEncodeRegistry`). A standalone SET_REGISTRY RPC is therefore not
//! implemented; see [`crate::deferred::set_registry_rpc_73`].

use alloc::vec;
use alloc::vec::Vec;

use crate::abi::{Error, read_u32, write_u32};

/// `NV_REGISTRY_ENTRY_TYPE_DWORD`.
pub const REGISTRY_TYPE_DWORD: u8 = 1;
/// `NV_REGISTRY_ENTRY_TYPE_BINARY` (accepted by the encoder).
pub const REGISTRY_TYPE_BINARY: u8 = 2;
/// `NV_REGISTRY_ENTRY_TYPE_STRING`.
pub const REGISTRY_TYPE_STRING: u8 = 3;
/// Largest accepted entry count.
pub const REGISTRY_MAX_ENTRIES: usize = 32;
/// Packed entry size.
pub const REGISTRY_ENTRY_BYTES: usize = 16;
/// Table header size.
pub const REGISTRY_HEADER_BYTES: usize = 8;
/// NVKV key carrying an entry name.
pub const NVKV_KEY_NAME: u16 = 0x3070;
/// NVKV key carrying a dword value.
pub const NVKV_KEY_DWORD: u16 = 0x3071;
/// NVKV key carrying a string value.
pub const NVKV_KEY_STRING: u16 = 0x3072;
/// NVKV key carrying a binary value.
pub const NVKV_KEY_BINARY: u16 = 0x3073;

/// A packed `PACKED_REGISTRY_TABLE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryTable {
    /// The encoded table (`size` bytes from the header).
    pub bytes: Vec<u8>,
    /// Number of entries.
    pub entries: u32,
}

struct Item<'a> {
    key: &'a [u8],
    value: &'a [u8],
}

fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// `registryParseNumber`: decimal, or hex with a `0x`/`0X` prefix.
#[must_use]
pub fn parse_registry_number(text: &[u8]) -> Option<u32> {
    if text.is_empty() {
        return None;
    }
    let mut value: u64 = 0;
    let mut index = 0usize;
    let mut base: u64 = 10;
    if text.len() > 2 && text[0] == b'0' && (text[1] == b'x' || text[1] == b'X') {
        base = 16;
        index = 2;
    }
    while index < text.len() {
        let byte = text[index];
        let digit = match byte {
            b'0'..=b'9' => u64::from(byte - b'0'),
            b'a'..=b'f' if base == 16 => u64::from(byte - b'a') + 10,
            b'A'..=b'F' if base == 16 => u64::from(byte - b'A') + 10,
            _ => return None,
        };
        value = value * base + digit;
        if value > 0xffff_ffff {
            return None;
        }
        index += 1;
    }
    // Kept for fidelity with the C++ guard; unreachable with the prefix rule
    // above because a 16-base prefix requires len > 2.
    if base == 16 && text.len() == 2 {
        return None;
    }
    Some(value as u32)
}

/// Builds a packed registry table from a `"Key=Value;Key2=Value2"` spec.
///
/// Malformed items are skipped; the function fails only when the table cannot
/// fit `capacity` or exceeds [`REGISTRY_MAX_ENTRIES`].
pub fn build_registry(spec: &[u8], capacity: usize) -> Result<RegistryTable, Error> {
    if capacity < REGISTRY_HEADER_BYTES {
        return Err(Error::Invalid("registry capacity is smaller than 8 bytes"));
    }
    let mut items: Vec<Item<'_>> = Vec::new();
    let mut i = 0usize;
    while i < spec.len() {
        let mut j = i;
        while j < spec.len() && spec[j] != b';' && spec[j] != 0 {
            j += 1;
        }
        let mut a = i;
        let mut b = j;
        while a < b && is_space(spec[a]) {
            a += 1;
        }
        while b > a && is_space(spec[b - 1]) {
            b -= 1;
        }
        let mut eq = a;
        while eq < b && spec[eq] != b'=' {
            eq += 1;
        }
        if eq > a && eq + 1 < b {
            let mut key_end = eq;
            let mut value_start = eq + 1;
            while key_end > a && is_space(spec[key_end - 1]) {
                key_end -= 1;
            }
            while value_start < b && is_space(spec[value_start]) {
                value_start += 1;
            }
            if key_end > a && value_start < b {
                if items.len() == REGISTRY_MAX_ENTRIES {
                    return Err(Error::Invalid("more than 32 registry entries"));
                }
                items.push(Item {
                    key: &spec[a..key_end],
                    value: &spec[value_start..b],
                });
            }
        }
        if j < spec.len() && spec[j] == 0 {
            break;
        }
        i = j + 1;
    }

    let mut size: u64 = (REGISTRY_HEADER_BYTES + items.len() * REGISTRY_ENTRY_BYTES) as u64;
    for item in &items {
        size += item.key.len() as u64 + 1;
        if parse_registry_number(item.value).is_none() {
            size += item.value.len() as u64 + 1;
        }
    }
    if size > capacity as u64 {
        return Err(Error::Invalid("registry table does not fit"));
    }

    let mut out = vec![0u8; size as usize];
    let mut string = REGISTRY_HEADER_BYTES + items.len() * REGISTRY_ENTRY_BYTES;
    for (entry_index, item) in items.iter().enumerate() {
        let entry = REGISTRY_HEADER_BYTES + entry_index * REGISTRY_ENTRY_BYTES;
        let name = string as u32;
        out[string..string + item.key.len()].copy_from_slice(item.key);
        string += item.key.len();
        out[string] = 0;
        string += 1;

        let (data, length, kind) = match parse_registry_number(item.value) {
            Some(dword) => (dword, 4u32, REGISTRY_TYPE_DWORD),
            None => {
                let offset = string as u32;
                out[string..string + item.value.len()].copy_from_slice(item.value);
                string += item.value.len();
                out[string] = 0;
                string += 1;
                (offset, item.value.len() as u32 + 1, REGISTRY_TYPE_STRING)
            }
        };
        write_u32(&mut out, entry, name)?;
        out[entry + 4] = kind;
        write_u32(&mut out, entry + 8, data)?;
        write_u32(&mut out, entry + 12, length)?;
    }
    write_u32(&mut out, 0, size as u32)?;
    write_u32(&mut out, 4, items.len() as u32)?;
    Ok(RegistryTable {
        bytes: out,
        entries: items.len() as u32,
    })
}

/// NVKV writer (`NvkvWriter`, `NVGspGmcInit.hpp:68-95`).
struct NvkvWriter {
    out: Vec<u8>,
    capacity: usize,
}

impl NvkvWriter {
    fn new(capacity: usize) -> Self {
        Self {
            out: Vec::new(),
            capacity,
        }
    }

    fn word(&mut self, value: u64) -> Result<(), Error> {
        if self.out.len() + 8 > self.capacity {
            return Err(Error::Invalid("NVKV block does not fit"));
        }
        self.out.extend_from_slice(&value.to_le_bytes());
        Ok(())
    }

    fn u32(&mut self, key: u16, value: u32) -> Result<(), Error> {
        self.word((u64::from(value) << 32) | u64::from(key))
    }

    /// 64-bit NVKV word (`type 2`). The registry encoding only needs
    /// dwords/binary/string, but the writer keeps the full NVKV form.
    #[allow(dead_code)]
    fn u64(&mut self, key: u16, value: u64) -> Result<(), Error> {
        self.word((1u64 << 32) | (2u64 << 28) | u64::from(key))?;
        self.word(value)
    }

    fn bytes(&mut self, key: u16, data: &[u8]) -> Result<(), Error> {
        let count = data.len() as u64;
        let padded = (count + 7) & !7u64;
        let total = 8usize
            .checked_add(padded as usize)
            .ok_or(Error::Invalid("NVKV length overflow"))?;
        if self.out.len() + total > self.capacity {
            return Err(Error::Invalid("NVKV block does not fit"));
        }
        self.word((count << 32) | (3u64 << 28) | u64::from(key))?;
        let start = self.out.len();
        self.out.resize(start + padded as usize, 0);
        self.out[start..start + data.len()].copy_from_slice(data);
        Ok(())
    }
}

/// Encodes a packed registry table as NVKV entries.
///
/// An empty table (8-byte header, zero entries) encodes to zero bytes.
pub fn encode_nvkv(table: &[u8], capacity: usize) -> Result<Vec<u8>, Error> {
    if table.is_empty() {
        return Ok(Vec::new());
    }
    if table.len() < REGISTRY_HEADER_BYTES {
        return Err(Error::Invalid("registry table shorter than 8 bytes"));
    }
    let size = read_u32(table, 0)?;
    let count = read_u32(table, 4)?;
    if (size as usize) < REGISTRY_HEADER_BYTES
        || size as usize > table.len()
        || count as usize > (size as usize - REGISTRY_HEADER_BYTES) / REGISTRY_ENTRY_BYTES
        || count as usize > REGISTRY_MAX_ENTRIES
    {
        return Err(Error::Invalid("registry header is inconsistent"));
    }
    let strings = REGISTRY_HEADER_BYTES + count as usize * REGISTRY_ENTRY_BYTES;
    let mut writer = NvkvWriter::new(capacity);
    for index in 0..count as usize {
        let entry = REGISTRY_HEADER_BYTES + index * REGISTRY_ENTRY_BYTES;
        let name_offset = read_u32(table, entry)? as usize;
        let kind = table[entry + 4];
        let value = read_u32(table, entry + 8)?;
        let length = read_u32(table, entry + 12)?;
        if name_offset < strings || name_offset >= size as usize || length == 0 {
            return Err(Error::Invalid("registry entry name or length is invalid"));
        }
        let mut name_bytes = 0usize;
        while name_bytes < (size as usize) - name_offset
            && table[name_offset + name_bytes] != 0
            && name_bytes < 256
        {
            name_bytes += 1;
        }
        if name_bytes == 0 || name_bytes >= 256 || name_bytes >= (size as usize) - name_offset {
            return Err(Error::Invalid("registry entry name is not terminated"));
        }
        writer.bytes(
            NVKV_KEY_NAME,
            &table[name_offset..name_offset + name_bytes + 1],
        )?;
        match kind {
            REGISTRY_TYPE_DWORD => {
                if length != 4 {
                    return Err(Error::Invalid("dword registry entry length is not 4"));
                }
                writer.u32(NVKV_KEY_DWORD, value)?;
            }
            REGISTRY_TYPE_BINARY | REGISTRY_TYPE_STRING => {
                let value = value as usize;
                let length = length as usize;
                if value < strings
                    || value > size as usize
                    || length > size as usize - value
                    || length > 4096
                {
                    return Err(Error::Invalid("registry value range is invalid"));
                }
                if kind == REGISTRY_TYPE_STRING && table[value + length - 1] != 0 {
                    return Err(Error::Invalid("string registry entry is not terminated"));
                }
                let key = if kind == REGISTRY_TYPE_STRING {
                    NVKV_KEY_STRING
                } else {
                    NVKV_KEY_BINARY
                };
                writer.bytes(key, &table[value..value + length])?;
            }
            _ => return Err(Error::Invalid("unknown registry entry type")),
        }
    }
    Ok(writer.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nvkv_element_encodings() {
        let mut writer = NvkvWriter::new(64);
        writer.u32(NVKV_KEY_DWORD, 1).unwrap();
        writer.u64(0x2000, 0x1122_3344_5566_7788).unwrap();
        writer.bytes(NVKV_KEY_NAME, &[b'A', 0]).unwrap();
        assert_eq!(
            writer.out,
            alloc::vec![
                0x71, 0x30, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, // u32 0x3071 = 1
                0x00, 0x20, 0x00, 0x20, 0x01, 0x00, 0x00, 0x00, // u64 header 0x2000
                0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, // value
                0x70, 0x30, 0x00, 0x30, 0x02, 0x00, 0x00, 0x00, // bytes "A\0", count 2
                0x41, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            ]
        );
    }
}
