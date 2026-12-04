//! AppleGraphicsDeviceControl attribute replies.
//!
//! `NVGraphicsDeviceControl::vendor_doDeviceAttribute`
//! (`NVAccelerator.cpp:1242-1404`) answers IOPresentment's per-display queries.
//! The layouts are byte-exact transcriptions of that function and of the
//! `NVGspControl-agdc-711` override that carries the 0x8000 cursor entry
//! (`NVGspControl.cpp:1081-1090`).
//!
//! Two things are deliberately abstracted:
//!
//! * **Pointers.** 0x980 returns `IOService *` values (the provider at 0x34 and
//!   the framebuffers at 0x3c); AGDC's `filtered_doDeviceAttribute` turns them
//!   into registry IDs before copying the reply to user space. Here they are
//!   opaque 64-bit [`Token`]s supplied by the caller.
//! * **Mode timing.** 0x10's descriptor needs `getCurrentDisplayMode` /
//!   `getPixelInformation`; the caller passes the size in [`Pipe711`].

use crate::ports::IoReturn;

/// 0x1, `kAGDCVendorInfo`.
pub const ATTR_VENDOR_INFO: u32 = 0x1;
/// 0x3, a global flag word.
pub const ATTR_FLAG_WORD: u32 = 0x3;
/// 0x711, the per-display query block.
pub const ATTR_QUERY_711: u32 = 0x711;
/// 0x921, `kAGDCGPUCapability`.
pub const ATTR_GPU_CAPABILITY: u32 = 0x921;
/// 0x925, per-framebuffer boolean.
pub const ATTR_FB_FLAG: u32 = 0x925;
/// 0x980, the framebuffer list.
pub const ATTR_FRAMEBUFFERS: u32 = 0x980;
/// 0x2001, a "yes" with no payload.
pub const ATTR_YES: u32 = 0x2001;

/// Reply size for 0x1.
pub const VENDOR_INFO_BYTES: usize = 0x2c;
/// Reply size for 0x921.
pub const GPU_CAPABILITY_BYTES: usize = 0xb0;
/// Reply size for 0x980.
pub const FRAMEBUFFERS_BYTES: usize = 0xdc;
/// Reply size for 0x711.
pub const QUERY_711_BYTES: usize = 0x196c;
/// Reply size for 0x925.
pub const FB_FLAG_BYTES: usize = 0xc;
/// Bytes of a 0x711 reply an override may replace.
pub const OVERRIDE_WINDOW: usize = QUERY_711_BYTES - 8;
/// Framebuffers AGDC is told about (NVDisplay first, then one foreign one).
pub const MAX_AGDC_FRAMEBUFFERS: usize = 2;
/// Gamma table entries the 0x2 answer advertises (`kGamma`).
pub const GAMMA_ENTRIES: u32 = 1024;
/// Attribute log budget (`logged_ < 64`).
pub const ATTR_LOG_LIMIT: u32 = 64;
/// 0x711 log budget (`sub711_ < 16`).
pub const SUB_LOG_LIMIT: u32 = 16;

/// Opaque `IOService *` / registry token.
pub type Token = u64;

/// PCI identity reported in 0x1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GpuIds {
    /// `NVGspControl-gpu-vendor` (0x10de when absent).
    pub vendor: u16,
    /// `NVGspControl-gpu-device` (0x2704 when absent).
    pub device: u16,
}

impl Default for GpuIds {
    fn default() -> Self {
        Self {
            vendor: 0x10de,
            device: 0x2704,
        }
    }
}

/// The framebuffers handed to AGDC.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct FramebufferSet {
    /// Number of valid entries in `fbs` (0..=2).
    pub count: u32,
    /// The GPU service (provider) token.
    pub provider: Token,
    /// Framebuffer tokens, NVDisplay first.
    pub fbs: [Token; MAX_AGDC_FRAMEBUFFERS],
}

/// Inputs for the 0x711 timing answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Pipe711 {
    /// Framebuffers available (0 is treated as 1, as the source does).
    pub framebuffers: u32,
    /// `activeWidth` of the current mode, 0 falls back to 3840.
    pub mode_width: u32,
    /// `activeHeight` of the current mode, 0 falls back to 2160.
    pub mode_height: u32,
}

impl Default for Pipe711 {
    fn default() -> Self {
        Self {
            framebuffers: 1,
            mode_width: 3840,
            mode_height: 2160,
        }
    }
}

/// Something that can supply a `NVGspControl-agdc-711` entry.
pub trait OverrideSource {
    /// Bytes for decimal key `sub`, if the provider has an entry.
    fn sub_override(&mut self, sub: u32) -> Option<Vec<u8>>;
}

impl OverrideSource for () {
    fn sub_override(&mut self, _sub: u32) -> Option<Vec<u8>> {
        None
    }
}

fn put_u32(out: &mut [u8], off: usize, value: u32) {
    out[off..off + 4].copy_from_slice(&value.to_le_bytes());
}

fn put_u64(out: &mut [u8], off: usize, value: u64) {
    out[off..off + 8].copy_from_slice(&value.to_le_bytes());
}

fn zero(out: &mut [u8], off: usize, len: usize) {
    for b in &mut out[off..off + len] {
        *b = 0;
    }
}

/// 0x1 `kAGDCVendorInfo`: `{0x10000, "NVIDIA", ..., (vendor << 16) | device, 1}`.
pub fn vendor_info(out: &mut [u8], ids: GpuIds) -> IoReturn {
    if out.len() != VENDOR_INFO_BYTES {
        return IoReturn::Unsupported;
    }
    zero(out, 0, VENDOR_INFO_BYTES);
    put_u32(out, 0, 0x10000);
    out[4..10].copy_from_slice(b"NVIDIA");
    put_u32(
        out,
        0x24,
        (u32::from(ids.vendor) << 16) | u32::from(ids.device),
    );
    // 1 = a real GPU (Paravirt says 2).
    put_u32(out, 0x28, 1);
    IoReturn::Success
}

/// 0x921 `kAGDCGPUCapability`: five constants, the rest zero.
pub fn gpu_capability(out: &mut [u8]) -> IoReturn {
    if out.len() != GPU_CAPABILITY_BYTES {
        return IoReturn::Unsupported;
    }
    zero(out, 0, GPU_CAPABILITY_BYTES);
    put_u64(out, 0x08, 1);
    put_u64(out, 0x1c, 0x4_0000_0500);
    put_u32(out, 0x44, 0x500);
    put_u64(out, 0x50, 0x4_0000_0000);
    put_u64(out, 0x84, 1);
    IoReturn::Success
}

/// 0x3: one word, zero.
pub fn flag_word(out: &mut [u8]) -> IoReturn {
    if out.len() != 4 {
        return IoReturn::Unsupported;
    }
    put_u32(out, 0, 0);
    IoReturn::Success
}

/// 0x980: four identical masks, five counts, the GPU and the framebuffer tokens.
///
/// The source writes `n` five times and then overwrites offset 0x30 with
/// `nfb_`, so with no framebuffer at all offset 0x30 is 0 while the masks still
/// say "one display".
pub fn framebuffers(out: &mut [u8], set: &FramebufferSet) -> IoReturn {
    if out.len() != FRAMEBUFFERS_BYTES {
        return IoReturn::Unsupported;
    }
    zero(out, 0, FRAMEBUFFERS_BYTES);
    let n = if set.count == 0 { 1 } else { set.count };
    let mask = ((1u64 << n) - 1) * 2;
    for k in 0..4 {
        put_u64(out, 8 * k, mask);
    }
    for k in 0..5 {
        put_u32(out, 0x20 + 4 * k, n);
    }
    put_u32(out, 0x30, set.count);
    put_u64(out, 0x34, set.provider);
    for (i, token) in set
        .fbs
        .iter()
        .enumerate()
        .take((set.count as usize).min(MAX_AGDC_FRAMEBUFFERS))
    {
        put_u64(out, 0x3c + 8 * i, *token);
    }
    IoReturn::Success
}

/// 0x925: `{fb index, ?, ?}` in, `{..., 1}` out for a known index.
///
/// The reply buffer is **not** zeroed by the source; only offset 8 is written.
pub fn fb_flag(input: &[u8], out: &mut [u8], set: &FramebufferSet) -> IoReturn {
    if out.len() != FB_FLAG_BYTES || input.len() != FB_FLAG_BYTES {
        return IoReturn::Unsupported;
    }
    let idx = u32::from_le_bytes([input[0], input[1], input[2], input[3]]);
    let max = if set.count == 0 { 1 } else { set.count };
    if idx <= max {
        put_u32(out, 8, 1);
        IoReturn::Success
    } else {
        IoReturn::Unsupported
    }
}

/// Decimal key for a 0x711 sub-command, as `setProperties` parses it.
#[must_use]
pub fn sub_key(sub: u32) -> Option<String> {
    sub_bit(sub).map(|_| sub.to_string())
}

/// Slot for a sub-command: only powers of two below 16 have one
/// (`__builtin_ctz`).
#[must_use]
pub fn sub_bit(sub: u32) -> Option<usize> {
    if sub != 0 && (sub & (sub - 1)) == 0 && sub < (1 << OVERRIDE_SLOTS) {
        Some(sub.trailing_zeros() as usize)
    } else {
        None
    }
}

/// Slots in the override table (`kOverrides`).
pub const OVERRIDE_SLOTS: usize = 16;

/// The administrator override table (`ovr_`, `NVAGDC-711-override`).
#[derive(Clone, Debug, Default)]
pub struct Overrides {
    slots: [Option<Vec<u8>>; OVERRIDE_SLOTS],
}

impl Overrides {
    /// Empty table.
    #[must_use]
    pub fn new() -> Self {
        Self {
            slots: Default::default(),
        }
    }

    /// Install one entry. Rejects non-power-of-two subs and oversized data
    /// (`v->getLength() > 0x196c - 8`).
    pub fn set(&mut self, sub: u32, data: Vec<u8>) -> bool {
        match sub_bit(sub) {
            Some(slot) if data.len() <= OVERRIDE_WINDOW => {
                self.slots[slot] = Some(data);
                true
            }
            _ => false,
        }
    }

    /// Drop one entry.
    pub fn clear(&mut self, sub: u32) {
        if let Some(slot) = sub_bit(sub) {
            self.slots[slot] = None;
        }
    }

    /// Number of installed entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    /// True when nothing is installed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Look at one entry.
    #[must_use]
    pub fn get(&self, sub: u32) -> Option<&[u8]> {
        sub_bit(sub).and_then(|slot| self.slots[slot].as_deref())
    }

    /// Whole-dictionary update, as `setProperties` does it: validate everything
    /// first, then commit; an empty update clears the table.
    pub fn apply_admin_update(&mut self, entries: &[(u32, Vec<u8>)]) -> IoReturn {
        let mut next: [Option<Vec<u8>>; OVERRIDE_SLOTS] = Default::default();
        for (sub, data) in entries {
            match sub_bit(*sub) {
                Some(slot) if data.len() <= OVERRIDE_WINDOW => next[slot] = Some(data.clone()),
                // "if (b < 0 || !v || v->getLength() > 0x196c - 8) { ok = false; break; }"
                _ => return IoReturn::BadArgument,
            }
        }
        self.slots = next;
        IoReturn::Success
    }

    /// Overlay an entry onto a full-size 0x711 reply.
    ///
    /// `bzero(o + 8, osz - 8)` then the copy, only when the data fits.
    pub fn apply(&self, sub: u32, out: &mut [u8]) -> bool {
        if out.len() != QUERY_711_BYTES {
            return false;
        }
        let Some(data) = self.get(sub) else {
            return false;
        };
        if data.len() > out.len() - 8 {
            return false;
        }
        zero(out, 8, out.len() - 8);
        out[8..8 + data.len()].copy_from_slice(data);
        true
    }
}

/// The 0x8000 cursor entry `NVGspControl` publishes as `"32768"`
/// (`NVGspControl.cpp:1085`): `{count, flags, formats, maxFrames, h, w, maxH, maxW}`.
#[must_use]
pub const fn cursor_711_entry() -> [u32; 8] {
    [1, 0, 0x10000, 1, 64, 64, 64, 64]
}

/// The cursor entry as the bytes an override carries.
#[must_use]
pub fn cursor_711_bytes() -> Vec<u8> {
    let mut v = Vec::with_capacity(32);
    for w in cursor_711_entry() {
        v.extend_from_slice(&w.to_le_bytes());
    }
    v
}

/// Build one 0x711 sub answer. Returns false for an unhandled sub-command.
///
/// `out` is the whole 0x196c reply; only the sub's own fields are written, so
/// the echoed request stays visible everywhere else, exactly as the source does.
pub fn build_711_sub(sub: u32, out: &mut [u8], pipe: &Pipe711) -> bool {
    debug_assert_eq!(out.len(), QUERY_711_BYTES);
    match sub {
        0x1 => {
            put_u64(out, 0x08, 0x5_0000_0001);
            put_u64(out, 0x10, 0);
            put_u64(out, 0x18, 0x8_0000_0000);
            put_u32(out, 0x20, 0);
            put_u64(out, 0x24, 0);
            put_u32(out, 0x2c, 0x30300);
            // -1.0f, 1.0f
            put_u64(out, 0x30, 0x3f80_0000_bf80_0000);
            true
        }
        0x2 => {
            put_u32(out, 0x08, 1);
            put_u32(out, 0x0c, 5);
            put_u64(out, 0x10, 1);
            put_u64(out, 0x18, 0x80_0000_0000);
            put_u32(out, 0x20, 0);
            put_u64(out, 0x24, 0);
            // float 0.0 at 0x2c, float 1.0 at 0x30
            put_u64(out, 0x2c, 0x3f80_0000_0000_0000);
            put_u64(out, 0x34, u64::from(GAMMA_ENTRIES));
            true
        }
        0x4 => {
            put_u32(out, 0x08, 1);
            zero(out, 0x0c, 0x30);
            true
        }
        0x8 => {
            put_u32(out, 0x08, 1);
            zero(out, 0x0c, 0x32c);
            true
        }
        0x10 => {
            // 0.5.36: plane scaler, one entry per direction. min = max = the
            // mode, because the pipe copies and cannot scale.
            let w = pipe.mode_width;
            let h = pipe.mode_height;
            put_u32(out, 0x08, 1);
            zero(out, 0x0c, 0x1c);
            for base in [0x28usize, 0x1b0] {
                put_u64(out, base, 1);
                // Height first, then width: the reverse read "2160 x 3840".
                put_u32(out, base + 0x08, h);
                put_u32(out, base + 0x0c, w);
                put_u32(out, base + 0x10, h);
                put_u32(out, base + 0x14, w);
                put_u32(out, base + 0x18, 0x10000);
                zero(out, base + 0x1c, 0x16c);
            }
            true
        }
        0x20 | 0x80 | 0x400 | 0x800 => {
            put_u64(out, 0x08, 1);
            put_u64(out, 0x10, 0);
            true
        }
        0x100 => {
            put_u32(out, 0x08, 1);
            zero(out, 0x0c, 0x14);
            true
        }
        0x200 | 0x2000 | 0x4000 => {
            put_u64(out, 0x08, 1);
            true
        }
        0x1000 | 0x8000 => {
            put_u32(out, 0x08, 1);
            zero(out, 0x0c, 0x2c);
            true
        }
        _ => false,
    }
}

/// Stateful AGDC responder: framebuffer set, override table, log budgets.
#[derive(Clone, Debug, Default)]
pub struct Agdc {
    /// Reported PCI identity.
    pub gpu: GpuIds,
    /// Framebuffers handed to AGDC.
    pub fbs: FramebufferSet,
    /// Administrator overrides.
    pub overrides: Overrides,
    logged: u32,
    sub_logs: u32,
}

impl Agdc {
    /// Responder for `gpu` with no framebuffers yet.
    #[must_use]
    pub fn new(gpu: GpuIds) -> Self {
        Self {
            gpu,
            fbs: FramebufferSet::default(),
            overrides: Overrides::new(),
            logged: 0,
            sub_logs: 0,
        }
    }

    /// `vendor_doDeviceAttribute`.
    ///
    /// `input` is the caller's request, `out` the reply buffer, `pipe` the mode
    /// geometry for 0x10 and `gsp` the `NVGspControl-agdc-711` provider.
    pub fn dispatch<S: OverrideSource>(
        &mut self,
        attr: u32,
        input: &[u8],
        out: &mut [u8],
        pipe: &Pipe711,
        gsp: &mut S,
    ) -> IoReturn {
        let r = match attr {
            ATTR_VENDOR_INFO => vendor_info(out, self.gpu),
            ATTR_GPU_CAPABILITY => gpu_capability(out),
            ATTR_FLAG_WORD => flag_word(out),
            ATTR_FRAMEBUFFERS => framebuffers(out, &self.fbs),
            ATTR_YES => IoReturn::Success,
            ATTR_FB_FLAG => fb_flag(input, out, &self.fbs),
            ATTR_QUERY_711 => self.query_711(input, out, pipe, gsp),
            _ => IoReturn::Unsupported,
        };
        if self.logged < ATTR_LOG_LIMIT {
            self.logged += 1;
        }
        r
    }

    fn query_711<S: OverrideSource>(
        &mut self,
        input: &[u8],
        out: &mut [u8],
        pipe: &Pipe711,
        gsp: &mut S,
    ) -> IoReturn {
        let max = if self.fbs.count == 0 {
            1
        } else {
            self.fbs.count
        };
        let (idx, sub) = if input.len() >= 8 {
            (
                u32::from_le_bytes([input[0], input[1], input[2], input[3]]),
                u32::from_le_bytes([input[4], input[5], input[6], input[7]]),
            )
        } else {
            (u32::MAX, u32::MAX)
        };
        // 0.180.12: the whole 0x196c request is echoed back first.
        if out.len() == QUERY_711_BYTES && input.len() >= QUERY_711_BYTES {
            out.copy_from_slice(&input[..QUERY_711_BYTES]);
        }
        let mut r = IoReturn::Unsupported;
        if out.len() == QUERY_711_BYTES && idx < max {
            r = if build_711_sub(sub, out, pipe) {
                IoReturn::Success
            } else {
                IoReturn::Unsupported
            };
        }
        // 0.5.36: an override can replace bytes 8.. without a rebuild.
        if out.len() == QUERY_711_BYTES && idx < max {
            let from_admin = self.overrides.apply(sub, out);
            let from_gsp = if from_admin {
                false
            } else {
                match gsp.sub_override(sub) {
                    Some(data) if data.len() <= OVERRIDE_WINDOW => {
                        zero(out, 8, QUERY_711_BYTES - 8);
                        out[8..8 + data.len()].copy_from_slice(&data);
                        true
                    }
                    _ => false,
                }
            };
            if from_admin || from_gsp {
                r = IoReturn::Success;
            }
        }
        if self.sub_logs < SUB_LOG_LIMIT {
            self.sub_logs += 1;
        }
        r
    }

    /// Attribute log lines emitted so far (the source stops at 64).
    #[must_use]
    pub const fn logged(&self) -> u32 {
        self.logged
    }

    /// 0x711 log lines emitted so far (the source stops at 16).
    #[must_use]
    pub const fn sub_logs(&self) -> u32 {
        self.sub_logs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply711() -> Vec<u8> {
        vec![0u8; QUERY_711_BYTES]
    }

    fn request(idx: u32, sub: u32) -> Vec<u8> {
        let mut v = vec![0xAAu8; QUERY_711_BYTES];
        v[0..4].copy_from_slice(&idx.to_le_bytes());
        v[4..8].copy_from_slice(&sub.to_le_bytes());
        v
    }

    #[test]
    fn vendor_info_bytes() {
        let mut out = [0u8; VENDOR_INFO_BYTES];
        assert_eq!(
            vendor_info(
                &mut out,
                GpuIds {
                    vendor: 0x10de,
                    device: 0x2704
                }
            ),
            IoReturn::Success
        );
        assert_eq!(&out[0..4], &0x0001_0000u32.to_le_bytes());
        assert_eq!(&out[4..10], b"NVIDIA");
        assert_eq!(&out[0x24..0x28], &0x10de_2704u32.to_le_bytes());
        assert_eq!(&out[0x28..0x2c], &1u32.to_le_bytes());
        // Everything between the name and 0x24 is zero.
        assert!(out[10..0x24].iter().all(|b| *b == 0));
    }

    #[test]
    fn vendor_info_rejects_the_wrong_size_like_the_source() {
        let mut small = [0u8; 4];
        assert_eq!(
            vendor_info(&mut small, GpuIds::default()),
            IoReturn::Unsupported
        );
        let mut big = [0u8; VENDOR_INFO_BYTES + 1];
        assert_eq!(
            vendor_info(&mut big, GpuIds::default()),
            IoReturn::Unsupported
        );
    }

    #[test]
    fn gpu_capability_bytes() {
        let mut out = [0u8; GPU_CAPABILITY_BYTES];
        assert_eq!(gpu_capability(&mut out), IoReturn::Success);
        assert_eq!(&out[0x08..0x10], &1u64.to_le_bytes());
        assert_eq!(&out[0x1c..0x24], &0x4_0000_0500u64.to_le_bytes());
        assert_eq!(&out[0x44..0x48], &0x500u32.to_le_bytes());
        assert_eq!(&out[0x50..0x58], &0x4_0000_0000u64.to_le_bytes());
        assert_eq!(&out[0x84..0x8c], &1u64.to_le_bytes());
        let nonzero: Vec<usize> = out
            .iter()
            .enumerate()
            .filter(|(_, b)| **b != 0)
            .map(|(i, _)| i)
            .collect();
        // 0x08: 1; 0x1c: 0x4_0000_0500; 0x44: 0x500; 0x50: 0x4_0000_0000; 0x84: 1.
        assert_eq!(nonzero, vec![0x08, 0x1d, 0x20, 0x45, 0x54, 0x84]);
    }

    #[test]
    fn flag_word_is_zero_and_needs_four_bytes() {
        let mut out = [0xFFu8; 4];
        assert_eq!(flag_word(&mut out), IoReturn::Success);
        assert_eq!(out, [0, 0, 0, 0]);
        assert_eq!(flag_word(&mut [0u8; 8]), IoReturn::Unsupported);
    }

    #[test]
    fn framebuffers_with_two_displays() {
        let set = FramebufferSet {
            count: 2,
            provider: 0x1111,
            fbs: [0x2222, 0x3333],
        };
        let mut out = [0xFFu8; FRAMEBUFFERS_BYTES];
        assert_eq!(framebuffers(&mut out, &set), IoReturn::Success);
        for k in 0..4 {
            assert_eq!(&out[8 * k..8 * k + 8], &6u64.to_le_bytes());
        }
        for k in 0..5 {
            assert_eq!(&out[0x20 + 4 * k..0x24 + 4 * k], &2u32.to_le_bytes());
        }
        assert_eq!(&out[0x30..0x34], &2u32.to_le_bytes());
        assert_eq!(&out[0x34..0x3c], &0x1111u64.to_le_bytes());
        assert_eq!(&out[0x3c..0x44], &0x2222u64.to_le_bytes());
        assert_eq!(&out[0x44..0x4c], &0x3333u64.to_le_bytes());
        assert!(out[0x4c..].iter().all(|b| *b == 0), "tail not cleared");
    }

    #[test]
    fn framebuffers_without_a_display_keeps_the_source_quirk() {
        let set = FramebufferSet::default();
        let mut out = [0u8; FRAMEBUFFERS_BYTES];
        assert_eq!(framebuffers(&mut out, &set), IoReturn::Success);
        for k in 0..4 {
            assert_eq!(&out[8 * k..8 * k + 8], &2u64.to_le_bytes(), "mask {}", k);
        }
        for k in 0..4 {
            assert_eq!(&out[0x20 + 4 * k..0x24 + 4 * k], &1u32.to_le_bytes());
        }
        // five writes of 1, then the nfb_ overwrite
        assert_eq!(&out[0x30..0x34], &0u32.to_le_bytes());
        assert_eq!(&out[0x34..0x3c], &0u64.to_le_bytes());
    }

    #[test]
    fn fb_flag_accepts_index_equal_to_the_count() {
        let set = FramebufferSet {
            count: 1,
            ..Default::default()
        };
        let mut input = [0u8; FB_FLAG_BYTES];
        input[0] = 1;
        let mut out = [0x55u8; FB_FLAG_BYTES];
        assert_eq!(fb_flag(&input, &mut out, &set), IoReturn::Success);
        assert_eq!(&out[8..12], &1u32.to_le_bytes());
        assert_eq!(&out[0..8], &[0x55u8; 8], "source does not clear the reply");

        input[0] = 2;
        assert_eq!(fb_flag(&input, &mut out, &set), IoReturn::Unsupported);
    }

    #[test]
    fn sub_bits_are_powers_of_two_below_16() {
        assert_eq!(sub_bit(0), None);
        assert_eq!(sub_bit(1), Some(0));
        assert_eq!(sub_bit(2), Some(1));
        assert_eq!(sub_bit(0x4000), Some(14));
        assert_eq!(sub_bit(0x8000), Some(15));
        assert_eq!(sub_bit(0x10000), None);
        assert_eq!(sub_bit(3), None);
        assert_eq!(sub_key(0x8000).as_deref(), Some("32768"));
    }

    #[test]
    fn cursor_entry_matches_nvgspcontrol() {
        assert_eq!(cursor_711_entry(), [1, 0, 0x10000, 1, 64, 64, 64, 64]);
        let bytes = cursor_711_bytes();
        assert_eq!(bytes.len(), 32);
        assert_eq!(&bytes[0..4], &1u32.to_le_bytes());
        assert_eq!(&bytes[8..12], &0x10000u32.to_le_bytes());
        assert_eq!(&bytes[28..32], &64u32.to_le_bytes());
    }

    #[test]
    fn gamma_sub_advertises_1024_entries() {
        let mut out = reply711();
        let pipe = Pipe711::default();
        assert!(build_711_sub(0x2, &mut out, &pipe));
        assert_eq!(&out[0x08..0x0c], &1u32.to_le_bytes());
        assert_eq!(&out[0x0c..0x10], &5u32.to_le_bytes());
        assert_eq!(&out[0x10..0x18], &1u64.to_le_bytes());
        assert_eq!(&out[0x18..0x20], &0x80_0000_0000u64.to_le_bytes());
        // type 0x80 at 0x1c inside the u64 above
        assert_eq!(out[0x1c], 0x80);
        assert_eq!(&out[0x2c..0x34], &0x3f80_0000_0000_0000u64.to_le_bytes());
        assert_eq!(&out[0x34..0x3c], &1024u64.to_le_bytes());
    }

    #[test]
    fn scaler_sub_writes_height_before_width() {
        let mut out = reply711();
        let pipe = Pipe711 {
            framebuffers: 1,
            mode_width: 3840,
            mode_height: 2160,
        };
        assert!(build_711_sub(0x10, &mut out, &pipe));
        assert_eq!(&out[0x08..0x0c], &1u32.to_le_bytes());
        assert!(out[0x0c..0x28].iter().all(|b| *b == 0));
        for base in [0x28usize, 0x1b0] {
            assert_eq!(&out[base..base + 8], &1u64.to_le_bytes());
            assert_eq!(&out[base + 8..base + 0x0c], &2160u32.to_le_bytes());
            assert_eq!(&out[base + 0x0c..base + 0x10], &3840u32.to_le_bytes());
            assert_eq!(&out[base + 0x10..base + 0x14], &2160u32.to_le_bytes());
            assert_eq!(&out[base + 0x14..base + 0x18], &3840u32.to_le_bytes());
            assert_eq!(&out[base + 0x18..base + 0x1c], &0x10000u32.to_le_bytes());
            assert!(out[base + 0x1c..base + 0x188].iter().all(|b| *b == 0));
        }
    }

    #[test]
    fn every_documented_sub_is_handled_once() {
        const SUBS: &[u32] = &[
            0x1, 0x2, 0x4, 0x8, 0x10, 0x20, 0x80, 0x100, 0x200, 0x400, 0x800, 0x1000, 0x2000,
            0x4000, 0x8000,
        ];
        for sub in SUBS {
            let mut out = reply711();
            assert!(
                build_711_sub(*sub, &mut out, &Pipe711::default()),
                "sub {sub:#x}"
            );
        }
        for sub in [0u32, 0x3, 0x40, 0x10000, u32::MAX] {
            let mut out = reply711();
            assert!(
                !build_711_sub(sub, &mut out, &Pipe711::default()),
                "sub {sub:#x}"
            );
        }
    }

    #[test]
    fn cursor_sub_is_count_plus_zeroes_from_the_driver() {
        let mut out = reply711();
        assert!(build_711_sub(0x8000, &mut out, &Pipe711::default()));
        assert_eq!(&out[0x08..0x0c], &1u32.to_le_bytes());
        assert!(out[0x0c..0x38].iter().all(|b| *b == 0));
    }

    #[test]
    fn query_echoes_the_request_then_overlays() {
        let mut agdc = Agdc::new(GpuIds::default());
        let req = request(0, 0x1);
        let mut out = reply711();
        assert_eq!(
            agdc.dispatch(ATTR_QUERY_711, &req, &mut out, &Pipe711::default(), &mut ()),
            IoReturn::Success
        );
        // Sub 0x1 fields are written ...
        assert_eq!(&out[0x08..0x10], &0x5_0000_0001u64.to_le_bytes());
        // ... bytes the sub does not touch keep the request's 0xAA.
        assert_eq!(out[0x40], 0xAA);
        assert_eq!(&out[0x1960..0x1964], &[0xAA; 4]);
    }

    #[test]
    fn query_without_a_framebuffer_accepts_index_zero_only() {
        let mut agdc = Agdc::new(GpuIds::default());
        let mut out = reply711();
        let ok = agdc.dispatch(
            ATTR_QUERY_711,
            &request(0, 0x100),
            &mut out,
            &Pipe711::default(),
            &mut (),
        );
        assert_eq!(ok, IoReturn::Success);
        let mut out = reply711();
        let bad = agdc.dispatch(
            ATTR_QUERY_711,
            &request(1, 0x100),
            &mut out,
            &Pipe711::default(),
            &mut (),
        );
        assert_eq!(bad, IoReturn::Unsupported);
    }

    #[test]
    fn query_with_short_input_does_not_echo() {
        let mut agdc = Agdc::new(GpuIds::default());
        let mut out = reply711();
        let r = agdc.dispatch(
            ATTR_QUERY_711,
            &[0u8; 4],
            &mut out,
            &Pipe711::default(),
            &mut (),
        );
        assert_eq!(r, IoReturn::Unsupported);
        assert!(out.iter().all(|b| *b == 0));
    }

    #[test]
    fn query_rejects_a_wrong_reply_size() {
        let mut agdc = Agdc::new(GpuIds::default());
        let mut out = [0u8; 0x100];
        let r = agdc.dispatch(
            ATTR_QUERY_711,
            &request(0, 0x1),
            &mut out,
            &Pipe711::default(),
            &mut (),
        );
        assert_eq!(r, IoReturn::Unsupported);
    }

    #[test]
    fn unknown_attribute_is_unsupported() {
        let mut agdc = Agdc::new(GpuIds::default());
        let mut out = [0u8; 4];
        assert_eq!(
            agdc.dispatch(0x999, &[], &mut out, &Pipe711::default(), &mut ()),
            IoReturn::Unsupported
        );
        assert_eq!(
            agdc.dispatch(ATTR_YES, &[], &mut out, &Pipe711::default(), &mut ()),
            IoReturn::Success
        );
    }

    #[test]
    fn admin_override_replaces_the_sub_answer() {
        let mut agdc = Agdc::new(GpuIds::default());
        // The 0x8000 cursor entry, exactly as NVGspControl publishes it.
        assert_eq!(
            agdc.overrides
                .apply_admin_update(&[(0x8000, cursor_711_bytes())]),
            IoReturn::Success
        );
        let mut out = reply711();
        assert_eq!(
            agdc.dispatch(
                ATTR_QUERY_711,
                &request(0, 0x8000),
                &mut out,
                &Pipe711::default(),
                &mut ()
            ),
            IoReturn::Success
        );
        assert_eq!(&out[0x08..0x0c], &1u32.to_le_bytes());
        assert_eq!(&out[0x0c..0x10], &0u32.to_le_bytes());
        assert_eq!(&out[0x10..0x14], &0x10000u32.to_le_bytes());
        assert_eq!(&out[0x14..0x18], &1u32.to_le_bytes());
        assert_eq!(&out[0x18..0x1c], &64u32.to_le_bytes());
        assert_eq!(&out[0x1c..0x20], &64u32.to_le_bytes());
        assert_eq!(&out[0x20..0x24], &64u32.to_le_bytes());
        assert_eq!(&out[0x24..0x28], &64u32.to_le_bytes());
        // The override zeroes everything after the entry.
        assert!(out[0x28..].iter().all(|b| *b == 0));
    }

    #[test]
    fn gsp_override_is_used_when_the_admin_table_is_empty() {
        struct Gsp;
        impl OverrideSource for Gsp {
            fn sub_override(&mut self, sub: u32) -> Option<Vec<u8>> {
                (sub == 0x8000).then(cursor_711_bytes)
            }
        }
        let mut agdc = Agdc::new(GpuIds::default());
        let mut out = reply711();
        assert_eq!(
            agdc.dispatch(
                ATTR_QUERY_711,
                &request(0, 0x8000),
                &mut out,
                &Pipe711::default(),
                &mut Gsp
            ),
            IoReturn::Success
        );
        assert_eq!(&out[0x10..0x14], &0x10000u32.to_le_bytes());
    }

    #[test]
    fn override_larger_than_the_window_is_refused() {
        let mut agdc = Agdc::new(GpuIds::default());
        let too_big = vec![0u8; OVERRIDE_WINDOW + 1];
        assert_eq!(
            agdc.overrides.apply_admin_update(&[(1, too_big)]),
            IoReturn::BadArgument
        );
        assert!(agdc.overrides.is_empty());
        assert!(
            !agdc.overrides.set(3, cursor_711_bytes()),
            "3 is not a slot"
        );
    }

    #[test]
    fn admin_update_is_all_or_nothing() {
        let mut ov = Overrides::new();
        assert_eq!(
            ov.apply_admin_update(&[(1, vec![1, 2, 3])]),
            IoReturn::Success
        );
        assert_eq!(ov.len(), 1);
        // One bad entry rejects the whole update and keeps the old table.
        assert_eq!(
            ov.apply_admin_update(&[(2, vec![9]), (3, vec![0])]),
            IoReturn::BadArgument
        );
        assert_eq!(ov.len(), 1);
        assert_eq!(ov.get(1), Some(&[1u8, 2, 3][..]));
        // An empty update clears everything.
        assert_eq!(ov.apply_admin_update(&[]), IoReturn::Success);
        assert!(ov.is_empty());
    }

    #[test]
    fn override_apply_requires_a_full_size_reply() {
        let mut ov = Overrides::new();
        assert!(ov.set(1, vec![7u8; 4]));
        assert!(!ov.apply(1, &mut [0u8; 0x100]));
        let mut out = reply711();
        assert!(ov.apply(1, &mut out));
        assert_eq!(&out[8..12], &[7, 7, 7, 7]);
        assert!(!ov.apply(2, &mut out));
    }

    #[test]
    fn log_budgets_stop_at_the_source_limits() {
        let mut agdc = Agdc::new(GpuIds::default());
        let mut out = [0u8; 4];
        for _ in 0..(ATTR_LOG_LIMIT + 10) {
            let _ = agdc.dispatch(0x999, &[], &mut out, &Pipe711::default(), &mut ());
        }
        assert_eq!(agdc.logged(), ATTR_LOG_LIMIT);
        let mut block = reply711();
        for _ in 0..(SUB_LOG_LIMIT + 5) {
            let _ = agdc.dispatch(
                ATTR_QUERY_711,
                &request(0, 0x1),
                &mut block,
                &Pipe711::default(),
                &mut (),
            );
        }
        assert_eq!(agdc.sub_logs(), SUB_LOG_LIMIT);
    }
}
