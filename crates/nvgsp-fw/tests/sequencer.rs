//! Sequencer message encode/decode and the opcode interpreter.

use std::collections::{HashMap, HashSet};

use nvgsp_fw::regs::{falcon, sec2, sequencer as seq_regs};
use nvgsp_fw::sequencer::{
    COMMANDS_OFFSET, Instruction, MIN_MESSAGE_BYTES, OPCODE_PAYLOAD_WORDS, PARAMS_OFFSET,
    POLL_RETRIES, SAVED_SLOTS, SequencerError, SequencerIo, SequencerProgram, encode_message,
    execute,
};

#[derive(Default)]
struct Mock {
    regs: HashMap<u32, u32>,
    forced: HashMap<u32, u32>,
    writes: Vec<(u32, u32)>,
    fail: HashSet<u32>,
    delay_count: u32,
    delay_total: u64,
}

impl Mock {
    fn force(mut self, register: u32, value: u32) -> Self {
        self.forced.insert(register, value);
        self
    }

    fn set(mut self, register: u32, value: u32) -> Self {
        self.regs.insert(register, value);
        self
    }

    fn fail(mut self, register: u32) -> Self {
        self.fail.insert(register);
        self
    }

    fn last_write(&self, register: u32) -> Option<u32> {
        self.writes
            .iter()
            .rev()
            .find(|(target, _)| *target == register)
            .map(|(_, value)| *value)
    }
}

impl SequencerIo for Mock {
    fn read(&mut self, register: u32) -> Option<u32> {
        if self.fail.contains(&register) {
            return None;
        }
        if let Some(value) = self.forced.get(&register) {
            return Some(*value);
        }
        Some(*self.regs.get(&register).unwrap_or(&0))
    }

    fn write(&mut self, register: u32, value: u32) -> bool {
        self.writes.push((register, value));
        self.regs.insert(register, value);
        true
    }

    fn delay(&mut self, microseconds: u32) {
        self.delay_count += 1;
        self.delay_total += u64::from(microseconds);
    }
}

fn message(commands: &[u32]) -> Vec<u8> {
    let mut bytes = vec![0u8; 4096];
    let written = encode_message(&mut bytes, 1024, [0; SAVED_SLOTS], commands).expect("encode");
    bytes.truncate(written);
    bytes
}

/// Declares `bytes` (the message) and `prog` (a program borrowing it) in the
/// caller's scope; a helper function cannot return both.
macro_rules! program {
    ($bytes:ident, $prog:ident, $commands:expr) => {
        let $bytes = message($commands);
        let $prog = SequencerProgram::decode(&$bytes).expect("decode");
    };
}

#[test]
fn layout_constants_match_the_cpp() {
    assert_eq!(PARAMS_OFFSET, 80);
    assert_eq!(COMMANDS_OFFSET, 120);
    assert_eq!(SAVED_SLOTS, 8);
    assert_eq!(MIN_MESSAGE_BYTES, 120);
    assert_eq!(POLL_RETRIES, 200_000);
    assert_eq!(OPCODE_PAYLOAD_WORDS, [2, 3, 5, 1, 2, 0, 0, 0, 0]);
}

#[test]
fn encode_decode_round_trip_covers_every_opcode() {
    let commands = [
        0u32,
        0x1000,
        0x0000_00ff, // 0 write
        1,
        0x2000,
        0x0000_000f,
        0x0000_0050, // 1 modify
        2,
        0x3000,
        0x0000_00ff,
        0x0000_0003,
        0xdead,
        0xbeef, // 2 poll
        3,
        500, // 3 delay
        4,
        0x4000,
        7, // 4 store
        5,
        6,
        7,
        8,
    ];
    let bytes = message(&commands);
    assert_eq!(bytes.len(), COMMANDS_OFFSET + commands.len() * 4);

    let program = SequencerProgram::decode(&bytes).expect("decode");
    assert_eq!(program.command_end(), commands.len() as u32);
    assert_eq!(program.header().buffer_size, 1024);
    assert_eq!(program.header().saved, [0; SAVED_SLOTS]);
    assert_eq!(program.validate(), Ok(9));

    let mut index = 0usize;
    let mut seen = Vec::new();
    while index < commands.len() {
        let (instruction, next) = program.instruction(index).expect("instruction");
        assert_eq!(next, index + 1 + instruction.payload_words() as usize);
        seen.push(instruction);
        index = next;
    }
    assert_eq!(
        seen,
        vec![
            Instruction::Write {
                register: 0x1000,
                value: 0xff
            },
            Instruction::Modify {
                register: 0x2000,
                clear_mask: 0x0f,
                set_value: 0x50
            },
            Instruction::Poll {
                register: 0x3000,
                mask: 0xff,
                expected: 3
            },
            Instruction::Delay { microseconds: 500 },
            Instruction::Store {
                register: 0x4000,
                slot: 7
            },
            Instruction::CoreReset,
            Instruction::CoreStart,
            Instruction::CoreHalt,
            Instruction::CoreResume,
        ]
    );
}

#[test]
fn header_validation_matches_the_cpp() {
    assert_eq!(
        SequencerProgram::decode(&[0u8; 119]).unwrap_err(),
        SequencerError::TooShort { bytes: 119 }
    );

    let mut bytes = vec![0u8; 240];
    assert_eq!(
        SequencerProgram::decode(&bytes).unwrap_err(),
        SequencerError::ZeroBufferSize
    );

    // commandEnd >= bufferSize is rejected before any length arithmetic.
    bytes[PARAMS_OFFSET..PARAMS_OFFSET + 4].copy_from_slice(&16u32.to_le_bytes());
    bytes[PARAMS_OFFSET + 4..PARAMS_OFFSET + 8].copy_from_slice(&16u32.to_le_bytes());
    assert_eq!(
        SequencerProgram::decode(&bytes).unwrap_err(),
        SequencerError::CommandEndBeyondBuffer {
            command_end: 16,
            buffer_size: 16
        }
    );

    // 120 + commandEnd * 4 > messageBytes.
    bytes[PARAMS_OFFSET..PARAMS_OFFSET + 4].copy_from_slice(&64u32.to_le_bytes());
    bytes[PARAMS_OFFSET + 4..PARAMS_OFFSET + 8].copy_from_slice(&31u32.to_le_bytes());
    assert_eq!(
        SequencerProgram::decode(&bytes).unwrap_err(),
        SequencerError::CommandsBeyondMessage {
            command_end: 31,
            bytes: 240,
            need: 244
        }
    );
    let mut exact = vec![0u8; 244];
    exact[PARAMS_OFFSET..PARAMS_OFFSET + 4].copy_from_slice(&64u32.to_le_bytes());
    exact[PARAMS_OFFSET + 4..PARAMS_OFFSET + 8].copy_from_slice(&31u32.to_le_bytes());
    assert!(SequencerProgram::decode(&exact[..243]).is_err());
    let program = SequencerProgram::decode(&exact).expect("decode");
    assert_eq!(program.word(30), Some(0));
    assert_eq!(program.word(31), None);
}

#[test]
fn unknown_and_truncated_opcodes_are_reported_at_the_failing_word() {
    let commands = [0u32, 1, 2, 9];
    program!(bytes, prog, &commands);
    assert_eq!(bytes.len(), 120 + 16);
    assert_eq!(
        prog.instruction(3).unwrap_err(),
        SequencerError::UnknownOpcode {
            failed_index: 3,
            opcode: 9
        }
    );

    // opcode 2 needs 5 payload words; only 2 are present.
    let commands = [2u32, 0x3000, 0xff];
    program!(bytes, prog, &commands);
    assert_eq!(
        prog.instruction(0).unwrap_err(),
        SequencerError::TruncatedCommand {
            failed_index: 0,
            opcode: 2
        }
    );

    let commands: [u32; 0] = [];
    program!(bytes, prog, &commands);
    assert_eq!(prog.validate(), Ok(0));
    assert_eq!(
        prog.instruction(0).unwrap_err(),
        SequencerError::IndexPastEnd {
            index: 0,
            command_end: 0
        }
    );
}

#[test]
fn execute_write_modify_delay_and_store() {
    let commands = [
        0u32, 0x100, 0xabcd, 1, 0x200, 0x0f, 0x05, 3, 250, 4, 0x300, 7,
    ];
    program!(bytes, prog, &commands);
    let mut io = Mock::default().set(0x200, 0xf0).set(0x300, 0x1);
    let outcome = execute(&mut io, &prog, 0, 0);
    assert!(outcome.ok);
    assert_eq!(outcome.trace.commands, 4);
    assert_eq!(outcome.trace.writes, 1);
    assert_eq!(outcome.trace.modifies, 1);
    assert_eq!(outcome.trace.delays, 1);
    assert_eq!(outcome.trace.stores, 1);
    assert_eq!(outcome.trace.failed_index, 0);
    assert_eq!(io.last_write(0x100), Some(0xabcd));
    assert_eq!(io.last_write(0x200), Some(0xf5));
    assert_eq!(io.delay_count, 1);
    assert_eq!(io.delay_total, 250);
}

#[test]
fn execute_store_slot_out_of_range_fails() {
    let commands = [4u32, 0x300, 8];
    program!(bytes, prog, &commands);
    let mut io = Mock::default();
    let outcome = execute(&mut io, &prog, 0, 0);
    assert!(!outcome.ok);
    assert_eq!(outcome.trace.failed_index, 0);
    assert_eq!(outcome.trace.failed_opcode, 4);
    assert_eq!(outcome.trace.failed_register, 0x300);
    assert_eq!(outcome.trace.last_value, 0);
    assert_eq!(outcome.trace.stores, 1);
}

#[test]
fn execute_poll_success_and_timeout() {
    let commands = [2u32, 0x400, 0x7, 0x7, 0, 0];
    program!(bytes, prog, &commands);
    let mut io = Mock::default().set(0x400, 0x7);
    let outcome = execute(&mut io, &prog, 0, 0);
    assert!(outcome.ok);
    assert_eq!(outcome.trace.polls, 1);
    assert_eq!(io.delay_count, 0);

    // Never matches: the full 200000 x 10 us budget is spent.
    let mut io = Mock::default().set(0x400, 0);
    let outcome = execute(&mut io, &prog, 0, 0);
    assert!(!outcome.ok);
    assert_eq!(outcome.trace.failed_index, 0);
    assert_eq!(outcome.trace.failed_opcode, 2);
    assert_eq!(outcome.trace.failed_register, 0x400);
    assert_eq!(outcome.trace.last_value, 0);
    assert_eq!(io.delay_count, POLL_RETRIES);
    assert_eq!(io.delay_total, u64::from(POLL_RETRIES) * 10);

    // Read failure stops the poll immediately.
    let mut io = Mock::default().fail(0x400);
    let outcome = execute(&mut io, &prog, 0, 0);
    assert!(!outcome.ok);
    assert_eq!(io.delay_count, 0);
}

#[test]
fn execute_core_reset_matches_the_register_sequence() {
    let commands = [5u32];
    program!(bytes, prog, &commands);
    let mut io = Mock::default().force(seq_regs::GSP_BCR, 1);
    let outcome = execute(&mut io, &prog, 0x1234, 0);
    assert!(outcome.ok);
    assert_eq!(outcome.trace.core_reset, 1);
    assert_eq!(io.writes[0], (seq_regs::GSP_ENGINE_RESET, 1));
    assert_eq!(io.last_write(seq_regs::GSP_ENGINE_RESET), Some(0));
    assert_eq!(io.last_write(seq_regs::GSP_BCR), Some(0));
    assert_eq!(io.last_write(seq_regs::GSP_BOOT_ID), Some(0x1234));
    assert_eq!(
        io.last_write(falcon::FBIF_CTL),
        Some(seq_regs::FBIF_CTL_ENABLE)
    );
    assert_eq!(io.last_write(falcon::DMA_CTL), Some(0));

    // HWCFG2 idle bit never clears -> resetPulse times out after 5000 tries.
    let mut io = Mock::default().force(seq_regs::GSP_HWCFG2, 0x1000);
    let outcome = execute(&mut io, &prog, 0, 0);
    assert!(!outcome.ok);
    assert_eq!(outcome.trace.core_reset, 0);
    assert_eq!(outcome.trace.failed_index, 0);
    assert_eq!(outcome.trace.failed_opcode, 5);
    assert_eq!(io.delay_count, 5000);
}

#[test]
fn execute_core_start_uses_the_alias_when_bit6_is_set() {
    let commands = [6u32];
    program!(bytes, prog, &commands);
    let mut io = Mock::default().force(falcon::CPU_CTL, 1 << 6);
    assert!(execute(&mut io, &prog, 0, 0).ok);
    assert_eq!(io.last_write(falcon::CPU_CTL_ALIAS), Some(1 << 1));

    let mut io = Mock::default().force(falcon::CPU_CTL, 0);
    assert!(execute(&mut io, &prog, 0, 0).ok);
    assert_eq!(io.last_write(falcon::CPU_CTL), Some(1 << 1));

    let mut io = Mock::default().fail(falcon::CPU_CTL);
    let outcome = execute(&mut io, &prog, 0, 0);
    assert!(!outcome.ok);
    assert_eq!(outcome.trace.failed_opcode, 6);
}

#[test]
fn execute_core_halt_polls_halted_bit() {
    let commands = [7u32];
    program!(bytes, prog, &commands);
    let mut io = Mock::default().force(falcon::CPU_CTL, 1 << 4);
    let outcome = execute(&mut io, &prog, 0, 0);
    assert!(outcome.ok);
    assert_eq!(outcome.trace.core_halt, 1);

    let mut io = Mock::default().fail(falcon::CPU_CTL);
    let outcome = execute(&mut io, &prog, 0, 0);
    assert!(!outcome.ok);
    assert_eq!(outcome.trace.core_halt, 0);
    assert_eq!(outcome.trace.failed_opcode, 7);
}

#[test]
fn execute_core_resume_publishes_libos_args() {
    let commands = [8u32];
    program!(bytes, prog, &commands);
    let libos = 0x1234_5678_9abc_def0u64;
    let mut io = Mock::default()
        .force(seq_regs::SEC2_STATUS, seq_regs::SEC2_BOOTED)
        .force(sec2::MAILBOX0, 0);
    let outcome = execute(&mut io, &prog, 0, libos);
    assert!(outcome.ok);
    assert_eq!(outcome.trace.core_resume, 1);
    assert_eq!(io.last_write(seq_regs::GSP_BCR), Some(0x111));
    assert_eq!(io.last_write(sec2::MAILBOX0), Some(0x9abc_def0));
    assert_eq!(io.last_write(sec2::MAILBOX1), Some(0x1234_5678));
    assert_eq!(io.last_write(sec2::CPU_CTL), Some(1 << 1));

    // Non-zero SEC2 mailbox reply fails the hand-off.
    let mut io = Mock::default()
        .force(seq_regs::SEC2_STATUS, seq_regs::SEC2_BOOTED)
        .force(sec2::MAILBOX0, 5);
    let outcome = execute(&mut io, &prog, 0, libos);
    assert!(!outcome.ok);
    assert_eq!(outcome.trace.core_resume, 0);
    assert_eq!(outcome.trace.failed_opcode, 8);
    assert_eq!(outcome.trace.last_value, 0);
}

#[test]
fn execute_is_lazy_like_the_cpp() {
    // A valid write executes before the unknown opcode is rejected
    // (`NVGspControl.cpp:533-550` validates while executing).
    let commands = [0u32, 0x100, 1, 9];
    program!(bytes, prog, &commands);
    let mut io = Mock::default();
    let outcome = execute(&mut io, &prog, 0, 0);
    assert!(!outcome.ok);
    assert_eq!(outcome.trace.commands, 1);
    assert_eq!(outcome.trace.writes, 1);
    assert_eq!(io.last_write(0x100), Some(1));
    assert_eq!(outcome.trace.failed_index, 3);
    assert_eq!(outcome.trace.failed_opcode, 9);
}

#[test]
fn encoder_rejects_impossible_headers() {
    let mut out = [0u8; 256];
    assert_eq!(
        encode_message(&mut out, 0, [0; 8], &[]).unwrap_err(),
        SequencerError::CommandEndBeyondBuffer {
            command_end: 0,
            buffer_size: 0
        }
    );
    assert_eq!(
        encode_message(&mut out, 4, [0; 8], &[0, 1, 2, 3]).unwrap_err(),
        SequencerError::CommandEndBeyondBuffer {
            command_end: 4,
            buffer_size: 4
        }
    );
    let mut tiny = [0u8; 128];
    assert_eq!(
        encode_message(&mut tiny, 64, [0; 8], &[0, 1, 2]).unwrap_err(),
        SequencerError::OutputTooSmall {
            bytes: 128,
            need: 132
        }
    );
    assert_eq!(
        encode_message(&mut out, 64, [1; 8], &[3, 7]).expect("encode"),
        128
    );
    assert_eq!(
        out[COMMANDS_OFFSET..COMMANDS_OFFSET + 8],
        [3, 0, 0, 0, 7, 0, 0, 0]
    );
    assert_eq!(&out[PARAMS_OFFSET + 8..PARAMS_OFFSET + 12], &[1, 0, 0, 0]);
}
