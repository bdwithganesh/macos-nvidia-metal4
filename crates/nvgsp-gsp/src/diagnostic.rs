//! Diagnostic RPC whitelist.
//!
//! Ported from `NVGspCore/NVGspDiagnostic615.hpp:5-56`. The native615 runtime
//! only admits three RM RPC functions while the normal engine/channel state is
//! paused: 76 (control), 103 (allocate) and 10 (free). Functions 14 and 15 are
//! explicitly refused, and everything else is refused by default.

use alloc::vec::Vec;

use crate::abi::{CONTROL_HEADER_BYTES, ControlHeader615, Error, LIFECYCLE_CLIENT_615, read_u32};
use crate::abi::{
    RPC_FUNCTION_ALLOC, RPC_FUNCTION_CONTROL, RPC_FUNCTION_FREE, USER_RPC_MAX_PAYLOAD,
    diagnostic_baseline_615, diagnostic_handle_615,
};

/// Every RM RPC function the diagnostic admission gate accepts.
pub const DIAGNOSTIC_ALLOWED_FUNCTIONS: [u32; 3] =
    [RPC_FUNCTION_FREE, RPC_FUNCTION_CONTROL, RPC_FUNCTION_ALLOC];

/// Maximum class list bytes (`kClassList615Capacity * 4`).
pub const DIAGNOSTIC_CLASS_LIST_MAX_615: usize = 200 * 4;

/// `AllocHeader615` (`NVGspLifecycle615.hpp:7-9`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AllocHeader615 {
    /// Client handle.
    pub client: u32,
    /// Parent handle.
    pub parent: u32,
    /// Object handle.
    pub object: u32,
    /// Object class.
    pub object_class: u32,
    /// RM status.
    pub status: u32,
    /// Params bytes.
    pub params_bytes: u32,
    /// Flags.
    pub flags: u32,
    /// Reserved, must be zero.
    pub reserved: u32,
}

impl AllocHeader615 {
    /// Structure size.
    pub const BYTES: usize = 32;

    /// Parses a 32-byte header.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: bytes.len(),
            });
        }
        Ok(Self {
            client: read_u32(bytes, 0)?,
            parent: read_u32(bytes, 4)?,
            object: read_u32(bytes, 8)?,
            object_class: read_u32(bytes, 12)?,
            status: read_u32(bytes, 16)?,
            params_bytes: read_u32(bytes, 20)?,
            flags: read_u32(bytes, 24)?,
            reserved: read_u32(bytes, 28)?,
        })
    }

    /// Writes the header.
    pub fn write_into(&self, out: &mut [u8]) -> Result<(), Error> {
        if out.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: out.len(),
            });
        }
        let words = [
            self.client,
            self.parent,
            self.object,
            self.object_class,
            self.status,
            self.params_bytes,
            self.flags,
            self.reserved,
        ];
        for (i, word) in words.iter().enumerate() {
            crate::abi::write_u32(out, i * 4, *word)?;
        }
        Ok(())
    }

    /// Encodes a complete `[header][params]` allocate payload.
    pub fn encode(&self, params: &[u8]) -> Result<Vec<u8>, Error> {
        let mut out = alloc::vec![0u8; Self::BYTES + params.len()];
        self.write_into(&mut out)?;
        out[Self::BYTES..].copy_from_slice(params);
        Ok(out)
    }
}

/// `FreeParams615` (`NVGspLifecycle615.hpp:16`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FreeParams615 {
    /// Client handle.
    pub client: u32,
    /// Parent handle.
    pub parent: u32,
    /// Object handle.
    pub object: u32,
    /// RM status.
    pub status: u32,
}

impl FreeParams615 {
    /// Structure size.
    pub const BYTES: usize = 16;

    /// Parses a 16-byte payload.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() != Self::BYTES {
            return Err(Error::LengthMismatch {
                expected: Self::BYTES,
                got: bytes.len(),
            });
        }
        Ok(Self {
            client: read_u32(bytes, 0)?,
            parent: read_u32(bytes, 4)?,
            object: read_u32(bytes, 8)?,
            status: read_u32(bytes, 12)?,
        })
    }

    /// Writes the payload.
    pub fn write_into(&self, out: &mut [u8]) -> Result<(), Error> {
        if out.len() < Self::BYTES {
            return Err(Error::ShortBuffer {
                need: Self::BYTES,
                got: out.len(),
            });
        }
        crate::abi::write_u32(out, 0, self.client)?;
        crate::abi::write_u32(out, 4, self.parent)?;
        crate::abi::write_u32(out, 8, self.object)?;
        crate::abi::write_u32(out, 12, self.status)
    }
}

/// Faithful port of `diagnosticRequest615`.
///
/// `payload` is the RM RPC params block (for function 76 that is the 40-byte
/// control header plus params); `classes` is the class list captured from the
/// device query and is only consulted for function 103.
#[must_use]
pub fn diagnostic_request_615(function: u32, payload: &[u8], classes: &[u8]) -> bool {
    if payload.len() > USER_RPC_MAX_PAYLOAD {
        return false;
    }
    // Actual bare-metal GSP rejected legacy RM-only 14 with INVALID_FUNCTION.
    if function == 14 || function == 15 {
        return false;
    }
    match function {
        RPC_FUNCTION_CONTROL => {
            if payload.len() < CONTROL_HEADER_BYTES {
                return false;
            }
            let Ok(header) = ControlHeader615::parse(payload) else {
                return false;
            };
            header.client == LIFECYCLE_CLIENT_615
                && diagnostic_handle_615(header.object)
                && header.command != 0
                && header.status == 0
                && header.rpc_flags == 0
                && header.control_flags == 0
                && header.access_right == 0
                && header.reserved == 0
                && header.params_bytes as usize == payload.len() - CONTROL_HEADER_BYTES
        }
        RPC_FUNCTION_ALLOC => {
            if payload.len() < AllocHeader615::BYTES
                || classes.is_empty()
                || classes.len() % 4 != 0
                || classes.len() > DIAGNOSTIC_CLASS_LIST_MAX_615
            {
                return false;
            }
            let Ok(header) = AllocHeader615::parse(payload) else {
                return false;
            };
            if header.client != LIFECYCLE_CLIENT_615
                || !diagnostic_handle_615(header.parent)
                || !diagnostic_handle_615(header.object)
                || diagnostic_baseline_615(header.object)
                || header.status != 0
                || header.flags != 0
                || header.reserved != 0
                || header.params_bytes as usize != payload.len() - AllocHeader615::BYTES
            {
                return false;
            }
            classes
                .chunks_exact(4)
                .any(|chunk| chunk == header.object_class.to_le_bytes())
        }
        RPC_FUNCTION_FREE => {
            let Ok(header) = FreeParams615::parse(payload) else {
                return false;
            };
            header.client == LIFECYCLE_CLIENT_615
                && header.parent == 0
                && header.status == 0
                && diagnostic_handle_615(header.object)
                && !diagnostic_baseline_615(header.object)
        }
        _ => false,
    }
}

/// Convenience wrapper that also rejects functions outside the whitelist
/// before inspecting the payload.
#[must_use]
pub fn diagnostic_function_allowed(function: u32) -> bool {
    DIAGNOSTIC_ALLOWED_FUNCTIONS.contains(&function)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::abi::{DISPLAY_COMMON_615, LIFECYCLE_DEVICE_615};

    fn control_payload(object: u32, command: u32, params: &[u8]) -> Vec<u8> {
        let header =
            ControlHeader615::request(LIFECYCLE_CLIENT_615, object, command, params.len() as u32);
        let mut out = alloc::vec![0u8; CONTROL_HEADER_BYTES + params.len()];
        header.write_into(&mut out).unwrap();
        out[CONTROL_HEADER_BYTES..].copy_from_slice(params);
        out
    }

    #[test]
    fn control_function_is_allowed_on_diagnostic_object() {
        let payload = control_payload(DISPLAY_COMMON_615, 0x730108, &[0u8; 16]);
        assert!(diagnostic_request_615(76, &payload, &[]));
    }

    #[test]
    fn control_function_rejects_non_lifecycle_client() {
        let mut payload = control_payload(DISPLAY_COMMON_615, 0x730108, &[0u8; 16]);
        payload[0..4].copy_from_slice(&LIFECYCLE_DEVICE_615.to_le_bytes());
        assert!(!diagnostic_request_615(76, &payload, &[]));
    }

    #[test]
    fn control_function_rejects_params_size_mismatch() {
        let mut payload = control_payload(DISPLAY_COMMON_615, 0x730108, &[0u8; 16]);
        payload[16..20].copy_from_slice(&8u32.to_le_bytes());
        assert!(!diagnostic_request_615(76, &payload, &[]));
    }

    #[test]
    fn legacy_page_table_functions_are_refused() {
        assert!(!diagnostic_request_615(14, &[0u8; 40], &[]));
        assert!(!diagnostic_request_615(15, &[0u8; 40], &[]));
    }
}
