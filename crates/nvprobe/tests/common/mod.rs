//! Shared mock platform for the integration tests.
//!
//! The image is the one from `NVFramebuffer.cpp`'s header comment: console at
//! `0x1890000000`, `BAR1 phys=0x1890000000 len=0x10000000`, RTX 4080
//! `10de:2704`, `cmd=0x0003`. BAR0 is a 4 MiB window so the 1 MiB PROM
//! aperture at `0x300000` is addressable.

use nvprobe::pci::{BarInfo, BarMap, ConfigSpace, MemoryBar, PciConfig};
use nvprobe::probe::{DmaBufferInfo, ProbeHardware};
use nvprobe::regs;
use nvprobe::{ConsoleInfo, rom};

pub const CONSOLE_BASE: u64 = 0x1890000000;
pub const BAR0_LENGTH: usize = 0x0100_0000;

pub struct MockDevice {
    pub config: ConfigSpace,
    pub bar0: Option<MemoryBar>,
    pub platform: bool,
    pub console: Option<ConsoleInfo>,
    pub bars: Vec<BarInfo>,
    pub args: Vec<(&'static str, i32)>,
    pub package: Option<Vec<u8>>,
    pub attempts: Vec<&'static str>,
    pub dma_available: bool,
    pub dma_pages: usize,
}

impl MockDevice {
    /// A bare RTX 4080 function with no BAR0 mapping and no platform expert.
    pub fn rtx4080() -> Self {
        let mut config = ConfigSpace::zeroed(256);
        config.set_ids(0x10de, 0x2704);
        config.set_u16(0x04, 0x0003);
        Self {
            config,
            bar0: None,
            platform: false,
            console: None,
            bars: Vec::new(),
            args: Vec::new(),
            package: None,
            attempts: Vec::new(),
            dma_available: true,
            dma_pages: 512,
        }
    }

    /// The full reference machine: platform expert, relocated console and two
    /// memory BARs.
    pub fn reference() -> Self {
        let mut device = Self::rtx4080();
        device.platform = true;
        device.console = Some(ConsoleInfo {
            base: CONSOLE_BASE,
            width: 3840,
            height: 2160,
            depth: 32,
            row_bytes: 16384,
        });
        device.bars = vec![
            BarInfo {
                index: 0,
                register: 0x10,
                physical: 0x0000_f000_0000,
                length: BAR0_LENGTH as u64,
            },
            BarInfo {
                index: 1,
                register: 0x14,
                physical: CONSOLE_BASE,
                length: 0x1000_0000,
            },
        ];
        device
    }

    pub fn with_bar0(mut self, bar: MemoryBar) -> Self {
        self.bar0 = Some(bar);
        self
    }

    pub fn with_arg(mut self, name: &'static str, value: i32) -> Self {
        self.args.push((name, value));
        self
    }

    pub fn with_attempt(mut self, key: &'static str) -> Self {
        self.attempts.push(key);
        self
    }
}

impl ProbeHardware for MockDevice {
    fn config(&self) -> &dyn PciConfig {
        &self.config
    }

    fn platform_present(&self) -> bool {
        self.platform
    }

    fn console_info(&self) -> Option<ConsoleInfo> {
        self.console
    }

    fn device_memory(&self, register: u8) -> Option<BarInfo> {
        self.bars
            .iter()
            .copied()
            .find(|bar| bar.register == register)
    }

    fn bar0(&self) -> Option<&dyn BarMap> {
        self.bar0.as_ref().map(|bar| bar as &dyn BarMap)
    }

    fn boot_arg(&self, name: &str) -> Option<i32> {
        self.args
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| *value)
    }

    fn embedded_package(&self) -> Option<&[u8]> {
        self.package.as_deref()
    }

    fn property_bool(&self, key: &str) -> bool {
        self.attempts.contains(&key)
    }

    fn dma_buffer(&mut self, bytes: usize, contiguous: bool) -> Option<DmaBufferInfo> {
        if !self.dma_available {
            return None;
        }
        let pages = if contiguous { 1 } else { bytes.div_ceil(4096) };
        let pages = pages.min(self.dma_pages.max(1));
        Some(DmaBufferInfo {
            bus_address: 0x0010_0000,
            page_buses: (0..pages)
                .map(|page| 0x0020_0000 + page as u64 * 0x1000)
                .collect(),
        })
    }
}

/// Register values placed in the synthetic BAR0.
pub const BOOT0: u32 = 0x1ba0_0100;
pub const BOOT42: u32 = 0x0000_0042;
pub const WPR2_LO: u32 = 0x0000_1000;
pub const WPR2_HI: u32 = 0x8000_1000;
pub const GSP_CPUCTL: u32 = 0x0000_0001;
pub const USABLE_FB_MB: u32 = 16_384;
pub const VGA_WORKSPACE: u32 = 0x0000_0808;
pub const HEAD_STATES: [u32; 4] = [0x0000_0300, 0x0000_0100, 0x0000_0200, 0];
pub const SEC2_FUSE: u32 = 0x0000_0005;
pub const GSP_FUSE: u32 = 0x0000_0100;

/// `0xA000_0000 | index` for the 17 survey registers, in source order.
pub fn survey_value(index: usize) -> u32 {
    0xa000_0000 | index as u32
}

/// BAR0 with every readable register and a one-image ROM chain.
pub fn reference_bar0() -> MemoryBar {
    let mut bar = MemoryBar::new(BAR0_LENGTH);
    bar.set_u32(regs::BOOT0, BOOT0);
    bar.set_u32(regs::BOOT42, BOOT42);
    bar.set_u32(regs::WPR2_LO, WPR2_LO);
    bar.set_u32(regs::WPR2_HI, WPR2_HI);
    bar.set_u32(regs::GSP_RISCV_CPUCTL, GSP_CPUCTL);
    bar.set_u32(regs::USABLE_FB_SIZE_MB, USABLE_FB_MB);
    bar.set_u32(regs::VGA_WORKSPACE_BASE, VGA_WORKSPACE);
    for (head, state) in HEAD_STATES.iter().enumerate() {
        bar.set_u32(
            regs::HEAD_STATE_BASE + head as u64 * regs::HEAD_STRIDE,
            *state,
        );
    }
    bar.set_u32(regs::SEC2_UCODE3_FUSE, SEC2_FUSE);
    bar.set_u32(regs::GSP_UCODE9_FUSE, GSP_FUSE);
    for (index, register) in regs::GSP_SURVEY.iter().enumerate() {
        bar.set_u32(register.offset, survey_value(index));
    }
    // A single LAST image: signature, PCIR at +0x1a, one 512-byte block.
    let mut header = vec![0u8; 512];
    rom::build_image(&mut header, 0, 1, true);
    for index in 0..header.len() {
        let offset = regs::PROM_BASE + index as u64;
        // Write through a 4-byte-aligned view; the builder only touches the
        // first 0x30 bytes, so a word copy keeps the helper simple.
        if index % 4 == 0 {
            let mut word = [0u8; 4];
            for (i, slot) in word.iter_mut().enumerate() {
                *slot = header.get(index + i).copied().unwrap_or(0);
            }
            bar.set_u32(offset, u32::from_le_bytes(word));
        }
    }
    bar
}

/// Expected log for [`MockDevice::reference`] + [`reference_bar0`].
pub fn expected_reference_log() -> Vec<String> {
    let mut lines = vec![
        "NVFBProbe: ==== begin ==== vendor=10de device=2704 class=000000\n".to_string(),
        "NVFBProbe: console base=0x1890000000 3840x2160 depth=32 rowBytes=16384\n".to_string(),
        "NVFBProbe: BAR0 reg=0x10 phys=0xf0000000 len=0x1000000\n".to_string(),
        "NVFBProbe: BAR1 reg=0x14 phys=0x1890000000 len=0x10000000   <== CONSOLE IS HERE\n"
            .to_string(),
        format!("NVFBProbe: BOOT0=0x{BOOT0:08x} BOOT42=0x{BOOT42:08x} arch=0x3b impl=0xa\n"),
        format!("NVFBProbe: WPR2 lo=0x{WPR2_LO:08x} hi=0x{WPR2_HI:08x} enabled=1\n"),
        format!("NVFBProbe: GSP RISC-V CPUCTL=0x{GSP_CPUCTL:08x}\n"),
        format!(
            "NVFBProbe: usable-FB={USABLE_FB_MB} MiB VGA-workspace-reg=0x{VGA_WORKSPACE:08x} valid=1 offset=0x80000\n"
        ),
    ];
    for (head, state) in HEAD_STATES.iter().enumerate() {
        let mode = (state >> 8) & 3;
        lines.push(format!(
            "NVFBProbe: head{head} state=0x{state:08x} mode={mode}\n"
        ));
    }
    lines.extend([
        "NVFBProbe: SEC2 ucode3 fuse raw=0x00000005 version=3\n".to_string(),
        "NVFBProbe: captured VBIOS bytes=1048576 standard-chain=512 images=1\n".to_string(),
        "NVFBProbe: DMA-map small=1 addr=0x100000 scatter=1 pages=1 first=0x200000 last=0x3ff000\n"
            .to_string(),
        "NVFBProbe: cmd=0003  ==== end ==== declining attachment\n".to_string(),
    ]);
    lines
}
