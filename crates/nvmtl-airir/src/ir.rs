//! In-memory AIR module, built from the bitstream tree.
//!
//! Port of `NVMTLDriver/air/airir.c` and `airir.h`: module version, the type
//! table, module values (globals, functions, constants), function bodies with
//! the instruction subset the C models, and metadata strings/nodes/named
//! nodes. The numeric record codes live in [`crate::format`].
//!
//! The C module is a set of owning arrays; this port keeps the same shape with
//! `Vec`/`String`. Sentinels are preserved: [`NO_TYPE`] is C's `~0u` for "no
//! type / not a value", and metadata nodes store `raw - 1` so a null metadata
//! operand is `-1` exactly as `air_md` does.
//!
//! The only fields the current `NVMTLDriver` reads are `functions[].name`
//! (for `nvExtractLinkedAir`); the rest is the C API that a future consumer
//! uses. Resource/argument information is not decoded here beyond the raw
//! `air.*` metadata records and strings that the C keeps; `nakc --visible`
//! remains the source of `MTLFunction` bindings.

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::bitstream::{Block, Order, Record};
use crate::error::Error;
use crate::format::{
    BLOCK_CONSTANTS, BLOCK_FUNCTION, BLOCK_METADATA, BLOCK_MODULE, BLOCK_STRTAB, BLOCK_TYPE,
    CONST_AGGREGATE, CONST_CE_BINOP, CONST_CE_CAST, CONST_CE_GEP, CONST_CE_INBOUNDS_GEP,
    CONST_CSTRING, CONST_DATA, CONST_FLOAT, CONST_INTEGER, CONST_NULL, CONST_POISON, CONST_SETTYPE,
    CONST_STRING, CONST_UNDEF, CONST_WIDE_INTEGER, FUNC_ALLOCA, FUNC_ATOMICRMW, FUNC_ATOMICRMW_OLD,
    FUNC_BINOP, FUNC_BR, FUNC_CALL, FUNC_CAST, FUNC_CMP2, FUNC_CMPXCHG, FUNC_DEBUG_LOC,
    FUNC_DEBUG_LOC_AGAIN, FUNC_DECLAREBLOCKS, FUNC_EXTRACTELT, FUNC_EXTRACTVAL, FUNC_FENCE,
    FUNC_FREEZE, FUNC_GEP, FUNC_INSERTELT, FUNC_INSERTVAL, FUNC_LOAD, FUNC_PHI, FUNC_RET,
    FUNC_SHUFFLEVEC, FUNC_STORE, FUNC_SWITCH, FUNC_UNOP, FUNC_UNREACHABLE, FUNC_VSELECT,
    MAX_CALL_OPERANDS, MAX_FUNCTION_PARAMS, MAX_FUNCTION_VALUES, MAX_GEP_INDICES, MAX_METADATA,
    MAX_METADATA_STRINGS, MAX_TYPES, MD_ATTACHMENT, MD_DISTINCT_NODE, MD_GLOBAL_DECL_ATTACHMENT,
    MD_INDEX, MD_INDEX_OFFSET, MD_KIND, MD_NAME, MD_NAMED_NODE, MD_NODE, MD_STRING_OLD, MD_STRINGS,
    MD_VALUE, MODULE_FUNCTION, MODULE_GLOBALVAR, MODULE_VERSION, TYPE_ARRAY, TYPE_BFLOAT,
    TYPE_DOUBLE, TYPE_FLOAT, TYPE_FUNCTION, TYPE_HALF, TYPE_INTEGER, TYPE_LABEL, TYPE_METADATA,
    TYPE_NUMENTRY, TYPE_OPAQUE, TYPE_OPAQUE_POINTER, TYPE_POINTER, TYPE_STRUCT_ANON,
    TYPE_STRUCT_NAME, TYPE_STRUCT_NAMED, TYPE_VECTOR, TYPE_VOID,
};

/// C's `~0u` sentinel: no type, no value, opaque pointee, absent GEP pointee.
pub const NO_TYPE: u32 = u32::MAX;

/// `air_type_kind` (`airir.h:9-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TypeKind {
    /// `AT_VOID`.
    #[default]
    Void,
    /// `AT_FLOAT`.
    Float,
    /// `AT_INT`.
    Int,
    /// `AT_PTR`.
    Ptr,
    /// `AT_VEC`.
    Vec,
    /// `AT_ARRAY`.
    Array,
    /// `AT_STRUCT`.
    Struct,
    /// `AT_FUNC`.
    Func,
    /// `AT_LABEL`.
    Label,
    /// `AT_METADATA`.
    Metadata,
    /// `AT_OPAQUE`.
    Opaque,
    /// `AT_OTHER` (also `TYPE_CODE_BFLOAT`).
    Other,
}

/// One entry of the type table (`air_type`, `airir.h:14-23`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Type {
    /// Type kind.
    pub kind: TypeKind,
    /// `FLOAT`/`INT` width in bits.
    pub bits: u32,
    /// Pointee, vector/array element, or function return type.
    pub elem: u32,
    /// Vector/array length, or struct/function member count.
    pub count: u32,
    /// Struct members or function parameters.
    pub members: Vec<u32>,
    /// Pointer address space.
    pub addr_space: u32,
    /// `TYPE_CODE_STRUCT_ANON`/`_NAMED` packed flag.
    pub packed: bool,
    /// `TYPE_CODE_FUNCTION` vararg flag.
    pub vararg: bool,
    /// Named struct/opaque name.
    pub name: Option<String>,
}

/// `air_value_kind` (`airir.h:25-28`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// `AV_GLOBAL`.
    Global,
    /// `AV_FUNCTION`.
    Function,
    /// `AV_CINT`.
    CInt,
    /// `AV_CFP`.
    CFloat,
    /// `AV_CNULL`.
    CNull,
    /// `AV_CUNDEF`.
    CUndef,
    /// `AV_CAGG`.
    CAggregate,
    /// `AV_CDATA`.
    CData,
    /// `AV_CEXPR`.
    CExpr,
    /// `AV_ARG`.
    Arg,
    /// `AV_INST`.
    Inst,
    /// `AV_BAD` (an unknown constant record, or a forward placeholder).
    Bad,
}

/// One value (`air_value`, `airir.h:52-60`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    /// Value kind.
    pub kind: ValueKind,
    /// Type id or [`NO_TYPE`].
    pub ty: u32,
    /// `CINT` sign-extended value, `CFP` raw bits, `ARG` index.
    pub ival: u64,
    /// `CAGG`/`CEXPR` operands.
    pub elts: Vec<u32>,
    /// `CDATA` elements.
    pub data: Vec<u64>,
    /// `CEXPR` operation kind.
    pub sub: u32,
    /// `CEXPR` cast/binop opcode or GEP pointee type.
    pub sub2: u32,
    /// `INST`: instruction index inside the function.
    pub inst: u32,
}

impl Value {
    fn new(kind: ValueKind, ty: u32) -> Self {
        Self {
            kind,
            ty,
            ival: 0,
            elts: Vec::new(),
            data: Vec::new(),
            sub: 0,
            sub2: 0,
            inst: 0,
        }
    }

    fn bad() -> Self {
        Self::new(ValueKind::Bad, NO_TYPE)
    }
}

/// Instruction opcodes owned by the C module, not LLVM's numbering
/// (`airir.h:30-36`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstOp {
    /// `AI_BINOP`.
    BinOp,
    /// `AI_CAST`.
    Cast,
    /// `AI_GEP`.
    Gep,
    /// `AI_SELECT`.
    Select,
    /// `AI_EXTRACTELT`.
    ExtractElt,
    /// `AI_INSERTELT`.
    InsertElt,
    /// `AI_SHUFFLE`.
    Shuffle,
    /// `AI_CMP`.
    Cmp,
    /// `AI_RET`.
    Ret,
    /// `AI_BR`.
    Br,
    /// `AI_SWITCH`.
    Switch,
    /// `AI_UNREACHABLE`.
    Unreachable,
    /// `AI_PHI`.
    Phi,
    /// `AI_ALLOCA`.
    Alloca,
    /// `AI_LOAD`.
    Load,
    /// `AI_STORE`.
    Store,
    /// `AI_CALL`.
    Call,
    /// `AI_EXTRACTVAL`.
    ExtractVal,
    /// `AI_INSERTVAL`.
    InsertVal,
    /// `AI_UNOP`.
    UnOp,
    /// `AI_ATOMICRMW`.
    AtomicRmw,
    /// `AI_CMPXCHG`.
    CmpXchg,
    /// `AI_FENCE`.
    Fence,
    /// `AI_FREEZE`.
    Freeze,
}

/// One instruction (`air_inst`, `airir.h:38-50`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inst {
    /// Operation.
    pub op: InstOp,
    /// Binop/cast/cmp predicate/RMW opcode.
    pub sub: u32,
    /// Result type, or [`NO_TYPE`] when the instruction defines no value.
    pub ty: u32,
    /// Value operands.
    pub ops: Vec<u32>,
    /// Branch/switch/phi block ids.
    pub blocks: Vec<u32>,
    /// `EXTRACTVAL`/`INSERTVAL` struct indices.
    pub idx: Vec<u32>,
    /// Load/store/alloca alignment.
    pub align: u32,
    /// Binop flags, inbounds, load/store volatility.
    pub flags: u32,
    /// GEP source element type, call function type, alloca allocated type.
    pub callee_type: u32,
    /// Result value id, or [`NO_TYPE`].
    pub value: u32,
    /// Basic block this instruction belongs to.
    pub bb: u32,
}

impl Inst {
    fn new(op: InstOp, bb: u32) -> Self {
        Self {
            op,
            sub: 0,
            ty: NO_TYPE,
            ops: Vec::new(),
            blocks: Vec::new(),
            idx: Vec::new(),
            align: 0,
            flags: 0,
            callee_type: 0,
            value: NO_TYPE,
            bb,
        }
    }
}

/// One function (`air_function`, `airir.h:62-74`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Function {
    /// Function name.
    pub name: String,
    /// Function type id (never a pointer).
    pub ty: u32,
    /// Declaration without a body.
    pub is_proto: bool,
    /// Module value id of the function.
    pub value: u32,
    /// Argument count.
    pub nargs: u32,
    /// First argument value id in [`Function::values`].
    pub first_arg: u32,
    /// Number of declared basic blocks (`DECLAREBLOCKS`).
    pub nblocks: u32,
    /// Instructions in stream order.
    pub insts: Vec<Inst>,
    /// Module values followed by arguments, constants and instruction results.
    pub values: Vec<Value>,
}

/// One global variable (`air_global`, `airir.h:76-81`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Global {
    /// Name.
    pub name: String,
    /// Pointer type id.
    pub ty: u32,
    /// Global's value type.
    pub value_type: u32,
    /// Address space.
    pub addr_space: u32,
    /// Initializer value id plus one, `0` for none.
    pub init: u32,
    /// `isconstant` flag.
    pub is_const: bool,
}

/// Metadata entry (`air_md`, `airir.h:84-91`). Strings and nodes share one id
/// space; the id is the index in [`Module::metadata`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Metadata {
    /// `AM_STRING`.
    String(String),
    /// `AM_VALUE`: type id and module value id.
    Value {
        /// Type id.
        ty: u32,
        /// Module value id.
        value: u32,
    },
    /// `AM_NODE`: metadata ids, `-1` for null.
    Node(Vec<i32>),
    /// `AM_OTHER`: a record kind the C keeps but does not decode.
    Other,
}

/// Named metadata (`air_named_md`, `airir.h:93`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedMetadata {
    /// Name written by the preceding `METADATA_NAME` record.
    pub name: String,
    /// Raw metadata ids.
    pub ops: Vec<u32>,
}

/// Parsed AIR module (`air_module`, `airir.h:95-109`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Module {
    /// `MODULE_CODE_VERSION`.
    pub version: u32,
    /// Type table.
    pub types: Vec<Type>,
    /// Module-level values (globals, functions, then constants).
    pub values: Vec<Value>,
    /// Global variables.
    pub globals: Vec<Global>,
    /// Functions in module-record order.
    pub functions: Vec<Function>,
    /// Metadata entries.
    pub metadata: Vec<Metadata>,
    /// Named metadata nodes.
    pub named_metadata: Vec<NamedMetadata>,
}

impl Module {
    /// Parses raw or wrapped AIR bitcode (`air_read`, `airir.c:692-782`).
    pub fn parse(data: &[u8]) -> Result<Self, Error> {
        let root = crate::bitstream::parse(data)?;
        let module_block = root.find(BLOCK_MODULE).ok_or(Error::NoModuleBlock)?;

        let strings = root
            .find(BLOCK_STRTAB)
            .and_then(|block| block.records.first())
            .and_then(|record| record.blob);

        let type_block = module_block.find(BLOCK_TYPE).ok_or(Error::NoTypeTable)?;
        let mut types = Vec::new();
        read_types(&mut types, type_block)?;

        let mut values: Vec<Value> = Vec::new();
        let mut globals: Vec<Global> = Vec::new();
        let mut functions: Vec<Function> = Vec::new();
        let mut bodies: Vec<usize> = Vec::new();
        let mut version = 0u32;

        for record in &module_block.records {
            match record.code {
                MODULE_VERSION => {
                    if record.operands.is_empty() {
                        return Err(Error::ShortModuleVersion);
                    }
                    version = record.operands[0] as u32;
                    continue;
                }
                MODULE_GLOBALVAR | MODULE_FUNCTION => {}
                _ => continue,
            }
            if record.operands.len() < 5 {
                return Err(Error::ShortModuleRecord);
            }
            let strings = strings.ok_or(Error::OldBitcode)?;
            if version < 2 {
                return Err(Error::OldBitcode);
            }

            let name = record_name(strings, record);
            if record.code == MODULE_GLOBALVAR {
                let flags = record.operands[3] as u32;
                let mut global = Global {
                    name,
                    ty: 0,
                    value_type: 0,
                    addr_space: 0,
                    init: record.operands[4] as u32,
                    is_const: flags & 1 != 0,
                };
                if flags & 2 != 0 {
                    global.value_type = record.operands[2] as u32;
                    global.addr_space = flags >> 2;
                    global.ty = add_type_ptr(&mut types, global.value_type, global.addr_space)?;
                } else {
                    global.ty = record.operands[2] as u32;
                    let ty = types
                        .get(global.ty as usize)
                        .ok_or(Error::TypeIndexOutOfRange {
                            index: global.ty,
                            ntypes: types.len(),
                        })?;
                    global.value_type = ty.elem;
                    global.addr_space = ty.addr_space;
                }
                let mut value = Value::new(ValueKind::Global, global.ty);
                value.ival = globals.len() as u64;
                globals.push(global);
                values.push(value);
            } else {
                let mut ty = record.operands[2] as u32;
                let first = types.get(ty as usize).ok_or(Error::TypeIndexOutOfRange {
                    index: ty,
                    ntypes: types.len(),
                })?;
                if first.kind == TypeKind::Ptr {
                    ty = first.elem;
                }
                let is_proto = record.operands[4] != 0;
                let index = functions.len();
                functions.push(Function {
                    name,
                    ty,
                    is_proto,
                    value: values.len() as u32,
                    nargs: 0,
                    first_arg: 0,
                    nblocks: 0,
                    insts: Vec::new(),
                    values: Vec::new(),
                });
                if !is_proto {
                    bodies.push(index);
                }
                let ptr = add_type_ptr(&mut types, ty, 0)?;
                let mut value = Value::new(ValueKind::Function, ptr);
                value.ival = index as u64;
                values.push(value);
            }
        }

        if let Some(constants) = module_block.find(BLOCK_CONSTANTS) {
            read_constants(&mut values, constants)?;
        }

        let mut metadata = Vec::new();
        let mut named_metadata = Vec::new();
        for block in &module_block.blocks {
            if block.id == BLOCK_METADATA {
                read_metadata(&mut metadata, &mut named_metadata, block)?;
            }
        }

        let mut body = 0usize;
        for block in &module_block.blocks {
            if block.id != BLOCK_FUNCTION {
                continue;
            }
            let index = *bodies.get(body).ok_or(Error::MoreBodiesThanFunctions)?;
            read_function(&mut types, &values, &mut functions[index], block)?;
            body += 1;
        }

        Ok(Self {
            version,
            types,
            values,
            globals,
            functions,
            metadata,
            named_metadata,
        })
    }

    /// `air_named` (`airir.c:805-808`): first named metadata with `name`.
    #[must_use]
    pub fn named_metadata(&self, name: &str) -> Option<&NamedMetadata> {
        self.named_metadata.iter().find(|named| named.name == name)
    }

    /// `air_function_by_value` (`airir.c:810-813`).
    #[must_use]
    pub fn function_by_value(&self, value: u32) -> Option<&Function> {
        self.functions
            .iter()
            .find(|function| function.value == value)
    }

    /// `air_md_string` (`airir.c:815-817`).
    #[must_use]
    pub fn metadata_string(&self, id: i32) -> Option<&str> {
        match usize::try_from(id)
            .ok()
            .and_then(|id| self.metadata.get(id))
        {
            Some(Metadata::String(text)) => Some(text),
            _ => None,
        }
    }

    /// `air_md_int` (`airir.c:819-827`): a `VALUE` metadata entry whose
    /// module value is a `CINT`; a `CNULL` reads as zero.
    #[must_use]
    pub fn metadata_int(&self, id: i32) -> Option<i64> {
        let metadata = usize::try_from(id)
            .ok()
            .and_then(|id| self.metadata.get(id))?;
        let Metadata::Value { value, .. } = metadata else {
            return None;
        };
        match self.values.get(*value as usize)? {
            Value {
                kind: ValueKind::CNull,
                ..
            } => Some(0),
            Value {
                kind: ValueKind::CInt,
                ival,
                ..
            } => Some(*ival as i64),
            _ => None,
        }
    }
}

fn record_name(strings: &[u8], record: &Record<'_>) -> String {
    let start = record.operands[0] as u32 as usize;
    let len = record.operands[1] as u32 as usize;
    match start.checked_add(len) {
        Some(end) if end <= strings.len() => bytes_to_string(&strings[start..end]),
        _ => "?".to_string(),
    }
}

/// C string semantics: decode up to the first NUL, lossily.
fn bytes_to_string(bytes: &[u8]) -> String {
    let end = bytes
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

fn string_from_operands(operands: &[u64]) -> String {
    let bytes: Vec<u8> = operands.iter().map(|value| *value as u8).collect();
    bytes_to_string(&bytes)
}

fn push_type(types: &mut Vec<Type>, ty: Type) -> Result<(), Error> {
    if types.len() >= MAX_TYPES {
        return Err(Error::TooManyTypes { limit: MAX_TYPES });
    }
    types.push(ty);
    Ok(())
}

fn add_type(types: &mut Vec<Type>, ty: Type) -> Result<u32, Error> {
    let index = types.len() as u32;
    push_type(types, ty)?;
    Ok(index)
}

/// `air_type_ptr` (`airir.c:51-59`).
fn add_type_ptr(types: &mut Vec<Type>, elem: u32, addr_space: u32) -> Result<u32, Error> {
    if let Some(index) = types
        .iter()
        .position(|ty| ty.kind == TypeKind::Ptr && ty.elem == elem && ty.addr_space == addr_space)
    {
        return Ok(index as u32);
    }
    let ty = Type {
        kind: TypeKind::Ptr,
        elem,
        addr_space,
        ..Type::default()
    };
    add_type(types, ty)
}

/// `air_type_vec` (`airir.c:61-68`).
fn add_type_vec(types: &mut Vec<Type>, elem: u32, count: u32) -> Result<u32, Error> {
    if let Some(index) = types
        .iter()
        .position(|ty| ty.kind == TypeKind::Vec && ty.elem == elem && ty.count == count)
    {
        return Ok(index as u32);
    }
    let ty = Type {
        kind: TypeKind::Vec,
        elem,
        count,
        ..Type::default()
    };
    add_type(types, ty)
}

/// `air_type_int` (`airir.c:70-77`).
fn add_type_int(types: &mut Vec<Type>, bits: u32) -> Result<u32, Error> {
    if let Some(index) = types
        .iter()
        .position(|ty| ty.kind == TypeKind::Int && ty.bits == bits)
    {
        return Ok(index as u32);
    }
    let ty = Type {
        kind: TypeKind::Int,
        bits,
        ..Type::default()
    };
    add_type(types, ty)
}

fn type_at(types: &[Type], index: u32) -> Result<&Type, Error> {
    types.get(index as usize).ok_or(Error::TypeIndexOutOfRange {
        index,
        ntypes: types.len(),
    })
}

/// `read_types` (`airir.c:79-134`).
fn read_types(types: &mut Vec<Type>, block: &Block<'_>) -> Result<(), Error> {
    let mut pending_name: Option<String> = None;
    for record in &block.records {
        let mut ty = Type::default();
        let operands = &record.operands;
        match record.code {
            TYPE_NUMENTRY => continue,
            TYPE_STRUCT_NAME => {
                pending_name = Some(string_from_operands(operands));
                continue;
            }
            TYPE_VOID => ty.kind = TypeKind::Void,
            TYPE_HALF => {
                ty.kind = TypeKind::Float;
                ty.bits = 16;
            }
            TYPE_BFLOAT => {
                ty.kind = TypeKind::Other;
                ty.bits = 16;
            }
            TYPE_FLOAT => {
                ty.kind = TypeKind::Float;
                ty.bits = 32;
            }
            TYPE_DOUBLE => {
                ty.kind = TypeKind::Float;
                ty.bits = 64;
            }
            TYPE_LABEL => ty.kind = TypeKind::Label,
            TYPE_METADATA => ty.kind = TypeKind::Metadata,
            TYPE_OPAQUE => {
                ty.kind = TypeKind::Opaque;
                ty.name = pending_name.take();
            }
            TYPE_INTEGER => {
                let bits = operands.first().ok_or(Error::ShortIntegerType)?;
                ty.kind = TypeKind::Int;
                ty.bits = *bits as u32;
            }
            TYPE_POINTER => {
                let elem = operands.first().ok_or(Error::ShortPointerType)?;
                ty.kind = TypeKind::Ptr;
                ty.elem = *elem as u32;
                ty.addr_space = operands.get(1).map_or(0, |value| *value as u32);
            }
            TYPE_OPAQUE_POINTER => {
                ty.kind = TypeKind::Ptr;
                ty.elem = NO_TYPE;
                ty.addr_space = operands.first().map_or(0, |value| *value as u32);
            }
            TYPE_ARRAY | TYPE_VECTOR => {
                if operands.len() < 2 {
                    return Err(Error::ShortArrayVectorType { code: record.code });
                }
                ty.kind = if record.code == TYPE_ARRAY {
                    TypeKind::Array
                } else {
                    TypeKind::Vec
                };
                ty.count = operands[0] as u32;
                ty.elem = operands[1] as u32;
            }
            TYPE_STRUCT_ANON | TYPE_STRUCT_NAMED => {
                ty.kind = TypeKind::Struct;
                ty.packed = operands.first().is_some_and(|value| *value != 0);
                let count = operands.len().saturating_sub(1);
                ty.count = count as u32;
                ty.members = operands[1..].iter().map(|value| *value as u32).collect();
                if record.code == TYPE_STRUCT_NAMED {
                    ty.name = pending_name.take();
                }
            }
            TYPE_FUNCTION => {
                if operands.len() < 2 {
                    return Err(Error::ShortFunctionType);
                }
                ty.kind = TypeKind::Func;
                ty.vararg = operands[0] != 0;
                ty.elem = operands[1] as u32;
                let count = operands.len() - 2;
                ty.count = count as u32;
                ty.members = operands[2..].iter().map(|value| *value as u32).collect();
            }
            code => return Err(Error::UnsupportedTypeRecord { code }),
        }
        push_type(types, ty)?;
    }
    Ok(())
}

/// `sext_vbr` (`airir.c:145`).
fn sext_vbr(value: u64) -> i64 {
    if value & 1 != 0 {
        -((value >> 1) as i64)
    } else {
        (value >> 1) as i64
    }
}

/// `read_constants` (`airir.c:148-213`).
fn read_constants(values: &mut Vec<Value>, block: &Block<'_>) -> Result<(), Error> {
    let mut ty = 0u32;
    for record in &block.records {
        let operands = &record.operands;
        let mut value = Value::new(ValueKind::Bad, ty);
        match record.code {
            CONST_SETTYPE => {
                ty = *operands.first().ok_or(Error::ShortSetType)? as u32;
                continue;
            }
            CONST_NULL => value.kind = ValueKind::CNull,
            CONST_UNDEF | CONST_POISON => value.kind = ValueKind::CUndef,
            CONST_INTEGER | CONST_WIDE_INTEGER => {
                let raw = operands.first().ok_or(if record.code == CONST_INTEGER {
                    Error::ShortIntegerConstant
                } else {
                    Error::ShortWideIntegerConstant
                })?;
                value.kind = ValueKind::CInt;
                value.ival = sext_vbr(*raw) as u64;
            }
            CONST_FLOAT => {
                let raw = operands.first().ok_or(Error::ShortFloatConstant)?;
                value.kind = ValueKind::CFloat;
                value.ival = *raw;
            }
            CONST_AGGREGATE => {
                value.kind = ValueKind::CAggregate;
                value.elts = operands.iter().map(|operand| *operand as u32).collect();
            }
            CONST_STRING | CONST_CSTRING | CONST_DATA => {
                value.kind = ValueKind::CData;
                value.data = operands.clone();
                if record.code == CONST_CSTRING {
                    value.data.push(0);
                }
            }
            CONST_CE_CAST => {
                if operands.len() < 3 {
                    return Err(Error::ShortCeCast);
                }
                value.kind = ValueKind::CExpr;
                value.sub = 1;
                value.sub2 = operands[0] as u32;
                value.elts = alloc::vec![operands[2] as u32];
            }
            CONST_CE_BINOP => {
                if operands.len() < 3 {
                    return Err(Error::ShortCeBinop);
                }
                value.kind = ValueKind::CExpr;
                value.sub = 2;
                value.sub2 = operands[0] as u32;
                value.elts = alloc::vec![operands[1] as u32, operands[2] as u32];
            }
            CONST_CE_GEP | CONST_CE_INBOUNDS_GEP => {
                let skip = operands.len() & 1;
                value.kind = ValueKind::CExpr;
                value.sub = 3;
                value.sub2 = if skip != 0 {
                    operands[0] as u32
                } else {
                    NO_TYPE
                };
                let count = (operands.len() - skip) / 2;
                value.elts = (0..count)
                    .map(|index| operands[skip + index * 2 + 1] as u32)
                    .collect();
            }
            code => {
                value.kind = ValueKind::Bad;
                value.sub = code;
            }
        }
        values.push(value);
    }
    Ok(())
}

fn push_metadata(metadata: &mut Vec<Metadata>, entry: Metadata) -> Result<(), Error> {
    if metadata.len() >= MAX_METADATA {
        return Err(Error::TooManyMetadata {
            limit: MAX_METADATA,
        });
    }
    metadata.push(entry);
    Ok(())
}

struct BlobBits<'a> {
    blob: &'a [u8],
    bits: usize,
    pos: usize,
}

impl BlobBits<'_> {
    fn read(&mut self, count: u32) -> Result<u64, Error> {
        let mut value = 0u64;
        for bit in 0..count {
            if self.pos >= self.bits {
                return Err(Error::MetadataStringLengthOutOfRange {
                    bit: self.pos,
                    bits: self.bits,
                });
            }
            let byte = self.blob[self.pos >> 3];
            value |= u64::from((byte >> (self.pos & 7)) & 1) << bit;
            self.pos += 1;
        }
        Ok(value)
    }
}

/// `MD_STRINGS`: VBR6 length prefixes (LSB-first, 5 payload bits per 6-bit
/// chunk) followed by the characters (`airir.c:629-657`).
fn read_metadata_strings(
    metadata: &mut Vec<Metadata>,
    record: &Record<'_>,
    count: u64,
    offset: u64,
) -> Result<(), Error> {
    let blob = record.blob.unwrap_or(&[]);
    let offset = usize::try_from(offset).map_err(|_| Error::BadMetadataStrings {
        count,
        offset,
        blob_len: blob.len(),
        has_blob: record.blob.is_some(),
    })?;
    if offset > blob.len() {
        return Err(Error::BadMetadataStrings {
            count,
            offset: offset as u64,
            blob_len: blob.len(),
            has_blob: record.blob.is_some(),
        });
    }

    let mut bits = BlobBits {
        blob,
        bits: blob.len() * 8,
        pos: 0,
    };
    let mut position = offset;
    for _ in 0..count {
        let mut len = 0u64;
        let mut shift = 0u32;
        loop {
            if shift >= 64 {
                return Err(Error::MetadataStringLengthOverflow);
            }
            let chunk = bits.read(6)?;
            len |= (chunk & 31) << shift;
            if chunk & 32 == 0 {
                break;
            }
            shift += 5;
        }
        if len > (blob.len() - position) as u64 {
            return Err(Error::MetadataStringOutOfRange {
                offset: position,
                len,
                blob_len: blob.len(),
            });
        }
        let end = position + len as usize;
        push_metadata(
            metadata,
            Metadata::String(bytes_to_string(&blob[position..end])),
        )?;
        position = end;
    }
    Ok(())
}

/// `read_metadata` (`airir.c:623-690`).
fn read_metadata(
    metadata: &mut Vec<Metadata>,
    named_metadata: &mut Vec<NamedMetadata>,
    block: &Block<'_>,
) -> Result<(), Error> {
    let mut name: Option<String> = None;
    for record in &block.records {
        let operands = &record.operands;
        match record.code {
            MD_STRINGS => {
                if operands.len() < 2 {
                    return Err(Error::ShortMetadataStrings);
                }
                let count = operands[0] as u32 as u64;
                let offset = operands[1] as u32 as u64;
                if record.blob.is_none()
                    || offset > record.blob.map_or(0, <[u8]>::len) as u64
                    || count > MAX_METADATA_STRINGS
                {
                    return Err(Error::BadMetadataStrings {
                        count,
                        offset,
                        blob_len: record.blob.map_or(0, <[u8]>::len),
                        has_blob: record.blob.is_some(),
                    });
                }
                read_metadata_strings(metadata, record, count, offset)?;
            }
            MD_STRING_OLD => {
                push_metadata(metadata, Metadata::String(string_from_operands(operands)))?;
            }
            MD_VALUE => {
                if operands.len() < 2 {
                    return Err(Error::ShortMetadataValue);
                }
                push_metadata(
                    metadata,
                    Metadata::Value {
                        ty: operands[0] as u32,
                        value: operands[1] as u32,
                    },
                )?;
            }
            MD_NODE | MD_DISTINCT_NODE => {
                let node = operands
                    .iter()
                    .map(|operand| (*operand as u32 as i32).wrapping_sub(1))
                    .collect();
                push_metadata(metadata, Metadata::Node(node))?;
            }
            MD_NAME => {
                name = Some(string_from_operands(operands));
            }
            MD_NAMED_NODE => {
                named_metadata.push(NamedMetadata {
                    name: name.take().unwrap_or_default(),
                    ops: operands.iter().map(|operand| *operand as u32).collect(),
                });
            }
            MD_KIND | MD_ATTACHMENT | MD_GLOBAL_DECL_ATTACHMENT | MD_INDEX_OFFSET | MD_INDEX => {}
            _ => push_metadata(metadata, Metadata::Other)?,
        }
    }
    Ok(())
}

/// Operand reader for one instruction record (`fnrd`, `airir.c:216-227`).
struct FnReader<'a> {
    operands: &'a [u64],
    index: usize,
    bad: bool,
}

impl<'a> FnReader<'a> {
    fn new(record: &'a Record<'_>) -> Self {
        Self {
            operands: &record.operands,
            index: 0,
            bad: false,
        }
    }

    fn next(&mut self) -> u64 {
        if self.index >= self.operands.len() {
            self.bad = true;
            return 0;
        }
        let value = self.operands[self.index];
        self.index += 1;
        value
    }

    /// `get_vt` (`airir.c:248-257`): relative value plus its type.
    fn get_vt(&mut self, values: &mut Vec<Value>, inst_num: u32) -> Result<(u32, u32), Error> {
        let relative = self.next() as u32;
        let id = inst_num.wrapping_sub(relative);
        if id >= inst_num {
            let ty = self.next() as u32;
            ensure_value(values, id, ty)?;
            Ok((id, ty))
        } else {
            Ok((
                id,
                values.get(id as usize).map_or(NO_TYPE, |value| value.ty),
            ))
        }
    }

    /// `get_v` (`airir.c:259-263`).
    fn get_v(&mut self, values: &mut Vec<Value>, inst_num: u32, ty: u32) -> Result<u32, Error> {
        let id = inst_num.wrapping_sub(self.next() as u32);
        if id >= inst_num {
            ensure_value(values, id, ty)?;
        }
        Ok(id)
    }
}

/// `ensure_value` (`airir.c:229-242`). Forward references become `Bad`
/// placeholders with their type patched in.
fn ensure_value(values: &mut Vec<Value>, id: u32, ty: u32) -> Result<(), Error> {
    if id >= MAX_FUNCTION_VALUES {
        return Err(Error::ValueIndexTooLarge {
            id,
            limit: MAX_FUNCTION_VALUES,
        });
    }
    if let Some(value) = values.get_mut(id as usize) {
        if value.kind == ValueKind::Bad && ty != NO_TYPE {
            value.ty = ty;
        }
        return Ok(());
    }
    while values.len() <= id as usize {
        values.push(Value::bad());
    }
    values[id as usize].ty = ty;
    Ok(())
}

/// `gep_result` (`airir.c:283-306`).
fn gep_result(
    types: &mut Vec<Type>,
    source_type: u32,
    pointer_type: u32,
    indices: &[u32],
    values: &[Value],
) -> Result<u32, Error> {
    let addr_space = match types.get(pointer_type as usize) {
        Some(ty) if ty.kind == TypeKind::Ptr => ty.addr_space,
        _ => 0,
    };
    let mut ty = source_type;
    for index in indices.iter().skip(2) {
        if ty as usize >= types.len() {
            break;
        }
        let current = &types[ty as usize];
        if current.kind == TypeKind::Struct {
            let Some(value) = values.get(*index as usize) else {
                ty = NO_TYPE;
                break;
            };
            let member = value.ival as u32;
            ty = current
                .members
                .get(member as usize)
                .copied()
                .unwrap_or(NO_TYPE);
        } else {
            ty = current.elem;
        }
    }
    add_type_ptr(
        types,
        if (ty as usize) < types.len() {
            ty
        } else {
            NO_TYPE
        },
        addr_space,
    )
}

/// C's `minOps` table (`airir.c:345-358`).
fn minimum_operands(code: u32) -> usize {
    match code {
        FUNC_BINOP | FUNC_UNOP | FUNC_FREEZE | FUNC_CAST | FUNC_VSELECT | FUNC_EXTRACTELT
        | FUNC_INSERTELT | FUNC_SHUFFLEVEC | FUNC_CMP2 | FUNC_STORE | FUNC_EXTRACTVAL
        | FUNC_ATOMICRMW | FUNC_ATOMICRMW_OLD | FUNC_CMPXCHG => 1,
        FUNC_RET => 0,
        FUNC_DECLAREBLOCKS | FUNC_BR | FUNC_SWITCH | FUNC_PHI | FUNC_FENCE => 1,
        FUNC_ALLOCA | FUNC_LOAD => 4,
        FUNC_CALL => 3,
        FUNC_GEP => 2,
        _ => 0,
    }
}

/// `read_function` (`airir.c:308-611`).
// Some cases `continue` before assigning `inst`; keeping the declaration above
// the match mirrors the C switch and keeps one `inst` per record.
#[allow(clippy::needless_late_init)]
fn read_function(
    types: &mut Vec<Type>,
    module_values: &[Value],
    function: &mut Function,
    block: &Block<'_>,
) -> Result<(), Error> {
    let function_type = types
        .get(function.ty as usize)
        .ok_or(Error::FunctionTypeOutOfRange {
            ty: function.ty,
            ntypes: types.len(),
        })?
        .clone();
    if function_type.kind != TypeKind::Func {
        return Err(Error::FunctionTypeNotFunction { ty: function.ty });
    }
    if function_type.count as usize > MAX_FUNCTION_PARAMS {
        return Err(Error::FunctionTooManyParameters {
            count: function_type.count as usize,
            limit: MAX_FUNCTION_PARAMS,
        });
    }

    function.values = module_values.to_vec();
    function.first_arg = function.values.len() as u32;
    function.nargs = function_type.count;
    for index in 0..function_type.count {
        let ty = function_type
            .members
            .get(index as usize)
            .copied()
            .unwrap_or(NO_TYPE);
        let mut value = Value::new(ValueKind::Arg, ty);
        value.ival = u64::from(index);
        function.values.push(value);
    }

    let mut inst_num = function.values.len() as u32;
    let mut bb = 0u32;

    for order in &block.order {
        match *order {
            Order::Block(index) => {
                let Some(sub) = block.blocks.get(index) else {
                    continue;
                };
                if sub.id == BLOCK_CONSTANTS {
                    read_constants(&mut function.values, sub)?;
                    inst_num = function.values.len() as u32;
                }
            }
            Order::Record(index) => {
                let Some(record) = block.records.get(index) else {
                    continue;
                };
                let code = record.code;
                let minimum = minimum_operands(code);
                if record.operands.len() < minimum {
                    return Err(Error::ShortInstructionRecord {
                        function: function.name.clone(),
                        code,
                        min_ops: minimum,
                        nops: record.operands.len(),
                    });
                }
                let mut reader = FnReader::new(record);
                let inst: Option<Inst>;

                match code {
                    FUNC_DECLAREBLOCKS => {
                        function.nblocks = reader.next() as u32;
                        continue;
                    }
                    FUNC_BINOP => {
                        let (v0, t0) = reader.get_vt(&mut function.values, inst_num)?;
                        let v1 = reader.get_v(&mut function.values, inst_num, t0)?;
                        let mut new = Inst::new(InstOp::BinOp, bb);
                        new.sub = reader.next() as u32;
                        if reader.index < record.operands.len() {
                            new.flags = reader.next() as u32;
                        }
                        new.ty = t0;
                        new.ops = alloc::vec![v0, v1];
                        inst = Some(new);
                    }
                    FUNC_UNOP => {
                        let (v0, t0) = reader.get_vt(&mut function.values, inst_num)?;
                        let mut new = Inst::new(InstOp::UnOp, bb);
                        new.sub = reader.next() as u32;
                        new.ty = t0;
                        new.ops = alloc::vec![v0];
                        inst = Some(new);
                    }
                    FUNC_FREEZE => {
                        let (v0, t0) = reader.get_vt(&mut function.values, inst_num)?;
                        let mut new = Inst::new(InstOp::Freeze, bb);
                        new.ty = t0;
                        new.ops = alloc::vec![v0];
                        inst = Some(new);
                    }
                    FUNC_CAST => {
                        let (v0, _) = reader.get_vt(&mut function.values, inst_num)?;
                        let mut new = Inst::new(InstOp::Cast, bb);
                        new.ty = reader.next() as u32;
                        new.sub = reader.next() as u32;
                        new.ops = alloc::vec![v0];
                        inst = Some(new);
                    }
                    FUNC_GEP => {
                        let mut new = Inst::new(InstOp::Gep, bb);
                        new.flags = reader.next() as u32;
                        let source = reader.next() as u32;
                        let mut indices: Vec<u32> = Vec::new();
                        while reader.index < record.operands.len()
                            && indices.len() < MAX_GEP_INDICES
                        {
                            indices.push(reader.get_vt(&mut function.values, inst_num)?.0);
                        }
                        if indices.is_empty() {
                            return Err(Error::GepWithoutIndices {
                                function: function.name.clone(),
                            });
                        }
                        let first_type = function
                            .values
                            .get(indices[0] as usize)
                            .map_or(NO_TYPE, |value| value.ty);
                        new.ty = gep_result(types, source, first_type, &indices, &function.values)?;
                        new.ops = indices;
                        new.callee_type = source;
                        inst = Some(new);
                    }
                    FUNC_VSELECT => {
                        let (v1, t0) = reader.get_vt(&mut function.values, inst_num)?;
                        let v2 = reader.get_v(&mut function.values, inst_num, t0)?;
                        let (v0, _) = reader.get_vt(&mut function.values, inst_num)?;
                        let mut new = Inst::new(InstOp::Select, bb);
                        new.ty = t0;
                        new.ops = alloc::vec![v0, v1, v2];
                        inst = Some(new);
                    }
                    FUNC_EXTRACTELT => {
                        let (v0, t0) = reader.get_vt(&mut function.values, inst_num)?;
                        let (v1, _) = reader.get_vt(&mut function.values, inst_num)?;
                        let mut new = Inst::new(InstOp::ExtractElt, bb);
                        new.ty = type_at(types, t0)?.elem;
                        new.ops = alloc::vec![v0, v1];
                        inst = Some(new);
                    }
                    FUNC_INSERTELT => {
                        let (v0, t0) = reader.get_vt(&mut function.values, inst_num)?;
                        let element = type_at(types, t0)?.elem;
                        let v1 = reader.get_v(&mut function.values, inst_num, element)?;
                        let (v2, _) = reader.get_vt(&mut function.values, inst_num)?;
                        let mut new = Inst::new(InstOp::InsertElt, bb);
                        new.ty = t0;
                        new.ops = alloc::vec![v0, v1, v2];
                        inst = Some(new);
                    }
                    FUNC_SHUFFLEVEC => {
                        let (v0, t0) = reader.get_vt(&mut function.values, inst_num)?;
                        let v1 = reader.get_v(&mut function.values, inst_num, t0)?;
                        let (v2, t1) = reader.get_vt(&mut function.values, inst_num)?;
                        let element = type_at(types, t0)?.elem;
                        let count = type_at(types, t1)?.count;
                        let mut new = Inst::new(InstOp::Shuffle, bb);
                        new.ty = add_type_vec(types, element, count)?;
                        new.ops = alloc::vec![v0, v1, v2];
                        inst = Some(new);
                    }
                    FUNC_CMP2 => {
                        let (v0, t0) = reader.get_vt(&mut function.values, inst_num)?;
                        let v1 = reader.get_v(&mut function.values, inst_num, t0)?;
                        let mut new = Inst::new(InstOp::Cmp, bb);
                        new.sub = reader.next() as u32;
                        if reader.index < record.operands.len() {
                            new.flags = reader.next() as u32;
                        }
                        let (is_vector, count) = {
                            let ty = type_at(types, t0)?;
                            (ty.kind == TypeKind::Vec, ty.count)
                        };
                        let int1 = add_type_int(types, 1)?;
                        new.ty = if is_vector {
                            add_type_vec(types, int1, count)?
                        } else {
                            int1
                        };
                        new.ops = alloc::vec![v0, v1];
                        inst = Some(new);
                    }
                    FUNC_RET => {
                        let mut new = Inst::new(InstOp::Ret, bb);
                        if !record.operands.is_empty() {
                            let (v0, _) = reader.get_vt(&mut function.values, inst_num)?;
                            new.ops = alloc::vec![v0];
                        }
                        bb += 1;
                        inst = Some(new);
                    }
                    FUNC_BR => {
                        let mut new = Inst::new(InstOp::Br, bb);
                        if record.operands.len() == 1 {
                            new.blocks = alloc::vec![record.operands[0] as u32];
                        } else {
                            new.blocks =
                                alloc::vec![record.operands[0] as u32, record.operands[1] as u32];
                            reader.index = 2;
                            let int1 = add_type_int(types, 1)?;
                            let v0 = reader.get_v(&mut function.values, inst_num, int1)?;
                            new.ops = alloc::vec![v0];
                        }
                        bb += 1;
                        inst = Some(new);
                    }
                    FUNC_SWITCH => {
                        if record.operands.len() < 3 {
                            return Err(Error::SwitchTooFewOperands {
                                function: function.name.clone(),
                                nops: record.operands.len(),
                            });
                        }
                        let mut new = Inst::new(InstOp::Switch, bb);
                        let ty = reader.next() as u32;
                        let v0 = reader.get_v(&mut function.values, inst_num, ty)?;
                        let cases = (record.operands.len() - 3) / 2;
                        new.blocks.push(reader.next() as u32);
                        new.ops.push(v0);
                        for _ in 0..cases {
                            new.ops.push(reader.next() as u32);
                            new.blocks.push(reader.next() as u32);
                        }
                        bb += 1;
                        inst = Some(new);
                    }
                    FUNC_UNREACHABLE => {
                        bb += 1;
                        inst = Some(Inst::new(InstOp::Unreachable, bb - 1));
                    }
                    FUNC_PHI => {
                        let mut new = Inst::new(InstOp::Phi, bb);
                        new.ty = reader.next() as u32;
                        let incoming = (record.operands.len() - 1) / 2;
                        for _ in 0..incoming {
                            let relative = sext_vbr(reader.next());
                            let id = (i64::from(inst_num) - relative) as u32;
                            if id >= inst_num {
                                ensure_value(&mut function.values, id, new.ty)?;
                            }
                            new.ops.push(id);
                            new.blocks.push(reader.next() as u32);
                        }
                        inst = Some(new);
                    }
                    FUNC_ALLOCA => {
                        let allocated = reader.next() as u32;
                        reader.next();
                        let size = reader.next() as u32;
                        let align = reader.next() as u32;
                        let mut new = Inst::new(InstOp::Alloca, bb);
                        new.align = align;
                        new.callee_type = allocated;
                        new.ty = add_type_ptr(types, allocated, 0)?;
                        new.ops = alloc::vec![size];
                        inst = Some(new);
                    }
                    FUNC_LOAD => {
                        let (v0, _) = reader.get_vt(&mut function.values, inst_num)?;
                        let mut new = Inst::new(InstOp::Load, bb);
                        new.ty = reader.next() as u32;
                        new.align = reader.next() as u32;
                        new.flags = reader.next() as u32;
                        new.ops = alloc::vec![v0];
                        inst = Some(new);
                    }
                    FUNC_STORE => {
                        let (v0, _) = reader.get_vt(&mut function.values, inst_num)?;
                        let (v1, _) = reader.get_vt(&mut function.values, inst_num)?;
                        let mut new = Inst::new(InstOp::Store, bb);
                        new.align = reader.next() as u32;
                        new.flags = reader.next() as u32;
                        new.ops = alloc::vec![v0, v1];
                        inst = Some(new);
                    }
                    FUNC_EXTRACTVAL | FUNC_INSERTVAL => {
                        let insert = code == FUNC_INSERTVAL;
                        let (v0, t0) = reader.get_vt(&mut function.values, inst_num)?;
                        let v1 = if insert {
                            reader.get_vt(&mut function.values, inst_num)?.0
                        } else {
                            // Only read for INSERTVAL; EXTRACTVAL has no value
                            // operand, so the slot is unused.
                            0
                        };
                        if reader.bad {
                            return Err(Error::TruncatedInstructionRecord {
                                function: function.name.clone(),
                                code,
                            });
                        }
                        let count = record.operands.len() - reader.index;
                        let mut indices = Vec::with_capacity(count);
                        let mut ty = t0;
                        for _ in 0..count {
                            let member = reader.next() as u32;
                            indices.push(member);
                            let current = type_at(types, ty)?;
                            ty = if current.kind == TypeKind::Struct {
                                current.members.get(member as usize).copied().ok_or(
                                    Error::StructMemberOutOfRange {
                                        ty,
                                        member,
                                        count: current.members.len(),
                                    },
                                )?
                            } else {
                                current.elem
                            };
                        }
                        let mut new = Inst::new(
                            if insert {
                                InstOp::InsertVal
                            } else {
                                InstOp::ExtractVal
                            },
                            bb,
                        );
                        new.ty = if insert { t0 } else { ty };
                        new.idx = indices;
                        new.ops = if insert {
                            alloc::vec![v0, v1]
                        } else {
                            alloc::vec![v0]
                        };
                        inst = Some(new);
                    }
                    FUNC_CALL => {
                        reader.next(); // parameter attributes
                        let cc = reader.next() as u32;
                        if cc & (1 << 17) != 0 {
                            reader.next(); // fast-math flags
                        }
                        let mut function_ty = NO_TYPE;
                        if cc & (1 << 15) != 0 {
                            function_ty = reader.next() as u32;
                        }
                        let (callee, callee_ty) = reader.get_vt(&mut function.values, inst_num)?;
                        if function_ty == NO_TYPE {
                            function_ty = type_at(types, callee_ty)?.elem;
                        }
                        let (return_type, parameters, members) = {
                            let ty = type_at(types, function_ty)?;
                            (ty.elem, ty.count as usize, ty.members.clone())
                        };
                        let mut operands = vec![callee];
                        let mut count = 0usize;
                        while count < parameters && count < MAX_CALL_OPERANDS {
                            let ty = members.get(count).copied().unwrap_or(NO_TYPE);
                            operands.push(reader.get_v(&mut function.values, inst_num, ty)?);
                            count += 1;
                        }
                        while reader.index < record.operands.len() && count < MAX_CALL_OPERANDS {
                            operands.push(reader.get_vt(&mut function.values, inst_num)?.0);
                            count += 1;
                        }
                        let mut new = Inst::new(InstOp::Call, bb);
                        new.callee_type = function_ty;
                        new.ty = return_type;
                        new.ops = operands;
                        inst = Some(new);
                    }
                    FUNC_ATOMICRMW | FUNC_ATOMICRMW_OLD => {
                        let (v0, _) = reader.get_vt(&mut function.values, inst_num)?;
                        let (v1, value_ty) = if code == FUNC_ATOMICRMW {
                            reader.get_vt(&mut function.values, inst_num)?
                        } else {
                            let pointer_ty = function
                                .values
                                .get(v0 as usize)
                                .map_or(NO_TYPE, |value| value.ty);
                            let element = type_at(types, pointer_ty)?.elem;
                            (
                                reader.get_v(&mut function.values, inst_num, element)?,
                                element,
                            )
                        };
                        let mut new = Inst::new(InstOp::AtomicRmw, bb);
                        new.sub = reader.next() as u32;
                        new.ty = value_ty;
                        new.ops = alloc::vec![v0, v1];
                        inst = Some(new);
                    }
                    FUNC_CMPXCHG => {
                        let (v0, _) = reader.get_vt(&mut function.values, inst_num)?;
                        let (v1, t1) = reader.get_vt(&mut function.values, inst_num)?;
                        let v2 = reader.get_v(&mut function.values, inst_num, t1)?;
                        let mut new = Inst::new(InstOp::CmpXchg, bb);
                        new.ty = t1;
                        new.ops = alloc::vec![v0, v1, v2];
                        inst = Some(new);
                    }
                    FUNC_FENCE => {
                        let mut new = Inst::new(InstOp::Fence, bb);
                        new.flags = record.operands[0] as u32;
                        function.insts.push(new);
                        continue;
                    }
                    FUNC_DEBUG_LOC | FUNC_DEBUG_LOC_AGAIN => continue,
                    code => {
                        return Err(Error::UnsupportedInstructionRecord {
                            function: function.name.clone(),
                            code,
                        });
                    }
                }

                if reader.bad {
                    return Err(Error::TruncatedInstructionRecord {
                        function: function.name.clone(),
                        code,
                    });
                }

                if let Some(mut new) = inst {
                    if new.ty != NO_TYPE {
                        let kind = type_at(types, new.ty)?.kind;
                        if kind != TypeKind::Void {
                            let id = inst_num;
                            let inst_index = function.insts.len() as u32;
                            if let Some(value) = function.values.get_mut(id as usize) {
                                value.kind = ValueKind::Inst;
                                value.ty = new.ty;
                                value.inst = inst_index;
                            } else {
                                let mut value = Value::new(ValueKind::Inst, new.ty);
                                value.inst = inst_index;
                                function.values.push(value);
                            }
                            new.value = id;
                            inst_num += 1;
                        }
                    }
                    function.insts.push(new);
                }
            }
        }
    }
    Ok(())
}

/// Convenience for tests and consumers: the function names in module order.
impl Module {
    /// Function names in module-record order.
    pub fn function_names(&self) -> impl Iterator<Item = &str> {
        self.functions.iter().map(|function| function.name.as_str())
    }
}
