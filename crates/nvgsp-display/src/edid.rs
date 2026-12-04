//! EDID parser.
//!
//! Port of `NVDisplay/NVDisplayEdid.hpp` (the freestanding parser NVDisplay
//! runs in-kernel) with the base-block established-timing list added: the
//! in-tree 0.3.0-era header parses detailed timings, standard timings and CTA
//! extensions only, while the newer parser recorded in `MEMORY/INDEX.md`
//! (2026-11-21 entry) also lists the base established timings as nominal
//! entries, keeps detailed timings first and deduplicates.
//!
//! Semantics preserved from the C++:
//! * a bad base-block header or checksum rejects the whole EDID;
//! * a bad extension checksum only skips that block (and is counted);
//! * at most 32 timings are kept, extras are dropped silently;
//! * the first base DTD is marked preferred and indexed as `preferred`;
//! * a CTA VIC that repeats an already-known detailed timing (same active
//!   size, refresh within 0.5 Hz) is dropped;
//! * display descriptors (0xFC name, 0xFD range) are only read when the
//!   18-byte slot has a zero pixel clock.
//!
//! 128, 256 and 384-byte buffers are supported: the base block plus as many
//! 128-byte extensions as the buffer actually contains, capped by the
//! advertised extension count.

/// Maximum number of timings kept (the C++ `kMaxTimings`).
pub const MAX_TIMINGS: usize = 32;
/// EDID block size (the C++ `kBlockSize`).
pub const BLOCK_SIZE: usize = 128;
/// Smallest accepted buffer: one base block.
pub const MIN_BYTES: usize = BLOCK_SIZE;
/// Largest buffer the parser looks at (base + two extensions).
pub const MAX_BYTES: usize = 384;
/// Monitor name buffer size (the C++ `char name[14]`).
pub const NAME_BYTES: usize = 14;

/// First four bytes of the base block header.
pub const HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];

/// Timing flag bits (the C++ `TimingFlags`).
pub mod flags {
    /// First base-block DTD (mandatory preferred timing since EDID 1.4).
    pub const PREFERRED: u8 = 0x01;
    /// Interlaced timing.
    pub const INTERLACED: u8 = 0x02;
    /// Hsync positive (digital separate/composite sync).
    pub const HSYNC_POSITIVE: u8 = 0x04;
    /// Vsync positive (digital separate sync only).
    pub const VSYNC_POSITIVE: u8 = 0x08;
    /// Full timing known; standard/established entries only have size + rate.
    pub const DETAILED: u8 = 0x10;
}

/// Where a timing came from (the C++ `Source`, plus the established list).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Source {
    /// Detailed timing descriptor in the base block.
    #[default]
    BaseDtd = 0,
    /// Standard timing pair in the base block.
    Standard = 1,
    /// Detailed timing descriptor in a CTA extension.
    CtaDtd = 2,
    /// CTA video data block VIC resolved through the CEA-861 table.
    CtaVic = 3,
    /// Base-block established timing bitmap (nominal size and rate only).
    Established = 4,
}

impl Source {
    /// Short name used by the NVDisplay debug dictionary.
    pub const fn as_str(self) -> &'static str {
        match self {
            Source::BaseDtd => "base-dtd",
            Source::Standard => "standard",
            Source::CtaDtd => "cta-dtd",
            Source::CtaVic => "cta-vic",
            Source::Established => "established",
        }
    }
}

/// One timing entry. Mirrors `nvedid::Timing`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timing {
    /// Pixel clock in kHz; 0 for standard and established entries.
    pub pixel_clock_khz: u32,
    /// Horizontal active pixels.
    pub h_active: u16,
    /// Horizontal blanking pixels.
    pub h_blank: u16,
    /// Horizontal sync offset (front porch).
    pub h_sync_offset: u16,
    /// Horizontal sync width.
    pub h_sync_width: u16,
    /// Vertical active lines.
    pub v_active: u16,
    /// Vertical blanking lines.
    pub v_blank: u16,
    /// Vertical sync offset (front porch).
    pub v_sync_offset: u16,
    /// Vertical sync width.
    pub v_sync_width: u16,
    /// Horizontal image size in millimetres.
    pub h_image_mm: u16,
    /// Vertical image size in millimetres.
    pub v_image_mm: u16,
    /// Refresh in milli-Hz. For standard/established entries this is the
    /// nominal rate times 1000.
    pub refresh_milli_hz: u32,
    /// Where the timing came from.
    pub source: Source,
    /// `flags` bits above.
    pub flags: u8,
}

impl Timing {
    /// `hActive + hBlank`.
    pub fn h_total(&self) -> u32 {
        u32::from(self.h_active) + u32::from(self.h_blank)
    }

    /// `vActive + vBlank`.
    pub fn v_total(&self) -> u32 {
        u32::from(self.v_active) + u32::from(self.v_blank)
    }

    /// True when the entry describes a full timing (a DTD).
    pub const fn is_detailed(&self) -> bool {
        self.flags & flags::DETAILED != 0
    }

    /// True when the entry is interlaced.
    pub const fn is_interlaced(&self) -> bool {
        self.flags & flags::INTERLACED != 0
    }

    /// True when this is the preferred timing.
    pub const fn is_preferred(&self) -> bool {
        self.flags & flags::PREFERRED != 0
    }
}

/// Why [`parse`] rejected a buffer. A rejected buffer yields no information at
/// all, matching the C++ "bad base block rejects the whole EDID".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Fewer than 128 bytes.
    TooShort,
    /// The eight-byte header is not `00 FF FF FF FF FF FF 00`.
    BadHeader,
    /// The base block checksum is not zero.
    BadBaseChecksum,
}

/// A parsed EDID. Sized like the C++ `nvedid::Info` (about 1.3 KiB) and
/// allocation-free.
#[derive(Clone)]
pub struct Info {
    /// Base header and checksum were valid.
    pub valid: bool,
    /// EDID version (byte 0x12).
    pub version: u8,
    /// EDID revision (byte 0x13).
    pub revision: u8,
    /// Extension count advertised at 0x7E.
    pub extension_count: u8,
    /// CTA extensions found in the buffer with a good checksum.
    pub extensions_parsed: u8,
    /// Extension blocks rejected for a bad checksum.
    pub bad_checksums: u8,
    /// Range descriptor present (0xFD).
    pub has_range: bool,
    /// Minimum vertical rate in Hz.
    pub min_v_hz: u8,
    /// Maximum vertical rate in Hz.
    pub max_v_hz: u8,
    /// Minimum horizontal rate in kHz.
    pub min_h_khz: u8,
    /// Maximum horizontal rate in kHz.
    pub max_h_khz: u8,
    /// Maximum pixel clock from the range descriptor, in MHz.
    pub max_pixel_clock_mhz: u16,
    name: [u8; NAME_BYTES],
    name_len: u8,
    preferred: i32,
    count: usize,
    timings: [Timing; MAX_TIMINGS],
}

impl Default for Info {
    fn default() -> Self {
        Self {
            valid: false,
            version: 0,
            revision: 0,
            extension_count: 0,
            extensions_parsed: 0,
            bad_checksums: 0,
            has_range: false,
            min_v_hz: 0,
            max_v_hz: 0,
            min_h_khz: 0,
            max_h_khz: 0,
            max_pixel_clock_mhz: 0,
            name: [0; NAME_BYTES],
            name_len: 0,
            preferred: -1,
            count: 0,
            timings: [Timing::default(); MAX_TIMINGS],
        }
    }
}

impl Info {
    /// Monitor name (0xFC), trimmed. Always ASCII: the parser maps anything
    /// outside `0x20..0x7f` to `?`.
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.name_len)]).unwrap_or("")
    }

    /// Raw monitor-name bytes including the terminator padding.
    pub fn name_bytes(&self) -> &[u8; NAME_BYTES] {
        &self.name
    }

    /// Index of the preferred timing, if the first base DTD parsed.
    pub fn preferred(&self) -> Option<usize> {
        if self.preferred < 0 {
            None
        } else {
            Some(self.preferred as usize)
        }
    }

    /// The timings that were kept, in parse order.
    pub fn timings(&self) -> &[Timing] {
        &self.timings[..self.count]
    }

    /// Appends a timing, dropping it when the table is full.
    fn add_timing(&mut self, t: Timing) -> bool {
        if self.count >= MAX_TIMINGS {
            return false;
        }
        self.timings[self.count] = t;
        self.count += 1;
        true
    }

    /// Number of entries from a given source.
    pub fn count_from(&self, source: Source) -> usize {
        self.timings().iter().filter(|t| t.source == source).count()
    }
}

/// Zero-sum check over one 128-byte block.
pub fn block_checksum_ok(block: &[u8]) -> bool {
    if block.len() < BLOCK_SIZE {
        return false;
    }
    let mut sum: u8 = 0;
    for b in &block[..BLOCK_SIZE] {
        sum = sum.wrapping_add(*b);
    }
    sum == 0
}

/// Refresh in milli-Hz from a pixel clock in kHz and raster totals, rounded
/// half up exactly like `nvedid::refreshMilliHz`.
pub fn refresh_milli_hz(pclk_khz: u32, h_total: u32, v_total: u32) -> u32 {
    let pixels = u64::from(h_total) * u64::from(v_total);
    if pixels == 0 {
        return 0;
    }
    let num = u64::from(pclk_khz) * 1_000_000;
    ((num + pixels / 2) / pixels) as u32
}

/// Refresh as 16.16 fixed point, as `IODisplayModeInformation` wants it.
pub fn refresh_fixed16(t: &Timing) -> u32 {
    let pixels = u64::from(t.h_total()) * u64::from(t.v_total());
    if !t.is_detailed() || pixels == 0 {
        return ((u64::from(t.refresh_milli_hz) << 16) / 1000) as u32;
    }
    let mut num = (u64::from(t.pixel_clock_khz) * 1000) << 16;
    if t.is_interlaced() {
        num *= 2;
    }
    ((num + pixels / 2) / pixels) as u32
}

/// Parses one 18-byte detailed timing descriptor. Returns `None` for display
/// descriptors (zero pixel clock) or nonsense, which also ends a CTA DTD list.
pub fn parse_dtd(d: &[u8], source: Source) -> Option<Timing> {
    if d.len() < 18 {
        return None;
    }
    let pclk10k = u32::from(d[0]) | (u32::from(d[1]) << 8);
    if pclk10k == 0 {
        return None;
    }
    let mut t = Timing {
        pixel_clock_khz: pclk10k * 10,
        h_active: u16::from(d[2]) | (u16::from(d[4] & 0xF0) << 4),
        h_blank: u16::from(d[3]) | (u16::from(d[4] & 0x0F) << 8),
        v_active: u16::from(d[5]) | (u16::from(d[7] & 0xF0) << 4),
        v_blank: u16::from(d[6]) | (u16::from(d[7] & 0x0F) << 8),
        h_sync_offset: u16::from(d[8]) | (u16::from(d[11] & 0xC0) << 2),
        h_sync_width: u16::from(d[9]) | (u16::from(d[11] & 0x30) << 4),
        v_sync_offset: u16::from(d[10] >> 4) | (u16::from(d[11] & 0x0C) << 2),
        v_sync_width: u16::from(d[10] & 0x0F) | (u16::from(d[11] & 0x03) << 4),
        h_image_mm: u16::from(d[12]) | (u16::from(d[14] & 0xF0) << 4),
        v_image_mm: u16::from(d[13]) | (u16::from(d[14] & 0x0F) << 8),
        ..Timing::default()
    };
    let f = d[17];
    t.flags = flags::DETAILED;
    if f & 0x80 != 0 {
        t.flags |= flags::INTERLACED;
    }
    if (f & 0x18) == 0x18 {
        // Digital separate sync: bit 2 = V polarity, bit 1 = H polarity.
        if f & 0x04 != 0 {
            t.flags |= flags::VSYNC_POSITIVE;
        }
        if f & 0x02 != 0 {
            t.flags |= flags::HSYNC_POSITIVE;
        }
    } else if (f & 0x18) == 0x10 {
        // Digital composite sync: bit 1 = H polarity.
        if f & 0x02 != 0 {
            t.flags |= flags::HSYNC_POSITIVE;
        }
    }
    t.source = source;
    if t.h_active == 0 || t.v_active == 0 {
        return None;
    }
    let mut mhz = refresh_milli_hz(t.pixel_clock_khz, t.h_total(), t.v_total());
    if t.is_interlaced() {
        mhz *= 2;
    }
    t.refresh_milli_hz = mhz;
    Some(t)
}

/// Parses one standard timing pair, keeping the C++ revision quirk: for
/// revision < 1.3 the 16:10 aspect code means square pixels.
pub fn parse_standard_timing(b0: u8, b1: u8, revision: u8) -> Option<Timing> {
    if (b0 == 0x01 && b1 == 0x01) || b0 == 0 {
        return None;
    }
    let w = (u32::from(b0) + 31) * 8;
    let h = match b1 >> 6 {
        0 => {
            if revision >= 3 {
                w * 10 / 16
            } else {
                w
            }
        }
        1 => w * 3 / 4,
        2 => w * 4 / 5,
        _ => w * 9 / 16,
    };
    Some(Timing {
        h_active: w as u16,
        v_active: h as u16,
        refresh_milli_hz: (u32::from(b1 & 0x3F) + 60) * 1000,
        source: Source::Standard,
        ..Timing::default()
    })
}

/// One CEA-861 progressive format the driver can drive.
struct VicTiming {
    vic: u8,
    pclk_khz: u32,
    h_active: u16,
    h_blank: u16,
    h_front: u16,
    h_sync: u16,
    v_active: u16,
    v_blank: u16,
    v_front: u16,
    v_sync: u16,
}

/// The C++ `kVics` table, verbatim.
const VICS: [VicTiming; 13] = [
    VicTiming {
        vic: 1,
        pclk_khz: 25_175,
        h_active: 640,
        h_blank: 160,
        h_front: 16,
        h_sync: 96,
        v_active: 480,
        v_blank: 45,
        v_front: 10,
        v_sync: 2,
    },
    VicTiming {
        vic: 4,
        pclk_khz: 74_250,
        h_active: 1280,
        h_blank: 370,
        h_front: 110,
        h_sync: 40,
        v_active: 720,
        v_blank: 30,
        v_front: 5,
        v_sync: 5,
    },
    VicTiming {
        vic: 16,
        pclk_khz: 148_500,
        h_active: 1920,
        h_blank: 280,
        h_front: 88,
        h_sync: 44,
        v_active: 1080,
        v_blank: 45,
        v_front: 4,
        v_sync: 5,
    },
    VicTiming {
        vic: 19,
        pclk_khz: 74_250,
        h_active: 1280,
        h_blank: 700,
        h_front: 440,
        h_sync: 40,
        v_active: 720,
        v_blank: 30,
        v_front: 5,
        v_sync: 5,
    },
    VicTiming {
        vic: 31,
        pclk_khz: 148_500,
        h_active: 1920,
        h_blank: 720,
        h_front: 528,
        h_sync: 44,
        v_active: 1080,
        v_blank: 45,
        v_front: 4,
        v_sync: 5,
    },
    VicTiming {
        vic: 32,
        pclk_khz: 74_250,
        h_active: 1920,
        h_blank: 830,
        h_front: 638,
        h_sync: 44,
        v_active: 1080,
        v_blank: 45,
        v_front: 4,
        v_sync: 5,
    },
    VicTiming {
        vic: 33,
        pclk_khz: 74_250,
        h_active: 1920,
        h_blank: 720,
        h_front: 528,
        h_sync: 44,
        v_active: 1080,
        v_blank: 45,
        v_front: 4,
        v_sync: 5,
    },
    VicTiming {
        vic: 34,
        pclk_khz: 74_250,
        h_active: 1920,
        h_blank: 280,
        h_front: 88,
        h_sync: 44,
        v_active: 1080,
        v_blank: 45,
        v_front: 4,
        v_sync: 5,
    },
    VicTiming {
        vic: 93,
        pclk_khz: 297_000,
        h_active: 3840,
        h_blank: 1660,
        h_front: 1276,
        h_sync: 88,
        v_active: 2160,
        v_blank: 90,
        v_front: 8,
        v_sync: 10,
    },
    VicTiming {
        vic: 94,
        pclk_khz: 297_000,
        h_active: 3840,
        h_blank: 1440,
        h_front: 1056,
        h_sync: 88,
        v_active: 2160,
        v_blank: 90,
        v_front: 8,
        v_sync: 10,
    },
    VicTiming {
        vic: 95,
        pclk_khz: 297_000,
        h_active: 3840,
        h_blank: 560,
        h_front: 176,
        h_sync: 88,
        v_active: 2160,
        v_blank: 90,
        v_front: 8,
        v_sync: 10,
    },
    VicTiming {
        vic: 96,
        pclk_khz: 594_000,
        h_active: 3840,
        h_blank: 1440,
        h_front: 1056,
        h_sync: 88,
        v_active: 2160,
        v_blank: 90,
        v_front: 8,
        v_sync: 10,
    },
    VicTiming {
        vic: 97,
        pclk_khz: 594_000,
        h_active: 3840,
        h_blank: 560,
        h_front: 176,
        h_sync: 88,
        v_active: 2160,
        v_blank: 90,
        v_front: 8,
        v_sync: 10,
    },
];

/// Resolves a CEA-861 VIC through the driver's table.
pub fn vic_timing(vic: u8) -> Option<Timing> {
    for k in &VICS {
        if k.vic != vic {
            continue;
        }
        let mut t = Timing {
            pixel_clock_khz: k.pclk_khz,
            h_active: k.h_active,
            h_blank: k.h_blank,
            h_sync_offset: k.h_front,
            h_sync_width: k.h_sync,
            v_active: k.v_active,
            v_blank: k.v_blank,
            v_sync_offset: k.v_front,
            v_sync_width: k.v_sync,
            flags: flags::DETAILED,
            source: Source::CtaVic,
            ..Timing::default()
        };
        if vic != 1 {
            // VIC 1 is the only format with negative sync on both axes.
            t.flags |= flags::HSYNC_POSITIVE | flags::VSYNC_POSITIVE;
        }
        t.refresh_milli_hz = refresh_milli_hz(t.pixel_clock_khz, t.h_total(), t.v_total());
        return Some(t);
    }
    None
}

/// The EDID 1.4 established-timing table: byte offset in the base block, bit,
/// active size, nominal refresh and the one interlaced legacy mode.
struct Established {
    byte: usize,
    mask: u8,
    h_active: u16,
    v_active: u16,
    hz: u16,
    interlaced: bool,
}

const ESTABLISHED: [Established; 17] = [
    Established {
        byte: 0x23,
        mask: 0x80,
        h_active: 720,
        v_active: 400,
        hz: 70,
        interlaced: false,
    },
    Established {
        byte: 0x23,
        mask: 0x40,
        h_active: 720,
        v_active: 400,
        hz: 88,
        interlaced: false,
    },
    Established {
        byte: 0x23,
        mask: 0x20,
        h_active: 640,
        v_active: 480,
        hz: 60,
        interlaced: false,
    },
    Established {
        byte: 0x23,
        mask: 0x10,
        h_active: 640,
        v_active: 480,
        hz: 67,
        interlaced: false,
    },
    Established {
        byte: 0x23,
        mask: 0x08,
        h_active: 640,
        v_active: 480,
        hz: 72,
        interlaced: false,
    },
    Established {
        byte: 0x23,
        mask: 0x04,
        h_active: 640,
        v_active: 480,
        hz: 75,
        interlaced: false,
    },
    Established {
        byte: 0x23,
        mask: 0x02,
        h_active: 800,
        v_active: 600,
        hz: 56,
        interlaced: false,
    },
    Established {
        byte: 0x23,
        mask: 0x01,
        h_active: 800,
        v_active: 600,
        hz: 60,
        interlaced: false,
    },
    Established {
        byte: 0x24,
        mask: 0x80,
        h_active: 800,
        v_active: 600,
        hz: 72,
        interlaced: false,
    },
    Established {
        byte: 0x24,
        mask: 0x40,
        h_active: 800,
        v_active: 600,
        hz: 75,
        interlaced: false,
    },
    Established {
        byte: 0x24,
        mask: 0x20,
        h_active: 832,
        v_active: 624,
        hz: 75,
        interlaced: false,
    },
    Established {
        byte: 0x24,
        mask: 0x10,
        h_active: 1024,
        v_active: 768,
        hz: 87,
        interlaced: true,
    },
    Established {
        byte: 0x24,
        mask: 0x08,
        h_active: 1024,
        v_active: 768,
        hz: 60,
        interlaced: false,
    },
    Established {
        byte: 0x24,
        mask: 0x04,
        h_active: 1024,
        v_active: 768,
        hz: 70,
        interlaced: false,
    },
    Established {
        byte: 0x24,
        mask: 0x02,
        h_active: 1024,
        v_active: 768,
        hz: 75,
        interlaced: false,
    },
    Established {
        byte: 0x24,
        mask: 0x01,
        h_active: 1280,
        v_active: 1024,
        hz: 75,
        interlaced: false,
    },
    Established {
        byte: 0x25,
        mask: 0x80,
        h_active: 1152,
        v_active: 870,
        hz: 75,
        interlaced: false,
    },
];

/// Nominal established timings for a base block.
pub fn established_timings(base: &[u8]) -> impl Iterator<Item = Timing> + '_ {
    ESTABLISHED
        .iter()
        .filter(move |e| base.len() > e.byte && base[e.byte] & e.mask != 0)
        .map(|e| Timing {
            h_active: e.h_active,
            v_active: e.v_active,
            refresh_milli_hz: u32::from(e.hz) * 1000,
            source: Source::Established,
            flags: if e.interlaced { flags::INTERLACED } else { 0 },
            ..Timing::default()
        })
}

/// Same active size and refresh within 0.5 Hz as an already-known detailed
/// timing: a VIC (or established entry) that only repeats a DTD.
pub fn have_timing(info: &Info, t: &Timing) -> bool {
    for o in info.timings() {
        let d = o.refresh_milli_hz.abs_diff(t.refresh_milli_hz);
        if o.is_detailed() && o.h_active == t.h_active && o.v_active == t.v_active && d < 500 {
            return true;
        }
    }
    false
}

fn parse_display_descriptor(d: &[u8], info: &mut Info) {
    if d.len() < 18 {
        return;
    }
    let tag = d[3];
    if tag == 0xFC {
        // Monitor name: stop at LF or NUL, keep ASCII printable only.
        let mut n = 0usize;
        let mut i = 5usize;
        while i < 18 && n < NAME_BYTES - 1 {
            let c = d[i];
            if c == 0x0A || c == 0x00 {
                break;
            }
            info.name[n] = if (0x20..0x7F).contains(&c) { c } else { b'?' };
            n += 1;
            i += 1;
        }
        while n > 0 && info.name[n - 1] == b' ' {
            n -= 1;
        }
        info.name_len = n as u8;
        for b in info.name.iter_mut().skip(n) {
            *b = 0;
        }
    } else if tag == 0xFD {
        // Range limits; EDID 1.4 offset flags live in d[4].
        let off = d[4];
        info.has_range = true;
        info.min_v_hz = d[5];
        info.max_v_hz = d[6];
        info.min_h_khz = d[7];
        info.max_h_khz = d[8];
        // +255 offsets cannot be represented in u8; clamp like the C++.
        if off & 0x02 != 0 {
            info.max_v_hz = 0xFF;
        }
        if off & 0x08 != 0 {
            info.max_h_khz = 0xFF;
        }
        info.max_pixel_clock_mhz = u16::from(d[9]) * 10;
    }
}

fn parse_cta(b: &[u8], info: &mut Info) {
    // b[0] = 0x02 tag, b[1] = revision, b[2] = DTD offset (0 or 4: no DTDs).
    if b.len() < BLOCK_SIZE {
        return;
    }
    let dtd_off = usize::from(b[2]);
    if !(4..=BLOCK_SIZE - 1).contains(&dtd_off) {
        return;
    }
    // Data blocks at 4..dtd_off; tag 2 is the video data block with VICs.
    let mut i = 4usize;
    while i < dtd_off {
        let tag = b[i] >> 5;
        let n = usize::from(b[i] & 31);
        if i + 1 + n > dtd_off {
            break;
        }
        if tag == 2 {
            for j in 0..n {
                if let Some(t) = vic_timing(b[i + 1 + j] & 0x7F) {
                    if !have_timing(info, &t) {
                        info.add_timing(t);
                    }
                }
            }
        }
        i += 1 + n;
    }
    // DTDs after the data blocks; a zero pixel clock ends the list.
    let mut off = dtd_off;
    // The C++ condition is `off + 18 <= kBlockSize - 1`.
    while off <= BLOCK_SIZE - 1 - 18 {
        match parse_dtd(&b[off..off + 18], Source::CtaDtd) {
            Some(t) => {
                info.add_timing(t);
            }
            None => break,
        }
        off += 18;
    }
}

/// Parses an EDID buffer (128, 256 or 384 bytes).
pub fn parse(edid: &[u8]) -> Result<Info, ParseError> {
    if edid.len() < MIN_BYTES {
        return Err(ParseError::TooShort);
    }
    if edid[..8] != HEADER {
        return Err(ParseError::BadHeader);
    }
    if !block_checksum_ok(&edid[..BLOCK_SIZE]) {
        return Err(ParseError::BadBaseChecksum);
    }
    let mut info = Info {
        valid: true,
        version: edid[0x12],
        revision: edid[0x13],
        extension_count: edid[0x7E],
        ..Info::default()
    };

    // Detailed timing / display descriptors at 0x36, 0x48, 0x5A, 0x6C.
    for i in 0..4usize {
        let off = 0x36 + i * 18;
        let d = &edid[off..off + 18];
        if let Some(mut t) = parse_dtd(d, Source::BaseDtd) {
            if i == 0 {
                t.flags |= flags::PREFERRED; // mandatory since EDID 1.4
            }
            if info.add_timing(t) && i == 0 {
                info.preferred = 0;
            }
        } else if d[0] == 0 && d[1] == 0 {
            parse_display_descriptor(d, &mut info);
        }
    }
    // Established timings are nominal entries; a DTD of the same size and
    // rate already in the table wins (detailed timing priority).
    for t in established_timings(&edid[..BLOCK_SIZE]) {
        if !have_timing(&info, &t) {
            info.add_timing(t);
        }
    }
    // Standard timings at 0x26..0x35.
    for i in 0..8usize {
        if let Some(t) =
            parse_standard_timing(edid[0x26 + i * 2], edid[0x27 + i * 2], info.revision)
        {
            info.add_timing(t);
        }
    }
    // Extension blocks actually present in the buffer.
    let mut blk = 1usize;
    while blk <= usize::from(info.extension_count) && (blk + 1) * BLOCK_SIZE <= edid.len() {
        let b = &edid[blk * BLOCK_SIZE..(blk + 1) * BLOCK_SIZE];
        if !block_checksum_ok(b) {
            info.bad_checksums += 1;
        } else if b[0] == 0x02 {
            info.extensions_parsed += 1;
            parse_cta(b, &mut info);
        }
        blk += 1;
    }
    Ok(info)
}

/// Index of the best DTD for an active size: the preferred one when it
/// matches, else the first detailed (non-interlaced) timing of that size.
pub fn find_detailed(info: &Info, w: u32, h: u32) -> Option<usize> {
    if let Some(p) = info.preferred() {
        let t = info.timings()[p];
        if u32::from(t.h_active) == w && u32::from(t.v_active) == h && !t.is_interlaced() {
            return Some(p);
        }
    }
    info.timings().iter().position(|t| {
        t.is_detailed()
            && !t.is_interlaced()
            && u32::from(t.h_active) == w
            && u32::from(t.v_active) == h
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The raw 256-byte BenQ PD2705U EDID from
    /// `C:\hw\src\tests\nvdisplay_edid_check.cpp:12-29`, where it is described
    /// as the capture NVGspControl read over DP AUX. It is embedded here byte
    /// for byte and the checksums are asserted below, so a transcription slip
    /// cannot pass silently.
    const BENQ_PD2705U: [u8; 256] = [
        0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x09, 0xd1, 0x39, 0x80, 0x45, 0x54, 0x00,
        0x00, 0x0a, 0x20, 0x01, 0x04, 0xb5, 0x3c, 0x22, 0x78, 0x3f, 0x28, 0x95, 0xa7, 0x55, 0x4e,
        0xa3, 0x26, 0x0f, 0x50, 0x54, 0xa5, 0x6b, 0x80, 0xd1, 0xc0, 0xb3, 0x00, 0xa9, 0xc0, 0x81,
        0x80, 0x81, 0x00, 0x81, 0xc0, 0x01, 0x01, 0x01, 0x01, 0x4d, 0xd0, 0x00, 0xa0, 0xf0, 0x70,
        0x3e, 0x80, 0x30, 0x20, 0x35, 0x00, 0x55, 0x50, 0x21, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00,
        0xff, 0x00, 0x38, 0x33, 0x4e, 0x30, 0x33, 0x39, 0x32, 0x30, 0x30, 0x31, 0x39, 0x0a, 0x20,
        0x00, 0x00, 0x00, 0xfd, 0x00, 0x32, 0x4c, 0x87, 0x87, 0x3c, 0x01, 0x0a, 0x20, 0x20, 0x20,
        0x20, 0x20, 0x20, 0x00, 0x00, 0x00, 0xfc, 0x00, 0x42, 0x65, 0x6e, 0x51, 0x20, 0x50, 0x44,
        0x32, 0x37, 0x30, 0x35, 0x55, 0x0a, 0x01, 0xcc, 0x02, 0x03, 0x45, 0xf1, 0x4f, 0x5d, 0x5e,
        0x5f, 0x60, 0x61, 0x10, 0x1f, 0x22, 0x21, 0x20, 0x04, 0x13, 0x12, 0x03, 0x01, 0x23, 0x09,
        0x07, 0x07, 0x83, 0x01, 0x00, 0x00, 0xe2, 0x00, 0xcf, 0x6d, 0x03, 0x0c, 0x00, 0x20, 0x00,
        0x38, 0x78, 0x20, 0x00, 0x60, 0x01, 0x02, 0x03, 0x68, 0x1a, 0x00, 0x00, 0x01, 0x01, 0x28,
        0x3c, 0x00, 0xe3, 0x05, 0xc3, 0x01, 0xe3, 0x0f, 0x18, 0x00, 0xe6, 0x06, 0x05, 0x01, 0x62,
        0x62, 0x00, 0x56, 0x5e, 0x00, 0xa0, 0xa0, 0xa0, 0x29, 0x50, 0x30, 0x20, 0x35, 0x00, 0x55,
        0x50, 0x21, 0x00, 0x00, 0x1e, 0x4d, 0x6c, 0x80, 0xa0, 0x70, 0x70, 0x3e, 0x80, 0x30, 0x20,
        0x3a, 0x00, 0x55, 0x50, 0x21, 0x00, 0x00, 0x1a, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0xf0,
    ];

    /// Centi-Hz, the rounding the C++ host check uses.
    fn centi_hz(t: &Timing) -> u32 {
        (t.refresh_milli_hz + 5) / 10
    }

    fn set_checksum(block: &mut [u8]) {
        let mut sum: u8 = 0;
        for b in &block[..BLOCK_SIZE - 1] {
            sum = sum.wrapping_add(*b);
        }
        block[BLOCK_SIZE - 1] = 0u8.wrapping_sub(sum);
    }

    fn base_block() -> [u8; BLOCK_SIZE] {
        let mut b = [0u8; BLOCK_SIZE];
        b[..8].copy_from_slice(&HEADER);
        b[0x12] = 1;
        b[0x13] = 4;
        b
    }

    /// Encodes a DTD the way `parse_dtd` decodes it.
    #[allow(clippy::too_many_arguments)]
    fn encode_dtd(
        pclk10k: u16,
        h_active: u16,
        h_blank: u16,
        h_so: u16,
        h_sw: u16,
        v_active: u16,
        v_blank: u16,
        v_so: u16,
        v_sw: u16,
        hmm: u16,
        vmm: u16,
        flags_byte: u8,
    ) -> [u8; 18] {
        let mut d = [0u8; 18];
        d[0] = pclk10k as u8;
        d[1] = (pclk10k >> 8) as u8;
        d[2] = h_active as u8;
        d[3] = h_blank as u8;
        d[4] = (((h_active >> 8) & 0x0f) as u8) << 4 | (((h_blank >> 8) & 0x0f) as u8);
        d[5] = v_active as u8;
        d[6] = v_blank as u8;
        d[7] = (((v_active >> 8) & 0x0f) as u8) << 4 | (((v_blank >> 8) & 0x0f) as u8);
        d[8] = h_so as u8;
        d[9] = h_sw as u8;
        d[10] = (((v_so & 0x0f) as u8) << 4) | ((v_sw & 0x0f) as u8);
        d[11] = ((((h_so >> 8) & 0x03) as u8) << 6)
            | ((((h_sw >> 8) & 0x03) as u8) << 4)
            | ((((v_so >> 4) & 0x03) as u8) << 2)
            | (((v_sw >> 4) & 0x03) as u8);
        d[12] = hmm as u8;
        d[13] = vmm as u8;
        d[14] = (((hmm >> 8) & 0x0f) as u8) << 4 | (((vmm >> 8) & 0x0f) as u8);
        d[17] = flags_byte;
        d
    }

    fn put_dtd(base: &mut [u8; BLOCK_SIZE], slot: usize, dtd: &[u8; 18]) {
        let off = 0x36 + slot * 18;
        base[off..off + 18].copy_from_slice(dtd);
    }

    fn cta_block(vics: &[u8], dtd: Option<[u8; 18]>) -> [u8; BLOCK_SIZE] {
        let mut b = [0u8; BLOCK_SIZE];
        b[0] = 0x02; // CTA-861 extension tag
        b[1] = 0x03; // revision
        let mut off = 4usize;
        if !vics.is_empty() {
            b[off] = 0x40 | (vics.len() as u8 & 31);
            for (i, v) in vics.iter().enumerate() {
                b[off + 1 + i] = *v;
            }
            off += 1 + vics.len();
        }
        // The DTD offset always points past the data blocks, even when no DTD
        // follows: the zero pixel clock there ends the list.
        b[2] = off as u8;
        if let Some(d) = dtd {
            b[off..off + 18].copy_from_slice(&d);
        }
        set_checksum(&mut b);
        b
    }

    #[test]
    fn benq_fixture_checksums_are_zero() {
        // Proves the embedded copy is exactly the tree's fixture.
        assert!(block_checksum_ok(&BENQ_PD2705U[..128]));
        assert!(block_checksum_ok(&BENQ_PD2705U[128..256]));
        assert!(!block_checksum_ok(&BENQ_PD2705U[..127]));
        assert_eq!(BENQ_PD2705U[0x7E], 1);
    }

    #[test]
    fn benq_preferred_timing() {
        let info = parse(&BENQ_PD2705U).expect("fixture must parse");
        assert!(info.valid);
        assert_eq!((info.version, info.revision), (1, 4));
        assert_eq!(info.extension_count, 1);
        assert_eq!(info.extensions_parsed, 1);
        assert_eq!(info.bad_checksums, 0);
        assert_eq!(info.name(), "BenQ PD2705U");
        assert!(info.has_range);
        assert_eq!(info.min_v_hz, 50);
        assert_eq!(info.max_v_hz, 76);
        assert_eq!(info.min_h_khz, 135);
        assert_eq!(info.max_h_khz, 135);
        assert_eq!(info.max_pixel_clock_mhz, 600);

        let p = info.preferred().expect("first DTD is preferred");
        assert_eq!(p, 0);
        let t = info.timings()[p];
        assert_eq!(t.source, Source::BaseDtd);
        assert!(t.is_preferred() && t.is_detailed() && !t.is_interlaced());
        assert_eq!(t.h_active, 3840);
        assert_eq!(t.v_active, 2160);
        assert_eq!(t.pixel_clock_khz, 533_250);
        assert_eq!(t.h_total(), 4000);
        assert_eq!(t.v_total(), 2222);
        assert_eq!(t.h_sync_offset, 48);
        assert_eq!(t.h_sync_width, 32);
        assert_eq!(t.v_sync_offset, 3);
        assert_eq!(t.v_sync_width, 5);
        assert_eq!(t.h_image_mm, 597);
        assert_eq!(t.v_image_mm, 336);
        assert_eq!(centi_hz(&t), 6000);
        assert_eq!(t.refresh_milli_hz, 59_997);
        assert!(t.flags & flags::HSYNC_POSITIVE != 0);
        assert!(t.flags & flags::VSYNC_POSITIVE == 0);
        assert_eq!(find_detailed(&info, 3840, 2160), Some(0));
    }

    #[test]
    fn benq_timing_table_shape() {
        let info = parse(&BENQ_PD2705U).expect("fixture must parse");
        assert_eq!(info.count, 31); // 1 base DTD + 10 established + 6 standard + 12 VIC + 2 CTA DTD
        assert_eq!(info.count_from(Source::BaseDtd), 1);
        assert_eq!(info.count_from(Source::Established), 10);
        assert_eq!(info.count_from(Source::Standard), 6);
        assert_eq!(info.count_from(Source::CtaVic), 12);
        assert_eq!(info.count_from(Source::CtaDtd), 2);

        // Established entries are nominal and keep the table order.
        let est: [u16; 10] = info
            .timings()
            .iter()
            .filter(|t| t.source == Source::Established)
            .map(|t| t.h_active)
            .collect::<std::vec::Vec<_>>()
            .try_into()
            .unwrap();
        assert_eq!(est, [720, 640, 640, 800, 800, 832, 1024, 1024, 1280, 1152]);
        for t in info
            .timings()
            .iter()
            .filter(|t| t.source == Source::Established)
        {
            assert!(!t.is_detailed());
            assert_eq!(t.pixel_clock_khz, 0);
            assert!(t.refresh_milli_hz % 1000 == 0);
        }
        assert_eq!(info.timings()[10].v_active, 870); // 1152x870@75 last
        assert_eq!(info.timings()[10].refresh_milli_hz, 75_000);

        // Standard timings, in EDID order.
        let std: [u16; 6] = info
            .timings()
            .iter()
            .filter(|t| t.source == Source::Standard)
            .map(|t| t.h_active)
            .collect::<std::vec::Vec<_>>()
            .try_into()
            .unwrap();
        assert_eq!(std, [1920, 1680, 1600, 1280, 1280, 1280]);
        let std_v: [u16; 6] = info
            .timings()
            .iter()
            .filter(|t| t.source == Source::Standard)
            .map(|t| t.v_active)
            .collect::<std::vec::Vec<_>>()
            .try_into()
            .unwrap();
        assert_eq!(std_v, [1080, 1050, 900, 1024, 800, 720]);
    }

    #[test]
    fn benq_cta_timings_and_vic_dedupe() {
        let info = parse(&BENQ_PD2705U).expect("fixture must parse");
        let cta = info
            .timings()
            .iter()
            .find(|t| t.source == Source::CtaDtd && t.h_active == 2560)
            .copied()
            .expect("2560x1440 CTA DTD");
        assert_eq!(cta.pixel_clock_khz, 241_500);
        assert_eq!(centi_hz(&cta), 5995);
        assert_eq!(cta.h_total(), 2720);

        let pbp = info
            .timings()
            .iter()
            .find(|t| t.source == Source::CtaDtd && t.h_active == 1920)
            .copied()
            .expect("1920x2160 CTA DTD");
        assert_eq!(pbp.pixel_clock_khz, 277_250);
        assert_eq!(centi_hz(&pbp), 5999);

        // VIC 97 (4K60) repeats the base DTD and is folded away; VIC 95
        // (4K30) and VIC 16 (1080p60) survive.
        let mut vics = 0;
        let mut v1080 = 0;
        let mut v4k60 = 0;
        let mut v4k30 = 0;
        for t in info.timings().iter().filter(|t| t.source == Source::CtaVic) {
            vics += 1;
            if t.h_active == 1920
                && t.v_active == 1080
                && t.pixel_clock_khz == 148_500
                && t.h_blank == 280
                && centi_hz(t) == 6000
            {
                v1080 += 1;
            }
            if t.h_active == 3840 && centi_hz(t) == 6000 {
                v4k60 += 1;
            }
            if t.h_active == 3840 && centi_hz(t) == 3000 {
                v4k30 += 1;
            }
        }
        assert_eq!((vics, v1080, v4k60, v4k30), (12, 1, 0, 1));

        // VIC 1 is the only table entry with negative sync on both axes.
        let vic1 = info
            .timings()
            .iter()
            .find(|t| t.source == Source::CtaVic && t.h_active == 640)
            .copied()
            .unwrap();
        assert_eq!(
            vic1.flags & (flags::HSYNC_POSITIVE | flags::VSYNC_POSITIVE),
            0
        );
        // VIC 16 is +/+.
        let vic16 = info
            .timings()
            .iter()
            .find(|t| t.source == Source::CtaVic && t.h_active == 1920 && t.v_active == 1080)
            .copied()
            .unwrap();
        assert_eq!(
            vic16.flags & (flags::HSYNC_POSITIVE | flags::VSYNC_POSITIVE),
            flags::HSYNC_POSITIVE | flags::VSYNC_POSITIVE
        );

        // Ordering: the CTA DTDs are the last two entries.
        let n = info.count;
        assert_eq!(info.timings()[n - 2].h_active, 2560);
        assert_eq!(info.timings()[n - 1].h_active, 1920);
        assert_eq!(find_detailed(&info, 2560, 1440), Some(n - 2));
        assert_eq!(find_detailed(&info, 1920, 2160), Some(n - 1));
        assert_eq!(find_detailed(&info, 1234, 567), None);
    }

    #[test]
    fn base_only_buffer_still_parses() {
        let info = parse(&BENQ_PD2705U[..128]).expect("base block alone parses");
        assert!(info.valid);
        assert_eq!(info.extension_count, 1);
        assert_eq!(info.extensions_parsed, 0);
        assert_eq!(info.bad_checksums, 0);
        assert_eq!(info.count_from(Source::CtaDtd), 0);
        assert_eq!(info.count_from(Source::CtaVic), 0);
    }

    #[test]
    fn bad_extension_checksum_only_skips_that_block() {
        let mut bad = BENQ_PD2705U;
        bad[0xC6] ^= 0x01;
        let info = parse(&bad).expect("base block is still good");
        assert!(info.valid);
        assert_eq!(info.bad_checksums, 1);
        assert_eq!(info.extensions_parsed, 0);
        assert_eq!(info.count_from(Source::CtaDtd), 0);
        assert_eq!(info.count_from(Source::CtaVic), 0);
        // The base-block entries are untouched.
        assert_eq!(info.count_from(Source::BaseDtd), 1);
        assert_eq!(info.count_from(Source::Established), 10);
    }

    #[test]
    fn bad_base_checksum_rejects_everything() {
        let mut bad = BENQ_PD2705U;
        bad[0x40] ^= 0x01;
        assert!(matches!(parse(&bad), Err(ParseError::BadBaseChecksum)));
    }

    #[test]
    fn header_and_length_gates() {
        let mut bad = BENQ_PD2705U;
        bad[0] = 0x01;
        assert!(matches!(parse(&bad), Err(ParseError::BadHeader)));
        assert!(matches!(
            parse(&BENQ_PD2705U[..127]),
            Err(ParseError::TooShort)
        ));
        assert!(matches!(parse(&[]), Err(ParseError::TooShort)));
    }

    #[test]
    fn refresh_math_golden_values() {
        // 1080p60: 148.5 MHz over 2200x1125 is exactly 60 Hz.
        assert_eq!(refresh_milli_hz(148_500, 2200, 1125), 60_000);
        // 4K60 from the BenQ DTD: 533.25 MHz over 4000x2222 rounds to 59.997.
        assert_eq!(refresh_milli_hz(533_250, 4000, 2222), 59_997);
        // Zero totals must not divide by zero.
        assert_eq!(refresh_milli_hz(148_500, 0, 1125), 0);
        assert_eq!(refresh_milli_hz(148_500, 2200, 0), 0);
        // A deliberate non-integer case: 25.175 MHz over 800x525.
        assert_eq!(refresh_milli_hz(25_175, 800, 525), 59_940);

        // 16.16 fixed point: 1080p60 is exactly 60 << 16.
        let t = Timing {
            pixel_clock_khz: 148_500,
            h_active: 1920,
            h_blank: 280,
            v_active: 1080,
            v_blank: 45,
            flags: flags::DETAILED,
            ..Timing::default()
        };
        assert_eq!(refresh_fixed16(&t), 60 << 16);
        // Interlaced doubles the field rate.
        let mut i = t;
        i.flags |= flags::INTERLACED;
        assert_eq!(refresh_fixed16(&i), 120 << 16);
        // Non-detailed entries fall back to the nominal milli-Hz.
        let mut n = t;
        n.flags = 0;
        n.refresh_milli_hz = 59_940;
        assert_eq!(refresh_fixed16(&n), ((59_940u64 << 16) / 1000) as u32);
    }

    #[test]
    fn dtd_decoder_matches_the_encoder() {
        let dtd = encode_dtd(53_325, 3840, 160, 48, 32, 2160, 62, 3, 5, 600, 340, 0x1a);
        let t = parse_dtd(&dtd, Source::BaseDtd).unwrap();
        assert_eq!(t.pixel_clock_khz, 533_250);
        assert_eq!((t.h_active, t.h_blank), (3840, 160));
        assert_eq!((t.v_active, t.v_blank), (2160, 62));
        assert_eq!((t.h_sync_offset, t.h_sync_width), (48, 32));
        assert_eq!((t.v_sync_offset, t.v_sync_width), (3, 5));
        assert_eq!((t.h_image_mm, t.v_image_mm), (600, 340));
        assert_eq!(t.flags, flags::DETAILED | flags::HSYNC_POSITIVE);
        assert_eq!(t.source, Source::BaseDtd);

        // Zero pixel clock is a display descriptor, not a timing.
        assert!(parse_dtd(&[0u8; 18], Source::BaseDtd).is_none());
        // Zero active size is nonsense and also ends a CTA DTD list.
        let mut zero = dtd;
        zero[2] = 0;
        zero[4] = 0;
        assert!(parse_dtd(&zero, Source::BaseDtd).is_none());
        // Short slice must not panic.
        assert!(parse_dtd(&dtd[..17], Source::BaseDtd).is_none());

        // Polarity decode for composite sync and interlaced.
        let mut composite = dtd;
        composite[17] = 0x12; // digital composite, hsync positive
        let t = parse_dtd(&composite, Source::BaseDtd).unwrap();
        assert_eq!(
            t.flags & (flags::HSYNC_POSITIVE | flags::VSYNC_POSITIVE),
            flags::HSYNC_POSITIVE
        );
        let mut interlaced = dtd;
        interlaced[17] = 0x9a; // bit7 = interlaced, separate sync +H +V
        let t = parse_dtd(&interlaced, Source::BaseDtd).unwrap();
        assert!(t.is_interlaced());
        assert_eq!(t.refresh_milli_hz, 59_997 * 2);
    }

    #[test]
    fn standard_timing_quirk_and_rejects() {
        // 0x81 0xc0 -> (129+31)*8 = 1280 wide, 16:9 -> 720, 60 Hz.
        let t = parse_standard_timing(0x81, 0xc0, 4).unwrap();
        assert_eq!((t.h_active, t.v_active), (1280, 720));
        assert_eq!(t.refresh_milli_hz, 60_000);
        assert_eq!(t.source, Source::Standard);
        assert!(!t.is_detailed());

        // Aspect code 0 is 16:10 from revision 1.3 on and 1:1 before it.
        assert_eq!(parse_standard_timing(0xb3, 0x00, 4).unwrap().v_active, 1050);
        assert_eq!(parse_standard_timing(0xb3, 0x00, 2).unwrap().v_active, 1680);
        // Aspect codes 2 and 3.
        assert_eq!(parse_standard_timing(0x81, 0x80, 4).unwrap().v_active, 1024);
        assert_eq!(parse_standard_timing(0x81, 0x40, 4).unwrap().v_active, 960);
        // The unused-pair markers.
        assert!(parse_standard_timing(0x01, 0x01, 4).is_none());
        assert!(parse_standard_timing(0x00, 0x00, 4).is_none());
        // Refresh field is (bits 5:0) + 60.
        assert_eq!(
            parse_standard_timing(0x81, 0xc1, 4)
                .unwrap()
                .refresh_milli_hz,
            61_000
        );
    }

    #[test]
    fn established_bitmap_decodes_all_sixteen_plus_one() {
        let mut base = base_block();
        base[0x23] = 0xa5;
        base[0x24] = 0x6b;
        base[0x25] = 0x80;
        let list: std::vec::Vec<Timing> = established_timings(&base).collect();
        assert_eq!(list.len(), 10);
        assert_eq!(
            (list[0].h_active, list[0].v_active, list[0].refresh_milli_hz),
            (720, 400, 70_000)
        );
        assert_eq!((list[9].h_active, list[9].v_active), (1152, 870));

        base[0x23] = 0xff;
        base[0x24] = 0xff;
        base[0x25] = 0xff;
        let list: std::vec::Vec<Timing> = established_timings(&base).collect();
        // 8 + 8 + 1: bits 6:0 of 0x25 are reserved and ignored.
        assert_eq!(list.len(), 17);
        let interlaced = list
            .iter()
            .find(|t| t.h_active == 1024 && t.refresh_milli_hz == 87_000)
            .unwrap();
        assert!(interlaced.is_interlaced());
    }

    #[test]
    fn established_timings_defer_to_a_detailed_timing() {
        // A DTD for 1024x768@60 must win over the established bit.
        let mut base = base_block();
        base[0x24] = 0x08;
        let dtd = encode_dtd(6499, 1024, 320, 24, 136, 768, 38, 3, 6, 0, 0, 0x1a);
        put_dtd(&mut base, 0, &dtd);
        set_checksum(&mut base);
        let info = parse(&base).unwrap();
        assert_eq!(info.count_from(Source::BaseDtd), 1);
        assert_eq!(info.count_from(Source::Established), 0);
        // Same size but a different nominal rate survives.
        let mut base = base_block();
        base[0x24] = 0x02; // 1024x768@75
        put_dtd(&mut base, 0, &dtd);
        set_checksum(&mut base);
        let info = parse(&base).unwrap();
        assert_eq!(info.count_from(Source::Established), 1);
        assert_eq!(info.timings()[1].refresh_milli_hz, 75_000);
    }

    #[test]
    fn display_descriptor_name_and_range_offsets() {
        let mut base = base_block();
        // Name descriptor with a trailing space and a non-printable byte.
        let mut name = [0u8; 18];
        name[3] = 0xFC;
        name[5..18].copy_from_slice(b"Test\x01 Panel \n");
        put_dtd(&mut base, 1, &name);
        // Range descriptor with both +255 offset flags set.
        let mut range = [0u8; 18];
        range[3] = 0xFD;
        range[4] = 0x0A; // bit1 (max V) + bit3 (max H)
        range[5] = 30;
        range[6] = 120;
        range[7] = 40;
        range[8] = 200;
        range[9] = 85;
        put_dtd(&mut base, 2, &range);
        set_checksum(&mut base);
        let info = parse(&base).unwrap();
        assert_eq!(info.name(), "Test? Panel");
        assert!(info.has_range);
        assert_eq!(info.min_v_hz, 30);
        assert_eq!(info.max_v_hz, 0xFF);
        assert_eq!(info.min_h_khz, 40);
        assert_eq!(info.max_h_khz, 0xFF);
        assert_eq!(info.max_pixel_clock_mhz, 850);
    }

    #[test]
    fn three_hundred_eighty_four_bytes_parses_two_extensions() {
        let mut buf = [0u8; 384];
        let mut base = base_block();
        base[0x7E] = 2;
        set_checksum(&mut base);
        buf[..128].copy_from_slice(&base);
        buf[128..256].copy_from_slice(&cta_block(
            &[16],
            Some(encode_dtd(
                65_000, 1600, 400, 24, 136, 1200, 30, 3, 6, 0, 0, 0x1e,
            )),
        ));
        buf[256..384].copy_from_slice(&cta_block(
            &[],
            Some(encode_dtd(
                40_000, 800, 200, 16, 96, 600, 25, 2, 4, 0, 0, 0x1a,
            )),
        ));
        assert!(block_checksum_ok(&buf[256..384]));

        let info = parse(&buf).expect("384-byte EDID must parse");
        assert_eq!(info.extension_count, 2);
        assert_eq!(info.extensions_parsed, 2);
        assert_eq!(info.bad_checksums, 0);
        assert_eq!(info.count_from(Source::CtaVic), 1);
        assert_eq!(info.count_from(Source::CtaDtd), 2);
        // VIC 16 first, then the two CTA DTDs in block order.
        assert_eq!(info.timings()[0].h_active, 1920);
        assert_eq!(info.timings()[1].h_active, 1600);
        assert_eq!(find_detailed(&info, 800, 600), Some(2));
    }

    #[test]
    fn timing_table_is_capped_at_thirty_two() {
        let mut base = base_block();
        // Four distinct DTDs that no VIC repeats.
        for (i, size) in [(1111u16, 2222u16), (1222, 1333), (1444, 1555), (1666, 1777)]
            .iter()
            .enumerate()
        {
            let (w, h) = *size;
            put_dtd(
                &mut base,
                i,
                &encode_dtd(50_000 + i as u16, w, 200, 20, 40, h, 40, 2, 4, 0, 0, 0x1a),
            );
        }
        base[0x23] = 0xff;
        base[0x24] = 0xff;
        base[0x25] = 0xff;
        for i in 0..8 {
            base[0x26 + i * 2] = 0x81; // 1280 wide, 16:9
            base[0x27 + i * 2] = 0xc0 | (i as u8 & 0x3f);
        }
        base[0x7E] = 1;
        set_checksum(&mut base);
        let vics = [16u8, 31, 32, 33, 34, 93, 94, 95, 96, 97, 4, 19, 1];
        let mut buf = [0u8; 256];
        buf[..128].copy_from_slice(&base);
        buf[128..256].copy_from_slice(&cta_block(&vics, None));
        let info = parse(&buf).unwrap();
        assert_eq!(info.count, MAX_TIMINGS);
        assert_eq!(
            info.count_from(Source::CtaVic) + info.count_from(Source::Established),
            32 - 4 - 8
        );
    }

    #[test]
    fn cta_with_no_dtds_and_bad_offset() {
        let mut base = base_block();
        base[0x7E] = 1;
        set_checksum(&mut base);
        let mut buf = [0u8; 256];
        buf[..128].copy_from_slice(&base);

        // dtd_off 0 means "no DTDs, no data blocks": the CTA parse returns
        // early, but the extension is still counted.
        let mut blk = cta_block(&[], None);
        blk[2] = 0;
        set_checksum(&mut blk);
        buf[128..256].copy_from_slice(&blk);
        let info = parse(&buf).unwrap();
        assert_eq!(info.extensions_parsed, 1);
        assert_eq!(info.count_from(Source::CtaVic), 0);

        // dtd_off 4 with a zero pixel clock at 4: no data blocks, no DTDs.
        let blk = cta_block(&[], None);
        assert_eq!(blk[2], 4);
        buf[128..256].copy_from_slice(&blk);
        let info = parse(&buf).unwrap();
        assert_eq!(info.count_from(Source::CtaVic), 0);
        assert_eq!(info.count_from(Source::CtaDtd), 0);

        // A real video block at 4 with no DTDs behind it: VIC only.
        let blk = cta_block(&[16, 31], None);
        assert_eq!(blk[2], 7);
        buf[128..256].copy_from_slice(&blk);
        let info = parse(&buf).unwrap();
        assert_eq!(info.count_from(Source::CtaVic), 2);
        assert_eq!(info.count_from(Source::CtaDtd), 0);
    }

    #[test]
    fn malformed_input_never_panics() {
        // Every single-byte corruption either parses or returns an error.
        for i in 0..256usize {
            let mut b = BENQ_PD2705U;
            b[i] ^= 0xff;
            let _ = parse(&b);
        }
        // Truncated buffers of every length.
        for len in 0..=BENQ_PD2705U.len() {
            let _ = parse(&BENQ_PD2705U[..len]);
        }
    }
}
