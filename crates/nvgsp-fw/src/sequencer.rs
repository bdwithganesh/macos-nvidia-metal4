//! SEC2/SEC "CPU sequencer" message: the opcode program embedded in the
//! `kRunCpuSequencer` RPC payload (`NVGspControl.cpp:519-630`).
//!
//! This is the message half of the Booter unload hand-off: it carries register
//! writes, read-modify-writes, polls, delays and saved-value slots that the
//! driver replays against BAR0. The port keeps the exact header split
//! (`params` at +80, 8 saved slots, commands at +120), the exact opcode payload
//! sizes and the exact 200000 x 10 us poll budget.
//!
//! Encoding is the documented inverse of that layout (the C++ only decodes);
//! it exists so callers/tests can build the same message, and is flagged as
//! derived in `docs/PORT-nvgsp-fw.md`.

use crate::regs::{falcon, sec2, sequencer as seq_regs};
use crate::util::{put_u32, u32_at};

/// `message + 80` — the `params` pointer (`NVGspControl.cpp:523`).
pub const PARAMS_OFFSET: usize = 80;
/// `params + 10` — first command word (`NVGspControl.cpp:526`).
pub const COMMANDS_OFFSET: usize = 120;
/// `saved = params + 2` — 8 saved u32 slots (`NVGspControl.cpp:525`).
pub const SAVED_SLOTS: usize = 8;
/// `messageBytes < 120` is rejected (`NVGspControl.cpp:522`).
pub const MIN_MESSAGE_BYTES: usize = 120;
/// Poll budget: `retry < 200000` with `IODelay(10)` (`NVGspControl.cpp:564-570`).
pub const POLL_RETRIES: u32 = 200_000;
/// Poll delay in microseconds (`NVGspControl.cpp:569`).
pub const POLL_DELAY_US: u32 = 10;
/// `resetPulse(...)` default iteration count (`NVGspControl.cpp:83-95`, calls
/// at `:579,599`).
pub const RESET_PULSE_ITERATIONS: u32 = 5000;
/// `resetPulse` delay in microseconds (`NVGspControl.cpp:92`).
pub const RESET_PULSE_DELAY_US: u32 = 10;
/// Reads after each reset write (`NVGspControl.cpp:86-89`).
pub const RESET_PULSE_SETTLE_READS: u32 = 10;

/// Opcode payload sizes after the opcode word (`NVGspControl.cpp:538-544`).
pub const OPCODE_PAYLOAD_WORDS: [u32; 9] = [2, 3, 5, 1, 2, 0, 0, 0, 0];

/// Decoded instruction (`NVGspControl.cpp:553-616`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instruction {
    /// `opcode 0`: `io.write(reg, value)`.
    Write { register: u32, value: u32 },
    /// `opcode 1`: `io.write(reg, (current & !clear_mask) | set_value)`.
    Modify {
        register: u32,
        clear_mask: u32,
        set_value: u32,
    },
    /// `opcode 2`: poll until `(current & mask) == expected`.
    Poll {
        register: u32,
        mask: u32,
        expected: u32,
    },
    /// `opcode 3`: `IODelay(microseconds)`.
    Delay { microseconds: u32 },
    /// `opcode 4`: save `reg` into `saved[slot]`.
    Store { register: u32, slot: u32 },
    /// `opcode 5`: reset GSP falcon, FBIF enable, DMA control zero.
    CoreReset,
    /// `opcode 6`: STARTCPU on CPU_CTL/alias.
    CoreStart,
    /// `opcode 7`: poll CPU_CTL HALTED set.
    CoreHalt,
    /// `opcode 8`: reset GSP falcon, start SEC2 with LibOS args, wait BOOTED.
    CoreResume,
}

impl Instruction {
    /// Payload word count (`OPCODE_PAYLOAD_WORDS`).
    pub fn payload_words(&self) -> u32 {
        OPCODE_PAYLOAD_WORDS[self.opcode() as usize]
    }

    /// Opcode number, needed for the `failedOpcode` trace field.
    pub fn opcode(&self) -> u32 {
        match self {
            Instruction::Write { .. } => 0,
            Instruction::Modify { .. } => 1,
            Instruction::Poll { .. } => 2,
            Instruction::Delay { .. } => 3,
            Instruction::Store { .. } => 4,
            Instruction::CoreReset => 5,
            Instruction::CoreStart => 6,
            Instruction::CoreHalt => 7,
            Instruction::CoreResume => 8,
        }
    }
}

/// Sequencer message header (`NVGspControl.cpp:523-529`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SequencerHeader {
    pub buffer_size: u32,
    pub command_end: u32,
    pub saved: [u32; SAVED_SLOTS],
}

/// Failure kinds of [`SequencerProgram::decode`],
/// [`SequencerProgram::instruction`] and [`encode_message`]
/// (`NVGspControl.cpp:522-550`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SequencerError {
    /// `messageBytes < 120`.
    TooShort { bytes: usize },
    /// `!bufferSize`.
    ZeroBufferSize,
    /// `commandEnd >= bufferSize`.
    CommandEndBeyondBuffer { command_end: u32, buffer_size: u32 },
    /// `120 + commandEnd * 4 > messageBytes`.
    CommandsBeyondMessage {
        command_end: u32,
        bytes: usize,
        need: u64,
    },
    /// Opcode outside `0..=8` (`NVGspControl.cpp:544-545`).
    UnknownOpcode { failed_index: u32, opcode: u32 },
    /// `i + payload > commandEnd` (`NVGspControl.cpp:547-549`).
    TruncatedCommand { failed_index: u32, opcode: u32 },
    /// Index is at or past `commandEnd`.
    IndexPastEnd { index: usize, command_end: u32 },
    /// Encoder output buffer too small.
    OutputTooSmall { bytes: usize, need: u64 },
    /// Encoder command list longer than `u32::MAX` words.
    TooManyCommands { words: usize },
}

impl core::fmt::Display for SequencerError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl core::error::Error for SequencerError {}

/// A header-validated sequencer program borrowing the message bytes.
#[derive(Clone, Copy, Debug)]
pub struct SequencerProgram<'a> {
    header: SequencerHeader,
    message: &'a [u8],
}

impl<'a> SequencerProgram<'a> {
    /// Validate and decode the message header (`NVGspControl.cpp:522-529`).
    ///
    /// The C++ validates opcodes lazily while executing, so a program with an
    /// unknown opcode at word 10 still executes words 0..9 first. This port
    /// preserves that order: `decode` checks only the header, and
    /// [`Self::instruction`] performs the opcode/payload checks.
    pub fn decode(message: &'a [u8]) -> Result<Self, SequencerError> {
        if message.len() < MIN_MESSAGE_BYTES {
            return Err(SequencerError::TooShort {
                bytes: message.len(),
            });
        }
        let buffer_size = u32_at(message, PARAMS_OFFSET).ok_or(SequencerError::TooShort {
            bytes: message.len(),
        })?;
        let command_end = u32_at(message, PARAMS_OFFSET + 4).ok_or(SequencerError::TooShort {
            bytes: message.len(),
        })?;
        if buffer_size == 0 {
            return Err(SequencerError::ZeroBufferSize);
        }
        if command_end >= buffer_size {
            return Err(SequencerError::CommandEndBeyondBuffer {
                command_end,
                buffer_size,
            });
        }
        let need = COMMANDS_OFFSET as u64 + u64::from(command_end) * 4;
        if need > message.len() as u64 {
            return Err(SequencerError::CommandsBeyondMessage {
                command_end,
                bytes: message.len(),
                need,
            });
        }
        let mut saved = [0u32; SAVED_SLOTS];
        for (index, slot) in saved.iter_mut().enumerate() {
            *slot =
                u32_at(message, PARAMS_OFFSET + 8 + index * 4).ok_or(SequencerError::TooShort {
                    bytes: message.len(),
                })?;
        }
        Ok(Self {
            header: SequencerHeader {
                buffer_size,
                command_end,
                saved,
            },
            message,
        })
    }

    /// The validated header.
    pub fn header(&self) -> &SequencerHeader {
        &self.header
    }

    /// Number of command words (`commandEnd`).
    pub fn command_end(&self) -> u32 {
        self.header.command_end
    }

    /// One raw command word (`commands[index]`).
    pub fn word(&self, index: usize) -> Option<u32> {
        u32_at(self.message, COMMANDS_OFFSET + index.checked_mul(4)?)
    }

    /// Read one instruction at `index` (`NVGspControl.cpp:533-550`).
    ///
    /// Returns the instruction and the next command index.
    pub fn instruction(&self, index: usize) -> Result<(Instruction, usize), SequencerError> {
        let command_end = self.header.command_end as usize;
        if index >= command_end {
            return Err(SequencerError::IndexPastEnd {
                index,
                command_end: self.header.command_end,
            });
        }
        let opcode = self.word(index).ok_or(SequencerError::IndexPastEnd {
            index,
            command_end: self.header.command_end,
        })?;
        let payload = match OPCODE_PAYLOAD_WORDS.get(opcode as usize) {
            Some(payload) => *payload,
            None => {
                return Err(SequencerError::UnknownOpcode {
                    failed_index: index as u32,
                    opcode,
                });
            }
        };
        let next = index + 1 + payload as usize;
        if next > command_end {
            return Err(SequencerError::TruncatedCommand {
                failed_index: index as u32,
                opcode,
            });
        }
        let word = |offset: usize| -> u32 { self.word(index + 1 + offset).unwrap_or_default() };
        let instruction = match opcode {
            0 => Instruction::Write {
                register: word(0),
                value: word(1),
            },
            1 => Instruction::Modify {
                register: word(0),
                clear_mask: word(1),
                set_value: word(2),
            },
            2 => Instruction::Poll {
                register: word(0),
                mask: word(1),
                expected: word(2),
            },
            3 => Instruction::Delay {
                microseconds: word(0),
            },
            4 => Instruction::Store {
                register: word(0),
                slot: word(1),
            },
            5 => Instruction::CoreReset,
            6 => Instruction::CoreStart,
            7 => Instruction::CoreHalt,
            8 => Instruction::CoreResume,
            // Unreachable: the payload table only accepts 0..=8.
            _ => {
                return Err(SequencerError::UnknownOpcode {
                    failed_index: index as u32,
                    opcode,
                });
            }
        };
        Ok((instruction, next))
    }

    /// Walk the whole program structurally (no I/O).
    pub fn validate(&self) -> Result<u32, SequencerError> {
        let mut index = 0usize;
        let mut count = 0u32;
        while index < self.command_end() as usize {
            let (_, next) = self.instruction(index)?;
            index = next;
            count += 1;
        }
        Ok(count)
    }
}

/// Encode a sequencer message: `params` at +80, `commandEnd` at +84, 8 saved
/// slots at +88, commands at +120. Bytes `[0, 80)` are left untouched because
/// the C++ decoder never reads them.
///
/// Derived from the decode layout; the C++ has no encoder.
pub fn encode_message(
    out: &mut [u8],
    buffer_size: u32,
    saved: [u32; SAVED_SLOTS],
    commands: &[u32],
) -> Result<usize, SequencerError> {
    if commands.len() > u32::MAX as usize {
        return Err(SequencerError::TooManyCommands {
            words: commands.len(),
        });
    }
    let command_end = commands.len() as u32;
    if command_end >= buffer_size {
        return Err(SequencerError::CommandEndBeyondBuffer {
            command_end,
            buffer_size,
        });
    }
    let need = COMMANDS_OFFSET as u64 + u64::from(command_end) * 4;
    if need > out.len() as u64 {
        return Err(SequencerError::OutputTooSmall {
            bytes: out.len(),
            need,
        });
    }
    put_u32(out, PARAMS_OFFSET, buffer_size);
    put_u32(out, PARAMS_OFFSET + 4, command_end);
    for (index, value) in saved.iter().enumerate() {
        put_u32(out, PARAMS_OFFSET + 8 + index * 4, *value);
    }
    for (index, value) in commands.iter().enumerate() {
        put_u32(out, COMMANDS_OFFSET + index * 4, *value);
    }
    Ok(need as usize)
}

/// Register I/O boundary. Mirrors the C++ `Bar0Io` used by
/// `runCpuSequencer`: `read` fails by returning `None`, `write` reports
/// success explicitly, `delay` sleeps microseconds.
pub trait SequencerIo {
    fn read(&mut self, register: u32) -> Option<u32>;
    fn write(&mut self, register: u32, value: u32) -> bool;
    fn delay(&mut self, microseconds: u32);
}

/// `struct SequencerResult` (`NVGspControl.cpp:65-69`), same fields.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SequencerTrace {
    pub commands: u32,
    pub writes: u32,
    pub modifies: u32,
    pub polls: u32,
    pub delays: u32,
    pub stores: u32,
    pub core_reset: u32,
    pub core_start: u32,
    pub core_halt: u32,
    pub core_resume: u32,
    pub failed_index: u32,
    pub failed_opcode: u32,
    pub failed_register: u32,
    pub last_value: u32,
}

/// `runCpuSequencer` outcome: the C++ `bool` return plus the trace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SequencerOutcome {
    pub ok: bool,
    pub trace: SequencerTrace,
}

/// `falconPoll` (`NVGspFalcon.hpp:37-47`): fails on read error or the
/// `0xbadf5620` sentinel.
fn falcon_poll<I: SequencerIo>(
    io: &mut I,
    register: u32,
    mask: u32,
    expected: u32,
    iterations: u32,
    delay_us: u32,
) -> bool {
    for _ in 0..iterations {
        match io.read(register) {
            None => return false,
            Some(value) if value == falcon::PRI_ERROR => return false,
            Some(value) if (value & mask) == expected => return true,
            Some(_) => {}
        }
        io.delay(delay_us);
    }
    false
}

/// `resetPulse` (`NVGspControl.cpp:83-95`).
fn reset_pulse<I: SequencerIo>(io: &mut I, engine: u32, hwcfg2: u32, iterations: u32) -> bool {
    if !io.write(engine, 1) {
        return false;
    }
    for _ in 0..RESET_PULSE_SETTLE_READS {
        if io.read(engine).is_none() {
            return false;
        }
    }
    if !io.write(engine, 0) {
        return false;
    }
    for _ in 0..RESET_PULSE_SETTLE_READS {
        if io.read(engine).is_none() {
            return false;
        }
    }
    for _ in 0..iterations {
        if let Some(value) = io.read(hwcfg2) {
            if value & seq_regs::HWCFG2_IDLE == 0 {
                return true;
            }
        }
        io.delay(RESET_PULSE_DELAY_US);
    }
    false
}

/// `runCpuSequencer` (`NVGspControl.cpp:519-630`) over [`SequencerIo`].
pub fn execute<I: SequencerIo>(
    io: &mut I,
    program: &SequencerProgram<'_>,
    chip_id0: u32,
    libos_args_bus: u64,
) -> SequencerOutcome {
    let mut value = SequencerTrace::default();
    let command_end = program.command_end();
    let mut i = 0u32;
    while i < command_end {
        let command_index = i;
        let (instruction, next) = match program.instruction(i as usize) {
            Ok(pair) => pair,
            Err(error) => {
                value.failed_index = match error {
                    SequencerError::UnknownOpcode { failed_index, .. }
                    | SequencerError::TruncatedCommand { failed_index, .. } => failed_index,
                    _ => command_index,
                };
                value.failed_opcode = match error {
                    SequencerError::UnknownOpcode { opcode, .. }
                    | SequencerError::TruncatedCommand { opcode, .. } => opcode,
                    _ => 0,
                };
                return SequencerOutcome {
                    ok: false,
                    trace: value,
                };
            }
        };
        let mut register = 0u32;
        let mut current = 0u32;
        let mut ok = true;
        match instruction {
            Instruction::Write {
                register: r,
                value: v,
            } => {
                register = r;
                ok = io.write(r, v);
                value.writes += 1;
            }
            Instruction::Modify {
                register: r,
                clear_mask,
                set_value,
            } => {
                register = r;
                ok = match io.read(r) {
                    Some(readback) => {
                        current = readback;
                        io.write(r, (readback & !clear_mask) | set_value)
                    }
                    None => false,
                };
                value.modifies += 1;
            }
            Instruction::Poll {
                register: r,
                mask,
                expected,
            } => {
                register = r;
                ok = false;
                for _ in 0..POLL_RETRIES {
                    if let Some(readback) = io.read(r) {
                        current = readback;
                        if readback & mask == expected {
                            ok = true;
                            break;
                        }
                    } else {
                        break;
                    }
                    io.delay(POLL_DELAY_US);
                }
                value.polls += 1;
            }
            Instruction::Delay { microseconds } => {
                io.delay(microseconds);
                value.delays += 1;
            }
            Instruction::Store { register: r, slot } => {
                register = r;
                ok = slot < SAVED_SLOTS as u32 && io.read(r).is_some();
                value.stores += 1;
            }
            Instruction::CoreReset => {
                ok = reset_pulse(
                    io,
                    seq_regs::GSP_ENGINE_RESET,
                    seq_regs::GSP_HWCFG2,
                    RESET_PULSE_ITERATIONS,
                ) && io.write(seq_regs::GSP_BCR, seq_regs::GSP_BCR_IDLE)
                    && falcon_poll(io, seq_regs::GSP_BCR, 1, 1, POLL_RETRIES, POLL_DELAY_US)
                    && io.write(seq_regs::GSP_BOOT_ID, chip_id0)
                    && match io.read(falcon::FBIF_CTL) {
                        Some(readback) => {
                            current = readback;
                            io.write(falcon::FBIF_CTL, readback | seq_regs::FBIF_CTL_ENABLE)
                        }
                        None => false,
                    }
                    && io.write(falcon::DMA_CTL, 0);
                value.core_reset = u32::from(ok);
            }
            Instruction::CoreStart => {
                ok = match io.read(falcon::CPU_CTL) {
                    Some(readback) => {
                        current = readback;
                        let start = if readback & seq_regs::CPU_CTL_ALIAS_SELECT != 0 {
                            falcon::CPU_CTL_ALIAS
                        } else {
                            falcon::CPU_CTL
                        };
                        io.write(start, seq_regs::CPU_CTL_RUN)
                    }
                    None => false,
                };
                value.core_start = u32::from(ok);
            }
            Instruction::CoreHalt => {
                ok = falcon_poll(
                    io,
                    falcon::CPU_CTL,
                    seq_regs::CPU_CTL_HALTED,
                    seq_regs::CPU_CTL_HALTED,
                    POLL_RETRIES,
                    POLL_DELAY_US,
                );
                value.core_halt = u32::from(ok);
            }
            Instruction::CoreResume => {
                let mut sec_mailbox = u32::MAX;
                ok = reset_pulse(
                    io,
                    seq_regs::GSP_ENGINE_RESET,
                    seq_regs::GSP_HWCFG2,
                    RESET_PULSE_ITERATIONS,
                ) && io.write(seq_regs::GSP_BCR, seq_regs::GSP_BCR_SEC2_START)
                    && io.write(sec2::MAILBOX0, libos_args_bus as u32)
                    && io.write(sec2::MAILBOX1, (libos_args_bus >> 32) as u32)
                    && match io.read(sec2::CPU_CTL) {
                        Some(readback) => {
                            let start = if readback & seq_regs::CPU_CTL_ALIAS_SELECT != 0 {
                                sec2::CPU_CTL_ALIAS
                            } else {
                                sec2::CPU_CTL
                            };
                            io.write(start, seq_regs::CPU_CTL_RUN)
                        }
                        None => false,
                    }
                    && falcon_poll(
                        io,
                        seq_regs::SEC2_STATUS,
                        seq_regs::SEC2_BOOTED,
                        seq_regs::SEC2_BOOTED,
                        POLL_RETRIES,
                        POLL_DELAY_US,
                    )
                    && match io.read(sec2::MAILBOX0) {
                        Some(readback) => {
                            sec_mailbox = readback;
                            true
                        }
                        None => false,
                    }
                    && sec_mailbox == 0;
                // `NVGspControl.cpp:613-614`: the trace records the SEC2
                // mailbox value before the generic failure epilogue.
                value.last_value = sec_mailbox;
                value.core_resume = u32::from(ok);
            }
        }
        if !ok {
            value.failed_index = command_index;
            value.failed_opcode = instruction.opcode();
            value.failed_register = register;
            value.last_value = current;
            return SequencerOutcome {
                ok: false,
                trace: value,
            };
        }
        i = next as u32;
        value.commands += 1;
    }
    SequencerOutcome {
        ok: i == command_end,
        trace: value,
    }
}
