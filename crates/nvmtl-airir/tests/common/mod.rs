//! Test helpers: an LSB-first bit writer for hand-built LLVM bitstreams,
//! `.metallib` module extraction, and a textual dump that matches the C
//! reference oracle byte for byte.
#![allow(dead_code)]

use nvmtl_airir::{Function, Inst, InstOp, Metadata, Module, Type, TypeKind, Value, ValueKind};

// ---------------------------------------------------------------------------
// Bit writer
// ---------------------------------------------------------------------------

/// LSB-first bit writer, the bit order of `llvm/docs/BitCodeFormat.rst` and
/// `bitstream.c`'s `fixed()`.
pub struct BitWriter {
    bytes: Vec<u8>,
    pub bit: usize,
}

impl BitWriter {
    pub fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bit: 0,
        }
    }

    pub fn write_bits(&mut self, value: u64, count: u32) {
        for index in 0..count {
            if self.bit % 8 == 0 {
                self.bytes.push(0);
            }
            if (value >> index) & 1 != 0 {
                self.bytes[self.bit / 8] |= 1 << (self.bit % 8);
            }
            self.bit += 1;
        }
    }

    /// `vbr(n)` with a terminating chunk (`B:18-29`).
    pub fn write_vbr(&mut self, mut value: u64, width: u32) {
        assert!((2..=32).contains(&width), "VBR width {width}");
        let payload = width - 1;
        let high = 1u64 << payload;
        let mask = high - 1;
        loop {
            let chunk = value & mask;
            value >>= payload;
            if value == 0 {
                self.write_bits(chunk, width);
                return;
            }
            self.write_bits(chunk | high, width);
        }
    }

    pub fn align32(&mut self) {
        while self.bit % 32 != 0 {
            self.write_bits(0, 1);
        }
    }

    fn patch32(&mut self, at: usize, value: u32) {
        assert_eq!(at % 8, 0, "patch must be byte aligned");
        let bytes = value.to_le_bytes();
        self.bytes[at / 8..at / 8 + 4].copy_from_slice(&bytes);
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) {
        assert_eq!(self.bit % 8, 0, "write_bytes needs byte alignment");
        self.bytes.extend_from_slice(bytes);
        self.bit += bytes.len() * 8;
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.align32();
        assert_eq!(self.bit % 8, 0);
        self.bytes
    }
}

pub const BC_MAGIC: [u8; 4] = *b"BC\xc0\xde";
pub const BLOCK_MODULE: u32 = 8;
pub const BLOCK_CONSTANTS: u32 = 11;
pub const BLOCK_FUNCTION: u32 = 12;
pub const BLOCK_METADATA: u32 = 15;
pub const BLOCK_TYPE: u32 = 17;
pub const BLOCK_STRTAB: u32 = 23;
pub const BLOCK_BLOCKINFO: u32 = 0;

pub const MODULE_VERSION: u32 = 1;
pub const MODULE_GLOBALVAR: u32 = 7;
pub const MODULE_FUNCTION: u32 = 8;
pub const TYPE_VOID: u32 = 2;
pub const TYPE_FLOAT: u32 = 3;
pub const TYPE_INTEGER: u32 = 7;
pub const TYPE_POINTER: u32 = 8;
pub const TYPE_FUNCTION: u32 = 21;

/// One abbreviation operand, in definition order (`B:67-89`).
#[derive(Clone, Copy)]
pub enum AbbrevSpec {
    Literal(u64),
    Fixed(u32),
    Vbr(u32),
    Array,
    Char6,
    Blob,
}

/// Emits a top-level block with a valid word count (the C reader ignores the
/// count, but real files carry it).
pub fn enter_block(
    writer: &mut BitWriter,
    parent_width: u32,
    id: u32,
    width: u32,
    body: impl FnOnce(&mut BitWriter),
) {
    writer.write_bits(1, parent_width); // ENTER_SUBBLOCK
    writer.write_vbr(u64::from(id), 8);
    writer.write_vbr(u64::from(width), 4);
    writer.align32();
    let length_bit = writer.bit;
    writer.write_bits(0, 32);
    let start = writer.bit;
    body(writer);
    writer.write_bits(0, width); // END_BLOCK in the block's own width
    writer.align32();
    let words = ((writer.bit - start) / 32) as u32;
    writer.patch32(length_bit, words);
}

/// `DEFINE_ABBREV` with the given operands.
pub fn write_abbrev(writer: &mut BitWriter, width: u32, operands: &[AbbrevSpec]) {
    writer.write_bits(2, width); // DEFINE_ABBREV
    writer.write_vbr(operands.len() as u64, 5);
    for operand in operands {
        match *operand {
            AbbrevSpec::Literal(value) => {
                writer.write_bits(1, 1);
                writer.write_vbr(value, 8);
            }
            AbbrevSpec::Fixed(width) => {
                writer.write_bits(0, 1);
                writer.write_bits(1, 3);
                writer.write_vbr(u64::from(width), 5);
            }
            AbbrevSpec::Vbr(width) => {
                writer.write_bits(0, 1);
                writer.write_bits(2, 3);
                writer.write_vbr(u64::from(width), 5);
            }
            AbbrevSpec::Array => {
                writer.write_bits(0, 1);
                writer.write_bits(3, 3);
            }
            AbbrevSpec::Char6 => {
                writer.write_bits(0, 1);
                writer.write_bits(4, 3);
            }
            AbbrevSpec::Blob => {
                writer.write_bits(0, 1);
                writer.write_bits(5, 3);
            }
        }
    }
}

/// UNABBREV_RECORD.
pub fn write_record(writer: &mut BitWriter, width: u32, code: u32, operands: &[u64]) {
    writer.write_bits(3, width);
    writer.write_vbr(u64::from(code), 6);
    writer.write_vbr(operands.len() as u64, 6);
    for operand in operands {
        writer.write_vbr(*operand, 6);
    }
}

/// Record whose code selects abbreviation `index` (code = 4 + index).
///
/// The field is `width` bits wide, the block's abbreviation width; a block
/// must be at least 3 bits wide to reference any abbreviation at all.
pub fn write_abbrev_code(writer: &mut BitWriter, index: u32, width: u32) {
    writer.write_bits(u64::from(4 + index), width);
}

/// A `Blob` operand exactly as `bitstream.c` reads it: VBR6 byte count,
/// 32-bit alignment, bytes, alignment. There is no separate length word
/// (`B:143-153`).
pub fn write_blob_operand(writer: &mut BitWriter, blob: &[u8]) {
    writer.write_vbr(blob.len() as u64, 6);
    writer.align32();
    writer.write_bytes(blob);
    writer.align32();
}

/// Record with a single `Blob` abbreviation operand.
pub fn write_blob_only_record(writer: &mut BitWriter, index: u32, width: u32, blob: &[u8]) {
    write_abbrev_code(writer, index, width);
    write_blob_operand(writer, blob);
}

/// A complete raw bitcode stream: magic then `build`.
pub fn bitcode(build: impl FnOnce(&mut BitWriter)) -> Vec<u8> {
    let mut writer = BitWriter::new();
    writer.write_bytes(&BC_MAGIC);
    build(&mut writer);
    writer.finish()
}

/// Wraps raw bitcode in the 20-byte `de c0 17 0b` header the C accepts.
pub fn wrap_bitcode(inner: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; 20];
    out[..4].copy_from_slice(&[0xde, 0xc0, 0x17, 0x0b]);
    out[8..12].copy_from_slice(&20u32.to_le_bytes());
    out[12..16].copy_from_slice(&(inner.len() as u32).to_le_bytes());
    out.extend_from_slice(inner);
    out
}

// ---------------------------------------------------------------------------
// Minimal AIR module builder
// ---------------------------------------------------------------------------

/// Builds a module block with the pieces the C extracts. Each list is a
/// `(record code, operands)` pair; the caller owns correctness.
pub struct IrBuilder {
    pub version: Option<Vec<u64>>,
    pub strtab: Option<Vec<u8>>,
    pub types: Vec<(u32, Vec<u64>)>,
    pub module_records: Vec<(u32, Vec<u64>)>,
    pub constants: Vec<(u32, Vec<u64>)>,
    pub bodies: Vec<Vec<(u32, Vec<u64>)>>,
    pub metadata: Vec<(u32, Vec<u64>)>,
    pub metadata_blob: Option<(u64, u64, Vec<u8>)>,
    pub include_module: bool,
}

impl Default for IrBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl IrBuilder {
    pub fn new() -> Self {
        Self {
            version: Some(vec![2]),
            strtab: Some(Vec::new()),
            types: Vec::new(),
            module_records: Vec::new(),
            constants: Vec::new(),
            bodies: Vec::new(),
            metadata: Vec::new(),
            metadata_blob: None,
            include_module: true,
        }
    }

    pub fn build(&self) -> Vec<u8> {
        bitcode(|writer| {
            if let Some(strtab) = &self.strtab {
                enter_block(writer, 2, BLOCK_STRTAB, 3, |writer| {
                    write_abbrev(writer, 3, &[AbbrevSpec::Literal(1), AbbrevSpec::Blob]);
                    write_blob_only_record(writer, 0, 3, strtab);
                });
            }
            if !self.include_module {
                return;
            }
            enter_block(writer, 2, BLOCK_MODULE, 2, |writer| {
                if let Some(version) = &self.version {
                    write_record(writer, 2, MODULE_VERSION, version);
                }
                if !self.types.is_empty() {
                    enter_block(writer, 2, BLOCK_TYPE, 2, |writer| {
                        for (code, operands) in &self.types {
                            write_record(writer, 2, *code, operands);
                        }
                    });
                }
                for (code, operands) in &self.module_records {
                    write_record(writer, 2, *code, operands);
                }
                if !self.constants.is_empty() {
                    enter_block(writer, 2, BLOCK_CONSTANTS, 2, |writer| {
                        for (code, operands) in &self.constants {
                            write_record(writer, 2, *code, operands);
                        }
                    });
                }
                for body in &self.bodies {
                    enter_block(writer, 2, BLOCK_FUNCTION, 2, |writer| {
                        for (code, operands) in body {
                            write_record(writer, 2, *code, operands);
                        }
                    });
                }
                if self.metadata_blob.is_some() || !self.metadata.is_empty() {
                    enter_block(writer, 2, BLOCK_METADATA, 3, |writer| {
                        if let Some((count, offset, blob)) = &self.metadata_blob {
                            write_abbrev(
                                writer,
                                3,
                                &[
                                    AbbrevSpec::Literal(35),
                                    AbbrevSpec::Fixed(6),
                                    AbbrevSpec::Fixed(6),
                                    AbbrevSpec::Blob,
                                ],
                            );
                            write_abbrev_code(writer, 0, 3);
                            writer.write_bits(*count, 6);
                            writer.write_bits(*offset, 6);
                            write_blob_operand(writer, blob);
                        }
                        for (code, operands) in &self.metadata {
                            write_record(writer, 3, *code, operands);
                        }
                    });
                }
            });
        })
    }
}

/// Encodes metadata string lengths and characters for `METADATA_STRINGS`.
///
/// Returns `(blob, character_offset)`. Lengths are a bitstream at offset 0;
/// characters start at the next 32-bit boundary, which is what Apple emits.
pub fn metadata_strings_blob(strings: &[&str]) -> (Vec<u8>, u64) {
    let mut writer = BitWriter::new();
    for text in strings {
        writer.write_vbr(text.len() as u64, 6);
    }
    let mut blob = writer.finish();
    let offset = blob.len() as u64;
    for text in strings {
        blob.extend_from_slice(text.as_bytes());
    }
    (blob, offset)
}

/// Raw 6-bit chunks, used to build a non-terminating length prefix.
pub fn raw_chunks(chunk: u64, count: usize) -> Vec<u8> {
    let mut writer = BitWriter::new();
    for _ in 0..count {
        writer.write_bits(chunk, 6);
    }
    writer.finish()
}

// ---------------------------------------------------------------------------
// .metallib module extraction
// ---------------------------------------------------------------------------

fn read_u32(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().unwrap())
}

fn read_u64(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().unwrap())
}

/// One function entry's module bytes.
pub struct ModuleSlice<'a> {
    pub name: String,
    pub bytes: &'a [u8],
}

/// Extracts every module from a plain `MTLB` container using the same header
/// offsets as `metallib.c` (0x18 list, 0x48 bitcode).
pub fn metallib_modules(data: &[u8]) -> Vec<ModuleSlice<'_>> {
    assert_eq!(&data[..4], b"MTLB");
    let list = read_u64(data, 0x18) as usize;
    let count = read_u32(data, list);
    let bitcode = read_u64(data, 0x48) as usize;
    let mut modules = Vec::new();
    let mut position = list + 4;
    for _ in 0..count {
        let length = read_u32(data, position) as usize;
        let entry = &data[position..position + length];
        let mut name = String::new();
        let mut size = 0u64;
        let mut offset = 0u64;
        let mut cursor = 4;
        while cursor + 6 <= entry.len() {
            let tag = &entry[cursor..cursor + 4];
            let len =
                u16::from_le_bytes(entry[cursor + 4..cursor + 6].try_into().unwrap()) as usize;
            let value = &entry[cursor + 6..cursor + 6 + len];
            match tag {
                b"NAME" => {
                    let end = value
                        .iter()
                        .position(|byte| *byte == 0)
                        .unwrap_or(value.len());
                    name = String::from_utf8_lossy(&value[..end]).into_owned();
                }
                b"MDSZ" => size = read_u64(value, 0),
                b"OFFT" => offset = read_u64(value, 16),
                b"ENDT" => break,
                _ => {}
            }
            cursor += 6 + len;
        }
        let start = bitcode + offset as usize;
        modules.push(ModuleSlice {
            name,
            bytes: &data[start..start + size as usize],
        });
        position += length;
    }
    modules
}

// ---------------------------------------------------------------------------
// C-oracle-compatible dump
// ---------------------------------------------------------------------------

fn type_kind_name(kind: TypeKind) -> &'static str {
    match kind {
        TypeKind::Void => "void",
        TypeKind::Float => "float",
        TypeKind::Int => "int",
        TypeKind::Ptr => "ptr",
        TypeKind::Vec => "vec",
        TypeKind::Array => "array",
        TypeKind::Struct => "struct",
        TypeKind::Func => "func",
        TypeKind::Label => "label",
        TypeKind::Metadata => "metadata",
        TypeKind::Opaque => "opaque",
        TypeKind::Other => "other",
    }
}

fn value_kind_name(kind: ValueKind) -> &'static str {
    match kind {
        ValueKind::Global => "global",
        ValueKind::Function => "function",
        ValueKind::CInt => "cint",
        ValueKind::CFloat => "cfp",
        ValueKind::CNull => "cnull",
        ValueKind::CUndef => "cundef",
        ValueKind::CAggregate => "cagg",
        ValueKind::CData => "cdata",
        ValueKind::CExpr => "cexpr",
        ValueKind::Arg => "arg",
        ValueKind::Inst => "inst",
        ValueKind::Bad => "bad",
    }
}

fn inst_kind_name(op: InstOp) -> &'static str {
    match op {
        InstOp::BinOp => "binop",
        InstOp::Cast => "cast",
        InstOp::Gep => "gep",
        InstOp::Select => "select",
        InstOp::ExtractElt => "extractelt",
        InstOp::InsertElt => "insertelt",
        InstOp::Shuffle => "shuffle",
        InstOp::Cmp => "cmp",
        InstOp::Ret => "ret",
        InstOp::Br => "br",
        InstOp::Switch => "switch",
        InstOp::Unreachable => "unreachable",
        InstOp::Phi => "phi",
        InstOp::Alloca => "alloca",
        InstOp::Load => "load",
        InstOp::Store => "store",
        InstOp::Call => "call",
        InstOp::ExtractVal => "extractval",
        InstOp::InsertVal => "insertval",
        InstOp::UnOp => "unop",
        InstOp::AtomicRmw => "atomicrmw",
        InstOp::CmpXchg => "cmpxchg",
        InstOp::Fence => "fence",
        InstOp::Freeze => "freeze",
    }
}

fn signed_u32(value: u32) -> i32 {
    value as i32
}

fn push_value(out: &mut String, index: u32, value: &Value, prefix: &str) {
    out.push_str(&format!(
        "{prefix} {index} {} type={} ival={}",
        value_kind_name(value.kind),
        signed_u32(value.ty),
        value.ival as i64
    ));
    if matches!(value.kind, ValueKind::CAggregate | ValueKind::CExpr) {
        out.push_str(&format!(" n={} elts=", value.elts.len()));
        out.push_str(
            &value
                .elts
                .iter()
                .map(|elt| signed_u32(*elt).to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    if value.kind == ValueKind::CData {
        out.push_str(&format!(" n={} data=", value.data.len()));
        out.push_str(
            &value
                .data
                .iter()
                .map(|elt| elt.to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    if value.kind == ValueKind::CExpr {
        out.push_str(&format!(
            " sub={} sub2={}",
            value.sub,
            signed_u32(value.sub2)
        ));
    }
    if value.kind == ValueKind::Inst {
        out.push_str(&format!(" inst={}", value.inst));
    }
    out.push('\n');
}

fn push_inst(out: &mut String, index: usize, inst: &Inst) {
    out.push_str(&format!(
        " inst {index} {} sub={} type={} nops={} nblocks={} nidx={} align={} flags={} callee={} value={} bb={} ops=",
        inst_kind_name(inst.op),
        inst.sub,
        signed_u32(inst.ty),
        inst.ops.len(),
        inst.blocks.len(),
        inst.idx.len(),
        inst.align,
        inst.flags,
        signed_u32(inst.callee_type),
        signed_u32(inst.value),
        inst.bb
    ));
    out.push_str(
        &inst
            .ops
            .iter()
            .map(|operand| signed_u32(*operand).to_string())
            .collect::<Vec<_>>()
            .join(","),
    );
    out.push_str(" blocks=");
    out.push_str(
        &inst
            .blocks
            .iter()
            .map(|block| signed_u32(*block).to_string())
            .collect::<Vec<_>>()
            .join(","),
    );
    out.push_str(" idx=");
    out.push_str(
        &inst
            .idx
            .iter()
            .map(|idx| signed_u32(*idx).to_string())
            .collect::<Vec<_>>()
            .join(","),
    );
    out.push('\n');
}

fn push_function(out: &mut String, index: usize, function: &Function, module_values: usize) {
    out.push_str(&format!(
        "function {index} name={} type={} proto={} value={} nargs={} first_arg={} nblocks={} ninsts={} nvalues={}\n",
        function.name,
        signed_u32(function.ty),
        u8::from(function.is_proto),
        function.value,
        function.nargs,
        function.first_arg,
        function.nblocks,
        function.insts.len(),
        function.values.len()
    ));
    for (value_index, value) in function.values.iter().enumerate().skip(module_values) {
        push_value(out, value_index as u32, value, " fvalue");
    }
    for (inst_index, inst) in function.insts.iter().enumerate() {
        push_inst(out, inst_index, inst);
    }
}

fn push_type(out: &mut String, index: usize, ty: &Type) {
    out.push_str(&format!(
        "type {index} {} bits={} elem={} count={} as={} packed={} vararg={} name={} members=",
        type_kind_name(ty.kind),
        ty.bits,
        signed_u32(ty.elem),
        ty.count,
        ty.addr_space,
        u8::from(ty.packed),
        u8::from(ty.vararg),
        ty.name.as_deref().unwrap_or("-")
    ));
    if matches!(ty.kind, TypeKind::Struct | TypeKind::Func) {
        out.push_str(
            &ty.members
                .iter()
                .map(|member| signed_u32(*member).to_string())
                .collect::<Vec<_>>()
                .join(","),
        );
    }
    out.push('\n');
}

fn push_metadata(out: &mut String, index: usize, metadata: &Metadata) {
    match metadata {
        Metadata::String(text) => {
            out.push_str(&format!("md {index} kind=0 str={text}\n"));
        }
        Metadata::Value { ty, value } => {
            out.push_str(&format!(
                "md {index} kind=1 type={} value={}\n",
                signed_u32(*ty),
                signed_u32(*value)
            ));
        }
        Metadata::Node(ops) => {
            out.push_str(&format!("md {index} kind=2 n={} ops=", ops.len()));
            out.push_str(
                &ops.iter()
                    .map(|operand| operand.to_string())
                    .collect::<Vec<_>>()
                    .join(","),
            );
            out.push('\n');
        }
        Metadata::Other => {
            out.push_str(&format!("md {index} kind=3\n"));
        }
    }
}

/// Same text as the C oracle in `docs/PORT-nvmtl-airir.md`, without the
/// filename header line.
pub fn dump_module(module: &Module) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "module version={} types={} values={} globals={} functions={} md={} named={}\n",
        module.version,
        module.types.len(),
        module.values.len(),
        module.globals.len(),
        module.functions.len(),
        module.metadata.len(),
        module.named_metadata.len()
    ));
    for (index, ty) in module.types.iter().enumerate() {
        push_type(&mut out, index, ty);
    }
    for (index, value) in module.values.iter().enumerate() {
        push_value(&mut out, index as u32, value, "mvalue");
    }
    for (index, global) in module.globals.iter().enumerate() {
        out.push_str(&format!(
            "global {index} name={} type={} value_type={} as={} init={} const={}\n",
            global.name,
            signed_u32(global.ty),
            signed_u32(global.value_type),
            global.addr_space,
            global.init,
            u8::from(global.is_const)
        ));
    }
    for (index, function) in module.functions.iter().enumerate() {
        push_function(&mut out, index, function, module.values.len());
    }
    for (index, metadata) in module.metadata.iter().enumerate() {
        push_metadata(&mut out, index, metadata);
    }
    for (index, named) in module.named_metadata.iter().enumerate() {
        out.push_str(&format!(
            "named {index} name={} n={} ops=",
            named.name,
            named.ops.len()
        ));
        out.push_str(
            &named
                .ops
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
        out.push('\n');
    }
    out
}
