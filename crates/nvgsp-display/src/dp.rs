//! DisplayPort CDB/AUX helpers.
//!
//! Ports `NVGspControl::dpLaneBytes`, `dpLaneCount`, `dpTrainingData`
//! (`NVGspControl.cpp:6814-6835`), the DPCD 0x202 link gate used by
//! `pollDisplayHotplug`/`deliverHotplug` (`:6556-6587`, `:6623-6731`),
//! `dpSetPower` (`:5315-5355`) and the AUX request layout shared by
//! `dpAuxRead` (`:6735-6812`) and `dpReadEdid` (`:6837-6875`).
//!
//! Only the stable parts of the DPCD register file are modelled. The
//! link-rate/lane-count values in `dpcd_` default to zero until a DPCD read
//! happens, and the C++ code treats that as "assume HBR2 x4"; that fallback is
//! preserved here byte for byte.

/// DPCD `LINK_BW_SET` (0x001).
pub const DPCD_LINK_BW_SET: usize = 0x001;
/// DPCD `LANE_COUNT_SET` (0x002).
pub const DPCD_LANE_COUNT_SET: usize = 0x002;
/// DPCD `LANE0_1_STATUS` (0x202).
pub const DPCD_LANE0_1_STATUS: usize = 0x202;
/// DPCD `SET_POWER` (0x600).
pub const DPCD_SET_POWER: usize = 0x600;
/// I2C-over-AUX EDID slave address.
pub const DPCD_EDID_I2C_ADDR: u8 = 0x50;

/// Link rate code 0x06, 1.62 Gbps per lane. The C++ comment calls it RBR.
pub const LINK_RATE_RBR: u8 = 0x06;
/// Link rate code 0x0a, 2.70 Gbps per lane. The C++ comment calls it RBR2;
/// the DP spec name for this code is HBR.
pub const LINK_RATE_RBR2: u8 = 0x0A;
/// Link rate code 0x14, 5.40 Gbps per lane (HBR2).
pub const LINK_RATE_HBR2: u8 = 0x14;
/// Link rate code 0x1e, 8.10 Gbps per lane (HBR3).
pub const LINK_RATE_HBR3: u8 = 0x1E;

/// Per-lane bit rate used for 0x06 (162 Mbps).
pub const LANE_RATE_BPS_RBR: u64 = 162_000_000;
/// Per-lane bit rate used for 0x0a (270 Mbps).
pub const LANE_RATE_BPS_RBR2: u64 = 270_000_000;
/// Per-lane bit rate used for 0x14 (540 Mbps).
pub const LANE_RATE_BPS_HBR2: u64 = 540_000_000;
/// Per-lane bit rate used for 0x1e (810 Mbps).
pub const LANE_RATE_BPS_HBR3: u64 = 810_000_000;

/// `LANE0_1_STATUS` value meaning both lanes CR-done, equalised and symbol
/// locked: CR/EQ/SYMBOL bits per lane with the two reserved bits clear.
pub const LANE_STATUS_TRAINED: u8 = 0x77;

/// `SET_POWER` value for D0 (on).
pub const DPCD_POWER_D0: u8 = 1;
/// `SET_POWER` value for D3 (off).
pub const DPCD_POWER_D3: u8 = 2;

/// Number of DPCD bytes mirrored by the driver's `dpcd_[48]` field.
pub const DPCD_BYTES: usize = 48;

/// Smallest DPRX DPCD read the AUX path allows (`dpAuxRead`: `bytes > 16` is
/// rejected).
pub const AUX_READ_MAX: usize = 16;

/// AUX control commands (`NV0073_CTRL_CMD_DP_AUXCH_CTRL` `cmd` field).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum AuxCommand {
    /// Native DPCD write (cmd 0x8), used by `dpSetPower`.
    NativeWrite = 0x8,
    /// Native DPCD read (cmd 0x9), used by `dpAuxRead`.
    NativeRead = 0x9,
    /// I2C-over-AUX write (cmd 0x4): EDID segment/offset write.
    I2cWrite = 0x4,
    /// I2C-over-AUX read (cmd 0x5): 16-byte EDID chunk.
    I2cRead = 0x5,
    /// I2C-over-AUX stop (cmd 0x1).
    I2cStop = 0x1,
}

/// The two lanes reported by one `LANE0_1_STATUS` byte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LaneStatus {
    /// Clock recovery done (bit 0 of the lane's nibble).
    pub clock_recovery_done: bool,
    /// Channel equalisation done (bit 1 of the lane's nibble).
    pub channel_eq_done: bool,
    /// Symbol lock done (bit 2 of the lane's nibble).
    pub symbol_locked: bool,
}

impl LaneStatus {
    /// True when all three training bits are set for this lane.
    pub fn trained(&self) -> bool {
        self.clock_recovery_done && self.channel_eq_done && self.symbol_locked
    }

    /// Decodes one lane nibble (bits 0-2 used, bit 3 reserved).
    pub fn from_nibble(nibble: u8) -> Self {
        Self {
            clock_recovery_done: nibble & 0x1 != 0,
            channel_eq_done: nibble & 0x2 != 0,
            symbol_locked: nibble & 0x4 != 0,
        }
    }
}

/// Decodes a `LANE0_1_STATUS` byte into lane 0 and lane 1.
pub fn decode_lane_status(byte: u8) -> [LaneStatus; 2] {
    [
        LaneStatus::from_nibble(byte & 0x0f),
        LaneStatus::from_nibble((byte >> 4) & 0x0f),
    ]
}

/// The exact gate `deliverHotplug`/`pollDisplayHotplug` use: both status bytes
/// must read `0x77`, i.e. both lanes trained with the reserved bits clear.
pub fn lanes_trained(status: [u8; 2]) -> bool {
    status[0] == LANE_STATUS_TRAINED && status[1] == LANE_STATUS_TRAINED
}

/// Per-lane bit rate for a `LINK_BW_SET` code, with the C++ fallback of HBR2
/// when DPCD was never read (`rate < 0x06`).
pub fn lane_rate_bps(rate_code: u8) -> u64 {
    if rate_code >= LINK_RATE_HBR3 {
        LANE_RATE_BPS_HBR3
    } else if rate_code >= LINK_RATE_HBR2 {
        LANE_RATE_BPS_HBR2
    } else if rate_code >= LINK_RATE_RBR2 {
        LANE_RATE_BPS_RBR2
    } else if rate_code >= LINK_RATE_RBR {
        LANE_RATE_BPS_RBR
    } else {
        LANE_RATE_BPS_HBR2
    }
}

/// Lane count from `LANE_COUNT_SET` bits 3:0, clamped to the C++ fallback of
/// four lanes for 0 or out-of-range values.
pub fn lane_count(lane_count_set: u8) -> u32 {
    let lanes = u32::from(lane_count_set & 0x0f);
    if (1..=4).contains(&lanes) { lanes } else { 4 }
}

/// Normalises a raw DPCD rate code to one of the four values the driver
/// programs, falling back to HBR2.
pub fn normalized_rate_code(rate_code: u8) -> u8 {
    if rate_code >= LINK_RATE_HBR3 {
        LINK_RATE_HBR3
    } else if rate_code >= LINK_RATE_HBR2 {
        LINK_RATE_HBR2
    } else if rate_code >= LINK_RATE_RBR2 {
        LINK_RATE_RBR2
    } else if rate_code >= LINK_RATE_RBR {
        LINK_RATE_RBR
    } else {
        LINK_RATE_HBR2
    }
}

/// `dpTrainingData()`: `(rate << 8) | lanes`, the value handed to
/// `NV0073_CTRL_CMD_DP_TRAIN` (cmd 0x2083) as `data`.
pub fn training_data(rate_code: u8, lane_count_set: u8) -> u32 {
    (u32::from(normalized_rate_code(rate_code)) << 8) | lane_count(lane_count_set)
}

/// `dpSetPower` byte for DPCD 0x600: 1 = D0, 2 = D3.
pub fn set_power_value(on: bool) -> u8 {
    if on { DPCD_POWER_D0 } else { DPCD_POWER_D3 }
}

/// The driver's mirror of the first 48 DPCD bytes.
///
/// The C++ member is `UInt8 dpcd_[48] = {}`, so an unread DPCD behaves as all
/// zeroes and the rate/lane helpers fall back to HBR2 x4.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dpcd {
    bytes: [u8; DPCD_BYTES],
}

impl Dpcd {
    /// An all-zero mirror, i.e. "DPCD was never read".
    pub const fn unread() -> Self {
        Self {
            bytes: [0; DPCD_BYTES],
        }
    }

    /// Copies up to 48 bytes from a DPCD dump; the rest stays zero.
    pub fn from_slice(raw: &[u8]) -> Self {
        let mut bytes = [0u8; DPCD_BYTES];
        let n = if raw.len() < DPCD_BYTES {
            raw.len()
        } else {
            DPCD_BYTES
        };
        bytes[..n].copy_from_slice(&raw[..n]);
        Self { bytes }
    }

    /// Builds a mirror from the two registers the mode math reads.
    pub fn from_link_setup(link_bw_set: u8, lane_count_set: u8) -> Self {
        let mut me = Self::unread();
        me.bytes[DPCD_LINK_BW_SET] = link_bw_set;
        me.bytes[DPCD_LANE_COUNT_SET] = lane_count_set;
        me
    }

    /// Raw mirror bytes.
    pub fn bytes(&self) -> &[u8; DPCD_BYTES] {
        &self.bytes
    }

    /// `LINK_BW_SET` byte.
    pub fn link_bw_set(&self) -> u8 {
        self.bytes[DPCD_LINK_BW_SET]
    }

    /// `LANE_COUNT_SET` byte.
    pub fn lane_count_set_byte(&self) -> u8 {
        self.bytes[DPCD_LANE_COUNT_SET]
    }

    /// `dpLaneBytes()`: per-lane bit rate.
    pub fn lane_rate_bps(&self) -> u64 {
        lane_rate_bps(self.link_bw_set())
    }

    /// `dpLaneCount()`: lanes actually in use.
    pub fn lanes(&self) -> u32 {
        lane_count(self.lane_count_set_byte())
    }

    /// `dpTrainingData()`.
    pub fn training_data(&self) -> u32 {
        training_data(self.link_bw_set(), self.lane_count_set_byte())
    }

    /// Total link bit rate (lane rate times lane count), the `kLink` of
    /// `setMode`.
    pub fn total_link_bps(&self) -> u64 {
        self.lane_rate_bps() * u64::from(self.lanes())
    }
}

impl Default for Dpcd {
    fn default() -> Self {
        Self::unread()
    }
}

/// One step of the EDID read sequence encoded by `dpReadEdid`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdidReadStep {
    /// Raw loop index (`step` in the C++ for-loop, 3..20).
    pub step: u32,
    /// AUX command to issue.
    pub command: AuxCommand,
    /// I2C slave address (always 0x50).
    pub address: u8,
    /// AUX `size` field: 0 for the offset write, 15 for a 16-byte read.
    pub size_code: u32,
    /// Byte offset in the 256-byte EDID buffer the reply is copied to, or
    /// `None` for the offset write.
    pub destination: Option<usize>,
}

/// Number of steps in the EDID read loop (`step` 3..=19).
pub const EDID_READ_STEPS: usize = 17;
/// Bytes copied per EDID read step.
pub const EDID_CHUNK_BYTES: usize = 16;
/// Smallest EDID the driver accepts (`got >= 128`).
pub const EDID_MIN_BYTES: usize = 128;

/// The fixed EDID read plan of `dpReadEdid`: one I2C offset write, sixteen
/// 16-byte reads and a final stop. Mirrors the C++ loop exactly, including the
/// fact that the stop step still copies its 16 bytes into the last chunk.
pub fn edid_read_plan() -> [EdidReadStep; EDID_READ_STEPS] {
    let mut plan = [EdidReadStep {
        step: 0,
        command: AuxCommand::I2cStop,
        address: DPCD_EDID_I2C_ADDR,
        size_code: 0,
        destination: None,
    }; EDID_READ_STEPS];
    for step in 3..20u32 {
        let (command, size_code) = match step {
            3 => (AuxCommand::I2cWrite, 0),
            4..=18 => (AuxCommand::I2cRead, 15),
            _ => (AuxCommand::I2cStop, 15),
        };
        plan[(step - 3) as usize] = EdidReadStep {
            step,
            command,
            address: DPCD_EDID_I2C_ADDR,
            size_code,
            destination: if step >= 4 {
                Some((step as usize - 4) * EDID_CHUNK_BYTES)
            } else {
                None
            },
        };
    }
    plan
}

/// `dpReadEdid` does not fail the whole read on a step failure once the loop
/// has passed the first eight reads (`step >= 12`): it breaks out and lets the
/// `got >= 128` check decide. Earlier failures return an error immediately.
pub fn edid_partial_read_allowed(step: u32) -> bool {
    step >= 12
}

/// Retry counts and inter-attempt delays from the C++ paths, in milliseconds.
pub mod retry {
    /// `dpAuxRead`: five attempts, 5 ms apart.
    pub const AUX_READ_ATTEMPTS: u32 = 5;
    /// `dpAuxRead` delay between attempts.
    pub const AUX_READ_DELAY_MS: u64 = 5;
    /// `dpReadEdid`: five attempts per step, 2 ms apart.
    pub const EDID_ATTEMPTS: u32 = 5;
    /// `dpReadEdid` delay between attempts.
    pub const EDID_DELAY_MS: u64 = 2;
    /// `dpSetPower`: ten attempts, 10 ms apart (sink leaving D3 defers AUX).
    pub const SET_POWER_ATTEMPTS: u32 = 10;
    /// `dpSetPower` delay between attempts.
    pub const SET_POWER_DELAY_MS: u64 = 10;
    /// `modesetHead0`: three train attempts, 200 ms apart.
    pub const TRAIN_ATTEMPTS: u32 = 3;
    /// `modesetHead0` delay between train attempts.
    pub const TRAIN_DELAY_MS: u64 = 200;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lane_rate_thresholds_match_the_cpp_ladder() {
        assert_eq!(lane_rate_bps(0x00), LANE_RATE_BPS_HBR2); // never read
        assert_eq!(lane_rate_bps(0x05), LANE_RATE_BPS_HBR2);
        assert_eq!(lane_rate_bps(0x06), 162_000_000);
        assert_eq!(lane_rate_bps(0x09), 162_000_000);
        assert_eq!(lane_rate_bps(0x0a), 270_000_000);
        assert_eq!(lane_rate_bps(0x13), 270_000_000);
        assert_eq!(lane_rate_bps(0x14), 540_000_000);
        assert_eq!(lane_rate_bps(0x1d), 540_000_000);
        assert_eq!(lane_rate_bps(0x1e), 810_000_000);
        assert_eq!(lane_rate_bps(0xff), 810_000_000);
    }

    #[test]
    fn lane_count_clamps_like_the_cpp() {
        assert_eq!(lane_count(0x00), 4);
        assert_eq!(lane_count(0x01), 1);
        assert_eq!(lane_count(0x02), 2);
        assert_eq!(lane_count(0x04), 4);
        assert_eq!(lane_count(0x05), 4);
        assert_eq!(lane_count(0x0f), 4);
        assert_eq!(lane_count(0x84), 4); // bit7 is the enhanced-framing flag
        assert_eq!(lane_count(0x82), 2);
    }

    #[test]
    fn training_data_word_is_rate_high_byte_lanes_low() {
        // HBR2 x4 -> 0x1404, the value modesetHead0 sends (comment at :5817).
        assert_eq!(training_data(0x14, 0x04), 0x1404);
        assert_eq!(training_data(0x1e, 0x04), 0x1e04);
        assert_eq!(training_data(0x0a, 0x02), 0x0a02);
        assert_eq!(training_data(0x06, 0x01), 0x0601);
        // Out-of-ladder codes normalise to the next-lower known rate.
        assert_eq!(training_data(0x1f, 0x04), 0x1e04);
        assert_eq!(training_data(0x15, 0x04), 0x1404);
        assert_eq!(training_data(0x0b, 0x04), 0x0a04);
        assert_eq!(training_data(0x07, 0x04), 0x0604);
        // 0x00 = DPCD never read -> HBR2 x4.
        assert_eq!(training_data(0x00, 0x00), 0x1404);
        // Bit 7 of LANE_COUNT_SET must not leak into the low byte.
        assert_eq!(training_data(0x14, 0x84), 0x1404);
    }

    #[test]
    fn dpcd_unread_preserves_the_hbr2_x4_assumption() {
        let d = Dpcd::unread();
        assert_eq!(d.lane_rate_bps(), 540_000_000);
        assert_eq!(d.lanes(), 4);
        assert_eq!(d.total_link_bps(), 2_160_000_000);
        assert_eq!(d.training_data(), 0x1404);
        assert_eq!(d.bytes(), &[0u8; DPCD_BYTES]);
    }

    #[test]
    fn dpcd_from_link_setup_reads_back_rate_and_lanes() {
        let d = Dpcd::from_link_setup(0x0a, 0x02);
        assert_eq!(d.link_bw_set(), 0x0a);
        assert_eq!(d.lane_count_set_byte(), 0x02);
        assert_eq!(d.lane_rate_bps(), 270_000_000);
        assert_eq!(d.lanes(), 2);
        assert_eq!(d.total_link_bps(), 540_000_000);
        assert_eq!(d.training_data(), 0x0a02);

        let mut raw = [0u8; 48];
        raw[1] = 0x1e;
        raw[2] = 0x84;
        let d = Dpcd::from_slice(&raw);
        assert_eq!(d.training_data(), 0x1e04);
        assert_eq!(d.total_link_bps(), 3_240_000_000);
    }

    #[test]
    fn dpcd_from_slice_clamps_to_48_bytes() {
        let raw = [0xffu8; 64];
        let d = Dpcd::from_slice(&raw);
        assert_eq!(d.bytes().len(), 48);
        assert_eq!(d.link_bw_set(), 0xff);
        assert_eq!(d.lanes(), 4);
        // A short dump zero-extends instead of failing.
        let d = Dpcd::from_slice(&[0x00]);
        assert_eq!(d.bytes()[1], 0);
        assert_eq!(d.lanes(), 4);
    }

    #[test]
    fn lane_status_0x77_is_the_trained_gate() {
        assert!(lanes_trained([0x77, 0x77]));
        assert!(!lanes_trained([0x77, 0x76]));
        assert!(!lanes_trained([0x07, 0x77]));
        assert!(!lanes_trained([0xf7, 0x77])); // reserved bit set
        assert!(!lanes_trained([0x00, 0x00]));

        let [l0, l1] = decode_lane_status(0x77);
        assert!(l0.trained() && l1.trained());
        let [l0, l1] = decode_lane_status(0x74);
        assert!(!l0.clock_recovery_done && !l0.channel_eq_done && l0.symbol_locked);
        assert!(l1.trained());

        let [l0, _] = decode_lane_status(0x04);
        assert!(!l0.clock_recovery_done);
        assert!(!l0.channel_eq_done);
        assert!(l0.symbol_locked);
    }

    #[test]
    fn set_power_encodes_d0_and_d3() {
        assert_eq!(set_power_value(true), 1);
        assert_eq!(set_power_value(false), 2);
    }

    #[test]
    fn edid_read_plan_covers_256_bytes() {
        let plan = edid_read_plan();
        assert_eq!(plan.len(), EDID_READ_STEPS);
        assert_eq!(plan[0].step, 3);
        assert_eq!(plan[0].command, AuxCommand::I2cWrite);
        assert_eq!(plan[0].address, 0x50);
        assert_eq!(plan[0].size_code, 0);
        assert_eq!(plan[0].destination, None);

        let first_read = plan[1];
        assert_eq!(first_read.step, 4);
        assert_eq!(first_read.command, AuxCommand::I2cRead);
        assert_eq!(first_read.size_code, 15);
        assert_eq!(first_read.destination, Some(0));

        let last = plan[EDID_READ_STEPS - 1];
        assert_eq!(last.step, 19);
        assert_eq!(last.command, AuxCommand::I2cStop);
        assert_eq!(last.destination, Some(240));

        // Every destination is 16-byte aligned and inside the 256-byte buffer.
        for (i, s) in plan.iter().enumerate() {
            if let Some(dest) = s.destination {
                assert_eq!(dest, (i - 1) * 16);
                assert!(dest + EDID_CHUNK_BYTES <= 256);
            }
        }
        assert_eq!(plan[16].destination.unwrap() + 16, 256);
        assert!(!edid_partial_read_allowed(11));
        assert!(edid_partial_read_allowed(12));
        assert_eq!(retry::SET_POWER_ATTEMPTS, 10);
        assert_eq!(retry::AUX_READ_ATTEMPTS, 5);
        assert_eq!(retry::EDID_ATTEMPTS, 5);
        assert_eq!(retry::TRAIN_ATTEMPTS, 3);
    }
}
