//! Register constants used by the message decoder/interpreter.
//!
//! Source: `NVGspCore/NVGspFalcon.hpp:8-30` (`namespace falcon`),
//! `NVGspCore/NVGspBooterFalcon.hpp:10-29` (`namespace sec2`) and the
//! sequencer/executor sites in `NVGspControl/NVGspControl.cpp:578-615`.
//! Values are byte-for-byte identical to the C++.

/// GSP Falcon engine register block (`NVGspFalcon.hpp:8-30`).
pub mod falcon {
    pub const BASE: u32 = 0x0011_0000;
    pub const MAILBOX0: u32 = BASE + 0x40;
    pub const MAILBOX1: u32 = BASE + 0x44;
    pub const CPU_CTL: u32 = BASE + 0x100;
    pub const BOOT_VEC: u32 = BASE + 0x104;
    pub const DMA_CTL: u32 = BASE + 0x10c;
    pub const DMA_BASE: u32 = BASE + 0x110;
    pub const DMA_MEM_OFFSET: u32 = BASE + 0x114;
    pub const DMA_COMMAND: u32 = BASE + 0x118;
    pub const DMA_FB_OFFSET: u32 = BASE + 0x11c;
    pub const DMA_BASE_HI: u32 = BASE + 0x128;
    pub const CPU_CTL_ALIAS: u32 = BASE + 0x130;
    pub const FBIF_TRANSCFG0: u32 = 0x0011_0600;
    pub const FBIF_CTL: u32 = 0x0011_0624;
    pub const BROM_MOD_SEL: u32 = 0x0011_1180;
    pub const BROM_UCODE_ID: u32 = 0x0011_1198;
    pub const BROM_ENGINE_MASK: u32 = 0x0011_119c;
    pub const BROM_PARA_ADDR0: u32 = 0x0011_1210;
    pub const FRTS_SCRATCH: u32 = 0x0000_1438;
    pub const WPR2_LO: u32 = 0x001f_a824;
    pub const WPR2_HI: u32 = 0x001f_a828;
    /// Sentinel read back by a wedged Falcon (`NVGspFalcon.hpp:29`).
    pub const PRI_ERROR: u32 = 0xbadf_5620;
}

/// SEC2 (Booter) register block (`NVGspBooterFalcon.hpp:10-29`).
pub mod sec2 {
    pub const BASE: u32 = 0x0084_0000;
    pub const MAILBOX0: u32 = BASE + 0x40;
    pub const MAILBOX1: u32 = BASE + 0x44;
    pub const CPU_CTL: u32 = BASE + 0x100;
    pub const BOOT_VEC: u32 = BASE + 0x104;
    pub const DMA_CTL: u32 = BASE + 0x10c;
    pub const DMA_BASE: u32 = BASE + 0x110;
    pub const DMA_MEM_OFFSET: u32 = BASE + 0x114;
    pub const DMA_COMMAND: u32 = BASE + 0x118;
    pub const DMA_FB_OFFSET: u32 = BASE + 0x11c;
    pub const DMA_BASE_HI: u32 = BASE + 0x128;
    pub const CPU_CTL_ALIAS: u32 = BASE + 0x130;
    pub const FBIF_TRANSCFG0: u32 = 0x0084_0600;
    pub const FBIF_CTL: u32 = 0x0084_0624;
    pub const BROM_MOD_SEL: u32 = 0x0084_1180;
    pub const BROM_UCODE_ID: u32 = 0x0084_1198;
    pub const BROM_ENGINE_MASK: u32 = 0x0084_119c;
    pub const BROM_PARA_ADDR0: u32 = 0x0084_1210;
    pub const PRI_ERROR: u32 = 0xbadf_5620;
}

/// Registers touched directly by `runCpuSequencer`
/// (`NVGspControl.cpp:578-615`). These are not part of the Falcon/SEC2 blocks.
pub mod sequencer {
    /// GSP falcon engine reset register (`NVGspControl.cpp:579,599`).
    pub const GSP_ENGINE_RESET: u32 = 0x0011_03c0;
    /// GSP falcon HWWCFG2 idle bit 12 (`NVGspControl.cpp:579,599`).
    pub const GSP_HWCFG2: u32 = 0x0011_00f4;
    /// GSP falcon BCR/idle control (`NVGspControl.cpp:580,600`).
    pub const GSP_BCR: u32 = 0x0011_1668;
    /// GSP falcon boot/ucode id register (`NVGspControl.cpp:582`).
    pub const GSP_BOOT_ID: u32 = 0x0011_0084;
    /// SEC2 status register polled by core-resume (`NVGspControl.cpp:609`).
    pub const SEC2_STATUS: u32 = 0x0011_80f8;
    /// Value op5 writes to [`GSP_BCR`] after reset (`NVGspControl.cpp:580`).
    pub const GSP_BCR_IDLE: u32 = 0;
    /// Value op8 writes to [`GSP_BCR`] before starting SEC2 (`NVGspControl.cpp:600`).
    pub const GSP_BCR_SEC2_START: u32 = 0x111;
    /// HWCFG2 idle bit checked by `resetPulse` (`NVGspControl.cpp:91`).
    pub const HWCFG2_IDLE: u32 = 1 << 12;
    /// `RUN_CPU` command written to CPU_CTL (`NVGspControl.cpp:591,608`).
    pub const CPU_CTL_RUN: u32 = 1 << 1;
    /// CPU_CTL HALTED bit (`NVGspControl.cpp:594-595,125-126`).
    pub const CPU_CTL_HALTED: u32 = 1 << 4;
    /// CPU_CTL alias selector bit (`NVGspControl.cpp:589,606,123`).
    pub const CPU_CTL_ALIAS_SELECT: u32 = 1 << 6;
    /// FBIF_CTL bit enabling the FBIF path (`NVGspControl.cpp:584`).
    pub const FBIF_CTL_ENABLE: u32 = 1 << 7;
    /// SEC2 "boot completed" bit in [`SEC2_STATUS`] (`NVGspControl.cpp:609`).
    pub const SEC2_BOOTED: u32 = 1 << 26;
}
