//! EDID parser: port of `NVDisplay/NVDisplayEdid.hpp`.
//!
//! Preserved semantics:
//!
//! * a bad base-block header or checksum rejects the whole EDID;
//! * a bad extension checksum only skips that block and is counted;
//! * at most [`MAX_TIMINGS`] timings are kept, extras are dropped silently;
//! * the first base DTD is marked preferred and indexed as [`Info::preferred`];
//! * a CTA VIC that repeats an already-known detailed timing (same active size,
//!   refresh within 0.5 Hz) is dropped;
//! * display descriptors (`0xFC` name, `0xFD` range) are only read when the
//!   18-byte slot has a zero pixel clock.
//!
//! Divergence from the in-tree C++ header, matching the newer parser recorded
//! in `MEMORY/INDEX.md` (2026-11-21): the base established-timing bitmaps at
//! `0x23..0x25` are listed as nominal entries (`Source::Established`) after the
//! base DTDs and before the standard timings, de-duplicated against a detailed
//! timing of the same size and rate. Detailed timings therefore keep priority,
//! which is what the mode table relies on.

/// Maximum number of timings kept (the C++ `kMaxTimings`).
pub const MAX_TIMINGS: usize = 32;
/// EDID block size (the C++ `kBlockSize`).
pub const BLOCK_SIZE: usize = 128;
/// Smallest accepted buffer: one base block.
pub const MIN_BYTES: usize = BLOCK_SIZE;
/// Largest buffer the parser looks at (base plus two extensions).
pub const MAX_BYTES: usize = 384;
/// Monitor name buffer size (the C++ `char name[14]`).
pub const NAME_BYTES: usize = 14;

/// First eight bytes of a base block.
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
    /// Full timing known; established/standard entries only have size + rate.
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
    /// Pixel clock in kHz; 0 for established and standard entries.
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
    /// Refresh in milli-Hz. For established/standard entries this is the
    /// nominal rate times 1000.
    pub refresh_milli_hz: u32,
    /// Where the timing came from.
    pub source: Source,
    /// `flags` bits above.
    pub flags: u8,
}

impl Timing {
    /// A zeroed timing (used for the fixed-size table).
    pub const EMPTY: Timing = Timing {
        pixel_clock_khz: 0,
        h_active: 0,
        h_blank: 0,
        h_sync_offset: 0,
        h_sync_width: 0,
        v_active: 0,
        v_blank: 0,
        v_sync_offset: 0,
        v_sync_width: 0,
        h_image_mm: 0,
        v_image_mm: 0,
        refresh_milli_hz: 0,
        source: Source::BaseDtd,
        flags: 0,
    };

    /// `hActive + hBlank`.
    pub fn h_total(&self) -> u32 {
        u32::from(self.h_active) + u32::from(self.h_blank)
    }

    /// `vActive + vBlank`.
    pub fn v_total(&self) -> u32 {
        u32::from(self.v_active) + u32::from(self.v_blank)
    }

    /// Full timing known (DTD/VIC rather than a nominal entry).
    pub fn is_detailed(&self) -> bool {
        self.flags & flags::DETAILED != 0
    }

    /// Interlaced timing.
    pub fn is_interlaced(&self) -> bool {
        self.flags & flags::INTERLACED != 0
    }

    /// First base DTD.
    pub fn is_preferred(&self) -> bool {
        self.flags & flags::PREFERRED != 0
    }

    /// Hsync polarity is positive.
    pub fn h_sync_positive(&self) -> bool {
        self.flags & flags::HSYNC_POSITIVE != 0
    }

    /// Vsync polarity is positive.
    pub fn v_sync_positive(&self) -> bool {
        self.flags & flags::VSYNC_POSITIVE != 0
    }

    /// The `tv[10]` word the driver passes to `nvgsp-set-mode`.
    ///
    /// Word 9 packs the polarity flags: bit 0 hsync positive, bit 1 vsync
    /// positive (`NVDisplay.cpp:1405-1408`).
    pub fn mode_words(&self) -> [u32; 10] {
        [
            self.pixel_clock_khz,
            u32::from(self.h_active),
            u32::from(self.h_blank),
            u32::from(self.h_sync_offset),
            u32::from(self.h_sync_width),
            u32::from(self.v_active),
            u32::from(self.v_blank),
            u32::from(self.v_sync_offset),
            u32::from(self.v_sync_width),
            u32::from(self.h_sync_positive() as u8)
                | (u32::from(self.v_sync_positive() as u8) << 1),
        ]
    }
}

/// Parsed EDID. The C++ zero-initialises this struct in place; here `Default`
/// does the same without `unsafe`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// Base header and checksum are valid.
    pub valid: bool,
    /// EDID version (byte `0x12`).
    pub version: u8,
    /// EDID revision (byte `0x13`).
    pub revision: u8,
    /// Extensions advertised in the base block.
    pub extension_count: u8,
    /// CTA extensions present in the buffer with a good checksum.
    pub extensions_parsed: u8,
    /// Extension blocks rejected for a bad checksum.
    pub bad_checksums: u8,
    /// Monitor name (`0xFC`), ASCII, NUL padded.
    pub name: [u8; NAME_BYTES],
    /// Used bytes in [`Info::name`].
    pub name_len: u8,
    /// A range-limits descriptor (`0xFD`) was found.
    pub has_range: bool,
    /// Minimum vertical rate in Hz.
    pub min_v_hz: u8,
    /// Maximum vertical rate in Hz.
    pub max_v_hz: u8,
    /// Minimum horizontal rate in kHz.
    pub min_h_khz: u8,
    /// Maximum horizontal rate in kHz.
    pub max_h_khz: u8,
    /// Maximum pixel clock in MHz (`0xFD` byte 9 times 10).
    pub max_pixel_clock_mhz: u16,
    /// Index into [`Info::timings`], `-1` if none.
    pub preferred: i32,
    /// Number of valid entries in [`Info::timings`].
    pub count: u32,
    /// Timing table, valid entries first.
    pub timings: [Timing; MAX_TIMINGS],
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
            name: [0; NAME_BYTES],
            name_len: 0,
            has_range: false,
            min_v_hz: 0,
            max_v_hz: 0,
            min_h_khz: 0,
            max_h_khz: 0,
            max_pixel_clock_mhz: 0,
            preferred: -1,
            count: 0,
            timings: [Timing::EMPTY; MAX_TIMINGS],
        }
    }
}

impl Info {
    /// Valid timings.
    pub fn timings(&self) -> &[Timing] {
        &self.timings[..self.count as usize]
    }

    /// The preferred timing, if the first base DTD parsed.
    pub fn preferred(&self) -> Option<usize> {
        if self.preferred >= 0 && (self.preferred as usize) < self.count as usize {
            Some(self.preferred as usize)
        } else {
            None
        }
    }

    /// Monitor name as a string (ASCII only, empty when absent).
    pub fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..self.name_len as usize]).unwrap_or("")
    }

    /// Number of timings from one source.
    pub fn count_from(&self, source: Source) -> usize {
        self.timings().iter().filter(|t| t.source == source).count()
    }

    /// Appends a timing, honouring the 32-entry cap.
    fn add_timing(&mut self, t: Timing) -> bool {
        if self.count as usize >= MAX_TIMINGS {
            return false;
        }
        self.timings[self.count as usize] = t;
        self.count += 1;
        true
    }
}

/// Why a buffer was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// Fewer than 128 bytes.
    TooShort,
    /// The eight-byte base header does not match.
    BadHeader,
    /// The base block checksum is not zero.
    BadBaseChecksum,
}

/// `true` when the 128-byte block sums to zero.
pub fn block_checksum_ok(block: &[u8]) -> bool {
    if block.len() < BLOCK_SIZE {
        return false;
    }
    block[..BLOCK_SIZE]
        .iter()
        .fold(0u8, |sum, b| sum.wrapping_add(*b))
        == 0
}

/// Refresh in milli-Hz from a pixel clock in kHz and totals (rounded).
pub fn refresh_milli_hz(pixel_clock_khz: u32, h_total: u32, v_total: u32) -> u32 {
    let pixels = u64::from(h_total) * u64::from(v_total);
    if pixels == 0 {
        return 0;
    }
    let num = u64::from(pixel_clock_khz) * 1_000_000;
    u32::try_from((num + pixels / 2) / pixels).unwrap_or(u32::MAX)
}

/// Refresh as 16.16 fixed point, as `IODisplayModeInformation` wants.
pub fn refresh_fixed16(t: &Timing) -> u32 {
    let pixels = t.h_total() as u64 * t.v_total() as u64;
    if !t.is_detailed() || pixels == 0 {
        return u32::try_from((u64::from(t.refresh_milli_hz) << 16) / 1000).unwrap_or(u32::MAX);
    }
    let mut num = (u64::from(t.pixel_clock_khz) * 1000) << 16;
    if t.is_interlaced() {
        num *= 2;
    }
    u32::try_from((num + pixels / 2) / pixels).unwrap_or(u32::MAX)
}

/// Parses an 18-byte detailed timing descriptor.
///
/// Returns `None` for display descriptors (pixel clock 0) or nonsense.
pub fn parse_dtd(d: &[u8; 18], source: Source) -> Option<Timing> {
    let pclk10k = u32::from(d[0]) | (u32::from(d[1]) << 8);
    if pclk10k == 0 {
        return None;
    }
    let mut t = Timing::EMPTY;
    t.pixel_clock_khz = pclk10k * 10;
    t.h_active = u16::from(d[2]) | ((u16::from(d[4]) & 0xF0) << 4);
    t.h_blank = u16::from(d[3]) | ((u16::from(d[4]) & 0x0F) << 8);
    t.v_active = u16::from(d[5]) | ((u16::from(d[7]) & 0xF0) << 4);
    t.v_blank = u16::from(d[6]) | ((u16::from(d[7]) & 0x0F) << 8);
    t.h_sync_offset = u16::from(d[8]) | ((u16::from(d[11]) & 0xC0) << 2);
    t.h_sync_width = u16::from(d[9]) | ((u16::from(d[11]) & 0x30) << 4);
    t.v_sync_offset = u16::from(d[10] >> 4) | ((u16::from(d[11]) & 0x0C) << 2);
    t.v_sync_width = u16::from(d[10] & 0x0F) | ((u16::from(d[11]) & 0x03) << 4);
    t.h_image_mm = u16::from(d[12]) | ((u16::from(d[14]) & 0xF0) << 4);
    t.v_image_mm = u16::from(d[13]) | ((u16::from(d[14]) & 0x0F) << 8);
    let f = d[17];
    t.flags = flags::DETAILED;
    if f & 0x80 != 0 {
        t.flags |= flags::INTERLACED;
    }
    if (f & 0x18) == 0x18 {
        // Digital separate sync: bit 2 = V, bit 1 = H polarity.
        if f & 0x04 != 0 {
            t.flags |= flags::VSYNC_POSITIVE;
        }
        if f & 0x02 != 0 {
            t.flags |= flags::HSYNC_POSITIVE;
        }
    } else if (f & 0x18) == 0x10 && f & 0x02 != 0 {
        // Digital composite: bit 1 = H polarity.
        t.flags |= flags::HSYNC_POSITIVE;
    }
    t.source = source;
    if t.h_active == 0 || t.v_active == 0 {
        return None;
    }
    let mut mhz = refresh_milli_hz(t.pixel_clock_khz, t.h_total(), t.v_total());
    if t.is_interlaced() {
        mhz = mhz.saturating_mul(2);
    }
    t.refresh_milli_hz = mhz;
    Some(t)
}

fn parse_display_descriptor(d: &[u8; 18], info: &mut Info) {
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
        if off & 0x02 != 0 {
            info.max_v_hz = 0xFF;
        }
        if off & 0x08 != 0 {
            info.max_h_khz = 0xFF;
        }
        info.max_pixel_clock_mhz = u16::from(d[9]) * 10;
    }
}

/// A standard timing pair, if it is not the unused marker.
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
    let mut t = Timing::EMPTY;
    t.h_active = w as u16;
    t.v_active = h as u16;
    t.refresh_milli_hz = (u32::from(b1 & 0x3F) + 60) * 1000;
    t.source = Source::Standard;
    Some(t)
}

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
            ..Timing::EMPTY
        })
}

/// `true` when an already-known detailed timing has the same active size and a
/// refresh within 0.5 Hz (the C++ `haveTiming`).
pub fn have_timing(info: &Info, t: &Timing) -> bool {
    info.timings().iter().any(|o| {
        o.is_detailed()
            && o.h_active == t.h_active
            && o.v_active == t.v_active
            && o.refresh_milli_hz.abs_diff(t.refresh_milli_hz) < 500
    })
}

/// CEA-861 progressive formats the head can drive.
struct VicTiming {
    vic: u8,
    pclk_khz: u32,
    // hActive, hBlank, hFront, hSync, vActive, vBlank, vFront, vSync
    v: [u16; 8],
}

const VICS: [VicTiming; 13] = [
    VicTiming {
        vic: 1,
        pclk_khz: 25_175,
        v: [640, 160, 16, 96, 480, 45, 10, 2],
    },
    VicTiming {
        vic: 4,
        pclk_khz: 74_250,
        v: [1280, 370, 110, 40, 720, 30, 5, 5],
    },
    VicTiming {
        vic: 16,
        pclk_khz: 148_500,
        v: [1920, 280, 88, 44, 1080, 45, 4, 5],
    },
    VicTiming {
        vic: 19,
        pclk_khz: 74_250,
        v: [1280, 700, 440, 40, 720, 30, 5, 5],
    },
    VicTiming {
        vic: 31,
        pclk_khz: 148_500,
        v: [1920, 720, 528, 44, 1080, 45, 4, 5],
    },
    VicTiming {
        vic: 32,
        pclk_khz: 74_250,
        v: [1920, 830, 638, 44, 1080, 45, 4, 5],
    },
    VicTiming {
        vic: 33,
        pclk_khz: 74_250,
        v: [1920, 720, 528, 44, 1080, 45, 4, 5],
    },
    VicTiming {
        vic: 34,
        pclk_khz: 74_250,
        v: [1920, 280, 88, 44, 1080, 45, 4, 5],
    },
    VicTiming {
        vic: 93,
        pclk_khz: 297_000,
        v: [3840, 1660, 1276, 88, 2160, 90, 8, 10],
    },
    VicTiming {
        vic: 94,
        pclk_khz: 297_000,
        v: [3840, 1440, 1056, 88, 2160, 90, 8, 10],
    },
    VicTiming {
        vic: 95,
        pclk_khz: 297_000,
        v: [3840, 560, 176, 88, 2160, 90, 8, 10],
    },
    VicTiming {
        vic: 96,
        pclk_khz: 594_000,
        v: [3840, 1440, 1056, 88, 2160, 90, 8, 10],
    },
    VicTiming {
        vic: 97,
        pclk_khz: 594_000,
        v: [3840, 560, 176, 88, 2160, 90, 8, 10],
    },
];

fn vic_timing(vic: u8) -> Option<Timing> {
    let k = VICS.iter().find(|k| k.vic == vic)?;
    let mut t = Timing::EMPTY;
    t.pixel_clock_khz = k.pclk_khz;
    t.h_active = k.v[0];
    t.h_blank = k.v[1];
    t.h_sync_offset = k.v[2];
    t.h_sync_width = k.v[3];
    t.v_active = k.v[4];
    t.v_blank = k.v[5];
    t.v_sync_offset = k.v[6];
    t.v_sync_width = k.v[7];
    t.flags = flags::DETAILED;
    if vic != 1 {
        t.flags |= flags::HSYNC_POSITIVE | flags::VSYNC_POSITIVE;
    }
    t.source = Source::CtaVic;
    t.refresh_milli_hz = refresh_milli_hz(t.pixel_clock_khz, t.h_total(), t.v_total());
    Some(t)
}

fn parse_cta(b: &[u8], info: &mut Info) {
    if b.len() < BLOCK_SIZE {
        return;
    }
    let dtd_off = usize::from(b[2]);
    if !(4..=BLOCK_SIZE - 1).contains(&dtd_off) {
        return;
    }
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
    while off <= BLOCK_SIZE - 1 - 18 {
        let mut d = [0u8; 18];
        d.copy_from_slice(&b[off..off + 18]);
        match parse_dtd(&d, Source::CtaDtd) {
            Some(t) => {
                info.add_timing(t);
            }
            None => break,
        }
        off += 18;
    }
}

/// Parses a 128, 256 or 384-byte EDID buffer.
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
        let mut d = [0u8; 18];
        d.copy_from_slice(&edid[off..off + 18]);
        if let Some(mut t) = parse_dtd(&d, Source::BaseDtd) {
            if i == 0 {
                t.flags |= flags::PREFERRED; // mandatory since EDID 1.4
            }
            if info.add_timing(t) && i == 0 {
                info.preferred = 0;
            }
        } else if d[0] == 0 && d[1] == 0 {
            parse_display_descriptor(&d, &mut info);
        }
    }
    // Established timings are nominal entries; a DTD of the same size and rate
    // already in the table wins (detailed timing priority).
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

/// Index of the best DTD for an active size: the preferred one when it matches,
/// else the first detailed non-interlaced timing of that size.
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
    use crate::fixtures::BENQ_PD2705U;

    fn base_block() -> [u8; BLOCK_SIZE] {
        let mut b = [0u8; BLOCK_SIZE];
        b[..8].copy_from_slice(&HEADER);
        b[0x12] = 1;
        b[0x13] = 4;
        b
    }

    fn set_checksum(block: &mut [u8]) {
        let mut sum = 0u8;
        for b in &block[..BLOCK_SIZE - 1] {
            sum = sum.wrapping_add(*b);
        }
        block[BLOCK_SIZE - 1] = 0u8.wrapping_sub(sum);
    }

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
        d[17] = flags_byte;
        d
    }

    #[test]
    fn benq_fixture_checksums_are_zero() {
        assert!(block_checksum_ok(&BENQ_PD2705U[..128]));
        assert!(block_checksum_ok(&BENQ_PD2705U[128..256]));
        assert!(!block_checksum_ok(&BENQ_PD2705U[..127]));
        assert_eq!(BENQ_PD2705U[0x7E], 1);
    }

    #[test]
    fn benq_preferred_timing() {
        let info = parse(BENQ_PD2705U).expect("fixture must parse");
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
        assert_eq!(info.preferred(), Some(0));

        let t = info.timings()[0];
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
        assert_eq!(t.refresh_milli_hz, 59_997);
        assert!(t.h_sync_positive());
        assert!(!t.v_sync_positive());
        assert_eq!(find_detailed(&info, 3840, 2160), Some(0));
    }

    #[test]
    fn benq_timing_table_shape_and_priority() {
        let info = parse(BENQ_PD2705U).expect("fixture must parse");
        assert_eq!(info.count, 31); // 1 DTD + 10 established + 6 standard + 12 VIC + 2 CTA DTD
        assert_eq!(info.count_from(Source::BaseDtd), 1);
        assert_eq!(info.count_from(Source::Established), 10);
        assert_eq!(info.count_from(Source::Standard), 6);
        assert_eq!(info.count_from(Source::CtaVic), 12);
        assert_eq!(info.count_from(Source::CtaDtd), 2);

        // Detailed timings come first, then the established bitmap.
        assert!(info.timings()[0].is_detailed());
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
            assert_eq!(t.refresh_milli_hz % 1000, 0);
        }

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
    fn benq_cta_vics_and_dtds() {
        let info = parse(BENQ_PD2705U).expect("fixture must parse");
        let vics: std::vec::Vec<(u16, u16, u32, u32)> = info
            .timings()
            .iter()
            .filter(|t| t.source == Source::CtaVic)
            .map(|t| {
                (
                    t.h_active,
                    t.v_active,
                    t.pixel_clock_khz,
                    t.refresh_milli_hz,
                )
            })
            .collect();
        assert_eq!(vics.len(), 12);
        // VIC 97 (4K60) repeats the base DTD and is folded away; the other
        // 594 MHz VIC 96 (4K50) survives.
        assert!(
            !vics
                .iter()
                .any(|v| v.0 == 3840 && v.2 == 594_000 && v.3 == 60_000)
        );
        assert_eq!(
            vics.iter()
                .filter(|v| v.0 == 3840 && v.2 == 594_000)
                .count(),
            1
        );
        // VIC 95 (4K30) and VIC 16 (1080p60) survive.
        assert!(vics.iter().any(|v| v.0 == 3840 && v.2 == 297_000));
        assert!(vics.iter().any(|v| v.0 == 1920 && v.2 == 148_500));

        let cta_4k30 = info
            .timings()
            .iter()
            .find(|t| {
                t.source == Source::CtaVic && t.h_active == 3840 && t.refresh_milli_hz == 30_000
            })
            .copied()
            .expect("4K30 VIC");
        assert_eq!(cta_4k30.v_active, 2160);
        assert_eq!(cta_4k30.h_blank, 560);
        assert_eq!(cta_4k30.refresh_milli_hz, 30_000);

        let cta_1440 = info
            .timings()
            .iter()
            .find(|t| t.source == Source::CtaDtd && t.h_active == 2560)
            .copied()
            .expect("2560x1440 CTA DTD");
        assert_eq!(cta_1440.pixel_clock_khz, 241_500);
        assert_eq!(cta_1440.h_total(), 2720);
        assert_eq!(cta_1440.refresh_milli_hz, 59_951);

        let pbp = info
            .timings()
            .iter()
            .find(|t| t.source == Source::CtaDtd && t.h_active == 1920)
            .copied()
            .expect("1920x2160 CTA DTD");
        assert_eq!(pbp.pixel_clock_khz, 277_250);
        assert_eq!(pbp.v_active, 2160);
        assert_eq!(pbp.refresh_milli_hz, 59_988);
    }

    #[test]
    fn established_bitmap_decodes_sixteen_plus_one() {
        let mut base = base_block();
        base[0x23] = 0xFF;
        base[0x24] = 0xFF;
        base[0x25] = 0x80;
        let list: std::vec::Vec<Timing> = established_timings(&base).collect();
        assert_eq!(list.len(), 17);
        assert_eq!(list[0].h_active, 720);
        assert_eq!(list[0].refresh_milli_hz, 70_000);
        assert!(list[11].is_interlaced());
        assert_eq!((list[16].h_active, list[16].v_active), (1152, 870));
        // Bit 6 of 0x25 is reserved; a set bit is ignored.
        base[0x25] = 0x40;
        assert_eq!(established_timings(&base).count(), 16);
    }

    #[test]
    fn established_entry_defers_to_a_detailed_timing() {
        let mut base = base_block();
        base[0x24] = 0x08; // 1024x768@60 established
        // The same size and rate as a base DTD must not appear twice:
        // 65.0 MHz over 1344x806 = 60.004 Hz, within 0.5 Hz.
        let d = encode_dtd(6500, 1024, 320, 24, 136, 768, 38, 3, 6, 0x1A);
        base[0x36..0x36 + 18].copy_from_slice(&d);
        set_checksum(&mut base);
        let info = parse(&base).expect("base must parse");
        assert_eq!(info.count_from(Source::BaseDtd), 1);
        assert_eq!(info.count_from(Source::Established), 0);
        // Without the DTD the established entry is kept.
        let mut only = base_block();
        only[0x24] = 0x08;
        set_checksum(&mut only);
        let info = parse(&only).expect("base must parse");
        assert_eq!(info.count_from(Source::Established), 1);
    }

    #[test]
    fn standard_timing_aspect_and_refresh() {
        // 1920 wide, 16:9, 60 Hz (code 3 = 16:9).
        let t = parse_standard_timing(0xD1, 0xC0, 4).expect("valid pair");
        assert_eq!(t.h_active, 1920);
        assert_eq!(t.v_active, 1080);
        assert_eq!(t.refresh_milli_hz, 60_000);
        // 4:3 at 75 Hz (code 1 = 4:3).
        let t = parse_standard_timing(0x61, 0x4F, 4).expect("valid pair");
        assert_eq!(t.h_active, 1024);
        assert_eq!(t.v_active, 768);
        assert_eq!(t.refresh_milli_hz, 75_000);
        // Before EDID 1.3 the 16:10 code means 1:1.
        let t = parse_standard_timing(0x61, 0x00, 2).expect("valid pair");
        assert_eq!((t.h_active, t.v_active), (1024, 1024));
        // Unused markers.
        assert!(parse_standard_timing(0x01, 0x01, 4).is_none());
        assert!(parse_standard_timing(0x00, 0x00, 4).is_none());
    }

    #[test]
    fn base_only_buffer_parses_and_bad_blocks_are_rejected() {
        let info = parse(&BENQ_PD2705U[..128]).expect("base block alone parses");
        assert_eq!(info.count_from(Source::CtaVic), 0);
        assert_eq!(info.extensions_parsed, 0);

        let mut bad = *BENQ_PD2705U;
        bad[0x7E] = 2;
        bad[128] ^= 1; // corrupt the extension tag byte -> checksum fails
        set_checksum(&mut bad[..128]);
        let info = parse(&bad).expect("base still parses");
        assert_eq!(info.bad_checksums, 1);

        let mut bad = *BENQ_PD2705U;
        bad[0] = 0x01;
        assert_eq!(parse(&bad), Err(ParseError::BadHeader));

        let mut bad = *BENQ_PD2705U;
        bad[0x20] ^= 0x5A;
        assert_eq!(parse(&bad), Err(ParseError::BadBaseChecksum));

        assert_eq!(parse(&BENQ_PD2705U[..127]), Err(ParseError::TooShort));
    }

    #[test]
    fn extension_count_is_capped_by_the_buffer() {
        let mut ext = *BENQ_PD2705U;
        ext[0x7E] = 2; // advertise two extensions, buffer holds one
        set_checksum(&mut ext[..128]);
        let info = parse(&ext).expect("parses");
        assert_eq!(info.extensions_parsed, 1);
        // A 384-byte buffer with two valid CTA blocks parses both.
        let mut two = [0u8; 384];
        two[..256].copy_from_slice(&BENQ_PD2705U[..]);
        two[256..384].copy_from_slice(&BENQ_PD2705U[128..256]);
        two[0x7E] = 2;
        set_checksum(&mut two[..128]);
        let info = parse(&two).expect("384-byte buffer parses");
        assert_eq!(info.extensions_parsed, 2);
        // CTA VICs of the second copy are de-duplicated against the first,
        // but CTA DTDs are appended unconditionally, so the table reaches the
        // 32-entry cap.
        assert_eq!(info.count as usize, MAX_TIMINGS);
    }

    #[test]
    fn timing_table_is_capped_at_32() {
        let mut base = base_block();
        base[0x23] = 0xFF;
        base[0x24] = 0xFF;
        base[0x25] = 0x80; // 17 established
        for i in 0..8 {
            base[0x26 + i * 2] = 0xD1; // 1920 wide
            base[0x27 + i * 2] = 0x40 | (i as u8); // 16:9, 60..67 Hz
        }
        base[0x7E] = 1;
        // A CTA block with 13 distinct VICs: 17 + 8 + 13 attempts exceed the
        // 32-entry cap.
        let mut edid = [0u8; 256];
        let mut cta = [0u8; 128];
        cta[0] = 0x02;
        cta[1] = 0x03;
        cta[2] = 18; // DTD offset, just past the video data block
        cta[4] = 0x40 | 13;
        let vics = [1u8, 4, 16, 19, 31, 32, 33, 34, 93, 94, 95, 96, 97];
        cta[5..18].copy_from_slice(&vics);
        set_checksum(&mut cta);
        set_checksum(&mut base);
        edid[..128].copy_from_slice(&base);
        edid[128..].copy_from_slice(&cta);
        let info = parse(&edid).expect("parses");
        assert_eq!(info.count as usize, MAX_TIMINGS);
        assert_eq!(info.count_from(Source::Established), 17);
    }

    #[test]
    fn refresh_math_endpoints() {
        // 533.250 MHz over 4000x2222 rounds to 59.997 Hz.
        assert_eq!(refresh_milli_hz(533_250, 4000, 2222), 59_997);
        // 16.16 fixed point for the same timing; the host check asks for
        // centi-Hz and gets 6000.
        let mut t = Timing::EMPTY;
        t.pixel_clock_khz = 533_250;
        t.h_active = 3840;
        t.h_blank = 160;
        t.v_active = 2160;
        t.v_blank = 62;
        t.flags = flags::DETAILED;
        t.refresh_milli_hz = 59_997;
        assert_eq!(refresh_fixed16(&t), 3_931_939); // 59.9966 * 65536, rounded
        // Interlaced doubles the rate.
        t.flags |= flags::INTERLACED;
        assert_eq!(refresh_fixed16(&t), 7_863_878);
        // A nominal entry uses its nominal rate.
        let nominal = Timing {
            refresh_milli_hz: 60_000,
            ..Timing::EMPTY
        };
        assert_eq!(refresh_fixed16(&nominal), 3_932_160);
        // Zero totals do not divide.
        assert_eq!(refresh_milli_hz(100_000, 0, 0), 0);
    }

    #[test]
    fn corruption_sweep_never_panics() {
        for i in 0..BENQ_PD2705U.len() {
            let mut b = *BENQ_PD2705U;
            b[i] ^= 0xFF;
            let _ = parse(&b);
        }
        for len in 0..=BENQ_PD2705U.len() {
            let _ = parse(&BENQ_PD2705U[..len]);
        }
    }
}
