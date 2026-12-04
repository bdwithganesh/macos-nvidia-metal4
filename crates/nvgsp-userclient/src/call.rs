//! What userspace actually supplied, expressed as plain data.
//!
//! `IOExternalMethodArguments` is an IOKit struct; this module keeps only the
//! fields the user client reads, with the same meanings:
//!
//! * `scalars_in` / `scalar_out_count` mirror `scalarInputCount` and
//!   `scalarOutputCount` (`kIOExternalMethodScalarInputCountMax` is 16; longer
//!   input is rejected by IOKit long before the dispatcher, so the fixed
//!   capacity here is not a new restriction).
//! * `struct_in` mirrors `structureInput`, `structureInputSize` and
//!   `structureInputDescriptor`; the effective length is the descriptor length
//!   when a descriptor is present, exactly like
//!   `md ? md->getLength() : arguments->structureInputSize`.
//! * `struct_out` mirrors `structureOutput` / `structureOutputSize`.
//!
//! The presence bits are separate from the lengths on purpose: the kernel can
//! hand the handler a non-zero size with a null pointer, and the client rejects
//! that case explicitly (`!arguments->structureInput`).

/// `kIOExternalMethodScalarInputCountMax`.
pub const MAX_SCALARS: usize = 16;

/// Up to [`MAX_SCALARS`] 64-bit scalar inputs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Scalars {
    values: [u64; MAX_SCALARS],
    len: u32,
}

impl Scalars {
    /// No scalars.
    pub const fn empty() -> Self {
        Scalars {
            values: [0; MAX_SCALARS],
            len: 0,
        }
    }

    /// Copy up to [`MAX_SCALARS`] values.
    pub fn from_slice(values: &[u64]) -> Result<Self, CallError> {
        if values.len() > MAX_SCALARS {
            return Err(CallError::TooManyScalars(values.len()));
        }
        let mut out = Scalars::empty();
        out.values[..values.len()].copy_from_slice(values);
        out.len = values.len() as u32;
        Ok(out)
    }

    /// Number of supplied scalars.
    pub const fn len(&self) -> u32 {
        self.len
    }

    /// `true` when no scalar was supplied.
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Value at `index`, or `None` past the end.
    pub fn get(&self, index: u32) -> Option<u64> {
        if index < self.len {
            Some(self.values[index as usize])
        } else {
            None
        }
    }

    /// Value at `index` truncated to `u32`, matching the source's
    /// `static_cast<UInt32>(arguments->scalarInput[i])`.
    pub fn get_u32(&self, index: u32) -> Option<u32> {
        self.get(index).map(|value| value as u32)
    }

    /// All supplied values.
    pub fn as_slice(&self) -> &[u64] {
        &self.values[..self.len as usize]
    }
}

/// `structureInput` / `structureInputSize` / `structureInputDescriptor`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct StructInput {
    len: u64,
    present: bool,
    descriptor: bool,
}

impl StructInput {
    /// No structure input at all.
    pub const fn absent() -> Self {
        StructInput {
            len: 0,
            present: false,
            descriptor: false,
        }
    }

    /// Inline `structureInput` pointer with `len` declared bytes.
    pub const fn inline(len: u32) -> Self {
        StructInput {
            len: len as u64,
            present: true,
            descriptor: false,
        }
    }

    /// A declared size with a null `structureInput` (the source's
    /// `!arguments->structureInput` rejection path).
    pub const fn inline_without_pointer(len: u32) -> Self {
        StructInput {
            len: len as u64,
            present: false,
            descriptor: false,
        }
    }

    /// `structureInputDescriptor`; the effective length is its `getLength()`.
    pub const fn descriptor(len: u64) -> Self {
        StructInput {
            len,
            present: true,
            descriptor: true,
        }
    }

    /// Effective byte length the handlers validate.
    pub const fn len(self) -> u64 {
        self.len
    }

    /// `true` when the handler sees zero bytes.
    pub const fn is_empty(self) -> bool {
        self.len == 0
    }

    /// Whether the kernel gave the handler a readable buffer.
    pub const fn present(self) -> bool {
        self.present
    }

    /// Whether an inline `structureInput` pointer is present.
    ///
    /// Only `submit`, `nativeCompute615` and `nativeClientDispatch615` consult
    /// `structureInputDescriptor`; every other handler reads
    /// `arguments->structureInput` directly and must reject a descriptor-only
    /// call (`!arguments->structureInput`).
    pub const fn inline_present(self) -> bool {
        self.present && !self.descriptor
    }

    /// Whether the bytes come from an `IOMemoryDescriptor`.
    pub const fn via_descriptor(self) -> bool {
        self.descriptor
    }
}

/// `structureOutput` / `structureOutputSize`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct StructOutput {
    len: u32,
    present: bool,
}

impl StructOutput {
    /// No structure output at all.
    pub const fn absent() -> Self {
        StructOutput {
            len: 0,
            present: false,
        }
    }

    /// A writable output buffer of `len` bytes.
    pub const fn sized(len: u32) -> Self {
        StructOutput { len, present: true }
    }

    /// A declared size with a null `structureOutput`.
    pub const fn without_pointer(len: u32) -> Self {
        StructOutput {
            len,
            present: false,
        }
    }

    /// Declared/output byte length.
    pub const fn len(self) -> u32 {
        self.len
    }

    /// `true` when the declared output length is zero.
    pub const fn is_empty(self) -> bool {
        self.len == 0
    }

    /// Whether the kernel gave the handler a writable buffer.
    pub const fn present(self) -> bool {
        self.present
    }
}

/// One `externalMethod` invocation as userspace shaped it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Call {
    /// Requested selector.
    pub selector: u32,
    /// Scalar inputs.
    pub scalars_in: Scalars,
    /// `scalarOutputCount`.
    pub scalar_out_count: u32,
    /// `scalarOutput != NULL`.
    pub scalar_out_present: bool,
    /// Structure input.
    pub struct_in: StructInput,
    /// Structure output.
    pub struct_out: StructOutput,
    /// First eight bytes of an inline structure input, when the caller has
    /// them. `nativeDiag615` reads its `{u32 op, u32 flags}` header from here.
    pub struct_in_head: Option<[u8; 8]>,
}

impl Call {
    /// A call with no arguments at all.
    pub const fn new(selector: u32) -> Self {
        Call {
            selector,
            scalars_in: Scalars::empty(),
            scalar_out_count: 0,
            scalar_out_present: false,
            struct_in: StructInput::absent(),
            struct_out: StructOutput::absent(),
            struct_in_head: None,
        }
    }

    /// Attach scalar inputs.
    pub fn scalars(self, values: &[u64]) -> Result<Self, CallError> {
        Ok(Call {
            scalars_in: Scalars::from_slice(values)?,
            ..self
        })
    }

    /// Attach a scalar-output count; the pointer is assumed present.
    pub const fn scalar_out(self, count: u32) -> Self {
        Call {
            scalar_out_count: count,
            scalar_out_present: true,
            ..self
        }
    }

    /// Attach a scalar-output count with a null `scalarOutput`.
    pub const fn scalar_out_absent(self, count: u32) -> Self {
        Call {
            scalar_out_count: count,
            scalar_out_present: false,
            ..self
        }
    }

    /// Attach structure input.
    pub const fn struct_in(self, input: StructInput) -> Self {
        Call {
            struct_in: input,
            ..self
        }
    }

    /// Attach a structure-output buffer of `len` bytes.
    pub const fn struct_out(self, len: u32) -> Self {
        Call {
            struct_out: StructOutput::sized(len),
            ..self
        }
    }

    /// Attach a declared structure-output size with a null buffer.
    pub const fn struct_out_absent(self, len: u32) -> Self {
        Call {
            struct_out: StructOutput::without_pointer(len),
            ..self
        }
    }

    /// Attach the first eight inline structure-input bytes.
    pub const fn with_struct_in_head(self, head: [u8; 8]) -> Self {
        Call {
            struct_in_head: Some(head),
            ..self
        }
    }
}

/// A `Call` that cannot represent what userspace supplied.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallError {
    /// More than [`MAX_SCALARS`] scalar inputs.
    TooManyScalars(usize),
}
