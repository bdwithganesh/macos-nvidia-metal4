//! LLVM bitstream container reader.
//!
//! Straight port of `NVMTLDriver/air/bitstream.c`: the stream is expanded into
//! a tree of blocks, records and blobs, with every abbreviation form decoded
//! (`Literal`, `Fixed`, `VBR`, `Array`, `Char6`, `Blob`), BLOCKINFO-inherited
//! abbreviations, the per-block interleaving table and the C bounds.
//!
//! The input may be raw `BC c0 de` bitcode or the 20-byte wrapper image
//! (`de c0 17 0b`) that `.metallib` modules carry. The wrapper's offset and
//! size are the only wrapper fields read, exactly like `bc_parse`.
//!
//! Differences from C, all safety-related and listed in
//! `docs/PORT-nvmtl-airir.md`:
//!
//! * a truncated read returns [`Error::UnexpectedEnd`] immediately instead of
//!   setting a sticky `bad` flag that fails later;
//! * VBR width 1 terminates after 64 chunks instead of looping forever;
//! * `Fixed` widths above 64 and ragged abbreviation indexes are typed errors
//!   instead of undefined behaviour;
//! * tables are `Vec`s, so `realloc` failure is not a rejection path.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::error::Error;
use crate::format::{
    BITCODE_MAGIC, BITCODE_WRAPPER_MAGIC, DEFINE_ABBREV, END_BLOCK, ENTER_SUBBLOCK,
    FIRST_ABBREV_CODE, MAX_ABBREV_OPERANDS, MAX_ABBREV_TABLE, MAX_BLOCK_DEPTH, MAX_BLOCK_ORDER,
    MAX_BLOCKINFO_ENTRIES, MAX_RECORD_OPERANDS, MAX_RECORD_OPERANDS_TOTAL, UNABBREV_RECORD,
    WRAPPER_HEADER_LEN, WRAPPER_OFFSET_FIELD, WRAPPER_SIZE_FIELD,
};

/// One entry of a block's interleaving table.
///
/// `airir.c` needs the order only for function bodies (records and the
/// `CONSTANTS` sub-block alternate). The rest of the tree keeps the same table
/// so a consumer can reconstruct the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// Index into [`Block::records`].
    Record(usize),
    /// Index into [`Block::blocks`].
    Block(usize),
}

/// One expanded record (`bc_record` in `bitstream.h:12-17`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record<'a> {
    /// Record code, the first abbreviation operand (`B:121`, `B:138`).
    pub code: u32,
    /// Operands after the code. Blob operands are not in this list.
    pub operands: Vec<u64>,
    /// The last blob operand of this record, if the abbreviation had one.
    pub blob: Option<&'a [u8]>,
}

impl Record<'_> {
    /// First operand as `u32`, or `None` when the record is empty.
    #[must_use]
    pub fn first_u32(&self) -> Option<u32> {
        self.operands.first().map(|v| *v as u32)
    }
}

/// One parsed block (`bc_block` in `bitstream.h:19-28`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block<'a> {
    /// Block id from the `ENTER_SUBBLOCK` header.
    pub id: u32,
    /// Records in stream order.
    pub records: Vec<Record<'a>>,
    /// Child blocks in stream order.
    pub blocks: Vec<Block<'a>>,
    /// Records and child blocks in stream order.
    pub order: Vec<Order>,
}

impl<'a> Block<'a> {
    fn empty(id: u32) -> Self {
        Self {
            id,
            records: Vec::new(),
            blocks: Vec::new(),
            order: Vec::new(),
        }
    }

    /// First child block with `id`, like `bc_find` (`B:303-306`).
    #[must_use]
    pub fn find(&self, id: u32) -> Option<&Block<'a>> {
        self.blocks.iter().find(|block| block.id == id)
    }

    /// First record with `code`.
    #[must_use]
    pub fn find_record(&self, code: u32) -> Option<&Record<'a>> {
        self.records.iter().find(|record| record.code == code)
    }
}

/// Pseudo-root of the bitstream (`bc_block` with id `~0`, `B:243`).
///
/// `bc_find` operates on this object, so it gets the same helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root<'a> {
    /// Top-level blocks in stream order.
    pub blocks: Vec<Block<'a>>,
    /// Top-level block order (always [`Order::Block`] entries).
    pub order: Vec<Order>,
}

impl<'a> Root<'a> {
    /// First top-level block with `id`.
    #[must_use]
    pub fn find(&self, id: u32) -> Option<&Block<'a>> {
        self.blocks.iter().find(|block| block.id == id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum AbbrevOp {
    Literal(u64),
    Fixed(u64),
    Vbr(u64),
    Array,
    Char6,
    Blob,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Abbrev {
    ops: Vec<AbbrevOp>,
}

#[derive(Debug, Default)]
struct BlockInfo {
    entries: Vec<(u32, Vec<Abbrev>)>,
}

impl BlockInfo {
    fn get(&self, id: u32) -> Option<&Vec<Abbrev>> {
        self.entries
            .iter()
            .find(|(entry_id, _)| *entry_id == id)
            .map(|(_, list)| list)
    }

    fn get_or_create(&mut self, id: u32) -> Result<&mut Vec<Abbrev>, Error> {
        if let Some(index) = self
            .entries
            .iter()
            .position(|(entry_id, _)| *entry_id == id)
        {
            return Ok(&mut self.entries[index].1);
        }
        if self.entries.len() >= MAX_BLOCKINFO_ENTRIES {
            return Err(Error::BlockInfoTableFull {
                limit: MAX_BLOCKINFO_ENTRIES,
            });
        }
        let index = self.entries.len();
        self.entries.push((id, Vec::new()));
        // `index` was `len()` before the push, so the lookup is always `Some`.
        // The checked form keeps the push's invariant out of a panic path.
        match self.entries.get_mut(index) {
            Some(entry) => Ok(&mut entry.1),
            None => Err(Error::BlockInfoTableFull {
                limit: MAX_BLOCKINFO_ENTRIES,
            }),
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    bits: usize,
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            bits: data.len().saturating_mul(8),
            // `bc_parse` starts after the four magic bytes (`B:257`).
            pos: 32,
        }
    }

    /// `fixed()` (`B:8-16`): LSB-first bits, at most a machine word.
    fn read_fixed(&mut self, n: u32) -> Result<u64, Error> {
        debug_assert!(n <= 64);
        let mut value = 0u64;
        for bit in 0..n {
            if self.pos >= self.bits {
                return Err(Error::UnexpectedEnd { bit: self.pos });
            }
            let byte = self.data[self.pos >> 3];
            value |= u64::from((byte >> (self.pos & 7)) & 1) << bit;
            self.pos += 1;
        }
        Ok(value)
    }

    /// `vbr()` (`B:18-29`). The C loop stops at a 64-bit shift; this one stops
    /// after 64 chunks so width 1 cannot spin forever.
    fn read_vbr(&mut self, width: u32) -> Result<u64, Error> {
        if width == 0 || width > 32 {
            return Err(Error::InvalidVbrWidth { width });
        }
        let high = 1u64 << (width - 1);
        let mask = high - 1;
        let mut value = 0u64;
        let mut shift = 0u32;
        for _ in 0..64 {
            let chunk = self.read_fixed(width)?;
            value |= (chunk & mask) << shift;
            if chunk & high == 0 {
                return Ok(value);
            }
            shift += width - 1;
            if shift >= 64 {
                break;
            }
        }
        Err(Error::VbrOverflow { width })
    }

    /// `align32()` (`B:31`).
    fn align32(&mut self) {
        self.pos = (self.pos + 31) & !31;
    }

    /// `read_abbrev()` (`B:67-89`).
    fn read_abbrev(&mut self) -> Result<Abbrev, Error> {
        let count = self.read_vbr(5)? as u32 as u64;
        if count > MAX_ABBREV_OPERANDS {
            return Err(Error::AbbrevOperandCount {
                count,
                limit: MAX_ABBREV_OPERANDS,
            });
        }
        let mut ops = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
        for _ in 0..count {
            if self.read_fixed(1)? != 0 {
                ops.push(AbbrevOp::Literal(self.read_vbr(8)?));
                continue;
            }
            let op = match self.read_fixed(3)? {
                1 => AbbrevOp::Fixed(self.read_vbr(5)?),
                2 => AbbrevOp::Vbr(self.read_vbr(5)?),
                3 => AbbrevOp::Array,
                4 => AbbrevOp::Char6,
                5 => AbbrevOp::Blob,
                code => return Err(Error::InvalidAbbrevOpcode { code }),
            };
            ops.push(op);
        }
        Ok(Abbrev { ops })
    }

    /// `scalar()` (`B:91-102`).
    fn read_scalar(&mut self, op: &AbbrevOp) -> Result<u64, Error> {
        match op {
            AbbrevOp::Literal(value) => Ok(*value),
            // C treats a zero width as a literal zero and consumes no bits.
            AbbrevOp::Fixed(0) => Ok(0),
            AbbrevOp::Fixed(width) => {
                if *width > 64 {
                    return Err(Error::AbbrevFixedWidth { width: *width });
                }
                self.read_fixed(*width as u32)
            }
            AbbrevOp::Vbr(0) => Ok(0),
            AbbrevOp::Vbr(width) => self.read_vbr(*width as u32),
            AbbrevOp::Char6 => {
                let code = self.read_fixed(6)?;
                Ok(u64::from(char6(code)))
            }
            AbbrevOp::Array | AbbrevOp::Blob => {
                unreachable!("array/blob are handled by read_record")
            }
        }
    }

    /// Blob operand (`B:143-153`): byte-aligned, bounds-checked, then aligned.
    fn read_blob(&mut self, length: u64) -> Result<&'a [u8], Error> {
        self.align32();
        if self.pos > self.bits {
            return Err(Error::UnexpectedEnd { bit: self.pos });
        }
        let remaining = self.bits - self.pos;
        if length > (remaining / 8) as u64 {
            return Err(Error::BlobOutOfRange {
                length,
                bit: self.pos,
                remaining_bits: remaining,
            });
        }
        let bytes = usize::try_from(length).map_err(|_| Error::BlobOutOfRange {
            length,
            bit: self.pos,
            remaining_bits: remaining,
        })?;
        let start = self.pos >> 3;
        self.pos += bytes * 8;
        self.align32();
        Ok(&self.data[start..start + bytes])
    }

    /// `read_record()` (`B:117-164`).
    fn read_record(&mut self, abbrev: Option<&Abbrev>) -> Result<Record<'a>, Error> {
        let mut code = 0u32;
        let mut first = true;
        let mut operands = Vec::new();
        let mut blob = None;

        match abbrev {
            None => {
                code = self.read_vbr(6)? as u32;
                let count = self.read_vbr(6)? as u32 as u64;
                if count > MAX_RECORD_OPERANDS {
                    return Err(Error::RecordOperandCount {
                        count,
                        limit: MAX_RECORD_OPERANDS,
                    });
                }
                for _ in 0..count {
                    push_operand(&mut operands, self.read_vbr(6)?)?;
                }
            }
            Some(abbrev) => {
                let mut index = 0;
                while index < abbrev.ops.len() {
                    match &abbrev.ops[index] {
                        AbbrevOp::Array => {
                            index += 1;
                            if index >= abbrev.ops.len() {
                                return Err(Error::ArrayWithoutElement);
                            }
                            let count = self.read_vbr(6)? as u32 as u64;
                            if count > MAX_RECORD_OPERANDS {
                                return Err(Error::RecordOperandCount {
                                    count,
                                    limit: MAX_RECORD_OPERANDS,
                                });
                            }
                            let element = &abbrev.ops[index];
                            for _ in 0..count {
                                let value = self.read_scalar(element)?;
                                if first {
                                    code = value as u32;
                                    first = false;
                                } else {
                                    push_operand(&mut operands, value)?;
                                }
                            }
                        }
                        AbbrevOp::Blob => {
                            let length = self.read_vbr(6)? as u32 as u64;
                            blob = Some(self.read_blob(length)?);
                        }
                        op => {
                            let value = self.read_scalar(op)?;
                            if first {
                                code = value as u32;
                                first = false;
                            } else {
                                push_operand(&mut operands, value)?;
                            }
                        }
                    }
                    index += 1;
                }
            }
        }

        Ok(Record {
            code,
            operands,
            blob,
        })
    }
}

fn push_operand(operands: &mut Vec<u64>, value: u64) -> Result<(), Error> {
    if operands.len() >= MAX_RECORD_OPERANDS_TOTAL {
        return Err(Error::RecordOperandsTooMany {
            limit: MAX_RECORD_OPERANDS_TOTAL,
        });
    }
    operands.push(value);
    Ok(())
}

fn char6(code: u64) -> u8 {
    match code {
        0..=25 => b'a' + (code as u8),
        26..=51 => b'A' + (code as u8 - 26),
        52..=61 => b'0' + (code as u8 - 52),
        62 => b'.',
        _ => b'_',
    }
}

fn push_abbrev(list: &mut Vec<Abbrev>, abbrev: Abbrev) -> Result<(), Error> {
    if list.len() >= MAX_ABBREV_TABLE {
        return Err(Error::AbbrevTableFull {
            limit: MAX_ABBREV_TABLE,
        });
    }
    list.push(abbrev);
    Ok(())
}

/// `read_block()` (`B:175-238`).
fn read_block<'a>(
    reader: &mut Reader<'a>,
    id: u32,
    width: u32,
    info: &mut BlockInfo,
    depth: u32,
) -> Result<Block<'a>, Error> {
    if depth > MAX_BLOCK_DEPTH {
        return Err(Error::BlockNestingTooDeep { depth });
    }

    let mut block = Block::empty(id);
    let mut local: Vec<Abbrev> = Vec::new();
    // C snapshots a pointer and refreshes it only when it existed. Cloning the
    // (small) list reproduces that sequencing, including a later BLOCKINFO.
    let mut inherited: Option<Vec<Abbrev>> = info.get(id).cloned();
    let mut info_target: Option<u32> = None;

    loop {
        let code = reader.read_fixed(width)? as u32;
        match code {
            END_BLOCK => {
                reader.align32();
                return Ok(block);
            }
            ENTER_SUBBLOCK => {
                let child_id = reader.read_vbr(8)? as u32;
                let child_width = reader.read_vbr(4)? as u32;
                reader.align32();
                // The C reader consumes and ignores the word count (`B:193`).
                reader.read_fixed(32)?;
                let index = block.blocks.len();
                push_order(&mut block.order, Order::Block(index))?;
                block.blocks.push(Block::empty(child_id));
                let child = read_block(reader, child_id, child_width, info, depth + 1)?;
                block.blocks[index] = child;
                // It may have appeared inside BLOCKINFO while we recursed.
                if inherited.is_some() {
                    inherited = info.get(id).cloned();
                }
            }
            DEFINE_ABBREV => {
                let abbrev = reader.read_abbrev()?;
                if id == crate::format::BLOCK_BLOCKINFO {
                    let target = info_target.ok_or(Error::BlockInfoSetBidMissing)?;
                    push_abbrev(info.get_or_create(target)?, abbrev)?;
                    if inherited.is_some() {
                        inherited = info.get(id).cloned();
                    }
                } else {
                    push_abbrev(&mut local, abbrev)?;
                }
            }
            _ => {
                let abbrev = if code >= FIRST_ABBREV_CODE {
                    let index = code - FIRST_ABBREV_CODE;
                    let inherited_len = inherited.as_ref().map_or(0, Vec::len);
                    if let Some(list) = inherited
                        .as_ref()
                        .filter(|_| (index as usize) < inherited_len)
                    {
                        Some(&list[index as usize])
                    } else {
                        let local_index = (index as usize).wrapping_sub(inherited_len);
                        if local_index < local.len() {
                            Some(&local[local_index])
                        } else {
                            return Err(Error::AbbrevIndexOutOfRange {
                                index,
                                block: id,
                                inherited: inherited_len,
                                local: local.len(),
                            });
                        }
                    }
                } else {
                    debug_assert_eq!(code, UNABBREV_RECORD);
                    None
                };

                let record = reader.read_record(abbrev)?;
                if id == crate::format::BLOCK_BLOCKINFO {
                    // BLOCKINFO holds SETBID and nothing else; C frees it.
                    if record.code == 1 {
                        if let Some(target) = record.first_u32() {
                            info_target = Some(target);
                        }
                    }
                } else {
                    let index = block.records.len();
                    push_order(&mut block.order, Order::Record(index))?;
                    block.records.push(record);
                }
            }
        }
    }
}

fn push_order(order: &mut Vec<Order>, value: Order) -> Result<(), Error> {
    if order.len() >= MAX_BLOCK_ORDER {
        return Err(Error::OrderTableTooLarge {
            limit: MAX_BLOCK_ORDER,
        });
    }
    order.push(value);
    Ok(())
}

/// Little-endian dword at `at`, or `None` when the four bytes are not present.
fn le_u32_at(data: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    let word: [u8; 4] = data.get(at..end)?.try_into().ok()?;
    Some(u32::from_le_bytes(word))
}

/// Unwraps the 20-byte bitcode wrapper and validates the `BC c0 de` magic
/// (`B:240-256`).
pub fn unwrap_bitcode(data: &[u8]) -> Result<&[u8], Error> {
    let mut data = data;
    if data.len() >= WRAPPER_HEADER_LEN && data.starts_with(&BITCODE_WRAPPER_MAGIC) {
        // The length guard above puts both fields in range; the checked reads
        // keep that guarantee local to the read instead of an `expect`.
        let offset = le_u32_at(data, WRAPPER_OFFSET_FIELD).ok_or(Error::NotBitcode)?;
        let size = le_u32_at(data, WRAPPER_SIZE_FIELD).ok_or(Error::NotBitcode)?;
        let end = (offset as usize)
            .checked_add(size as usize)
            .ok_or(Error::WrapperOutOfRange {
                offset,
                size,
                len: data.len(),
            })?;
        if end > data.len() {
            return Err(Error::WrapperOutOfRange {
                offset,
                size,
                len: data.len(),
            });
        }
        data = &data[offset as usize..end];
    }
    if data.len() < 4 || !data.starts_with(&BITCODE_MAGIC) {
        return Err(Error::NotBitcode);
    }
    Ok(data)
}

/// Parses raw or wrapped LLVM bitcode into the block tree (`bc_parse`,
/// `B:240-292`).
pub fn parse(data: &[u8]) -> Result<Root<'_>, Error> {
    let data = unwrap_bitcode(data)?;
    let mut reader = Reader::new(data);
    let mut info = BlockInfo::default();
    let mut root = Root {
        blocks: Vec::new(),
        order: Vec::new(),
    };

    while reader.pos + 32 <= reader.bits {
        let code = reader.read_fixed(2)? as u32;
        if code != ENTER_SUBBLOCK {
            // C tolerates a short zero tail (`B:262-263`).
            if code == 0 && reader.pos + 30 > reader.bits {
                break;
            }
            return Err(Error::UnexpectedTopLevelCode {
                code,
                bit: reader.pos,
            });
        }
        let id = reader.read_vbr(8)? as u32;
        let width = reader.read_vbr(4)? as u32;
        reader.align32();
        reader.read_fixed(32)?;

        let index = root.blocks.len();
        push_order(&mut root.order, Order::Block(index))?;
        root.blocks.push(Block::empty(id));
        let bit = reader.pos;
        let block = read_block(&mut reader, id, width, &mut info, 0).map_err(|cause| {
            Error::MalformedBlock {
                block: id,
                bit: reader.pos.max(bit),
                cause: Box::new(cause),
            }
        })?;
        root.blocks[index] = block;
    }
    Ok(root)
}
