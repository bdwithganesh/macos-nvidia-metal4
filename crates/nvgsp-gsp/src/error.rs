//! Error and status types for the 615 GSP control protocol.
//!
//! Status precedence mirrors `smIssueRateReply615`
//! (`NVGspCore/NVGspSmRate615.hpp:58`): RPC result, then private result, then
//! the control header status. `rpcFlags` is a separate failure bit and is not
//! folded into the numeric status.

use core::fmt;

/// Decoded failure status of a control reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    /// RPC message result (`record + 40`).
    pub rpc: u32,
    /// RPC private result (`record + 44`).
    pub private: u32,
    /// Control header status (`ControlHeader615::status`).
    pub control: u32,
    /// Control header `rpcFlags`.
    pub rpc_flags: u32,
}

impl Status {
    /// Builds a status from the three result words plus `rpcFlags`.
    #[must_use]
    pub const fn new(rpc: u32, private: u32, control: u32, rpc_flags: u32) -> Self {
        Self {
            rpc,
            private,
            control,
            rpc_flags,
        }
    }

    /// True when every result word and `rpcFlags` is zero.
    #[must_use]
    pub const fn is_success(&self) -> bool {
        self.rpc == 0 && self.private == 0 && self.control == 0 && self.rpc_flags == 0
    }

    /// The first non-zero status word, in the C++ precedence order.
    #[must_use]
    pub const fn first(&self) -> u32 {
        if self.rpc != 0 {
            self.rpc
        } else if self.private != 0 {
            self.private
        } else {
            self.control
        }
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "rpc=0x{:08x} private=0x{:08x} control=0x{:08x} rpcFlags=0x{:08x}",
            self.rpc, self.private, self.control, self.rpc_flags
        )
    }
}

/// Errors produced by the codecs and typed builders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// A fixed-size record was shorter than the ABI requires.
    ShortBuffer {
        /// Minimum number of bytes needed.
        need: usize,
        /// Bytes actually supplied.
        got: usize,
    },
    /// A fixed magic/version word did not match.
    BadMagic {
        /// Field name.
        field: &'static str,
        /// ABI value.
        expected: u32,
        /// Value found in the record.
        got: u32,
    },
    /// An RPC length field is inconsistent with the supplied buffer.
    BadLength {
        /// The length word from the record.
        length: u32,
        /// The total record size supplied by the caller.
        total: usize,
    },
    /// The record length is not the exact length this command requires.
    LengthMismatch {
        /// Required length.
        expected: usize,
        /// Actual length.
        got: usize,
    },
    /// The reply echoed a different client/object/command/params size.
    Mismatch {
        /// Field name.
        field: &'static str,
        /// Requested value.
        expected: u32,
        /// Echoed value.
        got: u32,
    },
    /// A reserved field that the ABI requires to be zero was not zero.
    NonZeroReserved,
    /// The params block exceeds what the transport accepts.
    ParamsTooLarge {
        /// Maximum accepted bytes.
        max: usize,
        /// Bytes supplied.
        got: usize,
    },
    /// The command ring cannot accept the record without overwriting an
    /// unconsumed slot.
    QueueFull {
        /// Slots currently between the consumer tail and the producer.
        used: u32,
        /// Slots the new record needs.
        elements: u32,
    },
    /// A value outside the ABI's allowed set.
    Invalid(&'static str),
    /// A control reply completed with a non-success status.
    Status(Status),
    /// The operation exists in the C++ tree but is intentionally not ported
    /// (see `docs/PORT-nvgsp-gsp.md`).
    Unsupported(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ShortBuffer { need, got } => {
                write!(f, "short buffer: need {need} bytes, got {got}")
            }
            Self::BadMagic {
                field,
                expected,
                got,
            } => write!(f, "bad {field}: expected 0x{expected:08x}, got 0x{got:08x}"),
            Self::BadLength { length, total } => {
                write!(f, "bad RPC length {length} for a {total}-byte record")
            }
            Self::LengthMismatch { expected, got } => {
                write!(f, "reply length {got}, expected exactly {expected}")
            }
            Self::Mismatch {
                field,
                expected,
                got,
            } => write!(
                f,
                "{field} mismatch: expected 0x{expected:08x}, got 0x{got:08x}"
            ),
            Self::NonZeroReserved => f.write_str("reserved field is not zero"),
            Self::ParamsTooLarge { max, got } => {
                write!(
                    f,
                    "params {got} bytes exceeds the {max}-byte transport limit"
                )
            }
            Self::QueueFull { used, elements } => {
                write!(
                    f,
                    "command queue has {used} used slots, record needs {elements}"
                )
            }
            Self::Invalid(what) => write!(f, "invalid value: {what}"),
            Self::Status(status) => write!(f, "RM refused the request: {status}"),
            Self::Unsupported(what) => write!(f, "not ported: {what}"),
        }
    }
}

impl core::error::Error for Error {}
