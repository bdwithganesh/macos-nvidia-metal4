//! The BAR0 register map and the decodes `NVFBProbe::probe` performs.
//!
//! Every offset comes from `NVFBProbe.cpp` (lines 33-62). The probe reads only
//! a 32-bit word at each offset, so the constants are byte offsets, not
//! indices. Nothing in this module performs I/O; [`survey`] takes a reader and
//! returns the values that were actually readable.

use crate::pci::{BarMap, read_bar32};

// Stable identification / status registers. Source order retained.
pub const BOOT0: u64 = 0x0000_0000;
pub const BOOT42: u64 = 0x0000_0A00;
pub const WPR2_LO: u64 = 0x001F_A824;
pub const WPR2_HI: u64 = 0x001F_A828;
pub const GSP_RISCV_CPUCTL: u64 = 0x0011_8388;
pub const USABLE_FB_SIZE_MB: u64 = 0x0011_83A4;
pub const VGA_WORKSPACE_BASE: u64 = 0x0062_5F04;
pub const HEAD_STATE_BASE: u64 = 0x0061_2078;
pub const HEAD_STRIDE: u64 = 0x0800;
pub const SEC2_UCODE3_FUSE: u64 = 0x0082_4148;
pub const GSP_UCODE9_FUSE: u64 = 0x0082_41E0;

pub const GSP_FALCON_MAILBOX0: u64 = 0x0011_0040;
pub const GSP_FALCON_MAILBOX1: u64 = 0x0011_0044;
pub const GSP_FALCON_RM: u64 = 0x0011_0084;
pub const GSP_FALCON_HWCFG2: u64 = 0x0011_00F4;
pub const GSP_FALCON_CPUCTL: u64 = 0x0011_0100;
pub const GSP_FALCON_BOOTVEC: u64 = 0x0011_0104;
pub const GSP_FALCON_DMACCTL: u64 = 0x0011_010C;
pub const GSP_FALCON_DMATRFCMD: u64 = 0x0011_0118;
pub const GSP_FALCON_ENGINE: u64 = 0x0011_03C0;
pub const GSP_FBIF_TRANSCFG0: u64 = 0x0011_0600;
pub const GSP_FBIF_CTL: u64 = 0x0011_0624;
pub const GSP_BROM_MODSEL: u64 = 0x0011_1180;
pub const GSP_BROM_UCODE_ID: u64 = 0x0011_1198;
pub const GSP_BROM_ENGINE_MASK: u64 = 0x0011_119C;
pub const GSP_BROM_PARAADDR0: u64 = 0x0011_1210;
pub const GSP_RISCV_BCR_CTL: u64 = 0x0011_1668;
pub const FWSEC_FRTS_SCRATCH: u64 = 0x0000_1438;

/// Published PROM aperture inside BAR0.
pub const PROM_BASE: u64 = 0x0030_0000;
/// 1 MiB, the size upstream RM reads.
pub const PROM_BYTES: usize = 0x0010_0000;
/// Four display heads are surveyed.
pub const HEAD_COUNT: u32 = 4;

/// One entry of the `gspSurvey[]` table: offset plus the property it feeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurveyRegister {
    pub offset: u64,
    pub property: &'static str,
}

/// `gspSurvey[]` in source order (lines 353-371).
pub const GSP_SURVEY: &[SurveyRegister] = &[
    SurveyRegister {
        offset: GSP_FALCON_MAILBOX0,
        property: "NVFBProbe-GSP-mailbox0",
    },
    SurveyRegister {
        offset: GSP_FALCON_MAILBOX1,
        property: "NVFBProbe-GSP-mailbox1",
    },
    SurveyRegister {
        offset: GSP_FALCON_RM,
        property: "NVFBProbe-GSP-falcon-rm",
    },
    SurveyRegister {
        offset: GSP_FALCON_HWCFG2,
        property: "NVFBProbe-GSP-hwcfg2",
    },
    SurveyRegister {
        offset: GSP_FALCON_CPUCTL,
        property: "NVFBProbe-GSP-falcon-cpuctl",
    },
    SurveyRegister {
        offset: GSP_FALCON_BOOTVEC,
        property: "NVFBProbe-GSP-bootvec",
    },
    SurveyRegister {
        offset: GSP_FALCON_DMACCTL,
        property: "NVFBProbe-GSP-dmactl",
    },
    SurveyRegister {
        offset: GSP_FALCON_DMATRFCMD,
        property: "NVFBProbe-GSP-dmatrfcmd",
    },
    SurveyRegister {
        offset: GSP_FALCON_ENGINE,
        property: "NVFBProbe-GSP-engine",
    },
    SurveyRegister {
        offset: GSP_FBIF_TRANSCFG0,
        property: "NVFBProbe-GSP-fbif-transcfg0",
    },
    SurveyRegister {
        offset: GSP_FBIF_CTL,
        property: "NVFBProbe-GSP-fbif-ctl",
    },
    SurveyRegister {
        offset: GSP_BROM_MODSEL,
        property: "NVFBProbe-GSP-brom-modsel",
    },
    SurveyRegister {
        offset: GSP_BROM_UCODE_ID,
        property: "NVFBProbe-GSP-brom-ucode-id",
    },
    SurveyRegister {
        offset: GSP_BROM_ENGINE_MASK,
        property: "NVFBProbe-GSP-brom-engine-mask",
    },
    SurveyRegister {
        offset: GSP_BROM_PARAADDR0,
        property: "NVFBProbe-GSP-brom-paraaddr0",
    },
    SurveyRegister {
        offset: GSP_RISCV_BCR_CTL,
        property: "NVFBProbe-GSP-riscv-bcr",
    },
    SurveyRegister {
        offset: FWSEC_FRTS_SCRATCH,
        property: "NVFBProbe-GSP-frts-scratch",
    },
];

/// `BOOT0` / `BOOT42` identification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootId {
    pub boot0: u32,
    pub boot42: u32,
    /// `((boot0 >> 24) & 0x1f) | (((boot0 >> 8) & 1) << 5)`: 6 bits.
    pub architecture: u32,
    /// `(boot0 >> 20) & 0xf`.
    pub implementation: u32,
}

impl BootId {
    pub fn decode(boot0: u32, boot42: u32) -> Self {
        Self {
            boot0,
            boot42,
            architecture: ((boot0 >> 24) & 0x1f) | (((boot0 >> 8) & 0x1) << 5),
            implementation: (boot0 >> 20) & 0xf,
        }
    }
}

/// WPR2 low/high pair; bit 31 of the high word enables it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wpr2 {
    pub low: u32,
    pub high: u32,
}

impl Wpr2 {
    pub fn decode(low: u32, high: u32) -> Self {
        Self { low, high }
    }

    pub fn enabled(&self) -> bool {
        (self.high >> 31) & 1 != 0
    }
}

/// `usable-FB` and `VGA-workspace-reg` pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FramebufferGeometry {
    pub usable_fb_mb: u32,
    pub vga_workspace_register: u32,
}

impl FramebufferGeometry {
    pub fn decode(usable_fb_mb: u32, vga_workspace_register: u32) -> Self {
        Self {
            usable_fb_mb,
            vga_workspace_register,
        }
    }

    /// Bit 3: the workspace offset field is valid.
    pub fn workspace_valid(&self) -> bool {
        self.vga_workspace_register & (1 << 3) != 0
    }

    /// `(reg & 0xffffff00) << 8`; the field is in 256-byte units.
    pub fn workspace_offset(&self) -> u64 {
        u64::from(self.vga_workspace_register & 0xffff_ff00) << 8
    }
}

/// One head's state word.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadState {
    pub head: u32,
    pub state: u32,
}

impl HeadState {
    /// `(state >> 8) & 3`.
    pub fn mode(&self) -> u32 {
        (self.state >> 8) & 3
    }
}

/// A fuse register and its decoded "highest set bit + 1" version.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FuseVersion {
    pub raw: u32,
    pub version: u32,
}

impl FuseVersion {
    pub fn decode(raw: u32) -> Self {
        Self {
            raw,
            version: fuse_version(raw),
        }
    }
}

/// The source's loop: `while (bits) { ++version; bits >>= 1; }`.
///
/// That is the 1-based position of the highest set bit, and 0 for a zero fuse.
pub fn fuse_version(raw: u32) -> u32 {
    if raw == 0 {
        0
    } else {
        32 - raw.leading_zeros()
    }
}

/// Offset of `head`'s state register, or `None` past [`HEAD_COUNT`].
pub fn head_state_offset(head: u32) -> Option<u64> {
    if head >= HEAD_COUNT {
        return None;
    }
    Some(HEAD_STATE_BASE + u64::from(head) * HEAD_STRIDE)
}

/// Read every register in [`GSP_SURVEY`], skipping the ones the window cannot
/// serve. The result keeps source order and, like the kext, sets no property
/// for an unreadable offset.
pub fn survey<M: BarMap + ?Sized>(bar: &M) -> Vec<(SurveyRegister, u32)> {
    let mut out = Vec::new();
    for register in GSP_SURVEY {
        if let Some(value) = read_bar32(bar, register.offset) {
            out.push((*register, value));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pci::MemoryBar;

    #[test]
    fn fuse_version_is_bit_length() {
        assert_eq!(fuse_version(0), 0);
        assert_eq!(fuse_version(1), 1);
        assert_eq!(fuse_version(0x2), 2);
        assert_eq!(fuse_version(0x7), 3);
        assert_eq!(fuse_version(0x80), 8);
        assert_eq!(fuse_version(0xf0), 8);
        assert_eq!(fuse_version(0x8000_0000), 32);
        assert_eq!(fuse_version(0xffff_ffff), 32);
    }

    #[test]
    fn boot_id_bit_layout() {
        // bits 24-28 = 0x1b, bit 8 = 1, bits 20-23 = 0xa.
        let boot0 = 0x1b00_0000 | (0xa << 20) | (1 << 8);
        let id = BootId::decode(boot0, 0x42);
        assert_eq!(id.architecture, 0x1b | 0x20);
        assert_eq!(id.implementation, 0xa);
        assert_eq!(id.boot42, 0x42);
        let zero = BootId::decode(0, 0);
        assert_eq!(zero.architecture, 0);
        assert_eq!(zero.implementation, 0);
        // Architecture bits are 6 wide: 0x1f | 0x20.
        let full = BootId::decode(0x1f00_0000 | (1 << 8), 0);
        assert_eq!(full.architecture, 0x3f);
    }

    #[test]
    fn wpr2_enable_is_high_bit() {
        assert!(Wpr2::decode(0, 0x8000_0000).enabled());
        assert!(!Wpr2::decode(0, 0x7fff_ffff).enabled());
        assert!(!Wpr2::decode(0, 0).enabled());
    }

    #[test]
    fn vga_workspace_decode() {
        let geometry = FramebufferGeometry::decode(16_384, 0x0000_0808);
        assert!(geometry.workspace_valid());
        assert_eq!(geometry.workspace_offset(), 0x80_000);
        let invalid = FramebufferGeometry::decode(0, 0x0000_0100);
        assert!(!invalid.workspace_valid());
        assert_eq!(invalid.workspace_offset(), 0x10000);
        assert_eq!(invalid.usable_fb_mb, 0);
    }

    #[test]
    fn head_mode_is_bits_9_and_10() {
        let head = HeadState {
            head: 0,
            state: 0x0000_0300,
        };
        assert_eq!(head.mode(), 3);
        assert_eq!(
            HeadState {
                head: 1,
                state: 0x0000_0400
            }
            .mode(),
            0
        );
    }

    #[test]
    fn head_offsets_stay_inside_four_heads() {
        assert_eq!(head_state_offset(0), Some(0x0061_2078));
        assert_eq!(head_state_offset(3), Some(0x0061_2078 + 3 * 0x800));
        assert_eq!(head_state_offset(4), None);
    }

    #[test]
    fn survey_skips_unreadable_registers() {
        // A window that ends just after mailbox1: falcon-rm at 0x110084 is out
        // of range and is skipped, while the low frts-scratch register at
        // 0x1438 still fits.
        let mut bar = MemoryBar::new(0x0011_0048);
        bar.set_u32(GSP_FALCON_MAILBOX0, 0x1000);
        bar.set_u32(GSP_FALCON_MAILBOX1, 0x1001);
        bar.set_u32(FWSEC_FRTS_SCRATCH, 0x1438);
        let values = survey(&bar);
        assert_eq!(values.len(), 3);
        assert_eq!(values[0].0.property, "NVFBProbe-GSP-mailbox0");
        assert_eq!(values[0].1, 0x1000);
        assert_eq!(values[1].0.property, "NVFBProbe-GSP-mailbox1");
        assert_eq!(values[1].1, 0x1001);
        assert_eq!(values[2].0.property, "NVFBProbe-GSP-frts-scratch");
        assert_eq!(values[2].1, 0x1438);
    }
}
