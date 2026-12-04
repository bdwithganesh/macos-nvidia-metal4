//! Typed parameter blocks and head method values.
//!
//! These are the byte layouts the C++ memcpy's into control RPCs, modelled as
//! fixed-size arrays with named accessors so the shim never hand-writes
//! offsets:
//!
//! * 48-byte AUX parameter block - `dpAuxRead` (`NVGspControl.cpp:6786-6794`),
//!   `dpSetPower` (`:5316-5325`), `dpReadEdid` (`:6842-6852`).
//! * 0x54-byte `NV0073_CTRL_CMD_DP_CONFIG_STREAM_PARAMS` block -
//!   `modesetHead0` step 8 (`:5839-5860`).
//! * 2048-byte `NVC372_CTRL_CMD_IS_MODE_POSSIBLE` block - `impCheckHead0`
//!   (`:5459-5503`).
//! * the head/window method values from `modesetHead0` (`:5717-5754`) and
//!   `flipWindowLocked` (`:6905-6935`).
//!
//! No RPC is built and no register is touched here; the caller owns that.

use crate::dp::AuxCommand;
use crate::mode::HeadMode;

/// Scan-out formats accepted by the window channel
/// (`NVGspWindowSurface.hpp:9-13`).
pub const WND_FORMAT_A8R8G8B8: u32 = 0xCF;
/// `X8R8G8B8`.
pub const WND_FORMAT_X8R8G8B8: u32 = 0xE6;
/// `A8B8G8R8` (VK R8G8B8A8).
pub const WND_FORMAT_A8B8G8R8: u32 = 0xD5;
/// `X8B8G8R8`.
pub const WND_FORMAT_X8B8G8R8: u32 = 0xF9;
/// `A2B10G10R10`.
pub const WND_FORMAT_A2B10G10R10: u32 = 0xD1;

/// True for the five 32-bpp scan-out formats the window channel takes.
pub fn window_format_valid(format: u32) -> bool {
    matches!(
        format,
        WND_FORMAT_A8R8G8B8
            | WND_FORMAT_X8R8G8B8
            | WND_FORMAT_A8B8G8R8
            | WND_FORMAT_X8B8G8R8
            | WND_FORMAT_A2B10G10R10
    )
}

/// Window 0 `SET_PARAMS` composition: bypass (the reset default).
pub const WINDOW_COMPOSITION_BYPASS: u32 = 0x10000;
/// Window 0 `SET_PARAMS` composition: normal depth-8 blend (experimental).
pub const WINDOW_COMPOSITION_BLEND: u32 = 0x80;
/// Window 0 `SET_PARAMS` blend parameters that pair with the blend value.
pub const WINDOW_COMPOSITION_PARAMS_BLEND: u32 = 0x11;
/// Window ILUT control: `DIRECT10`, interpolate (Linux window value).
pub const WINDOW_ILUT_DIRECT10: u32 = 0x40508;
/// Head OLUT control: `DIRECT10`, interpolation off (`0x40508 | 1`).
pub const HEAD_OLUT_DIRECT10: u32 = 0x40509;
/// OLUT normalisation word (`0xffffffff` = 1.0).
pub const OLUT_NORM_1_0: u32 = 0xFFFF_FFFF;
/// OCSC0 enable bit (identity matrix fully programmed).
pub const OCSC_ENABLE: u32 = 1;
/// OCSC identity coefficient (1.0 in 16.16).
pub const OCSC_COEFF_ONE: u32 = 0x10000;

/// `HEAD_USAGE_BOUNDS.CURSOR` field mask (bits 2:0).
pub const HEAD_USAGE_CURSOR_MASK: u32 = 7;
/// `HEAD_USAGE_BOUNDS.CURSOR` value for a 64x64 cursor.
pub const HEAD_USAGE_CURSOR_W64: u32 = 2;
/// `HEAD_USAGE_BOUNDS.OLUT_ALLOWED`.
pub const HEAD_USAGE_OLUT_ALLOWED: u32 = 1 << 4;
/// `HEAD_USAGE_BOUNDS.UPSCALING_ALLOWED`.
pub const HEAD_USAGE_UPSCALING_ALLOWED: u32 = 1 << 8;
/// `HEAD_USAGE_BOUNDS.TAPS_2`.
pub const HEAD_USAGE_TAPS_2: u32 = 1 << 12;
/// Window 0 usage bounds the VBIOS arms.
pub const WINDOW_USAGE_BOUNDS_VBIOS: u32 = 0x110f00;
/// Window 0 usage bounds with `TMO_LUT_ALLOWED`.
pub const WINDOW_USAGE_BOUNDS_LUT: u32 = 0x10110f00;

/// One head/window method push: `(count << 18) | (offset & 0x3ffc)` header
/// plus `count` data words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Method {
    /// Method offset inside the object (0x2000..0x2fff for the head).
    pub offset: u32,
    /// Number of data words that follow the header.
    pub count: u32,
}

impl Method {
    /// A one-word method (`(1 << 18) | offset`).
    pub const fn one(offset: u32) -> Self {
        Self { offset, count: 1 }
    }

    /// The pushbuffer header word.
    pub const fn header(&self) -> u32 {
        (self.count << 18) | (self.offset & 0x3ffc)
    }
}

/// Builds the pushbuffer header word for `count` data words.
pub const fn method_header(count: u32, offset: u32) -> u32 {
    (count << 18) | (offset & 0x3ffc)
}

/// The head method value `modesetHead0` writes for a snapshot offset, or
/// `None` when the snapshot value is left untouched.
///
/// `snapshot` is the live armed value read from `0x688000 + offset`.
pub fn mode_method(
    offset: u32,
    snapshot: u32,
    mode: &HeadMode,
    olut_enabled: bool,
    olut_csc_enabled: bool,
) -> Option<u32> {
    let olut = mode.olut && olut_enabled;
    match offset {
        0x2004 => Some((snapshot & !0xc) | mode.polarity),
        0x200c | 0x2028 => Some(mode.pclk_hz),
        0x204c | 0x2058 => Some(mode.active_size()),
        0x2064 => Some(mode.raster_size),
        0x2068 => Some(mode.sync_end),
        0x206c => Some(mode.blank_end),
        0x2070 => Some(mode.blank_start),
        0x2218 => Some(mode.min_frame_idle),
        0x2280 => Some(if olut { HEAD_OLUT_DIRECT10 } else { 0 }),
        0x2284 => {
            if olut {
                Some(OLUT_NORM_1_0)
            } else {
                None
            }
        }
        0x2288 => {
            if olut {
                Some(crate::gamma::OLUT_CTX_DMA)
            } else {
                None
            }
        }
        0x228c => {
            if olut {
                Some(0)
            } else {
                None
            }
        }
        0x2240 => Some(if mode.olut && olut_csc_enabled {
            OCSC_ENABLE
        } else {
            0
        }),
        0x2244 | 0x2258 | 0x226c => {
            if mode.olut && olut_csc_enabled {
                Some(OCSC_COEFF_ONE)
            } else {
                None
            }
        }
        0x2030 => {
            if !mode.cursor64 && !mode.olut {
                return None;
            }
            let mut v = snapshot;
            if mode.cursor64 {
                v = (v & !HEAD_USAGE_CURSOR_MASK) | HEAD_USAGE_CURSOR_W64;
            }
            if mode.olut {
                v |= HEAD_USAGE_OLUT_ALLOWED | HEAD_USAGE_UPSCALING_ALLOWED | HEAD_USAGE_TAPS_2;
            }
            Some(v)
        }
        _ => None,
    }
}

/// Why a parameter block could not be built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamError {
    /// AUX read length must be 1..=16 (`bytes - 1` is the size field).
    BadAuxSize,
    /// The data slice does not fit the AUX block (16 bytes).
    AuxDataTooLarge,
}

/// 48-byte AUX parameter block.
///
/// Field offsets: display id at 4, command at 12, address at 16, inline data
/// at 20 (16 bytes), `size` at 36.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AuxParams {
    bytes: [u8; 48],
}

impl AuxParams {
    /// Largest DPCD read the C++ accepts (`dpAuxRead` rejects `bytes > 16`).
    pub const MAX_READ: usize = crate::dp::AUX_READ_MAX;
    /// Inline data offset.
    pub const DATA_OFFSET: usize = 20;

    /// Starts a block with the display id, command and address set.
    pub fn new(display_id: u32, command: AuxCommand, address: u32) -> Self {
        let mut me = Self { bytes: [0; 48] };
        me.write_u32(4, display_id);
        me.write_u32(12, command as u32);
        me.write_u32(16, address);
        me
    }

    /// `dpAuxRead` / `dpReadEdid` request: `size = bytes - 1`.
    pub fn dpcd_read(display_id: u32, address: u32, bytes: usize) -> Result<Self, ParamError> {
        if bytes == 0 || bytes > Self::MAX_READ {
            return Err(ParamError::BadAuxSize);
        }
        let mut me = Self::new(display_id, AuxCommand::NativeRead, address);
        me.write_u32(36, (bytes - 1) as u32);
        Ok(me)
    }

    /// `dpSetPower` request: one inline byte, `size` left at zero.
    pub fn dpcd_write_u8(display_id: u32, address: u32, value: u8) -> Self {
        let mut me = Self::new(display_id, AuxCommand::NativeWrite, address);
        me.bytes[Self::DATA_OFFSET] = value;
        me
    }

    /// EDID offset write (cmd 0x4, address 0x50, size 0).
    pub fn edid_offset_write(display_id: u32) -> Self {
        Self::new(
            display_id,
            AuxCommand::I2cWrite,
            u32::from(crate::dp::DPCD_EDID_I2C_ADDR),
        )
    }

    /// EDID 16-byte read (cmd 0x5, address 0x50, size 15).
    pub fn edid_read(display_id: u32) -> Self {
        let mut me = Self::new(
            display_id,
            AuxCommand::I2cRead,
            u32::from(crate::dp::DPCD_EDID_I2C_ADDR),
        );
        me.write_u32(36, 15);
        me
    }

    /// EDID I2C stop (cmd 0x1, address 0x50, size 15).
    pub fn edid_stop(display_id: u32) -> Self {
        let mut me = Self::new(
            display_id,
            AuxCommand::I2cStop,
            u32::from(crate::dp::DPCD_EDID_I2C_ADDR),
        );
        me.write_u32(36, 15);
        me
    }

    /// Copies request data into the inline area.
    pub fn set_data(&mut self, data: &[u8]) -> Result<(), ParamError> {
        if data.len() > Self::MAX_READ {
            return Err(ParamError::AuxDataTooLarge);
        }
        self.bytes[Self::DATA_OFFSET..Self::DATA_OFFSET + data.len()].copy_from_slice(data);
        Ok(())
    }

    /// The `size` field.
    pub fn size(&self) -> u32 {
        self.read_u32(36)
    }

    /// The display id field.
    pub fn display_id(&self) -> u32 {
        self.read_u32(4)
    }

    /// The raw command field.
    pub fn command(&self) -> u32 {
        self.read_u32(12)
    }

    /// The address field.
    pub fn address(&self) -> u32 {
        self.read_u32(16)
    }

    /// The inline data byte at `index`.
    pub fn data(&self, index: usize) -> Option<u8> {
        if index >= Self::MAX_READ {
            None
        } else {
            Some(self.bytes[Self::DATA_OFFSET + index])
        }
    }

    /// The raw 48-byte block.
    pub fn bytes(&self) -> &[u8; 48] {
        &self.bytes
    }

    fn write_u32(&mut self, off: usize, v: u32) {
        self.bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn read_u32(&self, off: usize) -> u32 {
        u32::from_le_bytes([
            self.bytes[off],
            self.bytes[off + 1],
            self.bytes[off + 2],
            self.bytes[off + 3],
        ])
    }
}

impl core::fmt::Debug for AuxParams {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AuxParams")
            .field("display_id", &self.display_id())
            .field("command", &self.command())
            .field("address", &self.address())
            .field("size", &self.size())
            .finish()
    }
}

/// Default SST horizontal blank symbols when no mode is chosen.
pub const STREAM_DEFAULT_HBLANK_SYM: u32 = 134;
/// Default SST vertical blank symbols when no mode is chosen.
pub const STREAM_DEFAULT_VBLANK_SYM: u32 = 3835;
/// SST transfer unit size.
pub const STREAM_TU_SIZE: u32 = 64;
/// SST watermark.
pub const STREAM_WATERMARK: u32 = 20;
/// `dpColorFormat_RGB`.
pub const STREAM_COLOR_FORMAT_RGB: u32 = 0;

/// 0x54-byte `DP_CONFIG_STREAM_PARAMS` block.
#[derive(Clone, Copy)]
pub struct StreamParams {
    bytes: [u8; 0x54],
}

impl StreamParams {
    /// Fills the block the way `modesetHead0` step 8 does: `dpLink` 1,
    /// override enabled, enhanced framing, TU 64, watermark 20, RGB.
    pub fn new(mode: Option<&HeadMode>) -> Self {
        let mut me = Self { bytes: [0; 0x54] };
        let (hb, vb) = match mode {
            Some(m) => (m.h_blank_sym, m.v_blank_sym),
            None => (STREAM_DEFAULT_HBLANK_SYM, STREAM_DEFAULT_VBLANK_SYM),
        };
        me.write_u32(0x0C, 1); // dpLink
        me.bytes[0x10] = 1; // bEnableOverride
        me.write_u32(0x18, hb);
        me.write_u32(0x1C, vb);
        me.write_u32(0x20, STREAM_COLOR_FORMAT_RGB);
        me.bytes[0x44] = 1; // SST.bEnhancedFraming
        me.write_u32(0x48, STREAM_TU_SIZE);
        me.write_u32(0x4C, STREAM_WATERMARK);
        me
    }

    /// `dpLink`.
    pub fn dp_link(&self) -> u32 {
        self.read_u32(0x0C)
    }

    /// `bEnableOverride`.
    pub fn enable_override(&self) -> u8 {
        self.bytes[0x10]
    }

    /// `hBlankSym`.
    pub fn h_blank_sym(&self) -> u32 {
        self.read_u32(0x18)
    }

    /// `vBlankSym`.
    pub fn v_blank_sym(&self) -> u32 {
        self.read_u32(0x1C)
    }

    /// `colorFormat`.
    pub fn color_format(&self) -> u32 {
        self.read_u32(0x20)
    }

    /// `SST.bEnhancedFraming`.
    pub fn enhanced_framing(&self) -> u8 {
        self.bytes[0x44]
    }

    /// `SST.tuSize`.
    pub fn tu_size(&self) -> u32 {
        self.read_u32(0x48)
    }

    /// `SST.waterMark`.
    pub fn water_mark(&self) -> u32 {
        self.read_u32(0x4C)
    }

    /// The raw 0x54-byte block.
    pub fn bytes(&self) -> &[u8; 0x54] {
        &self.bytes
    }

    fn write_u32(&mut self, off: usize, v: u32) {
        self.bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn read_u32(&self, off: usize) -> u32 {
        u32::from_le_bytes([
            self.bytes[off],
            self.bytes[off + 1],
            self.bytes[off + 2],
            self.bytes[off + 3],
        ])
    }
}

impl core::fmt::Debug for StreamParams {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StreamParams")
            .field("h_blank_sym", &self.h_blank_sym())
            .field("v_blank_sym", &self.v_blank_sym())
            .field("tu_size", &self.tu_size())
            .field("water_mark", &self.water_mark())
            .finish()
    }
}

/// The fixed `kImp` defaults from `impCheckHead0`, relative to the 2048-byte
/// parameter block.
///
/// They are the firmware 4K60 timing (pclk 533250 kHz, 4000x2222, blank
/// 3951/2218, ends 111/58), which is why a 4K60 mode produces exactly these
/// values again.
pub const IMP_FIXED: [(u32, u32); 18] = [
    (4, 0x101),
    (12, 0x82302),
    (16, 0xfa0),
    (20, 0x8ae),
    (24, 0xf6f),
    (28, 0x8aa),
    (32, 0x6f),
    (36, 0x3a),
    (40, 0x1),
    (64, 0x400),
    (68, 0x400),
    (72, 0x2),
    (80, 0x2),
    (752, 0x197),
    (760, 0xf00),
    (764, 0x400),
    (768, 0x400),
    (772, 0x2000002),
];

/// 2048-byte `IS_MODE_POSSIBLE` parameter block.
#[derive(Clone, Copy)]
pub struct ImpParams {
    bytes: [u8; 2048],
}

impl ImpParams {
    /// Size of the parameter block.
    pub const LEN: usize = 2048;
    /// Offset of the mode timing words (`hv[7]`).
    pub const TIMING_OFFSET: usize = 12;
    /// Offset of the two 16-bit `minFrameIdle` words.
    pub const IDLE_OFFSET: usize = 76;
    /// Offset of `cursorSize32p`.
    pub const CURSOR_SIZE_OFFSET: usize = 81;
    /// `cursorSize32p` value for a 64-pixel cursor.
    pub const CURSOR_SIZE_64: u8 = 2;

    /// Applies the fixed defaults, then the chosen mode when there is one.
    pub fn new(mode: Option<&HeadMode>) -> Self {
        let mut me = Self { bytes: [0; 2048] };
        for (off, val) in IMP_FIXED {
            me.write_u32(off as usize, val);
        }
        if let Some(m) = mode {
            let hv = [
                m.pclk_hz / 1000,
                m.raster_size & 0xffff,
                m.raster_size >> 16,
                m.blank_start & 0xffff,
                m.blank_start >> 16,
                m.blank_end & 0xffff,
                m.blank_end >> 16,
            ];
            for (i, v) in hv.iter().enumerate() {
                me.write_u32(Self::TIMING_OFFSET + i * 4, *v);
            }
            me.write_u16(Self::IDLE_OFFSET, (m.min_frame_idle & 0xffff) as u16);
            me.write_u16(Self::IDLE_OFFSET + 2, (m.min_frame_idle >> 16) as u16);
            if m.cursor64 {
                me.bytes[Self::CURSOR_SIZE_OFFSET] = Self::CURSOR_SIZE_64;
            }
        }
        me
    }

    /// A 32-bit word of the block.
    pub fn word(&self, offset: usize) -> Option<u32> {
        if offset + 4 > Self::LEN {
            return None;
        }
        Some(self.read_u32(offset))
    }

    /// A byte of the block.
    pub fn byte(&self, offset: usize) -> Option<u8> {
        self.bytes.get(offset).copied()
    }

    /// The raw 2048-byte block.
    pub fn bytes(&self) -> &[u8; 2048] {
        &self.bytes
    }

    fn write_u32(&mut self, off: usize, v: u32) {
        self.bytes[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn write_u16(&mut self, off: usize, v: u16) {
        self.bytes[off..off + 2].copy_from_slice(&v.to_le_bytes());
    }

    fn read_u32(&self, off: usize) -> u32 {
        u32::from_le_bytes([
            self.bytes[off],
            self.bytes[off + 1],
            self.bytes[off + 2],
            self.bytes[off + 3],
        ])
    }
}

impl core::fmt::Debug for ImpParams {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ImpParams")
            .field("pclk_khz", &self.word(Self::TIMING_OFFSET))
            .field("htotal", &self.word(Self::TIMING_OFFSET + 4))
            .field("vtotal", &self.word(Self::TIMING_OFFSET + 8))
            .field("idle", &self.word(Self::IDLE_OFFSET))
            .field("cursor_size32p", &self.byte(Self::CURSOR_SIZE_OFFSET))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mode::{Link, ModeRequest, flags, validate};

    fn mode_4k60() -> HeadMode {
        let req = ModeRequest {
            pclk_khz: 533_250,
            h_active: 3840,
            h_blank: 160,
            h_sync_offset: 48,
            h_sync_width: 32,
            v_active: 2160,
            v_blank: 62,
            v_sync_offset: 3,
            v_sync_width: 5,
            flags: flags::HSYNC_POSITIVE,
        };
        validate(&req, Link::hbr2_x4()).unwrap()
    }

    #[test]
    fn method_headers_encode_count_and_offset() {
        assert_eq!(method_header(1, 0x200), 0x0004_0200);
        assert_eq!(method_header(2, 0x218), 0x0008_0218);
        assert_eq!(method_header(4, 0x224), 0x0010_0224);
        // The low two offset bits are dropped, as in the C++.
        assert_eq!(method_header(1, 0x2003), method_header(1, 0x2000));
        let m = Method::one(0x209C);
        assert_eq!(m.header(), 0x0004_209C);
        assert_eq!(m.count, 1);
    }

    #[test]
    fn head_method_values_match_the_golden_mode() {
        let m = mode_4k60();
        assert_eq!(mode_method(0x200c, 0, &m, false, false), Some(533_250_000));
        assert_eq!(mode_method(0x2028, 0, &m, false, false), Some(533_250_000));
        assert_eq!(mode_method(0x2064, 0, &m, false, false), Some(0x08AE_0FA0));
        assert_eq!(mode_method(0x2068, 0, &m, false, false), Some(0x0004_001F));
        assert_eq!(mode_method(0x206c, 0, &m, false, false), Some(0x003A_006F));
        assert_eq!(mode_method(0x2070, 0, &m, false, false), Some(0x08AA_0F6F));
        assert_eq!(mode_method(0x2218, 0, &m, false, false), Some(0x0003_003B));
        assert_eq!(mode_method(0x204c, 0, &m, false, false), Some(0x0870_0F00));
        // Polarity: clear bits 3:2, then OR the mode's bits.
        assert_eq!(
            mode_method(0x2004, 0xffff_ffff, &m, false, false),
            Some(0xffff_fffb)
        );
        // OLUT disabled: 0x2280 is written 0, the other three are untouched.
        assert_eq!(mode_method(0x2280, 0xdead_beef, &m, false, false), Some(0));
        assert_eq!(mode_method(0x2284, 0xdead_beef, &m, false, false), None);
        assert_eq!(mode_method(0x2288, 0xdead_beef, &m, false, false), None);
        assert_eq!(mode_method(0x228c, 0xdead_beef, &m, false, false), None);
        // OCSC is written 0 explicitly unless enabled.
        assert_eq!(mode_method(0x2240, 1, &m, false, false), Some(0));
        assert_eq!(mode_method(0x2244, 0, &m, false, false), None);
        // Unrelated offsets keep the snapshot.
        assert_eq!(mode_method(0x2050, 0x1234, &m, false, false), None);
        assert_eq!(mode_method(0x2000, 0x1234, &m, false, false), None);
    }

    #[test]
    fn olut_and_cursor_methods() {
        let mut m = mode_4k60();
        m.olut = true;
        assert_eq!(mode_method(0x2280, 0, &m, true, false), Some(0x40509));
        assert_eq!(mode_method(0x2284, 0, &m, true, false), Some(0xFFFF_FFFF));
        assert_eq!(mode_method(0x2288, 0, &m, true, false), Some(0xc0d0d006));
        assert_eq!(mode_method(0x228c, 0xdead_beef, &m, true, false), Some(0));
        // nvgsp-olut=0 turns the table off again even when the mode asks.
        assert_eq!(mode_method(0x2280, 0, &m, false, false), Some(0));
        assert_eq!(mode_method(0x2288, 0, &m, false, false), None);
        // OCSC needs both the mode and the NVRAM opt-in.
        assert_eq!(mode_method(0x2240, 1, &m, true, true), Some(1));
        assert_eq!(mode_method(0x2244, 0, &m, true, true), Some(0x10000));
        assert_eq!(mode_method(0x2258, 0, &m, true, true), Some(0x10000));
        assert_eq!(mode_method(0x226c, 0, &m, true, true), Some(0x10000));
        // HEAD_USAGE_BOUNDS: cursor 64 replaces bits 2:0, OLUT adds 0x1110.
        m.cursor64 = true;
        m.olut = true;
        assert_eq!(mode_method(0x2030, 0, &m, true, false), Some(0x1112));
        m.olut = false;
        assert_eq!(mode_method(0x2030, 7, &m, true, false), Some(2));
        assert_eq!(mode_method(0x2030, 0xfff8, &m, true, false), Some(0xfffa));
        m.cursor64 = false;
        assert_eq!(mode_method(0x2030, 0xffff, &m, true, false), None);
    }

    #[test]
    fn aux_params_layout_matches_dp_aux_read() {
        let p = AuxParams::dpcd_read(0x200, 0x202, 2).unwrap();
        assert_eq!(p.bytes().len(), 48);
        assert_eq!(p.display_id(), 0x200);
        assert_eq!(p.command(), 0x9);
        assert_eq!(p.address(), 0x202);
        assert_eq!(p.size(), 1); // bytes - 1
        assert_eq!(&p.bytes()[4..8], &[0x00, 0x02, 0x00, 0x00]);
        assert_eq!(&p.bytes()[12..16], &[0x09, 0x00, 0x00, 0x00]);
        assert_eq!(&p.bytes()[36..40], &[0x01, 0x00, 0x00, 0x00]);
        // Size gates.
        assert_eq!(
            AuxParams::dpcd_read(0x200, 0, 0),
            Err(ParamError::BadAuxSize)
        );
        assert_eq!(
            AuxParams::dpcd_read(0x200, 0, 17),
            Err(ParamError::BadAuxSize)
        );
        assert_eq!(AuxParams::dpcd_read(0x200, 0, 16).unwrap().size(), 15);
    }

    #[test]
    fn aux_params_power_and_edid_commands() {
        let on = AuxParams::dpcd_write_u8(0x200, 0x600, crate::dp::set_power_value(true));
        assert_eq!(on.command(), 0x8);
        assert_eq!(on.address(), 0x600);
        assert_eq!(on.data(0), Some(1));
        assert_eq!(on.size(), 0);
        let off = AuxParams::dpcd_write_u8(0x200, 0x600, crate::dp::set_power_value(false));
        assert_eq!(off.data(0), Some(2));

        let w = AuxParams::edid_offset_write(0x200);
        assert_eq!((w.command(), w.address(), w.size()), (0x4, 0x50, 0));
        let r = AuxParams::edid_read(0x200);
        assert_eq!((r.command(), r.address(), r.size()), (0x5, 0x50, 15));
        let s = AuxParams::edid_stop(0x200);
        assert_eq!((s.command(), s.address(), s.size()), (0x1, 0x50, 15));

        let mut p = AuxParams::dpcd_read(0x200, 0x100, 4).unwrap();
        assert_eq!(p.set_data(&[1, 2, 3, 4]), Ok(()));
        assert_eq!(p.data(0), Some(1));
        assert_eq!(p.data(3), Some(4));
        assert_eq!(p.data(4), Some(0));
        assert_eq!(p.data(16), None);
        assert_eq!(p.set_data(&[0u8; 17]), Err(ParamError::AuxDataTooLarge));
    }

    #[test]
    fn stream_params_encode_the_sst_block() {
        let p = StreamParams::new(Some(&mode_4k60()));
        assert_eq!(p.bytes().len(), 0x54);
        assert_eq!(p.dp_link(), 1);
        assert_eq!(p.enable_override(), 1);
        assert_eq!(p.h_blank_sym(), 584);
        assert_eq!(p.v_blank_sym(), 15_379);
        assert_eq!(p.color_format(), STREAM_COLOR_FORMAT_RGB);
        assert_eq!(p.enhanced_framing(), 1);
        assert_eq!(p.tu_size(), 64);
        assert_eq!(p.water_mark(), 20);
        // The four bytes at 0x44..0x48 must not be shifted: 0x180.176 put
        // colorFormat at bEnableTwoHeadOneOr and washed the panel out.
        assert_eq!(&p.bytes()[0x44..0x48], &[1, 0, 0, 0]);

        let d = StreamParams::new(None);
        assert_eq!(d.h_blank_sym(), 134);
        assert_eq!(d.v_blank_sym(), 3835);
        assert_eq!(d.tu_size(), 64);
        assert_eq!(d.water_mark(), 20);
    }

    #[test]
    fn imp_params_defaults_are_the_firmware_4k60_timing() {
        let p = ImpParams::new(None);
        assert_eq!(p.word(12), Some(533_250));
        assert_eq!(p.word(16), Some(4000));
        assert_eq!(p.word(20), Some(2222));
        assert_eq!(p.word(24), Some(3951));
        assert_eq!(p.word(28), Some(2218));
        assert_eq!(p.word(32), Some(111));
        assert_eq!(p.word(36), Some(58));
        assert_eq!(p.byte(81), Some(0));
        // A 4K60 mode reproduces the same timing words and adds the idle
        // fields, so the two sources agree.
        let m = mode_4k60();
        let q = ImpParams::new(Some(&m));
        for off in [12usize, 16, 20, 24, 28, 32, 36] {
            assert_eq!(q.word(off), p.word(off));
        }
        assert_eq!(q.word(76), Some(0x0003_003B));
        assert_eq!(q.byte(81), Some(0));
        // Fixed defaults not touched by the mode.
        assert_eq!(q.word(4), Some(0x101));
        assert_eq!(q.word(752), Some(0x197));
        assert_eq!(q.word(772), Some(0x2000002));
        assert_eq!(q.byte(2048), None);
        assert_eq!(q.word(2045), None);
    }

    #[test]
    fn imp_params_cursor64_sets_cursor_size() {
        let mut m = mode_4k60();
        m.cursor64 = true;
        m.min_frame_idle = 0x1234_5678;
        let p = ImpParams::new(Some(&m));
        assert_eq!(p.byte(81), Some(2));
        // The two 16-bit halves land little-endian at 76 and 78.
        assert_eq!(&p.bytes()[76..80], &[0x78, 0x56, 0x34, 0x12]);
        assert_eq!(p.word(76), Some(0x1234_5678));
    }

    #[test]
    fn window_format_and_composition_constants() {
        assert!(window_format_valid(0xCF));
        assert!(window_format_valid(0xE6));
        assert!(window_format_valid(0xD5));
        assert!(window_format_valid(0xF9));
        assert!(window_format_valid(0xD1));
        assert!(!window_format_valid(0xCE));
        assert!(!window_format_valid(0));
        assert_eq!(WINDOW_COMPOSITION_BYPASS, 0x10000);
        assert_eq!(WINDOW_COMPOSITION_BLEND, 0x80);
        assert_eq!(WINDOW_COMPOSITION_PARAMS_BLEND, 0x11);
        assert_eq!(WINDOW_ILUT_DIRECT10, 0x40508);
        assert_eq!(HEAD_OLUT_DIRECT10, 0x40509);
        assert_eq!(
            HEAD_USAGE_OLUT_ALLOWED | HEAD_USAGE_UPSCALING_ALLOWED | HEAD_USAGE_TAPS_2,
            0x1110
        );
        assert_eq!(WINDOW_USAGE_BOUNDS_VBIOS, 0x110f00);
        assert_eq!(WINDOW_USAGE_BOUNDS_LUT, 0x10110f00);
    }
}
