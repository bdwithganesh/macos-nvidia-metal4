//! Control request builder and reply decoder.
//!
//! Ported from `NVGspCore/NVGspControlAbi615.hpp:38-84` (`buildControl615`,
//! `decodeControlReply615`) and the native call sites in
//! `NVGspControl/NVGspControl.cpp:4520-4533`, `6741-6785`,
//! `NVGspControl/NVGspIsolation615.inc:1681-1697`.

use alloc::vec;
use alloc::vec::Vec;

use crate::abi::{
    CONTROL_HEADER_BYTES, CONTROL_REPLY_OVERHEAD, ControlHeader615, Error,
    RECORD_TO_CONTROL_OFFSET, RPC_FUNCTION_CONTROL, RPC_HEADER_VERSION, RPC_SIGNATURE,
    USER_RPC_MAX_PAYLOAD, read_u32, write_u32,
};
use crate::error::Status;

/// Identity a reply must echo for a given request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpectedControl {
    /// Client handle the request used.
    pub client: u32,
    /// Object handle the request used.
    pub object: u32,
    /// Command the request used.
    pub command: u32,
    /// Params size the request used.
    pub params_bytes: u32,
}

impl ExpectedControl {
    /// Builds the expectation for an existing request payload.
    #[must_use]
    pub fn for_params(client: u32, object: u32, command: u32, params: &[u8]) -> Self {
        Self {
            client,
            object,
            command,
            params_bytes: params.len() as u32,
        }
    }
}

/// Largest params block accepted after the 40-byte header keeps the whole
/// control payload inside `userRpcImpl`'s 3900-byte transport limit.
pub const MAX_CONTROL_PARAMS: usize = USER_RPC_MAX_PAYLOAD - CONTROL_HEADER_BYTES;

/// Builds one `[40-byte header][params]` control payload.
///
/// The result is what `userRpcImpl(76, payload, ..)` enqueues
/// (`NVGspControl.cpp:2743`). The whole payload must fit the 3900-byte
/// transport limit (`NVGspControl.cpp:2703`).
pub fn build_control(
    client: u32,
    object: u32,
    command: u32,
    params: &[u8],
) -> Result<Vec<u8>, Error> {
    if params.len() > MAX_CONTROL_PARAMS {
        return Err(Error::ParamsTooLarge {
            max: MAX_CONTROL_PARAMS,
            got: params.len(),
        });
    }
    let mut out = vec![0u8; CONTROL_HEADER_BYTES + params.len()];
    ControlHeader615::request(client, object, command, params.len() as u32).write_into(&mut out)?;
    out[CONTROL_HEADER_BYTES..].copy_from_slice(params);
    Ok(out)
}

/// Builds a control payload into a caller-supplied buffer.
///
/// Returns the number of bytes written. Unlike [`build_control`] this does not
/// apply the `userRpcImpl` 3900-byte transport limit; it only checks the
/// buffer.
pub fn build_control_into(
    out: &mut [u8],
    client: u32,
    object: u32,
    command: u32,
    params: &[u8],
) -> Result<usize, Error> {
    let need = CONTROL_HEADER_BYTES
        .checked_add(params.len())
        .ok_or(Error::ParamsTooLarge {
            max: usize::MAX,
            got: params.len(),
        })?;
    if out.len() < need {
        return Err(Error::ShortBuffer {
            need,
            got: out.len(),
        });
    }
    ControlHeader615::request(client, object, command, params.len() as u32)
        .write_into(&mut out[..CONTROL_HEADER_BYTES])?;
    out[CONTROL_HEADER_BYTES..need].copy_from_slice(params);
    Ok(need)
}

/// A decoded control reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlReply<'a> {
    /// Echoed control header.
    pub header: ControlHeader615,
    /// RPC result (`record + 40`).
    pub rpc_result: u32,
    /// RPC private result (`record + 44`).
    pub private_result: u32,
    /// Echoed params.
    pub params: &'a [u8],
}

impl ControlReply<'_> {
    /// The ABI's success predicate (`NVGspControlAbi615.hpp:55-58`): every
    /// result word and `rpcFlags` must be zero.
    #[must_use]
    pub fn successful(&self) -> bool {
        self.rpc_result == 0
            && self.private_result == 0
            && self.header.status == 0
            && self.header.rpc_flags == 0
    }

    /// Status with the C++ precedence (RPC, private, control).
    #[must_use]
    pub fn status(&self) -> Status {
        Status::new(
            self.rpc_result,
            self.private_result,
            self.header.status,
            self.header.rpc_flags,
        )
    }

    /// Converts a refused reply into [`Error::Status`].
    pub fn require_success(&self) -> Result<(), Error> {
        if self.successful() {
            Ok(())
        } else {
            Err(Error::Status(self.status()))
        }
    }
}

/// Decodes a raw status-queue record.
///
/// The record layout is the one `pollStatusLocked` sees
/// (`NVGspControl.cpp:8299-8482`): a 24-byte `GspQueueElementHeader`, a
/// 32-byte `RpcMessageHeader`, a 40-byte `ControlHeader615`, then params.
/// Trailing bytes are allowed, exactly like `decodeControlReply615`.
pub fn decode_control_reply<'a>(
    record: &'a [u8],
    expected: ExpectedControl,
) -> Result<ControlReply<'a>, Error> {
    let control_off = RECORD_TO_CONTROL_OFFSET;
    let minimum = control_off + CONTROL_HEADER_BYTES;
    if record.len() < minimum {
        return Err(Error::ShortBuffer {
            need: minimum,
            got: record.len(),
        });
    }

    // `decodeControlReply615` checks the RPC magic before anything else.
    let version = read_u32(record, 24)?;
    if version != RPC_HEADER_VERSION {
        return Err(Error::BadMagic {
            field: "rpc.headerVersion",
            expected: RPC_HEADER_VERSION,
            got: version,
        });
    }
    let signature = read_u32(record, 28)?;
    if signature != RPC_SIGNATURE {
        return Err(Error::BadMagic {
            field: "rpc.signature",
            expected: RPC_SIGNATURE,
            got: signature,
        });
    }
    let function = read_u32(record, 36)?;
    if function != RPC_FUNCTION_CONTROL {
        return Err(Error::Mismatch {
            field: "rpc.function",
            expected: RPC_FUNCTION_CONTROL,
            got: function,
        });
    }
    let length = read_u32(record, 32)?;
    let length_ok_min = 32 + CONTROL_HEADER_BYTES;
    // C++: `length > bytes - 24`; the caller-side subtraction is safe because
    // `record.len() >= 96` here.
    if (length as usize) < length_ok_min || (length as usize) > record.len() - 24 {
        return Err(Error::BadLength {
            length,
            total: record.len(),
        });
    }

    let header = ControlHeader615::parse(&record[control_off..control_off + CONTROL_HEADER_BYTES])?;
    if header.client != expected.client {
        return Err(Error::Mismatch {
            field: "control.client",
            expected: expected.client,
            got: header.client,
        });
    }
    if header.object != expected.object {
        return Err(Error::Mismatch {
            field: "control.object",
            expected: expected.object,
            got: header.object,
        });
    }
    if header.command != expected.command {
        return Err(Error::Mismatch {
            field: "control.command",
            expected: expected.command,
            got: header.command,
        });
    }
    if header.params_bytes != expected.params_bytes {
        return Err(Error::Mismatch {
            field: "control.paramsBytes",
            expected: expected.params_bytes,
            got: header.params_bytes,
        });
    }
    if header.params_bytes as usize > (length as usize) - 32 - CONTROL_HEADER_BYTES {
        return Err(Error::BadLength {
            length,
            total: record.len(),
        });
    }
    if header.reserved != 0 {
        return Err(Error::NonZeroReserved);
    }

    let params_start = control_off + CONTROL_HEADER_BYTES;
    let params_end = params_start + header.params_bytes as usize;
    Ok(ControlReply {
        header,
        rpc_result: read_u32(record, 40)?,
        private_result: read_u32(record, 44)?,
        params: &record[params_start..params_end],
    })
}

/// Decodes a reply that must be exactly `96 + paramsBytes` bytes.
///
/// The native615 call sites require the exact size before accepting a reply
/// (`NVGspControl.cpp:4527`, `6763`; `NVGspIsolation615.inc:1689`).
pub fn decode_control_reply_exact<'a>(
    record: &'a [u8],
    expected: ExpectedControl,
) -> Result<ControlReply<'a>, Error> {
    let required = CONTROL_REPLY_OVERHEAD + expected.params_bytes as usize;
    if record.len() != required {
        return Err(Error::LengthMismatch {
            expected: required,
            got: record.len(),
        });
    }
    decode_control_reply(record, expected)
}

/// Encodes the params of a control reply record for tests and shims.
///
/// This is the inverse of [`decode_control_reply`] and is useful to build
/// fixtures without duplicating offsets. It is not used by the ported
/// runtime paths.
pub fn encode_control_reply(
    expected: ExpectedControl,
    params: &[u8],
    rpc_result: u32,
    private_result: u32,
    status: u32,
    rpc_flags: u32,
    sequence: u32,
) -> Result<Vec<u8>, Error> {
    if params.len() != expected.params_bytes as usize {
        return Err(Error::Mismatch {
            field: "control.paramsBytes",
            expected: expected.params_bytes,
            got: params.len() as u32,
        });
    }
    let rpc_bytes = 32 + CONTROL_HEADER_BYTES + params.len();
    let mut out = vec![0u8; 24 + rpc_bytes];

    let element = crate::abi::GspQueueElementHeader {
        mctp_magic: crate::abi::MCTP_MAGIC,
        mctp_payload_size: (rpc_bytes + crate::abi::QUEUE_ELEMENT_HEADER_BYTES) as u32,
        mctp_header: crate::abi::MCTP_HEADER,
        nvdm_header: crate::abi::NVDM_HEADER,
        nvdm_payload_size: rpc_bytes as u32,
        reserved: 0,
    };
    element.write_into(&mut out)?;

    let rpc = crate::abi::RpcMessageHeader {
        header_version: RPC_HEADER_VERSION,
        signature: RPC_SIGNATURE,
        length: rpc_bytes as u32,
        function: RPC_FUNCTION_CONTROL,
        result: rpc_result,
        private_result,
        sequence,
        spare: 0,
    };
    rpc.write_into(&mut out[24..24 + 32])?;

    let header = ControlHeader615 {
        client: expected.client,
        object: expected.object,
        command: expected.command,
        status,
        params_bytes: expected.params_bytes,
        rpc_flags,
        control_flags: 0,
        access_right: 0,
        reserved: 0,
    };
    header.write_into(&mut out[RECORD_TO_CONTROL_OFFSET..])?;
    out[CONTROL_REPLY_OVERHEAD..].copy_from_slice(params);
    Ok(out)
}

/// Reads a single `u32` from a params block.
pub fn params_u32(params: &[u8], offset: usize) -> Result<u32, Error> {
    read_u32(params, offset)
}

/// Writes a single `u32` into a params block.
pub fn write_params_u32(params: &mut [u8], offset: usize, value: u32) -> Result<(), Error> {
    write_u32(params, offset, value)
}
