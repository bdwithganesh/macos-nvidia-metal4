//! Byte-by-byte builders for synthetic metallib containers.
//!
//! The layout follows `metallib.c` exactly: a 0x58-byte header, the function
//! list at 0x58 (u32 count prefix, then length-prefixed entries), and the
//! bitcode section after the entries. Unparsed header words stay zero.
#![allow(dead_code)]

use nvmtl_air::format::{
    BITCODE_LENGTH_FIELD, BITCODE_MAGIC, BITCODE_OFFSET_FIELD, FUNCTION_LIST_LENGTH_FIELD,
    FUNCTION_LIST_OFFSET_FIELD, METALLIB_HEADER_LEN, UNIVERSAL_MAGIC,
};

/// Function list offset used by Apple-produced fixtures and by the builders.
pub const LIST_OFFSET: usize = METALLIB_HEADER_LEN;

/// One synthetic function entry.
#[derive(Clone)]
pub struct Spec {
    /// `NAME` payload as written; real files include a trailing NUL.
    pub name: Vec<u8>,
    /// `TYPE` payload; `None` omits the tag.
    pub function_type: Option<u8>,
    /// `HASH` payload; `None` omits the tag.
    pub hash: Option<Vec<u8>>,
    /// Module bytes; must start with a bitcode magic for universal selection.
    pub module: Vec<u8>,
    pub include_mdsz: bool,
    pub include_offt: bool,
    pub extra_tags: Vec<Vec<u8>>,
    pub endt: bool,
    pub vers: bool,
}

impl Spec {
    /// A realistic entry: NAME with trailing NUL, TYPE, MDSZ, OFFT and VERS.
    #[must_use]
    pub fn new(name: &str, function_type: u8, module: Vec<u8>) -> Self {
        let mut name_bytes = name.as_bytes().to_vec();
        name_bytes.push(0);
        Self {
            name: name_bytes,
            function_type: Some(function_type),
            hash: None,
            module,
            include_mdsz: true,
            include_offt: true,
            extra_tags: Vec::new(),
            endt: true,
            vers: true,
        }
    }

    #[must_use]
    pub fn raw_name(mut self, name: Vec<u8>) -> Self {
        self.name = name;
        self
    }

    #[must_use]
    pub fn with_hash(mut self, hash: impl Into<Vec<u8>>) -> Self {
        self.hash = Some(hash.into());
        self
    }

    #[must_use]
    pub fn without_type(mut self) -> Self {
        self.function_type = None;
        self
    }

    #[must_use]
    pub fn without_mdsz(mut self) -> Self {
        self.include_mdsz = false;
        self
    }

    #[must_use]
    pub fn without_offt(mut self) -> Self {
        self.include_offt = false;
        self
    }

    #[must_use]
    pub fn without_endt(mut self) -> Self {
        self.endt = false;
        self
    }

    #[must_use]
    pub fn with_extra_tag(mut self, tag: Vec<u8>) -> Self {
        self.extra_tags.push(tag);
        self
    }
}

/// One tag: four bytes, little-endian u16 payload length, payload.
#[must_use]
pub fn tag(name: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + payload.len());
    out.extend_from_slice(name);
    out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// One entry: u32 length (including itself and `ENDT`), tags, optional `ENDT`.
#[must_use]
pub fn entry(tags: &[Vec<u8>], endt: bool) -> Vec<u8> {
    let mut body = Vec::new();
    for t in tags {
        body.extend_from_slice(t);
    }
    if endt {
        body.extend_from_slice(b"ENDT");
    }
    let mut out = Vec::with_capacity(4 + body.len());
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

/// Assembles a container from already-built entries and module payloads.
///
/// `declared_list_len` overrides the header's list length without moving the
/// entries or the bitcode section, which is how the malformed-count tests are
/// built.
#[must_use]
pub fn assemble(
    entries: &[Vec<u8>],
    modules: &[Vec<u8>],
    count: u32,
    declared_list_len: Option<u64>,
) -> Vec<u8> {
    let actual_list_len: u64 = entries.iter().map(|e| e.len() as u64).sum();
    let declared = declared_list_len.unwrap_or(actual_list_len);
    let mut data = vec![0u8; LIST_OFFSET];
    data[..4].copy_from_slice(b"MTLB");
    write_u64(&mut data, FUNCTION_LIST_OFFSET_FIELD, LIST_OFFSET as u64);
    write_u64(&mut data, FUNCTION_LIST_LENGTH_FIELD, declared);
    data.extend_from_slice(&count.to_le_bytes());
    for e in entries {
        data.extend_from_slice(e);
    }
    let bitcode_offset = data.len();
    write_u64(&mut data, BITCODE_OFFSET_FIELD, bitcode_offset as u64);
    let bitcode_len: usize = modules.iter().map(Vec::len).sum();
    write_u64(&mut data, BITCODE_LENGTH_FIELD, bitcode_len as u64);
    for m in modules {
        data.extend_from_slice(m);
    }
    data
}

/// Builds a well-formed container from `specs` (tags in real-file order).
#[must_use]
pub fn build(specs: &[Spec]) -> Vec<u8> {
    let mut entries = Vec::new();
    let mut modules = Vec::new();
    let mut module_offset = 0u64;
    for spec in specs {
        let mut tags = vec![tag(b"NAME", &spec.name)];
        if let Some(t) = spec.function_type {
            tags.push(tag(b"TYPE", &[t]));
        }
        if let Some(h) = &spec.hash {
            tags.push(tag(b"HASH", h));
        }
        if spec.include_mdsz {
            tags.push(tag(b"MDSZ", &(spec.module.len() as u64).to_le_bytes()));
        }
        if spec.include_offt {
            let mut payload = [0u8; 24];
            payload[16..].copy_from_slice(&module_offset.to_le_bytes());
            tags.push(tag(b"OFFT", &payload));
        }
        tags.extend(spec.extra_tags.iter().cloned());
        if spec.vers {
            tags.push(tag(b"VERS", &[2, 0, 5, 0, 3, 0, 0, 0]));
        }
        entries.push(entry(&tags, spec.endt));
        modules.push(spec.module.clone());
        module_offset += spec.module.len() as u64;
    }
    assemble(&entries, &modules, specs.len() as u32, None)
}

/// The 14-function compute corpus used by the container and universal tests.
#[must_use]
pub fn compute_specs() -> Vec<Spec> {
    (0..14)
        .map(|i| {
            Spec::new(&format!("k_c{i:02}"), 2, fake_module(i as u8, 8 + i * 5))
                .with_hash([i as u8 + 1; 32])
        })
        .collect()
}

/// The 5-function graphics corpus (three vertex, two fragment).
#[must_use]
pub fn graphics_specs() -> Vec<Spec> {
    [
        ("v_s0", 0u8),
        ("v_s1", 0),
        ("v_s2", 0),
        ("f_s0", 1),
        ("f_s1", 1),
    ]
    .iter()
    .enumerate()
    .map(|(i, (name, kind))| {
        Spec::new(name, *kind, fake_module(100 + i as u8, 9 + i * 4)).with_hash([200 + i as u8; 32])
    })
    .collect()
}

/// A fake AIR module: accepted magic plus deterministic payload.
#[must_use]
pub fn fake_module(seed: u8, len: usize) -> Vec<u8> {
    assert!(len >= 8, "a module needs the four-byte magic and a body");
    let mut module = vec![0u8; len];
    module[..4].copy_from_slice(&BITCODE_MAGIC);
    module[4] = seed;
    for (index, byte) in module.iter_mut().enumerate().skip(8) {
        *byte = seed.wrapping_add(index as u8).wrapping_mul(7);
    }
    module
}

/// Universal header: big-endian magic and count, then 20-byte entries.
#[must_use]
pub fn fat_header(claimed: u32, entries: &[(u32, u32)]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + entries.len() * 20);
    out.extend_from_slice(&UNIVERSAL_MAGIC);
    out.extend_from_slice(&claimed.to_be_bytes());
    for (offset, size) in entries {
        out.extend_from_slice(&0x0100_0007u32.to_be_bytes()); // CPU_TYPE_X86_64
        out.extend_from_slice(&3u32.to_be_bytes()); // CPU_SUBTYPE_X86_64_ALL
        out.extend_from_slice(&offset.to_be_bytes());
        out.extend_from_slice(&size.to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
    }
    out
}

/// Wraps `slices` in a fat header whose offsets are computed correctly.
#[must_use]
pub fn wrap(slices: &[&[u8]]) -> Vec<u8> {
    let header_len = 8 + slices.len() * 20;
    let mut entries = Vec::with_capacity(slices.len());
    let mut offset = header_len;
    for slice in slices {
        entries.push((offset as u32, slice.len() as u32));
        offset += slice.len();
    }
    let mut out = fat_header(slices.len() as u32, &entries);
    for slice in slices {
        out.extend_from_slice(slice);
    }
    out
}

pub fn write_u32(data: &mut [u8], at: usize, value: u32) {
    data[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

pub fn write_u64(data: &mut [u8], at: usize, value: u64) {
    data[at..at + 8].copy_from_slice(&value.to_le_bytes());
}

#[must_use]
pub fn read_u32(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

#[must_use]
pub fn read_u64(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}

/// Entry start offsets, walked exactly like the parser (length-prefixed).
#[must_use]
pub fn entry_positions(data: &[u8]) -> Vec<usize> {
    let list = read_u64(data, FUNCTION_LIST_OFFSET_FIELD) as usize;
    let count = read_u32(data, list);
    let mut positions = Vec::new();
    let mut position = list + 4;
    for _ in 0..count {
        positions.push(position);
        position += read_u32(data, position) as usize;
    }
    positions
}

/// Offset just past the last entry.
#[must_use]
pub fn entries_end(data: &[u8]) -> usize {
    let list = read_u64(data, FUNCTION_LIST_OFFSET_FIELD) as usize;
    let count = read_u32(data, list);
    let mut position = list + 4;
    for _ in 0..count {
        position += read_u32(data, position) as usize;
    }
    position
}

/// First occurrence of a four-byte tag in the container.
///
/// The synthetic module payloads do not contain tag names, so this is
/// unambiguous for these fixtures.
#[must_use]
pub fn find_tag(data: &[u8], name: &[u8; 4]) -> usize {
    data.windows(4)
        .position(|window| window == name)
        .unwrap_or_else(|| panic!("tag {:?} not present", core::str::from_utf8(name)))
}

/// Hex helper for hash comparisons.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}
