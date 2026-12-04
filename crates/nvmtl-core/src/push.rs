//! Constant-buffer ("push") layouts the compiler declares.
//!
//! Source: `NVMTLDriver/NVMTLDevice.m`
//!
//! * `nvResourcePush` — D:3784-3817: buffers at 2 dwords each, then per
//!   texture 2 address dwords + 4 info dwords (`pitch`, `w`, `h`, `fcode`),
//!   then one word per sampler.
//! * `nvStagePush` — D:2920-3008: buffers 2 dwords each, textures 2 dwords
//!   each (TIC handle), samplers 1 dword, constexpr samplers 1 dword, then
//!   `baseVertex`, `baseInstance`, optional constant-data pointer and
//!   framebuffer-fetch attachment handles.
//!
//! The bounds are part of the contract: `nbuf <= 256`, `ntex <= 256`,
//! `nsamp <= 64`, `nconstSamp <= 64`, `cdataDword <= 1022`, and the total
//! stays within 1024 dwords (D:2937-2951).

use core::fmt;

/// `nbuf > 256` is refused (D:2937).
pub const MAX_PUSH_BUFFERS: u32 = 256;
/// `ntex > 256` is refused (D:2937).
pub const MAX_PUSH_TEXTURES: u32 = 256;
/// `nsamp > 64` / `nconstSamp > 64` (D:2937-2938).
pub const MAX_PUSH_SAMPLERS: u32 = 64;
/// `cdataDword > 1022` (D:2938).
pub const MAX_CDATA_DWORD: u32 = 1022;
/// The push block is at most 1024 dwords (`n > 1024`, D:2951).
pub const MAX_PUSH_DWORDS: u32 = 1024;

/// `nvStagePush`'s layout (`NVMTLKernel`'s declared parameter counts).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StageShape {
    pub nbuf: u32,
    pub ntex: u32,
    pub nsamp: u32,
    pub nconst_samp: u32,
    /// `cdataDword`, 0 when the kernel has no constant blob.
    pub cdata_dword: u32,
    /// `rtReadMask`, bit n = attachment n is read by the fragment stage.
    pub rt_read_mask: u32,
    /// `rtReadDword`, 0 when there is no framebuffer fetch.
    pub rt_read_dword: u32,
}

/// Computed offsets of one `nvStagePush` record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StagePushLayout {
    pub tex_base: u32,
    pub samp_base: u32,
    /// `baseW`: `baseVertex` at `base_word`, `baseInstance` at +1.
    pub base_word: u32,
    /// `rtReadDword`.
    pub rt_read_dword: u32,
    /// Highest bit set in `rt_read_mask` (number of attachment slots).
    pub rt_read_bits: u32,
    pub total: u32,
}

impl StagePushLayout {
    /// Word offset of buffer `i`.
    pub fn buffer(&self, i: u32) -> u32 {
        2 * i
    }
    /// Word offset of texture `i`'s TIC handle.
    pub fn texture(&self, i: u32) -> u32 {
        self.tex_base + 2 * i
    }
    /// Word offset of sampler `i`.
    pub fn sampler(&self, i: u32) -> u32 {
        self.samp_base + i
    }
    /// Word offset of constexpr sampler `i`.
    pub fn const_sampler(&self, i: u32, nsamp: u32) -> u32 {
        self.samp_base + nsamp + i
    }
    /// Word offset of framebuffer-fetch attachment `i`'s handle.
    pub fn rt_read(&self, i: u32) -> u32 {
        self.rt_read_dword + 2 * i
    }
}

/// `nvStagePush`'s size computation (D:2937-2951). `None` is the C's `return
/// 0`.
pub fn stage_push_layout(shape: StageShape) -> Option<StagePushLayout> {
    if shape.nbuf > MAX_PUSH_BUFFERS
        || shape.ntex > MAX_PUSH_TEXTURES
        || shape.nsamp > MAX_PUSH_SAMPLERS
        || shape.nconst_samp > MAX_PUSH_SAMPLERS
        || shape.cdata_dword > MAX_CDATA_DWORD
    {
        return None;
    }
    let tex_base = shape.nbuf.checked_mul(2)?;
    let samp_base = tex_base.checked_add(shape.ntex.checked_mul(2)?)?;
    let base_word = samp_base
        .checked_add(shape.nsamp)?
        .checked_add(shape.nconst_samp)?;
    let mut total = base_word.checked_add(2)?;
    if shape.cdata_dword != 0 {
        total = total.max(shape.cdata_dword.checked_add(2)?);
    }
    let mut rt_read_bits = 0;
    if shape.rt_read_mask != 0 {
        rt_read_bits = 32 - shape.rt_read_mask.leading_zeros();
        if shape.rt_read_dword > 1024
            || u64::from(rt_read_bits) > u64::from(1024 - shape.rt_read_dword) / 2
        {
            return None;
        }
        total = total.max(shape.rt_read_dword.checked_add(2 * rt_read_bits)?);
    }
    if total > MAX_PUSH_DWORDS {
        return None;
    }
    Some(StagePushLayout {
        tex_base,
        samp_base,
        base_word,
        rt_read_dword: shape.rt_read_dword,
        rt_read_bits,
        total,
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushError {
    /// `nvStagePush` / `nvResourcePush` returned 0.
    LayoutOverflow,
    /// A bound buffer has no GPU address and no null-page fallback was
    /// supplied (D:2958-2960, 3797-3799).
    BufferWithoutAddress(u32),
    /// A texture slot the kernel declares is unbound (D:3802-3803); with
    /// hardware TIC handles an unbound slot is a zero word instead.
    TextureUnbound(u32),
    /// The constant-data pointer is used but no blob address was given
    /// (D:2976-2982).
    ConstantsWithoutAddress,
    /// The texture info array is shorter than `ntex`.
    TextureInfoMissing(u32),
}

impl fmt::Display for PushError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PushError::LayoutOverflow => write!(f, "push layout exceeds the declared limits"),
            PushError::BufferWithoutAddress(i) => write!(f, "buffer {i} has no GPU address"),
            PushError::TextureUnbound(i) => write!(f, "texture {i} not bound"),
            PushError::ConstantsWithoutAddress => write!(f, "kernel constants have no GPU address"),
            PushError::TextureInfoMissing(i) => write!(f, "texture {i} info missing"),
        }
    }
}

impl std::error::Error for PushError {}

/// Fill the `nvStagePush` record (D:2940-3007).
///
/// * `buffers[i] = None` uses `null_va`, the driver's null-page fallback
///   (`nvNullVa()`); pass 0 to make that an error instead.
/// * `textures[i]` is the 64-bit `MTLResourceID._impl` (TIC handle); unbound
///   slots stay zero.
/// * `samplers[i]` is the TSC index; unbound slots stay zero.
/// * `cdata` is the GPU address of the constant blob.
/// * `rt_reads[i]` is attachment `i`'s TIC handle when its mask bit is set.
#[allow(clippy::too_many_arguments)]
pub fn fill_stage_push(
    layout: StagePushLayout,
    shape: StageShape,
    buffers: &[Option<u64>],
    null_va: u64,
    textures: &[Option<u64>],
    samplers: &[Option<u32>],
    const_samplers: &[u32],
    base_vertex: i32,
    base_instance: u32,
    cdata: Option<u64>,
    rt_reads: &[Option<u64>],
) -> Result<Vec<u32>, PushError> {
    let mut push = vec![0u32; layout.total as usize];
    for i in 0..shape.nbuf {
        let va = buffers
            .get(i as usize)
            .copied()
            .flatten()
            .unwrap_or(null_va);
        if va == 0 {
            return Err(PushError::BufferWithoutAddress(i));
        }
        push[layout.buffer(i) as usize] = va as u32;
        push[layout.buffer(i) as usize + 1] = (va >> 32) as u32;
    }
    for i in 0..shape.ntex {
        let Some(handle) = textures.get(i as usize).copied().flatten() else {
            continue;
        };
        push[layout.texture(i) as usize] = handle as u32;
        push[layout.texture(i) as usize + 1] = (handle >> 32) as u32;
    }
    for i in 0..shape.nsamp {
        let v = samplers.get(i as usize).copied().flatten().unwrap_or(0);
        push[layout.sampler(i) as usize] = v;
    }
    for (i, v) in const_samplers
        .iter()
        .take(shape.nconst_samp as usize)
        .enumerate()
    {
        push[layout.const_sampler(i as u32, shape.nsamp) as usize] = *v;
    }
    push[layout.base_word as usize] = base_vertex as u32;
    push[layout.base_word as usize + 1] = base_instance;
    if shape.cdata_dword != 0 {
        let va = cdata.ok_or(PushError::ConstantsWithoutAddress)?;
        if va == 0 {
            return Err(PushError::ConstantsWithoutAddress);
        }
        push[shape.cdata_dword as usize] = va as u32;
        push[shape.cdata_dword as usize + 1] = (va >> 32) as u32;
    }
    for i in 0..layout.rt_read_bits {
        if shape.rt_read_mask & (1 << i) == 0 {
            continue;
        }
        let Some(handle) = rt_reads.get(i as usize).copied().flatten() else {
            // The C logs and leaves zero (an unbound or multi-sample
            // attachment reads 0).
            continue;
        };
        push[layout.rt_read(i) as usize] = handle as u32;
        push[layout.rt_read(i) as usize + 1] = (handle >> 32) as u32;
    }
    Ok(push)
}

/// `nvResourcePush`'s per-texture info (`pitch`, `w`, `h`, `fcode`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureInfo {
    pub pitch: u32,
    pub width: u32,
    pub height: u32,
    pub fcode: u32,
}

/// One texture slot for [`fill_resource_push`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TexturePush {
    pub va: u64,
    pub info: TextureInfo,
    pub bound: bool,
}

/// `nvResourcePush` layout (D:3787-3817).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourcePushLayout {
    pub tex_base: u32,
    pub tex_info: u32,
    pub samp_base: u32,
    pub total: u32,
}

/// `nvResourcePush` size and offsets; `None` when `n > max` (the C's
/// `return 0`).
pub fn resource_push_layout(
    nbuf: u32,
    ntex: u32,
    nsamp: u32,
    max: u32,
) -> Option<ResourcePushLayout> {
    let tex_base = nbuf.checked_mul(2)?;
    let tex_info = tex_base.checked_add(ntex.checked_mul(2)?)?;
    let samp_base = tex_info.checked_add(ntex.checked_mul(4)?)?;
    let total = samp_base.checked_add(nsamp)?;
    if total > max {
        return None;
    }
    Some(ResourcePushLayout {
        tex_base,
        tex_info,
        samp_base,
        total,
    })
}

/// Fill the `nvResourcePush` record (D:3792-3815).
pub fn fill_resource_push(
    layout: ResourcePushLayout,
    nbuf: u32,
    ntex: u32,
    nsamp: u32,
    buffers: &[Option<u64>],
    textures: &[TexturePush],
    samplers: &[Option<u32>],
) -> Result<Vec<u32>, PushError> {
    let mut push = vec![0u32; layout.total as usize];
    for i in 0..nbuf {
        let Some(va) = buffers.get(i as usize).copied().flatten() else {
            continue;
        };
        if va == 0 {
            return Err(PushError::BufferWithoutAddress(i));
        }
        push[(2 * i) as usize] = va as u32;
        push[(2 * i + 1) as usize] = (va >> 32) as u32;
    }
    for i in 0..ntex {
        let Some(t) = textures.get(i as usize) else {
            return Err(PushError::TextureInfoMissing(i));
        };
        if !t.bound || t.va == 0 {
            return Err(PushError::TextureUnbound(i));
        }
        push[(layout.tex_base + 2 * i) as usize] = t.va as u32;
        push[(layout.tex_base + 2 * i + 1) as usize] = (t.va >> 32) as u32;
        let o = (layout.tex_info + 4 * i) as usize;
        push[o] = t.info.pitch;
        push[o + 1] = t.info.width;
        push[o + 2] = t.info.height;
        push[o + 3] = t.info.fcode;
    }
    for i in 0..nsamp {
        push[(layout.samp_base + i) as usize] =
            samplers.get(i as usize).copied().flatten().unwrap_or(0);
    }
    Ok(push)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_layout_matches_the_c() {
        let shape = StageShape {
            nbuf: 3,
            ntex: 2,
            nsamp: 1,
            nconst_samp: 2,
            cdata_dword: 0,
            rt_read_mask: 0,
            rt_read_dword: 0,
        };
        let l = stage_push_layout(shape).unwrap();
        assert_eq!(l.tex_base, 6);
        assert_eq!(l.samp_base, 10);
        assert_eq!(l.base_word, 13);
        assert_eq!(l.total, 15);
    }
}
