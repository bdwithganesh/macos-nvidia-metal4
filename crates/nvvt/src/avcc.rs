//! `AVCDecoderConfigurationRecord` (`avcC`) parser — where the H.264 parameter
//! sets in a `CMVideoFormatDescription` come from.
//!
//! The plug-in never touches the `avcC` box itself: VideoToolbox parses it and
//! hands the parameter sets over through
//! `CMVideoFormatDescriptionGetH264ParameterSetAtIndex` (`NVVTDecoder.cpp:199-217`).
//! That call is the [`crate::traits::FormatDescription`] boundary. This module
//! exists so the boundary can be tested (and fed) from the container bytes a
//! file or a capture actually carries, and so the parse rules that decide
//! `nsets` / `nalUnitHeaderLength` are explicit:
//!
//! - ISO/IEC 14496-15 §5.3.3.1: `configurationVersion` must be 1; the two low
//!   bits of byte 4 are `lengthSizeMinusOne`, so the NAL length prefix is 1, 2
//!   or 4 bytes (3 is reserved); the five low bits of byte 5 are
//!   `numOfSequenceParameterSets`, and each parameter set is a big-endian
//!   16-bit length followed by that many bytes, SPS list first, then a
//!   `numOfPictureParameterSets` byte and its list.
//! - `CMVideoFormatDescriptionGetH264ParameterSetAtIndex` returns the sets in
//!   the same order (`[SPS…, PPS…]`), with `nalUnitHeaderLength` = the avcC
//!   length size. `start` accepts `nsets` 1..=32 and lengths 1/2/4
//!   (`NVVTDecoder.cpp:204-217`).
//!
//! Bytes after the PPS list are the high-profile extension
//! (`chroma_format`, bit depths, SPS-ext NALs). They are kept in
//! [`AvccConfig::trailing`] and not interpreted: the port reads bit depth and
//! chroma format from the SPS itself, like the C code.

use core::fmt;

/// Why an `avcC` payload was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvccError {
    /// The record ended before the field at `at` (needing `need` bytes).
    Truncated {
        /// Byte offset of the missing field.
        at: usize,
        /// Bytes the field needs.
        need: usize,
    },
    /// `configurationVersion != 1`.
    BadVersion(u8),
    /// `lengthSizeMinusOne` encoded a 3-byte length, which is reserved.
    BadLengthSize(u8),
    /// `numOfSequenceParameterSets == 0`: no SPS, nothing to configure.
    NoSequenceParameterSets,
    /// A parameter set declared length 0.
    ZeroLength {
        /// `true` for the SPS list.
        sps: bool,
        /// Index inside that list.
        index: usize,
    },
    /// A parameter set length pointed past the end of the record.
    Overrun {
        /// `true` for the SPS list.
        sps: bool,
        /// Index inside that list.
        index: usize,
        /// Declared length.
        len: usize,
        /// Bytes actually left.
        available: usize,
    },
    /// SPS + PPS count above the 32 `start` accepts.
    TooManyParameterSets(usize),
}

impl fmt::Display for AvccError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match *self {
            AvccError::Truncated { at, need } => {
                write!(f, "avcC truncated at {at} (needs {need} bytes)")
            }
            AvccError::BadVersion(v) => write!(f, "avcC configurationVersion {v} (expected 1)"),
            AvccError::BadLengthSize(v) => {
                write!(f, "avcC NAL length size {v} (expected 1, 2 or 4)")
            }
            AvccError::NoSequenceParameterSets => f.write_str("avcC has no SPS"),
            AvccError::ZeroLength { sps, index } => write!(
                f,
                "avcC {} {} has length 0",
                if sps { "SPS" } else { "PPS" },
                index
            ),
            AvccError::Overrun {
                sps,
                index,
                len,
                available,
            } => write!(
                f,
                "avcC {} {} declares {len} bytes, {available} left",
                if sps { "SPS" } else { "PPS" },
                index
            ),
            AvccError::TooManyParameterSets(n) => {
                write!(f, "avcC has {n} parameter sets (VT limit is 32)")
            }
        }
    }
}

impl std::error::Error for AvccError {}

/// A parsed `AVCDecoderConfigurationRecord`.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct AvccConfig {
    /// `AVCProfileIndication` (byte 1).
    pub profile: u8,
    /// `profile_compatibility` (byte 2).
    pub profile_compatibility: u8,
    /// `AVCLevelIndication` (byte 3).
    pub level: u8,
    /// `lengthSizeMinusOne + 1` — 1, 2 or 4.
    pub length_size: u8,
    /// Sequence parameter sets, NAL header byte included, start codes absent.
    pub sps: Vec<Vec<u8>>,
    /// Picture parameter sets, same framing.
    pub pps: Vec<Vec<u8>>,
    /// High-profile extension bytes after the PPS list (not interpreted).
    pub trailing: Vec<u8>,
}

impl AvccConfig {
    /// `nsets` as `CMVideoFormatDescriptionGetH264ParameterSetAtIndex`
    /// reports it: SPS list followed by PPS list.
    pub fn parameter_set_count(&self) -> usize {
        self.sps.len() + self.pps.len()
    }

    /// Iterate the parameter sets in VideoToolbox order (SPS first).
    pub fn parameter_sets(&self) -> impl Iterator<Item = &[u8]> {
        self.sps.iter().chain(self.pps.iter()).map(|v| v.as_slice())
    }
}

/// Parse an `avcC` payload (the box contents, not the `size`/`type` header).
pub fn parse(bytes: &[u8]) -> Result<AvccConfig, AvccError> {
    // version, profile, compatibility, level, lengthSize, numSps
    if bytes.len() < 6 {
        return Err(AvccError::Truncated {
            at: bytes.len(),
            need: 6,
        });
    }
    if bytes[0] != 1 {
        return Err(AvccError::BadVersion(bytes[0]));
    }
    let length_size = (bytes[4] & 3) + 1;
    if length_size == 3 {
        return Err(AvccError::BadLengthSize(length_size));
    }
    let num_sps = (bytes[5] & 0x1f) as usize;
    if num_sps == 0 {
        return Err(AvccError::NoSequenceParameterSets);
    }
    let mut out = AvccConfig {
        profile: bytes[1],
        profile_compatibility: bytes[2],
        level: bytes[3],
        length_size,
        sps: Vec::with_capacity(num_sps),
        pps: Vec::new(),
        trailing: Vec::new(),
    };
    let mut pos = 6;
    for index in 0..num_sps {
        let (set, next) = read_set(bytes, pos, true, index)?;
        out.sps.push(set);
        pos = next;
    }
    let num_pps = match bytes.get(pos) {
        Some(&n) => n as usize,
        None => return Err(AvccError::Truncated { at: pos, need: 1 }),
    };
    pos += 1;
    for index in 0..num_pps {
        let (set, next) = read_set(bytes, pos, false, index)?;
        out.pps.push(set);
        pos = next;
    }
    out.trailing.extend_from_slice(&bytes[pos..]);
    Ok(out)
}

fn read_set(
    bytes: &[u8],
    pos: usize,
    sps: bool,
    index: usize,
) -> Result<(Vec<u8>, usize), AvccError> {
    let len_bytes = match bytes.get(pos..pos + 2) {
        Some(b) => b,
        None => {
            return Err(AvccError::Truncated {
                at: pos.min(bytes.len()),
                need: 2,
            });
        }
    };
    let len = u16::from_be_bytes([len_bytes[0], len_bytes[1]]) as usize;
    if len == 0 {
        return Err(AvccError::ZeroLength { sps, index });
    }
    let start = pos + 2;
    let available = bytes.len() - start;
    if len > available {
        return Err(AvccError::Overrun {
            sps,
            index,
            len,
            available,
        });
    }
    Ok((bytes[start..start + len].to_vec(), start + len))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `configurationVersion = 1`, `lengthSizeMinusOne = 3`, given sets.
    fn build(sps: &[&[u8]], pps: &[&[u8]], trailing: &[u8]) -> Vec<u8> {
        let mut v = vec![1, 0x64, 0x00, 0x1f, 0xfc | 3, 0xe0 | sps.len() as u8];
        for s in sps {
            v.extend_from_slice(&(s.len() as u16).to_be_bytes());
            v.extend_from_slice(s);
        }
        v.push(pps.len() as u8);
        for p in pps {
            v.extend_from_slice(&(p.len() as u16).to_be_bytes());
            v.extend_from_slice(p);
        }
        v.extend_from_slice(trailing);
        v
    }

    #[test]
    fn one_sps_one_pps() {
        let b = build(&[&[0x67, 0x42, 0x00, 0x1e]], &[&[0x68, 0xce]], &[]);
        let c = parse(&b).unwrap();
        assert_eq!(c.length_size, 4);
        assert_eq!(c.profile, 0x64);
        assert_eq!(c.level, 0x1f);
        assert_eq!(c.sps, vec![vec![0x67, 0x42, 0x00, 0x1e]]);
        assert_eq!(c.pps, vec![vec![0x68, 0xce]]);
        assert_eq!(c.parameter_set_count(), 2);
        assert_eq!(c.parameter_sets().count(), 2);
        assert!(c.trailing.is_empty());
    }

    #[test]
    fn two_sps_three_pps_keep_order() {
        let b = build(
            &[&[0x67, 1], &[0x67, 2]],
            &[&[0x68, 1], &[0x68, 2], &[0x68, 3]],
            &[0xfd],
        );
        let c = parse(&b).unwrap();
        assert_eq!(c.parameter_set_count(), 5);
        let all: Vec<&[u8]> = c.parameter_sets().collect();
        assert_eq!(all[0], &[0x67, 1]);
        assert_eq!(all[1], &[0x67, 2]);
        assert_eq!(all[2], &[0x68, 1]);
        assert_eq!(all[4], &[0x68, 3]);
        assert_eq!(c.trailing, vec![0xfd]);
    }

    #[test]
    fn zero_pps_is_a_parse_success() {
        // The record is well formed; whether a stream decodes is decided later
        // (the first slice needs a PPS).
        let b = build(&[&[0x67, 1]], &[], &[]);
        let c = parse(&b).unwrap();
        assert_eq!(c.sps.len(), 1);
        assert!(c.pps.is_empty());
        assert_eq!(c.parameter_set_count(), 1);
    }

    #[test]
    fn length_sizes() {
        for (low_bits, expect) in [(0u8, 1u8), (1, 2), (3, 4)] {
            let mut b = build(&[&[0x67, 1]], &[&[0x68, 1]], &[]);
            b[4] = 0xfc | low_bits;
            assert_eq!(parse(&b).unwrap().length_size, expect);
        }
        let mut b = build(&[&[0x67, 1]], &[&[0x68, 1]], &[]);
        b[4] = 0xfc | 2;
        assert_eq!(parse(&b), Err(AvccError::BadLengthSize(3)));
    }

    #[test]
    fn bad_version_and_empty_sps() {
        let mut b = build(&[&[0x67, 1]], &[&[0x68, 1]], &[]);
        b[0] = 2;
        assert_eq!(parse(&b), Err(AvccError::BadVersion(2)));
        let mut b = build(&[&[0x67, 1]], &[&[0x68, 1]], &[]);
        b[5] = 0xe0;
        assert_eq!(parse(&b), Err(AvccError::NoSequenceParameterSets));
    }

    #[test]
    fn zero_length_and_overrun() {
        // SPS length 0.
        let b = [1, 0x64, 0, 0x1f, 0xff, 0xe1, 0, 0, 0];
        assert_eq!(
            parse(&b),
            Err(AvccError::ZeroLength {
                sps: true,
                index: 0
            })
        );
        // PPS declares 9 bytes, 1 available.
        let b = [1, 0x64, 0, 0x1f, 0xff, 0xe1, 0, 2, 0x67, 1, 1, 0, 9, 0x68];
        assert_eq!(
            parse(&b),
            Err(AvccError::Overrun {
                sps: false,
                index: 0,
                len: 9,
                available: 1
            })
        );
    }

    #[test]
    fn truncation_at_every_prefix() {
        let body = build(
            &[&[0x67, 0x42, 0x00, 0x1e]],
            &[&[0x68, 0xce, 0x3c, 0x80]],
            &[],
        );
        // 6 header + 2+4 SPS + 1 PPS count + 2+4 PPS = 19 bytes are required.
        assert_eq!(body.len(), 19);
        for n in 0..body.len() {
            assert!(parse(&body[..n]).is_err(), "prefix {n} must not parse");
        }
        assert!(parse(&body).is_ok());
        // The high-profile extension after the PPS list is optional, so a
        // prefix that stops inside it still parses.
        let mut extended = body.clone();
        extended.extend_from_slice(&[0xfd, 0xf8]);
        assert_eq!(parse(&extended[..19]).unwrap().trailing, Vec::<u8>::new());
        assert_eq!(parse(&extended).unwrap().trailing, vec![0xfd, 0xf8]);
    }

    #[test]
    fn too_many_sets_is_reported() {
        // 31 SPS + 2 PPS fits the avcC but not VT's 32-set limit; the check
        // lives in `format::H264FormatDescription::from_avcc`.
        let sps: Vec<Vec<u8>> = (0..31).map(|i| vec![0x67, i]).collect();
        let refs: Vec<&[u8]> = sps.iter().map(|v| v.as_slice()).collect();
        let b = build(&refs, &[&[0x68, 1], &[0x68, 2]], &[]);
        assert_eq!(parse(&b).unwrap().parameter_set_count(), 33);
    }
}
