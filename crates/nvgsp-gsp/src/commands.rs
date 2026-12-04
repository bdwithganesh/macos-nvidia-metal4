//! Typed control commands ported from the 615 call sites.
//!
//! Each builder returns the exact `[40-byte ControlHeader615][params]` block
//! that `userRpcImpl(76, ..)` expects. Each decoder validates the echoed
//! control header and applies the RM status.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::abi::{
    CONTROL_HEADER_BYTES, DISPLAY_COMMON_615, DISPLAY_DP_DEFAULT_615, Error, LIFECYCLE_CLIENT_615,
    LIFECYCLE_SUBDEVICE_615, read_u32, write_u32,
};
use crate::control::{
    ControlReply, ExpectedControl, build_control, decode_control_reply_exact, params_u32,
};
use crate::error::Status;

// ---------------------------------------------------------------------------
// PERF_GET_CURRENT_PSTATE (0x20802068)
// ---------------------------------------------------------------------------

/// `NV2080_CTRL_CMD_PERF_GET_CURRENT_PSTATE`.
///
/// Sources: `NVGspControl.cpp:2087` (ping), `4605` (native boost read-back),
/// `15595` (phase 222), `6157` (resume probe).
pub const PERF_GET_CURRENT_PSTATE_615: u32 = 0x2080_2068;

/// PERF_GET_CURRENT_PSTATE request: four zeroed param bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PstateQuery {
    /// Client handle.
    pub client: u32,
    /// Subdevice handle.
    pub object: u32,
}

impl PstateQuery {
    /// Request on the lifecycle subdevice, as every C++ call site does.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            client: LIFECYCLE_CLIENT_615,
            object: LIFECYCLE_SUBDEVICE_615,
        }
    }

    /// Request with explicit handles.
    #[must_use]
    pub const fn with_handles(client: u32, object: u32) -> Self {
        Self { client, object }
    }

    /// Encodes the control payload.
    pub fn build(&self) -> Result<Vec<u8>, Error> {
        build_control(
            self.client,
            self.object,
            PERF_GET_CURRENT_PSTATE_615,
            &[0u8; 4],
        )
    }

    /// The expectation a reply must satisfy.
    #[must_use]
    pub const fn expected(&self) -> ExpectedControl {
        ExpectedControl {
            client: self.client,
            object: self.object,
            command: PERF_GET_CURRENT_PSTATE_615,
            params_bytes: 4,
        }
    }

    /// Decodes the pinned P-state.
    pub fn decode(&self, record: &[u8]) -> Result<u32, Error> {
        let reply = decode_control_reply_exact(record, self.expected())?;
        reply.require_success()?;
        params_u32(reply.params, 0)
    }

    /// Decodes an already-parsed reply.
    pub fn decode_reply(&self, reply: &ControlReply<'_>) -> Result<u32, Error> {
        reply.require_success()?;
        if reply.params.len() != 4 {
            return Err(Error::Mismatch {
                field: "control.paramsBytes",
                expected: 4,
                got: reply.params.len() as u32,
            });
        }
        params_u32(reply.params, 0)
    }
}

impl Default for PstateQuery {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// BOOST_SET_2X / BOOST_SET_3X (0x20800a9a / 0x20800a9b)
// ---------------------------------------------------------------------------

/// `NV2080_CTRL_CMD_INTERNAL_PERF_BOOST_SET_2X` (`BOOST_TO_MAX`).
pub const BOOST_SET_2X_615: u32 = 0x2080_0a9a;
/// `NV2080_CTRL_CMD_INTERNAL_PERF_BOOST_SET_3X`.
pub const BOOST_SET_3X_615: u32 = 0x2080_0a9b;

/// Boost selector written into `params[0]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoostMode {
    /// `BOOST_TO_MAX`, value 2.
    ToMax2x,
    /// `BOOST_SET_3X`, value 3.
    Pinned3x,
}

impl BoostMode {
    /// The RM command for this mode.
    #[must_use]
    pub const fn command(self) -> u32 {
        match self {
            Self::ToMax2x => BOOST_SET_2X_615,
            Self::Pinned3x => BOOST_SET_3X_615,
        }
    }

    /// The `params[0]` selector.
    #[must_use]
    pub const fn selector(self) -> u8 {
        match self {
            Self::ToMax2x => 2,
            Self::Pinned3x => 3,
        }
    }
}

/// BOOST_SET request: `u8 mode, u8[3] pad, u32 seconds` (8 bytes).
///
/// Sources: `NVGspControl.cpp:4591-4595` (native path) and `4610-4622`
/// (legacy path, same params).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoostSet {
    /// Boost mode.
    pub mode: BoostMode,
    /// Duration in seconds.
    pub seconds: u32,
}

impl BoostSet {
    /// `BOOST_TO_MAX` for three seconds (`NVGspControl.cpp:4620-4621`).
    #[must_use]
    pub const fn to_max() -> Self {
        Self {
            mode: BoostMode::ToMax2x,
            seconds: 3,
        }
    }

    /// Indefinite `BOOST_SET_3X` (`NVGspControl.cpp:4592-4593`, `15578-15580`).
    #[must_use]
    pub const fn pinned() -> Self {
        Self {
            mode: BoostMode::Pinned3x,
            seconds: 0xffff_ffff,
        }
    }

    /// Explicit mode and duration.
    #[must_use]
    pub const fn with(mode: BoostMode, seconds: u32) -> Self {
        Self { mode, seconds }
    }

    /// The 8-byte params block.
    #[must_use]
    pub fn params(&self) -> [u8; 8] {
        let mut params = [0u8; 8];
        params[0] = self.mode.selector();
        params[4..8].copy_from_slice(&self.seconds.to_le_bytes());
        params
    }

    /// Encodes the control payload.
    pub fn build(&self) -> Result<Vec<u8>, Error> {
        build_control(
            LIFECYCLE_CLIENT_615,
            LIFECYCLE_SUBDEVICE_615,
            self.mode.command(),
            &self.params(),
        )
    }

    /// The expectation a reply must satisfy.
    #[must_use]
    pub const fn expected(&self) -> ExpectedControl {
        ExpectedControl {
            client: LIFECYCLE_CLIENT_615,
            object: LIFECYCLE_SUBDEVICE_615,
            command: self.mode.command(),
            params_bytes: 8,
        }
    }

    /// Confirms the reply; the C++ never reads boost reply params
    /// (`NVGspControl.cpp:4596-4600`).
    pub fn decode_ack(&self, record: &[u8]) -> Result<(), Error> {
        decode_control_reply_exact(record, self.expected())?.require_success()
    }
}

// ---------------------------------------------------------------------------
// DP AUX (NV0073_CTRL_CMD_DP_AUXCH_CTRL 0x731341)
// ---------------------------------------------------------------------------

/// `NV0073_CTRL_CMD_DP_AUXCH_CTRL`.
///
/// Sources: `NVGspControl.cpp:5320` (SET_POWER), `6750` (DPCD read),
/// `15656-15680` (EDID).
pub const DP_AUXCH_CTRL_615: u32 = 0x0073_1341;

/// Size of the AUX params block.
pub const DP_AUX_PARAMS_BYTES: usize = 48;
/// Offset of the 16-byte data buffer in AUX params (`NVGspControl.cpp:6775`).
pub const DP_AUX_DATA_OFFSET: usize = 20;
/// Offset of the transfer size / bytes-done word (`NVGspControl.cpp:6759`).
pub const DP_AUX_SIZE_OFFSET: usize = 36;
/// Offset of the reply code word (legacy decoder `reply + 144` with params at
/// 104, i.e. `params + 40`, `NVGspControl.cpp:5339`).
pub const DP_AUX_REPLY_OFFSET: usize = 40;

/// AUX transaction command bytes (`NVGspControl.cpp:5320`, `6755`,
/// `15666-15674`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum AuxCommand {
    /// `0x9`: AUX read.
    AuxRead = 0x9,
    /// `0x8`: AUX write.
    AuxWrite = 0x8,
    /// `0x5`: I2C-over-AUX read with MOT.
    I2cReadMot = 0x5,
    /// `0x1`: I2C-over-AUX read.
    I2cRead = 0x1,
    /// `0x4`: I2C-over-AUX write with MOT.
    I2cWriteMot = 0x4,
}

impl AuxCommand {
    /// Raw command word.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self as u32
    }
}

/// DP AUX params (`NV0073_CTRL_DP_AUXCH_CTRL_PARAMS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpAuxParams {
    /// Display id (`params + 4`).
    pub display_id: u32,
    /// Transaction command (`params + 12`).
    pub command: AuxCommand,
    /// DPCD / I2C address (`params + 16`).
    pub address: u32,
    /// Read length minus one, or zero for writes (`params + 36`).
    pub size: u32,
    /// 16-byte data buffer (`params + 20`).
    pub data: [u8; 16],
}

impl DpAuxParams {
    /// AUX read of `len` bytes (1..=16); `size = len - 1`
    /// (`NVGspControl.cpp:6755-6759`).
    pub fn read(display_id: u32, address: u32, len: u8) -> Result<Self, Error> {
        Self::read_with(AuxCommand::AuxRead, display_id, address, len)
    }

    /// I2C-over-AUX read of `len` bytes (1..=16)
    /// (`NVGspControl.cpp:15674-15680`).
    pub fn i2c_read(display_id: u32, address: u32, len: u8) -> Result<Self, Error> {
        Self::read_with(AuxCommand::I2cReadMot, display_id, address, len)
    }

    /// Shared read constructor; only read commands are accepted.
    pub fn read_with(
        command: AuxCommand,
        display_id: u32,
        address: u32,
        len: u8,
    ) -> Result<Self, Error> {
        if !matches!(
            command,
            AuxCommand::AuxRead | AuxCommand::I2cReadMot | AuxCommand::I2cRead
        ) {
            return Err(Error::Invalid("AUX read requires a read command"));
        }
        if len == 0 || len > 16 {
            return Err(Error::Invalid("AUX read length must be 1..=16"));
        }
        Ok(Self {
            display_id,
            command,
            address,
            size: u32::from(len - 1),
            data: [0u8; 16],
        })
    }

    /// I2C-over-AUX offset write with MOT (`NVGspControl.cpp:15668-15672`).
    #[must_use]
    pub fn i2c_write_mot(display_id: u32, address: u32, offset: u8) -> Self {
        let mut data = [0u8; 16];
        data[0] = offset;
        Self {
            display_id,
            command: AuxCommand::I2cWriteMot,
            address,
            size: 0,
            data,
        }
    }

    /// Writes the 48-byte params block.
    #[must_use]
    pub fn to_bytes(&self) -> [u8; DP_AUX_PARAMS_BYTES] {
        let mut out = [0u8; DP_AUX_PARAMS_BYTES];
        // Offsets are fixed by the C++ builder; see the module doc.
        out[4..8].copy_from_slice(&self.display_id.to_le_bytes());
        out[12..16].copy_from_slice(&self.command.raw().to_le_bytes());
        out[16..20].copy_from_slice(&self.address.to_le_bytes());
        out[DP_AUX_DATA_OFFSET..DP_AUX_DATA_OFFSET + 16].copy_from_slice(&self.data);
        out[DP_AUX_SIZE_OFFSET..DP_AUX_SIZE_OFFSET + 4].copy_from_slice(&self.size.to_le_bytes());
        out
    }

    /// Parses a 48-byte params block (request or echoed reply).
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() != DP_AUX_PARAMS_BYTES {
            return Err(Error::LengthMismatch {
                expected: DP_AUX_PARAMS_BYTES,
                got: bytes.len(),
            });
        }
        let command_raw = read_u32(bytes, 12)?;
        let command = match command_raw {
            0x9 => AuxCommand::AuxRead,
            0x8 => AuxCommand::AuxWrite,
            0x5 => AuxCommand::I2cReadMot,
            0x1 => AuxCommand::I2cRead,
            0x4 => AuxCommand::I2cWriteMot,
            _ => return Err(Error::Invalid("unknown AUX command")),
        };
        let mut data = [0u8; 16];
        data.copy_from_slice(&bytes[DP_AUX_DATA_OFFSET..DP_AUX_DATA_OFFSET + 16]);
        Ok(Self {
            display_id: read_u32(bytes, 4)?,
            command,
            address: read_u32(bytes, 16)?,
            size: read_u32(bytes, DP_AUX_SIZE_OFFSET)?,
            data,
        })
    }

    /// Encodes the full control payload on the display common object.
    pub fn build(&self) -> Result<Vec<u8>, Error> {
        build_control(
            LIFECYCLE_CLIENT_615,
            DISPLAY_COMMON_615,
            DP_AUXCH_CTRL_615,
            &self.to_bytes(),
        )
    }

    /// The expectation a reply must satisfy.
    #[must_use]
    pub const fn expected(&self) -> ExpectedControl {
        ExpectedControl {
            client: LIFECYCLE_CLIENT_615,
            object: DISPLAY_COMMON_615,
            command: DP_AUXCH_CTRL_615,
            params_bytes: DP_AUX_PARAMS_BYTES as u32,
        }
    }
}

/// Decoded DP AUX reply params.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpAuxReply<'a> {
    params: &'a [u8],
}

impl<'a> DpAuxReply<'a> {
    /// The 16-byte data buffer (`params + 20`).
    #[must_use]
    pub fn data(&self) -> [u8; 16] {
        let mut data = [0u8; 16];
        data.copy_from_slice(&self.params[DP_AUX_DATA_OFFSET..DP_AUX_DATA_OFFSET + 16]);
        data
    }

    /// Bytes transferred (`params + 36`, legacy decoder `reply + 140`).
    pub fn bytes_done(&self) -> Result<u32, Error> {
        read_u32(self.params, DP_AUX_SIZE_OFFSET)
    }

    /// AUX reply code (`params + 40`, legacy decoder `reply + 144`).
    pub fn reply_code(&self) -> Result<u32, Error> {
        read_u32(self.params, DP_AUX_REPLY_OFFSET)
    }

    /// Reads `len` bytes of the data buffer (1..=16).
    pub fn read_data(&self, len: u8) -> Result<&'a [u8], Error> {
        if len == 0 || len > 16 {
            return Err(Error::Invalid("AUX read length must be 1..=16"));
        }
        Ok(&self.params[DP_AUX_DATA_OFFSET..DP_AUX_DATA_OFFSET + usize::from(len)])
    }
}

/// Decodes an exact `96 + 48` AUX reply.
pub fn decode_dp_aux_reply(record: &[u8]) -> Result<DpAuxReply<'_>, Error> {
    let expected = ExpectedControl {
        client: LIFECYCLE_CLIENT_615,
        object: DISPLAY_COMMON_615,
        command: DP_AUXCH_CTRL_615,
        params_bytes: DP_AUX_PARAMS_BYTES as u32,
    };
    let reply = decode_control_reply_exact(record, expected)?;
    reply.require_success()?;
    Ok(DpAuxReply {
        params: reply.params,
    })
}

/// DPCD `SET_POWER` register address and D0/D3 values
/// (`NVGspControl.cpp:5313-5324`).
pub const DPCD_SET_POWER_ADDR: u32 = 0x600;
/// DPCD power state D0.
pub const DPCD_POWER_D0: u8 = 1;
/// DPCD power state D3.
pub const DPCD_POWER_D3: u8 = 2;

/// DP sink power request (DPCD 0x600 via one AUX write).
///
/// The C++ `dpSetPower` uses the legacy 24-byte envelope
/// (`NVGspControl.cpp:5315-5325`); that envelope is refused by the native
/// runtime (`diagnosticRequest615` requires the 40-byte 615 header). The port
/// uses the 615 header with the identical params block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpSetPower {
    /// `true` = D0, `false` = D3.
    pub on: bool,
    /// Display id; the C++ uses `dpDisplay()`, defaulting to 0x200.
    pub display_id: u32,
}

impl DpSetPower {
    /// D0 (on) on the default display.
    #[must_use]
    pub const fn on() -> Self {
        Self {
            on: true,
            display_id: DISPLAY_DP_DEFAULT_615,
        }
    }

    /// D3 (off) on the default display.
    #[must_use]
    pub const fn off() -> Self {
        Self {
            on: false,
            display_id: DISPLAY_DP_DEFAULT_615,
        }
    }

    /// Explicit power state and display id.
    #[must_use]
    pub const fn with_display(on: bool, display_id: u32) -> Self {
        Self { on, display_id }
    }

    /// The 48-byte params block.
    #[must_use]
    pub fn params(&self) -> [u8; DP_AUX_PARAMS_BYTES] {
        let mut params = [0u8; DP_AUX_PARAMS_BYTES];
        params[4..8].copy_from_slice(&self.display_id.to_le_bytes());
        params[12..16].copy_from_slice(&AuxCommand::AuxWrite.raw().to_le_bytes());
        params[16..20].copy_from_slice(&DPCD_SET_POWER_ADDR.to_le_bytes());
        params[DP_AUX_DATA_OFFSET] = if self.on {
            DPCD_POWER_D0
        } else {
            DPCD_POWER_D3
        };
        // size stays 0, as in the C++ builder.
        params
    }

    /// Encodes the control payload.
    pub fn build(&self) -> Result<Vec<u8>, Error> {
        build_control(
            LIFECYCLE_CLIENT_615,
            DISPLAY_COMMON_615,
            DP_AUXCH_CTRL_615,
            &self.params(),
        )
    }

    /// Confirms the reply status.
    pub fn decode_ack(&self, record: &[u8]) -> Result<(), Error> {
        decode_control_reply_exact(
            record,
            ExpectedControl {
                client: LIFECYCLE_CLIENT_615,
                object: DISPLAY_COMMON_615,
                command: DP_AUXCH_CTRL_615,
                params_bytes: DP_AUX_PARAMS_BYTES as u32,
            },
        )?
        .require_success()
    }
}

// ---------------------------------------------------------------------------
// SYSTEM_GET_CONNECT_STATE (0x730108)
// ---------------------------------------------------------------------------

/// `NV0073_CTRL_CMD_SYSTEM_GET_CONNECT_STATE`.
///
/// Sources: `NVGspControl.cpp:13745-13753` (legacy phase) and
/// `NVGspIsolation615.inc:1682-1695` (native path, authoritative for the
/// 16-byte params and the mask at `params + 8`).
pub const SYSTEM_GET_CONNECT_STATE_615: u32 = 0x0073_0108;

/// Supported-display mask used by both C++ paths.
pub const CONNECT_STATE_MASK_615: u32 = 0x7f00;

/// Connect-state request: `u32[4]` with the display mask at word 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConnectStateQuery {
    /// Display mask (`params + 8`).
    pub display_mask: u32,
}

impl ConnectStateQuery {
    /// Request over the supported mask 0x7f00.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            display_mask: CONNECT_STATE_MASK_615,
        }
    }

    /// Request with an explicit mask.
    #[must_use]
    pub const fn with_mask(display_mask: u32) -> Self {
        Self { display_mask }
    }

    /// The 16-byte params block.
    #[must_use]
    pub fn params(&self) -> [u8; 16] {
        let mut params = [0u8; 16];
        params[8..12].copy_from_slice(&self.display_mask.to_le_bytes());
        params
    }

    /// Encodes the control payload.
    pub fn build(&self) -> Result<Vec<u8>, Error> {
        build_control(
            LIFECYCLE_CLIENT_615,
            DISPLAY_COMMON_615,
            SYSTEM_GET_CONNECT_STATE_615,
            &self.params(),
        )
    }

    /// The expectation a reply must satisfy.
    #[must_use]
    pub const fn expected(&self) -> ExpectedControl {
        ExpectedControl {
            client: LIFECYCLE_CLIENT_615,
            object: DISPLAY_COMMON_615,
            command: SYSTEM_GET_CONNECT_STATE_615,
            params_bytes: 16,
        }
    }

    /// Decodes the connected display mask (`params + 8`).
    pub fn decode(&self, record: &[u8]) -> Result<u32, Error> {
        let reply = decode_control_reply_exact(record, self.expected())?;
        reply.require_success()?;
        params_u32(reply.params, 8)
    }
}

impl Default for ConnectStateQuery {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// GR_GET_SM_ISSUE_RATE_MODIFIER (0x20801230)
// ---------------------------------------------------------------------------

/// `NV2080_CTRL_CMD_GR_GET_SM_ISSUE_RATE_MODIFIER`
/// (`NVGspSmRate615.hpp:19`).
pub const SM_ISSUE_RATE_615: u32 = 0x2080_1230;
/// Params size (`kSmIssueRateParams615`).
pub const SM_ISSUE_RATE_PARAMS_BYTES: usize = 32;
/// Offset of the nine rate fields (`kSmIssueRateFieldOffset615`).
pub const SM_ISSUE_RATE_FIELD_OFFSET: usize = 16;
/// Number of rate fields.
pub const SM_ISSUE_RATE_FIELDS: usize = 9;
/// Exact reply size: `96 + 32` (`kSmIssueRateReply615`).
pub const SM_ISSUE_RATE_REPLY_BYTES: usize = 96 + SM_ISSUE_RATE_PARAMS_BYTES;

/// Field names in wire order (`NVGspSmRate615.hpp:27-29`).
pub const SM_ISSUE_RATE_NAMES: [&str; SM_ISSUE_RATE_FIELDS] = [
    "imla0", "fmla16", "dp", "fmla32", "ffma", "imla1", "imla2", "imla3", "imla4",
];

/// `smIssueRateField615`.
#[must_use]
pub fn sm_issue_rate_field(index: usize) -> Option<&'static str> {
    SM_ISSUE_RATE_NAMES.get(index).copied()
}

/// `smIssueRateName615`: 0 = full, n = 1/2^n; DP only defines 0 and 1.
#[must_use]
pub fn sm_issue_rate_name(field: usize, value: u8) -> &'static str {
    const RATES: [&str; 7] = ["full", "1/2", "1/4", "1/8", "1/16", "1/32", "1/64"];
    if field == 2 {
        return match value {
            0 => "full",
            1 => "reduced",
            _ => "undefined",
        };
    }
    RATES
        .get(usize::from(value))
        .copied()
        .unwrap_or("undefined")
}

/// Request for the nine SM issue-rate modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmIssueRateQuery;

impl SmIssueRateQuery {
    /// The request has a zeroed 32-byte params block (route flags 0 = default
    /// GR, `NVGspIsolation615.inc:1753`).
    pub fn build(&self) -> Result<Vec<u8>, Error> {
        build_control(
            LIFECYCLE_CLIENT_615,
            LIFECYCLE_SUBDEVICE_615,
            SM_ISSUE_RATE_615,
            &[0u8; SM_ISSUE_RATE_PARAMS_BYTES],
        )
    }

    /// The expectation a reply must satisfy.
    #[must_use]
    pub const fn expected(&self) -> ExpectedControl {
        ExpectedControl {
            client: LIFECYCLE_CLIENT_615,
            object: LIFECYCLE_SUBDEVICE_615,
            command: SM_ISSUE_RATE_615,
            params_bytes: SM_ISSUE_RATE_PARAMS_BYTES as u32,
        }
    }

    /// Decodes the nine fields.
    ///
    /// Mirrors `smIssueRateReply615` (`NVGspSmRate615.hpp:51-61`): the status
    /// is `rpc ? rpc : private ? private : header.status`, and a non-zero
    /// status or `rpcFlags` rejects the reply.
    pub fn decode(&self, record: &[u8]) -> Result<SmIssueRateReply, Error> {
        if record.len() != SM_ISSUE_RATE_REPLY_BYTES {
            return Err(Error::LengthMismatch {
                expected: SM_ISSUE_RATE_REPLY_BYTES,
                got: record.len(),
            });
        }
        let reply = decode_control_reply_exact(record, self.expected())?;
        let status = reply.status();
        if !status.is_success() {
            return Err(Error::Status(status));
        }
        let mut fields = [0u8; SM_ISSUE_RATE_FIELDS];
        fields.copy_from_slice(
            &reply.params
                [SM_ISSUE_RATE_FIELD_OFFSET..SM_ISSUE_RATE_FIELD_OFFSET + SM_ISSUE_RATE_FIELDS],
        );
        Ok(SmIssueRateReply { fields })
    }
}

/// The nine SM issue-rate modifier fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SmIssueRateReply {
    /// `imla0, fmla16, dp, fmla32, ffma, imla1, imla2, imla3, imla4`.
    pub fields: [u8; SM_ISSUE_RATE_FIELDS],
}

impl SmIssueRateReply {
    /// Field by name.
    #[must_use]
    pub fn field(&self, index: usize) -> Option<u8> {
        self.fields.get(index).copied()
    }

    /// Human-readable rate for field `index`.
    #[must_use]
    pub fn rate(&self, index: usize) -> &'static str {
        self.fields
            .get(index)
            .map_or("undefined", |v| sm_issue_rate_name(index, *v))
    }

    /// `"imla0=0,fmla16=0,..."` (`smIssueRateString615`,
    /// `NVGspSmRate615.hpp:64-79`).
    #[must_use]
    pub fn describe(&self) -> String {
        let mut out = String::new();
        for (i, name) in SM_ISSUE_RATE_NAMES.iter().enumerate() {
            if i != 0 {
                out.push(',');
            }
            out.push_str(name);
            out.push('=');
            out.push_str(&format!("{}", self.fields[i]));
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Small helper shared by decoders
// ---------------------------------------------------------------------------

/// Computes the status precedence for a reply without consuming it.
#[must_use]
pub fn reply_status(reply: &ControlReply<'_>) -> Status {
    reply.status()
}

/// Writes a `u32` into a params block (builder helper for shims).
pub fn set_params_u32(params: &mut [u8], offset: usize, value: u32) -> Result<(), Error> {
    write_u32(params, offset, value)
}

/// Reads the control header's command for diagnostics.
#[must_use]
pub const fn control_header_bytes() -> usize {
    CONTROL_HEADER_BYTES
}
