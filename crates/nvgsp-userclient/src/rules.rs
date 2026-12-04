//! The per-handler argument rules from `NVGspControlUserClient.cpp`.
//!
//! Each function is the body of the `if (...)` that the C++ handler runs
//! *before* it touches the driver. Order inside an arm follows the source so a
//! reviewer can line the rules up one-to-one; the returned code is the code the
//! handler returns, and no arm reports success for a path that was not
//! modelled.
//!
//! All of these run after [`crate::gate`] has applied the table bounds, the
//! admin gate, the generation gate and the dispatch count/size checks, which is
//! also the order in the kernel.

use crate::call::Call;
use crate::error::IoReturn;
use crate::gate::{ClientState, Rule};
use crate::package::{HEADER_BYTES as PACKAGE_HEADER_BYTES, PACKAGE_CAPACITY};
use crate::table::{Entry, Handler};

/// `commit` lower bound: `sizeof(nvgsp::PackageHeader)`.
pub const COMMIT_MIN_BYTES: u64 = PACKAGE_HEADER_BYTES;

/// `submit` maximum (`0x40000`).
pub const SUBMIT_MAX_BYTES: u64 = 0x40000;
/// `submitAsync` maximum.
pub const SUBMIT_ASYNC_MAX_BYTES: u64 = 4096;
/// `core` maximum (`256` dwords of `u32`).
pub const CORE_MAX_BYTES: u64 = 1024;
/// `gsplog` clamp.
pub const GSPLOG_MAX_BYTES: u32 = 4096;
/// `peek` word limit.
pub const PEEK_MAX_WORDS: u32 = 64;
/// `vram` word limit.
pub const VRAM_MAX_WORDS: u32 = 1024;
/// `execSegments` segment size, `{u64 va, u32 dwords, u32 flags}`.
pub const EXEC_SEGMENT_BYTES: u64 = 16;
/// `execSegments` segment limit; also `EXEC_MAX_SEGMENTS * EXEC_SEGMENT_BYTES`.
pub const EXEC_MAX_SEGMENTS: u32 = 64;
/// `execSegments` structure-input limit.
pub const EXEC_MAX_BYTES: u64 = 1024;
/// `fenceWait`/`ceFenceWait`/`engineFenceWait` timeout clamp.
pub const FENCE_MAX_TIMEOUT_US: u64 = 5_000_000;
/// `nativeClientDispatch615` minimum: 16 constant words + 16-byte header + 80.
pub const NATIVE_DISPATCH_MIN_BYTES: u64 = 16 + 16 + 80;
/// `nativeClientDispatch615` maximum: 16 + 256 + 32768 + 64.
pub const NATIVE_DISPATCH_MAX_BYTES: u64 = 16 + 256 + 32768 + 64;
/// `nativeCompute615` minimum NAK size.
pub const NATIVE_COMPUTE_MIN_BYTES: u64 = 80;
/// `nativeCompute615` maximum NAK size (`32768 + 64`).
pub const NATIVE_COMPUTE_MAX_BYTES: u64 = 32768 + 64;
/// `sizeof(nvgsp::ComputeResult615)`.
pub const NATIVE_COMPUTE_RESULT_BYTES: u32 = 288;
/// `nativeDisplay615` minimum structure input.
pub const NATIVE_DISPLAY_MIN_IN: u64 = 16;
/// `nativeDisplay615` maximum structure input.
pub const NATIVE_DISPLAY_MAX_IN: u64 = 3904;
/// `nativeDisplay615` minimum structure output.
pub const NATIVE_DISPLAY_MIN_OUT: u32 = 8;
/// `nativeDisplay615` maximum structure output.
pub const NATIVE_DISPLAY_MAX_OUT: u32 = 4096;
/// `nativeDiag615` structure input: `{u32 op, u32 flags}`.
pub const NATIVE_DIAG_IN_BYTES: u32 = 8;
/// `nativeDiag615` structure output.
pub const NATIVE_DIAG_OUT_BYTES: u32 = 24;
/// `rpc` maximum structure input.
pub const RPC_MAX_IN_BYTES: u64 = 3904;
/// `rpc` minimum structure input (the `u32 function`).
pub const RPC_MIN_IN_BYTES: u64 = 4;
/// `rpc` minimum structure output (the `u32 result` plus a data word).
pub const RPC_MIN_OUT_BYTES: u32 = 8;

/// What the handler will do after the gate says yes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    /// Handler does one thing.
    Plain,
    /// `submit` on selector 5 -> `submitGr`.
    SubmitGr,
    /// `submit` on selector 6 -> `submitCe`.
    SubmitCe,
    /// `commit` -> `stagePackage`.
    StagePackage,
    /// `nativeClientSubmit615` flags bit 2.
    DisplayProbe,
    /// `nativeClientSubmit615` flags bit 3.
    DisplayEdid,
    /// `nativeClient615` op 6.
    NativeDetile,
    /// `nativeClient615` op 0..5.
    NativeClientOp(u8),
    /// `nativeClientSubmit615` normal submit.
    NativeClientSubmit,
    /// `nativeClientMemory615` op 0..4.
    NativeMemory(u8),
    /// `nativeClientDispatch615`.
    NativeDispatch,
    /// `nativeDiag615` op 1.
    SmIssueRate,
    /// `nativeDiag615` op 2.
    FalconInfo,
    /// Selector 37.
    GenerationQuery,
}

/// What the validated handler will copy/write. Nothing here allocates.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Plan {
    /// Handler that will run.
    pub handler: Handler,
    /// Concrete branch inside that handler.
    pub effect: Effect,
    /// Bytes the handler will copy out of user memory, if any.
    pub copies_structure_in: Option<u32>,
    /// The handler passes `structureOutput` to the driver.
    pub writes_structure_out: bool,
    /// Value the handler stores back into `structureOutputSize`, when known.
    pub structure_out_size: Option<u32>,
    /// Number of scalar outputs the handler writes.
    pub writes_scalar_out: u32,
    /// Constant scalar-output value (selector 37 only).
    pub scalar_out_value: Option<u64>,
    /// The auto own-channel open runs before dispatch.
    pub auto_channel_open: bool,
    /// The handler repeats the `admin_` check.
    pub rechecks_admin: bool,
    /// The handler repeats `generationStatus()`.
    pub rechecks_generation: bool,
    /// Timeout after the handler's 5,000,000 us clamp.
    pub timeout_clamp_us: Option<u32>,
    /// Element count (`peek` words, `vram` words, `execSegments` segments).
    pub words: Option<u32>,
    /// Operation number for the native615 selectors.
    pub op: Option<u32>,
}

impl Plan {
    pub(crate) const fn base(handler: Handler) -> Self {
        Plan {
            handler,
            effect: Effect::Plain,
            copies_structure_in: None,
            writes_structure_out: false,
            structure_out_size: None,
            writes_scalar_out: 0,
            scalar_out_value: None,
            auto_channel_open: false,
            rechecks_admin: false,
            rechecks_generation: false,
            timeout_clamp_us: None,
            words: None,
            op: None,
        }
    }
}

/// `(rule, code)` pair; the gate adds the selector.
pub type Deny = (Rule, IoReturn);

const fn bad(rule: Rule) -> Deny {
    (rule, IoReturn::BadArgument)
}

/// Read `scalarInput[index]` or fail with the handler's count rule.
fn scalar(call: &Call, index: u32) -> Result<u64, Deny> {
    call.scalars_in
        .get(index)
        .ok_or(bad(Rule::ScalarInputCount))
}

/// Apply the source's `input > 5000000 ? 5000000 : input` clamp, then the
/// `static_cast<UInt32>`.
fn clamp_timeout(value: u64) -> u32 {
    let clamped = if value > FENCE_MAX_TIMEOUT_US {
        FENCE_MAX_TIMEOUT_US
    } else {
        value
    };
    clamped as u32
}

fn require_output(call: &Call) -> Result<(), Deny> {
    if call.struct_out.present() {
        Ok(())
    } else {
        Err(bad(Rule::StructureOutputMissing))
    }
}

fn require_scalar_output(call: &Call) -> Result<(), Deny> {
    if call.scalar_out_present {
        Ok(())
    } else {
        Err(bad(Rule::ScalarOutputMissing))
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

/// Validate one call whose selector and dispatch entry already passed
/// [`crate::gate`].
pub fn validate(entry: &Entry, client: &ClientState, call: &Call) -> Result<Plan, Deny> {
    if !client.driver_present {
        return Err(bad(Rule::NoDriver));
    }
    let plan = Plan::base(entry.handler());

    match entry.handler() {
        // input: {bytes}; the client must have mapped the package (type 0).
        Handler::Commit => {
            if !client.package_mapped {
                return Err(bad(Rule::PackageNotMapped));
            }
            let length = scalar(call, 0)?;
            if !(COMMIT_MIN_BYTES..=PACKAGE_CAPACITY).contains(&length) {
                return Err(bad(Rule::PackageLength));
            }
            Ok(Plan {
                effect: Effect::StagePackage,
                ..plan
            })
        }

        // boot/status: no scalar input (already enforced by the table).
        Handler::Boot | Handler::Status => Ok(plan),

        // setFlags/flip: exactly one scalar (table).
        Handler::SetFlags | Handler::Flip => Ok(plan),

        // struct in = method words; scalar out = execution time / fence seq.
        Handler::Submit => {
            let size = call.struct_in.len();
            if size < 4 {
                return Err(bad(Rule::StructureInputTooSmall));
            }
            if size & 3 != 0 {
                return Err(bad(Rule::StructureInputMisaligned));
            }
            if size > SUBMIT_MAX_BYTES {
                return Err(bad(Rule::StructureInputTooLarge));
            }
            if !call.struct_in.present() {
                return Err(bad(Rule::StructureInputMissing));
            }
            Ok(Plan {
                effect: if entry.selector == 6 {
                    Effect::SubmitCe
                } else {
                    Effect::SubmitGr
                },
                copies_structure_in: Some(size as u32),
                writes_scalar_out: 1,
                words: Some((size / 4) as u32),
                ..plan
            })
        }

        Handler::Ping => Ok(Plan {
            writes_scalar_out: 2,
            ..plan
        }),

        // scalar in {offset, count}; struct out = count dwords.
        Handler::Peek => {
            require_output(call)?;
            let count = call
                .scalars_in
                .get_u32(1)
                .ok_or(bad(Rule::ScalarInputCount))?;
            if count == 0 || count > PEEK_MAX_WORDS {
                return Err(bad(Rule::CountOutOfRange));
            }
            let bytes = count * 4;
            if call.struct_out.len() < bytes {
                return Err(bad(Rule::StructureOutputTooSmall));
            }
            Ok(Plan {
                writes_structure_out: true,
                structure_out_size: Some(bytes),
                words: Some(count),
                ..plan
            })
        }

        Handler::Poke => Ok(plan),

        // struct in = u32 function + params; struct out = u32 result + reply.
        Handler::Rpc => {
            if !call.struct_in.inline_present() {
                return Err(bad(Rule::StructureInputMissing));
            }
            if call.struct_in.len() < RPC_MIN_IN_BYTES {
                return Err(bad(Rule::StructureInputTooSmall));
            }
            if !call.struct_out.present() {
                return Err(bad(Rule::StructureOutputMissing));
            }
            if call.struct_out.len() < RPC_MIN_OUT_BYTES {
                return Err(bad(Rule::StructureOutputTooSmall));
            }
            if !client.privilege.is_administrator() {
                return Err((Rule::HandlerNotAdministrator, IoReturn::NotPrivileged));
            }
            if call.struct_in.len() > RPC_MAX_IN_BYTES {
                return Err(bad(Rule::StructureInputTooLarge));
            }
            match client.generation_status() {
                IoReturn::Success => {}
                IoReturn::NotReady => {
                    return Err((Rule::ResetInProgress, IoReturn::NotReady));
                }
                _ => return Err((Rule::StaleGeneration, IoReturn::Offline)),
            }
            Ok(Plan {
                writes_structure_out: true,
                rechecks_admin: true,
                rechecks_generation: true,
                ..plan
            })
        }

        // scalar in {offset, count, write}; struct in/out = count dwords.
        Handler::Vram => {
            let count = call
                .scalars_in
                .get_u32(1)
                .ok_or(bad(Rule::ScalarInputCount))?;
            let write = call.scalars_in.get(2).is_some_and(|value| value != 0);
            if count == 0 || count > VRAM_MAX_WORDS {
                return Err(bad(Rule::CountOutOfRange));
            }
            let bytes = count * 4;
            if write {
                if !call.struct_in.inline_present() {
                    return Err(bad(Rule::StructureInputMissing));
                }
                if call.struct_in.len() < u64::from(bytes) {
                    return Err(bad(Rule::StructureInputTooSmall));
                }
                Ok(Plan {
                    copies_structure_in: Some(bytes),
                    words: Some(count),
                    ..plan
                })
            } else {
                require_output(call)?;
                if call.struct_out.len() < bytes {
                    return Err(bad(Rule::StructureOutputTooSmall));
                }
                Ok(Plan {
                    writes_structure_out: true,
                    structure_out_size: Some(bytes),
                    words: Some(count),
                    ..plan
                })
            }
        }

        // struct in = core channel method words.
        Handler::Core => {
            if !call.struct_in.inline_present() {
                return Err(bad(Rule::StructureInputMissing));
            }
            let size = call.struct_in.len();
            if size < 4 {
                return Err(bad(Rule::StructureInputTooSmall));
            }
            if size & 3 != 0 {
                return Err(bad(Rule::StructureInputMisaligned));
            }
            if size > CORE_MAX_BYTES {
                return Err(bad(Rule::StructureInputTooLarge));
            }
            Ok(Plan {
                copies_structure_in: Some(size as u32),
                words: Some((size / 4) as u32),
                ..plan
            })
        }

        // scalar in {log index, offset}; struct out clamped to 4096.
        Handler::Gsplog => {
            require_output(call)?;
            if call.struct_out.is_empty() {
                return Err(bad(Rule::StructureOutputTooSmall));
            }
            let bytes = call.struct_out.len().min(GSPLOG_MAX_BYTES);
            Ok(Plan {
                writes_structure_out: true,
                structure_out_size: Some(bytes),
                ..plan
            })
        }

        Handler::Modeset | Handler::ModesetLight => Ok(Plan {
            writes_scalar_out: 1,
            ..plan
        }),

        // No argument checks at all beyond `self`/`driver_`.
        Handler::Srcycle => Ok(plan),

        // struct in = GR pushbuffer words; scalar out = fence sequence.
        Handler::SubmitAsync => {
            if !call.struct_in.inline_present() {
                return Err(bad(Rule::StructureInputMissing));
            }
            let size = call.struct_in.len();
            if size < 4 {
                return Err(bad(Rule::StructureInputTooSmall));
            }
            if size & 3 != 0 {
                return Err(bad(Rule::StructureInputMisaligned));
            }
            if size > SUBMIT_ASYNC_MAX_BYTES {
                return Err(bad(Rule::StructureInputTooLarge));
            }
            Ok(Plan {
                copies_structure_in: Some(size as u32),
                writes_scalar_out: 1,
                words: Some((size / 4) as u32),
                ..plan
            })
        }

        // scalar in {seq, timeout us}; scalar out = completed sequence.
        Handler::FenceWait => {
            require_scalar_output(call)?;
            let timeout = scalar(call, 1)?;
            Ok(Plan {
                writes_scalar_out: 1,
                timeout_clamp_us: Some(clamp_timeout(timeout)),
                ..plan
            })
        }

        Handler::GpuReset => Ok(plan),

        Handler::VaBind => Ok(plan),

        // struct in = n x {u64 va, u32 dwords, u32 flags}; scalar out = seq.
        Handler::ExecSegments => {
            if !call.struct_in.inline_present() {
                return Err(bad(Rule::StructureInputMissing));
            }
            let size = call.struct_in.len();
            if size == 0 {
                return Err(bad(Rule::StructureInputTooSmall));
            }
            if size % EXEC_SEGMENT_BYTES != 0 {
                return Err(bad(Rule::StructureInputMisaligned));
            }
            if size > EXEC_MAX_BYTES {
                return Err(bad(Rule::StructureInputTooLarge));
            }
            Ok(Plan {
                copies_structure_in: Some(size as u32),
                writes_scalar_out: 1,
                words: Some((size / EXEC_SEGMENT_BYTES) as u32),
                ..plan
            })
        }

        Handler::MemAlloc => Ok(Plan {
            writes_scalar_out: 2,
            ..plan
        }),

        // Freeing stays allowed for cleanup, but the handle must fit 32 bits.
        Handler::MemFree => {
            if scalar(call, 0)? >> 32 != 0 {
                return Err(bad(Rule::HighBitsSet));
            }
            Ok(plan)
        }

        // scalar in {handle, va, flags} or {handle, va, flags, offset, range}.
        Handler::VaBindObject => {
            let count = call.scalars_in.len();
            if count != 3 && count != 5 {
                return Err(bad(Rule::ScalarShape));
            }
            if scalar(call, 0)? >> 32 != 0 {
                return Err(bad(Rule::HighBitsSet));
            }
            Ok(plan)
        }

        Handler::VaUnbind => Ok(plan),

        Handler::MemInfo => Ok(Plan {
            writes_scalar_out: 3,
            ..plan
        }),

        // scalar in {handle, offset, pitch, width, height, format}.
        Handler::Present => {
            let handle = scalar(call, 0)?;
            let pitch = scalar(call, 2)?;
            let width = scalar(call, 3)?;
            let height = scalar(call, 4)?;
            let format = scalar(call, 5)?;
            if (handle | pitch | width | height | format) >> 32 != 0 {
                return Err(bad(Rule::HighBitsSet));
            }
            Ok(plan)
        }

        Handler::PresentStop => Ok(plan),

        // scalar in {seq, timeout us}; scalar out = completed CE sequence.
        Handler::CeFenceWait => {
            require_scalar_output(call)?;
            let timeout = scalar(call, 1)?;
            Ok(Plan {
                writes_scalar_out: 1,
                timeout_clamp_us: Some(clamp_timeout(timeout)),
                ..plan
            })
        }

        // scalar in {video engine}; out {setup stage, RM status}.
        Handler::VideoOpen => {
            if scalar(call, 0)? > 0xff {
                return Err(bad(Rule::EngineOutOfRange));
            }
            Ok(Plan {
                writes_scalar_out: 2,
                ..plan
            })
        }

        // scalar in {engine, seq, timeout us}; scalar out = completed seq.
        Handler::EngineFenceWait => {
            if scalar(call, 0)? > 0xff {
                return Err(bad(Rule::EngineOutOfRange));
            }
            require_scalar_output(call)?;
            let timeout = scalar(call, 2)?;
            Ok(Plan {
                writes_scalar_out: 1,
                timeout_clamp_us: Some(clamp_timeout(timeout)),
                ..plan
            })
        }

        Handler::AccelGo => Ok(plan),

        // scalar in {uaddr, bytes, va, flags}; scalar out = handle.
        Handler::UserMemBind => Ok(Plan {
            writes_scalar_out: 1,
            ..plan
        }),

        Handler::SetMode => Ok(Plan {
            writes_scalar_out: 1,
            ..plan
        }),

        Handler::CursorTest => Ok(plan),

        Handler::GrStateOwner => Ok(Plan {
            writes_scalar_out: 1,
            ..plan
        }),

        // Selector 37 never reaches the table; answered in `gate`.
        Handler::GenerationStatus => Err((Rule::UnsupportedOperation, IoReturn::Unsupported)),

        // scalar in {handle}; out {handle, phys}.
        Handler::MemAdopt => {
            if scalar(call, 0)? >> 32 != 0 {
                return Err(bad(Rule::HighBitsSet));
            }
            Ok(Plan {
                writes_scalar_out: 2,
                ..plan
            })
        }

        Handler::DiagnosticChannelKick => {
            if scalar(call, 0)? > u64::from(u32::MAX) {
                return Err(bad(Rule::HighBitsSet));
            }
            Ok(plan)
        }

        // scalar in {1 open, 0 close}; scalar out = physical chid.
        Handler::ClientChannel => {
            if scalar(call, 0)? > 1 {
                return Err(bad(Rule::CountOutOfRange));
            }
            Ok(Plan {
                writes_scalar_out: 1,
                ..plan
            })
        }

        Handler::DiagnosticVramReserve => {
            if !client.privilege.is_administrator() {
                return Err((Rule::HandlerNotAdministrator, IoReturn::NotPrivileged));
            }
            require_scalar_output(call)?;
            Ok(Plan {
                writes_scalar_out: 3,
                rechecks_admin: true,
                ..plan
            })
        }

        // scalar in {0 bootstrap, 1 query}; out {stage, status, ready}.
        Handler::NativeRuntime615 => {
            if !client.privilege.is_administrator() {
                return Err((Rule::HandlerNotAdministrator, IoReturn::NotPrivileged));
            }
            let operation = scalar(call, 0)?;
            if operation > 1 {
                return Err(bad(Rule::OperationOutOfRange));
            }
            require_scalar_output(call)?;
            Ok(Plan {
                writes_scalar_out: 3,
                rechecks_admin: true,
                op: Some(operation as u32),
                ..plan
            })
        }

        // struct out = sizeof(ComputeResult615); struct in = the NAK.
        Handler::NativeCompute615 => {
            if !client.privilege.is_administrator() {
                return Err((Rule::HandlerNotAdministrator, IoReturn::NotPrivileged));
            }
            require_output(call)?;
            if call.struct_out.len() != NATIVE_COMPUTE_RESULT_BYTES {
                return Err(bad(Rule::StructureOutputSize));
            }
            let bytes = call.struct_in.len();
            if bytes < NATIVE_COMPUTE_MIN_BYTES {
                return Err(bad(Rule::StructureInputTooSmall));
            }
            if bytes > NATIVE_COMPUTE_MAX_BYTES {
                return Err(bad(Rule::StructureInputTooLarge));
            }
            if !call.struct_in.present() {
                return Err(bad(Rule::StructureInputMissing));
            }
            Ok(Plan {
                copies_structure_in: Some(bytes as u32),
                writes_structure_out: true,
                structure_out_size: Some(NATIVE_COMPUTE_RESULT_BYTES),
                rechecks_admin: true,
                ..plan
            })
        }

        // scalar in {operation 0..15}; out {stage, status, passed}.
        Handler::NativeIsolation615 => {
            if !client.privilege.is_administrator() {
                return Err((Rule::HandlerNotAdministrator, IoReturn::NotPrivileged));
            }
            let operation = scalar(call, 0)?;
            if operation > 15 {
                return Err(bad(Rule::OperationOutOfRange));
            }
            require_scalar_output(call)?;
            Ok(Plan {
                writes_scalar_out: 3,
                rechecks_admin: true,
                op: Some(operation as u32),
                ..plan
            })
        }

        // scalar in {op} / {5, pushbuffer VA, words} / {4, engine} /
        // {5, va, words, engine}, or the 14-scalar op 6 detile.
        Handler::NativeClient615 => {
            let count = call.scalars_in.len();
            if count == 14 && call.scalars_in.get(0) == Some(6) {
                require_scalar_output(call)?;
                return Ok(Plan {
                    effect: Effect::NativeDetile,
                    writes_scalar_out: 3,
                    op: Some(6),
                    ..plan
                });
            }
            if count < 1 {
                return Err(bad(Rule::ScalarInputCount));
            }
            let operation = call.scalars_in.get(0).unwrap_or(0);
            if operation > 5 {
                return Err(bad(Rule::OperationOutOfRange));
            }
            require_scalar_output(call)?;
            let submit = operation == 5;
            let video = operation == 4 || operation == 5;
            let base: u32 = if submit { 3 } else { 1 };
            let count_u32 = count;
            if count_u32 != base && !(video && count_u32 == base + 1) {
                return Err(bad(Rule::ScalarShape));
            }
            let engine = if count_u32 > base {
                call.scalars_in
                    .get(base)
                    .ok_or(bad(Rule::ScalarInputCount))?
            } else {
                0
            };
            if engine > 1 {
                return Err(bad(Rule::EngineOutOfRange));
            }
            Ok(Plan {
                effect: Effect::NativeClientOp(operation as u8),
                writes_scalar_out: 3,
                op: Some(operation as u32),
                ..plan
            })
        }

        // struct in = 16 constant words + NAK; out {va, sequence, code bytes}.
        Handler::NativeClientDispatch615 => {
            require_scalar_output(call)?;
            let bytes = call.struct_in.len();
            if bytes != 0 {
                if bytes < NATIVE_DISPATCH_MIN_BYTES {
                    return Err(bad(Rule::StructureInputTooSmall));
                }
                if bytes > NATIVE_DISPATCH_MAX_BYTES {
                    return Err(bad(Rule::StructureInputTooLarge));
                }
                if !call.struct_in.present() {
                    return Err(bad(Rule::StructureInputMissing));
                }
            }
            Ok(Plan {
                effect: Effect::NativeDispatch,
                copies_structure_in: if bytes == 0 { None } else { Some(bytes as u32) },
                writes_structure_out: true,
                writes_scalar_out: 3,
                ..plan
            })
        }

        // scalar in {op, argument} or {op, address, bytes|kind << 56}.
        Handler::NativeClientMemory615 => {
            let count = call.scalars_in.len();
            if !(2..=3).contains(&count) {
                return Err(bad(Rule::ScalarInputCount));
            }
            let operation = call.scalars_in.get(0).unwrap_or(0);
            if operation > 4 {
                return Err(bad(Rule::OperationOutOfRange));
            }
            if (count == 3) != (operation == 2) {
                return Err(bad(Rule::ScalarShape));
            }
            require_scalar_output(call)?;
            Ok(Plan {
                effect: Effect::NativeMemory(operation as u8),
                writes_scalar_out: 3,
                op: Some(operation as u32),
                ..plan
            })
        }

        // scalar in {va, words[, flags]}; out {sequence, GP_PUT, words}.
        Handler::NativeClientSubmit615 => {
            let count = call.scalars_in.len();
            if !(2..=3).contains(&count) {
                return Err(bad(Rule::ScalarInputCount));
            }
            require_scalar_output(call)?;
            let flags = if count == 3 {
                call.scalars_in.get(2).unwrap_or(0)
            } else {
                0
            };
            if flags & !0xf != 0 {
                return Err(bad(Rule::FlagBits));
            }
            if flags & 0xc != 0 && !client.privilege.is_administrator() {
                return Err((Rule::FlagsRequireAdministrator, IoReturn::NotPrivileged));
            }
            let effect = if flags & 4 != 0 {
                Effect::DisplayProbe
            } else if flags & 8 != 0 {
                Effect::DisplayEdid
            } else {
                Effect::NativeClientSubmit
            };
            Ok(Plan {
                effect,
                writes_scalar_out: 3,
                ..plan
            })
        }

        // struct in = op header + payload; struct out = op result + data.
        Handler::NativeDisplay615 => {
            if !client.privilege.is_administrator() {
                return Err((Rule::HandlerNotAdministrator, IoReturn::NotPrivileged));
            }
            if !call.struct_in.inline_present() {
                return Err(bad(Rule::StructureInputMissing));
            }
            if call.struct_in.len() < NATIVE_DISPLAY_MIN_IN {
                return Err(bad(Rule::StructureInputTooSmall));
            }
            if call.struct_in.len() > NATIVE_DISPLAY_MAX_IN {
                return Err(bad(Rule::StructureInputTooLarge));
            }
            require_output(call)?;
            if call.struct_out.len() < NATIVE_DISPLAY_MIN_OUT {
                return Err(bad(Rule::StructureOutputTooSmall));
            }
            if call.struct_out.len() > NATIVE_DISPLAY_MAX_OUT {
                return Err(bad(Rule::StructureOutputTooLarge));
            }
            Ok(Plan {
                writes_structure_out: true,
                rechecks_admin: true,
                ..plan
            })
        }

        // struct in = {u32 op, u32 flags}; out = 24 bytes.
        Handler::NativeDiag615 => {
            if !client.privilege.is_administrator() {
                return Err((Rule::HandlerNotAdministrator, IoReturn::NotPrivileged));
            }
            if !call.struct_in.inline_present() {
                return Err(bad(Rule::StructureInputMissing));
            }
            if call.struct_in.len() != u64::from(NATIVE_DIAG_IN_BYTES) {
                return Err(bad(Rule::StructureInputSize));
            }
            require_output(call)?;
            if call.struct_out.len() != NATIVE_DIAG_OUT_BYTES {
                return Err(bad(Rule::StructureOutputSize));
            }
            let head = call
                .struct_in_head
                .ok_or(bad(Rule::StructureInputHeadUnavailable))?;
            let operation = read_u32(&head, 0);
            if operation != 1 && operation != 2 {
                return Err((Rule::UnsupportedOperation, IoReturn::Unsupported));
            }
            Ok(Plan {
                effect: if operation == 1 {
                    Effect::SmIssueRate
                } else {
                    Effect::FalconInfo
                },
                writes_structure_out: true,
                rechecks_admin: true,
                op: Some(operation),
                ..plan
            })
        }
    }
}
