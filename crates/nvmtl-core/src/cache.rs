//! Compiler cache keys, `.nak` validation, the `.abi` reflection record and
//! the cache/manifest reuse policy.
//!
//! Source: `NVMTLDriver/NVMTLCompiler.m`
//!
//! * `NV_AIR_CACHE_SCHEMA` — C:45
//! * `nvCacheDir` — C:230-273 (per-user `0700` cache, sandbox probe,
//!   `TMPDIR/nvmtl-cache` fallback)
//! * `nvSafeCacheFile` — C:217-221 (regular file, owned by the effective uid)
//! * `cachePath` — C:275-286 (GLSL key)
//! * `compileNak` — C:288-333 (reuse and write-back gates)
//! * `nvNakLayoutOK` — C:337-340
//! * `nvBundledKey` — C:349-357 (shipped `.nak` key)
//! * `nvCompileGLSL` — C:370-400 (magic, code alignment, header fields)
//! * `nvCompileAir` / `nvCompileAirUncached` — C:1316-1517 (AIR key,
//!   `.nak`+`.abi` pair, side-file publish order, `.abi` fields)
//! * `nvKernelForBlock` — C:1520-1545 (variant key and skip rules)
//!
//! The filesystem, `lstat`, `geteuid`, the sandbox query and the compiler
//! process are shim-bound. The caller passes the stat result, the ownership
//! check result and the file bytes.

use core::fmt;

use crate::sha256::sha256_hex16;

/// `NV_AIR_CACHE_SCHEMA` (`NVMTLCompiler.m:45`). Bumped when the AIR
/// linker/constructor/auto-link behaviour changes.
pub const NV_AIR_CACHE_SCHEMA: u32 = 4;

/// `NAK1` magic, little-endian at offset 0 (`NVMTLCompiler.m:293, 374, 386,
/// 1460`).
pub const NAK_MAGIC: u32 = 0x314b_414e;

/// Fixed `.nak` header length (`NVMTLCompiler.m:293, 390, 397, 1460`).
pub const NAK_HEADER_BYTES: usize = 64;

/// Side files written next to a `.nak` before it is published
/// (`NVMTLCompiler.m:1451`). `.cdata` and `.ts` exist only for some kernels;
/// `rename` returning `ENOENT` is not a failure.
pub const AIR_SIDECARS: [&str; 3] = [".cdata", ".ts", ".abi"];

/// `ENOENT` is the one `rename` error the publish loop tolerates
/// (`NVMTLCompiler.m:1454`). This is the Darwin number; the Rust caller
/// supplies `std::io::Error::raw_os_error()` from its own platform, hence the
/// explicit constant.
pub const ENOENT: i32 = 2;

/// Cache directory mode (`NVMTLCompiler.m:261-262, 268-269`).
pub const CACHE_DIR_MODE: u32 = 0o700;
/// Probe file mode (`NVMTLCompiler.m:246-247`).
pub const CACHE_PROBE_MODE: u32 = 0o600;
/// `file-write-create` sandbox operation (`NVMTLCompiler.m:242`).
pub const SANDBOX_OP_FILE_WRITE_CREATE: &str = "file-write-create";
/// `NV_SANDBOX_FILTER_PATH` (`NVMTLCompiler.m:227`).
pub const SANDBOX_FILTER_PATH: i32 = 1;
/// `NV_SANDBOX_CHECK_NO_REPORT` (`NVMTLCompiler.m:228`).
pub const SANDBOX_CHECK_NO_REPORT: i32 = 0x4000_0000;

/// Per-user cache directory suffix (`NVMTLCompiler.m:254-255`).
pub const USER_CACHE_SUFFIX: &str = "Library/Caches/org.local.macosdevicelab.NVMTLDriver";
/// Fallback directory name inside `NSTemporaryDirectory()` (`NVMTLCompiler.m:267`).
pub const TMP_CACHE_DIR_NAME: &str = "nvmtl-cache";

/// The two numbers from `struct stat` that enter the keys: `st_size` and
/// `st_mtimespec.tv_sec` (`NVMTLCompiler.m:278-279, 1325`). Nanoseconds are
/// deliberately not part of the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheStamp {
    pub size: u64,
    pub mtime_sec: i64,
}

impl CacheStamp {
    /// The `%lld.%ld` fragment the C format string inserts.
    fn fragment(self) -> String {
        format!("{}.{}", self.size as i64, self.mtime_sec)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CacheError {
    /// A `.nak` shorter than the 64-byte header.
    ShortNak { len: usize },
    /// Word 0 is not `NAK1`.
    BadMagic { found: u32 },
    /// `nvNakLayoutOK` returned false.
    NakLayout {
        len: usize,
        code_bytes: u64,
        sph_bytes: u64,
    },
    /// The GLSL path rejects a code size that is not a multiple of four
    /// (`NVMTLCompiler.m:390`, `h[1] & 3`).
    UnalignedCode { bytes: u32 },
    /// The AIR cache entry exists as `.nak` but not as `.nak.abi`
    /// (`NVMTLCompiler.m:1347-1352, 1460`).
    MissingAbi,
    /// `.cdata` is present but its length is not the reflection's length
    /// (`NVMTLCompiler.m:1509-1513`).
    CdataLength { got: usize, want: u32 },
    /// The reflection declares constants but `.cdata` is missing
    /// (`NVMTLCompiler.m:1509-1513`).
    MissingCdata,
    /// `nvSafeCacheFile` refused the file.
    UnsafeCacheFile,
    /// A cache file name contains a path separator, a drive/stream colon, or
    /// a leading/trailing-dot component. The C derives names from hex keys,
    /// so this is an additional invariant of the port.
    InvalidCacheName,
    /// Explicit traversal component (`..`, `.`).
    PathTraversal,
    /// Neither cache directory is writable (`NVMTLCompiler.m:270`).
    NoWritableCacheDir,
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CacheError::ShortNak { len } => write!(f, ".nak is {len} bytes, need at least 64"),
            CacheError::BadMagic { found } => {
                write!(f, ".nak magic 0x{found:08x} is not NAK1")
            }
            CacheError::NakLayout {
                len,
                code_bytes,
                sph_bytes,
            } => write!(
                f,
                ".nak layout does not fit: file {len}, code {code_bytes}, sph {sph_bytes}"
            ),
            CacheError::UnalignedCode { bytes } => {
                write!(f, ".nak code size {bytes} is not 4-byte aligned")
            }
            CacheError::MissingAbi => write!(f, ".nak has no matching .abi"),
            CacheError::CdataLength { got, want } => {
                write!(f, ".cdata is {got} bytes, reflection says {want}")
            }
            CacheError::MissingCdata => write!(f, ".cdata is missing"),
            CacheError::UnsafeCacheFile => {
                write!(f, "cache file is not a regular file owned by this user")
            }
            CacheError::InvalidCacheName => write!(f, "cache file name is not a plain leaf name"),
            CacheError::PathTraversal => write!(f, "cache path contains a traversal component"),
            CacheError::NoWritableCacheDir => write!(f, "no writable private cache directory"),
        }
    }
}

impl std::error::Error for CacheError {}

/// GLSL cache key: `SHA-256("src<schema>|<size>.<mtime>|<glsl>")`, first 16
/// bytes hex (`NVMTLCompiler.m:278-284`).
pub fn glsl_cache_key(stamp: CacheStamp, glsl: &str) -> String {
    let src = format!("src{}|{}|{}", NV_AIR_CACHE_SCHEMA, stamp.fragment(), glsl);
    sha256_hex16(src.as_bytes())
}

/// AIR cache key: `SHA-256("air<schema>|<lib name>|<function>|<x>,<y>,<z>|
/// <extra,joined>|<size>.<mtime>")` (`NVMTLCompiler.m:1321-1325`). `extra` is
/// the nakc argument list, joined with `,`; an empty list produces an empty
/// field (two consecutive `|`).
pub fn air_cache_key(
    stamp: CacheStamp,
    library_file_name: &str,
    function: &str,
    grid: [u32; 3],
    extra: &[String],
) -> String {
    let src = format!(
        "air{}|{}|{}|{},{},{}|{}|{}",
        NV_AIR_CACHE_SCHEMA,
        library_file_name,
        function,
        grid[0],
        grid[1],
        grid[2],
        extra.join(","),
        stamp.fragment()
    );
    sha256_hex16(src.as_bytes())
}

/// Key of a precompiled kernel shipped in `Contents/Resources/kcache`:
/// `SHA-256("bundle|<schema>|<glsl>")` (`NVMTLCompiler.m:349-357`). The
/// result has no `.nak` suffix; the file is `<key>.nak`.
pub fn bundled_cache_key(glsl: &str) -> String {
    let src = format!("bundle|{}|{}", NV_AIR_CACHE_SCHEMA, glsl);
    sha256_hex16(src.as_bytes())
}

/// `.nak` name for a key (`NVMTLCompiler.m:285`, `[NSString
/// stringWithFormat:@"%@/%@.nak", nvCacheDir(), hex]`).
pub fn cache_file_name(key: &str) -> String {
    format!("{key}.nak")
}

/// True when `name` is a single, plain path component: non-empty, at most
/// 128 bytes, no `/`, `\`, `:`, NUL or control characters, and not `.`/`..`.
///
/// The C never accepts an outside name here (the key is generated hex); this
/// is the port's guard for callers that pass a name through.
pub fn is_plain_file_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 {
        return false;
    }
    if name == "." || name == ".." {
        return false;
    }
    name.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-')
        && !name.starts_with('.')
}

/// A key as produced by [`glsl_cache_key`] / [`air_cache_key`] /
/// [`bundled_cache_key`]: exactly 32 lowercase hex characters.
pub fn is_hex_key(key: &str) -> bool {
    key.len() == 32
        && key
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Join a cache root with a validated leaf name. On Windows and Unix alike
/// the result uses `/`, matching the C's literal format string
/// (`NVMTLCompiler.m:285`).
pub fn cache_path(root: &str, name: &str) -> Result<String, CacheError> {
    if name == "." || name == ".." || name.split(['/', '\\']).any(|c| c == ".." || c == ".") {
        return Err(CacheError::PathTraversal);
    }
    if !is_plain_file_name(name) {
        return Err(CacheError::InvalidCacheName);
    }
    let root = root.trim_end_matches('/');
    Ok(format!("{root}/{name}"))
}

/// `nvCacheDir`'s per-user directory (`NVMTLCompiler.m:254-255`).
pub fn user_cache_dir(home: &str) -> String {
    let home = home.trim_end_matches('/');
    format!("{home}/{USER_CACHE_SUFFIX}")
}

/// `nvCacheDir`'s fallback directory (`NVMTLCompiler.m:265-269`). C uses
/// `NSTemporaryDirectory()` and substitutes `/tmp` when it is empty.
pub fn fallback_cache_dir(ns_temporary_directory: &str) -> String {
    let tmp = if ns_temporary_directory.is_empty() {
        "/tmp"
    } else {
        ns_temporary_directory.trim_end_matches('/')
    };
    format!("{tmp}/{TMP_CACHE_DIR_NAME}")
}

/// The writability probe's file name prefix (`NVMTLCompiler.m:240-241`):
/// `.probe.<pid>.<uuid>`.
pub fn cache_probe_name(pid: u32, uuid: &str) -> String {
    format!(".probe.{pid}.{uuid}")
}

/// `nvSafeCacheFile` (`NVMTLCompiler.m:217-221`): `lstat` succeeded, the
/// entry is a regular file, and `st_uid == geteuid()`.
///
/// Symlinks fail this test because `lstat` reports `S_IFLNK`, not `S_IFREG`.
pub fn safe_cache_file(lstat_ok: bool, is_regular: bool, uid: u32, euid: u32) -> bool {
    lstat_ok && is_regular && uid == euid
}

/// `nvNakLayoutOK` (`NVMTLCompiler.m:337-340`): the 64-byte header, then the
/// spherical-harmonics prefix (vertex/fragment only), then the code.
///
/// Subtraction-based so a large `code_bytes`/`sph_bytes` cannot wrap.
pub fn nak_layout_ok(length: u64, code_bytes: u64, sph_bytes: u64) -> bool {
    if length < NAK_HEADER_BYTES as u64 {
        return false;
    }
    if sph_bytes > length - NAK_HEADER_BYTES as u64 {
        return false;
    }
    code_bytes <= length - NAK_HEADER_BYTES as u64 - sph_bytes
}

/// Fields the driver reads out of a `.nak` header (`NVMTLCompiler.m:389-397`
/// for GLSL, `1463-1473` for AIR).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NakHeader {
    /// `h[1]`: code bytes.
    pub code_bytes: u32,
    /// `h[2]`: GPRs (QMD).
    pub regs: u32,
    /// `h[3]`: scratch bytes per lane.
    pub slm: u32,
    /// `h[4]`: shared bytes.
    pub smem: u32,
    /// `h[8]`: barrier count.
    pub barriers: u32,
    /// `h[10] * 4`: the 0x80-byte SPH block in front of vertex/fragment code.
    pub sph_bytes: u64,
    /// `h[9] == 4 && h[11] != 0` (`NVMTLCompiler.m:1468`).
    pub sample_shading: bool,
}

/// One little-endian header word. The length is checked with the read, so a
/// caller that moves the `NAK_HEADER_BYTES` guard cannot expose an index panic.
fn header_word(bytes: &[u8], index: usize) -> Result<u32, CacheError> {
    let start = index
        .checked_mul(4)
        .ok_or(CacheError::ShortNak { len: bytes.len() })?;
    let raw = bytes
        .get(start..)
        .and_then(|tail| tail.get(..4))
        .ok_or(CacheError::ShortNak { len: bytes.len() })?;
    let word: [u8; 4] = raw
        .try_into()
        .map_err(|_| CacheError::ShortNak { len: bytes.len() })?;
    Ok(u32::from_le_bytes(word))
}

impl NakHeader {
    /// Parse and validate the 64-byte header plus the declared layout.
    ///
    /// * `require_aligned_code` is the GLSL path's `(h[1] & 3)` check
    ///   (`NVMTLCompiler.m:390`); the AIR path uses the SPH-extended range
    ///   instead (`1466-1473`).
    pub fn parse(bytes: &[u8], require_aligned_code: bool) -> Result<Self, CacheError> {
        if bytes.len() < NAK_HEADER_BYTES {
            return Err(CacheError::ShortNak { len: bytes.len() });
        }
        let word = |i: usize| header_word(bytes, i);
        let magic = word(0)?;
        if magic != NAK_MAGIC {
            return Err(CacheError::BadMagic { found: magic });
        }
        let h = Self {
            code_bytes: word(1)?,
            regs: word(2)?,
            slm: word(3)?,
            smem: word(4)?,
            barriers: word(8)?,
            sph_bytes: u64::from(word(10)?) * 4,
            sample_shading: word(9)? == 4 && word(11)? != 0,
        };
        if require_aligned_code && h.code_bytes & 3 != 0 {
            return Err(CacheError::UnalignedCode {
                bytes: h.code_bytes,
            });
        }
        if !nak_layout_ok(bytes.len() as u64, u64::from(h.code_bytes), h.sph_bytes) {
            return Err(CacheError::NakLayout {
                len: bytes.len(),
                code_bytes: u64::from(h.code_bytes),
                sph_bytes: h.sph_bytes,
            });
        }
        Ok(h)
    }

    /// `(offset, length)` of the payload the driver copies into the kernel
    /// object: `NSMakeRange(64, sph + h[1])` (`NVMTLCompiler.m:1473`), or
    /// `(64, h[1])` for GLSL (`397`).
    pub fn payload_range(&self) -> (usize, usize) {
        (
            NAK_HEADER_BYTES,
            (self.sph_bytes as usize) + self.code_bytes as usize,
        )
    }
}

/// GLSL cache reuse (`NVMTLCompiler.m:288-295`): the cached file must pass
/// [`safe_cache_file`], be at least 64 bytes, and start with `NAK1`.
pub fn glsl_cache_reusable(safe_file: bool, bytes: &[u8]) -> bool {
    safe_file && bytes.len() >= NAK_HEADER_BYTES && bytes.starts_with(&NAK_MAGIC.to_le_bytes())
}

/// AIR cache reuse (`NVMTLCompiler.m:1347-1352`): `NVMTL_NO_CACHE` unset and
/// **both** `.nak` and `.nak.abi` are safe files. The contents are validated
/// later (`1460`).
pub fn air_cache_reusable(no_cache_env_set: bool, nak_safe: bool, abi_safe: bool) -> bool {
    !no_cache_env_set && nak_safe && abi_safe
}

/// Publish order of a freshly compiled AIR kernel (`NVMTLCompiler.m:1447-1456`):
/// side files first, `.nak` last, so a reader never sees a `.nak` without its
/// companions. The empty string denotes the `.nak` itself.
pub const PUBLISH_ORDER: [&str; 4] = [".cdata", ".ts", ".abi", ""];

/// `rename` result handling in the publish loop: only `ENOENT` is tolerated
/// (`NVMTLCompiler.m:1452-1454`).
pub fn publish_rename_ok(errno: Option<i32>) -> bool {
    match errno {
        None => true,
        Some(e) => e == ENOENT,
    }
}

/// The `.abi` reflection record the compiler writes next to a `.nak`
/// (`NVMTLCompiler.m:1480-1513`).
///
/// Parsing mirrors `componentsSeparatedByString:@" "` exactly: empty fields
/// are preserved, so double spaces shift the operands. `intValue` is decimal
/// (a leading `0x` yields 0) and stops at the first non-digit; `strtoull`
/// with base 16 accepts an optional `0x`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AbiRecord {
    pub nbuf: u32,
    pub ntex: u32,
    pub stage: u32,
    pub io: Option<String>,
    /// Raw `refl`, `reflm` and `refli` lines, in file order.
    pub refl: Vec<String>,
    /// `mesh` operands 1..=9.
    pub mesh: Option<[i32; 9]>,
    pub tess_domain: u32,
    pub tess_cps: u32,
    pub nsamp: u32,
    /// Operand 2 of every `csamp` line, as the raw 64-bit AIR sampler word.
    ///
    /// C converts the word to a pool index at parse time (`1496-1499`), so
    /// "no room for a sampler" is pool exhaustion, not a property of the
    /// bits. Allocation is shim-bound; the port keeps the word.
    pub const_sampler_bits: Vec<u64>,
    /// `cdata` offset in the kernel's constant blob (`cdataDword = off / 4`).
    pub cdata_offset: u32,
    pub cdata_bytes: u32,
    pub rt_read_dword: u32,
    pub rt_read_mask: u32,
}

/// `-[NSString intValue]`: skip leading whitespace, optional sign, decimal
/// digits, saturate into `i32`.
pub fn objc_int_value(s: &str) -> i32 {
    let t = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let (neg, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let mut v: i64 = 0;
    for b in digits.bytes() {
        if !b.is_ascii_digit() {
            break;
        }
        v = v.saturating_mul(10).saturating_add(i64::from(b - b'0'));
    }
    let v = if neg { -v } else { v };
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// `strtoull(s, NULL, 16)` with saturation: optional whitespace, optional
/// sign, optional `0x`, hex digits; any other first character yields 0.
pub fn strtoull_hex(s: &str) -> u64 {
    let t = s.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let (neg, t) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    let mut v: u64 = 0;
    for b in t.bytes() {
        let d = match b {
            b'0'..=b'9' => u64::from(b - b'0'),
            b'a'..=b'f' => u64::from(b - b'a') + 10,
            b'A'..=b'F' => u64::from(b - b'A') + 10,
            _ => break,
        };
        v = v.saturating_mul(16).saturating_add(d);
    }
    if neg { 0u64.wrapping_sub(v) } else { v }
}

impl AbiRecord {
    /// Parse the text. Never fails: a malformed line simply contributes
    /// nothing, exactly like the C's thresholds.
    pub fn parse(text: &str) -> Self {
        let mut r = Self::default();
        for line in text.split('\n') {
            let w: Vec<&str> = line.split(' ').collect();
            if w.len() >= 2 && w[0] == "nbuf" {
                r.nbuf = objc_int_value(w[1]) as u32;
            }
            if w.len() >= 2 && w[0] == "ntex" {
                r.ntex = objc_int_value(w[1]) as u32;
            }
            if w.len() >= 2 && w[0] == "stage" {
                r.stage = objc_int_value(w[1]) as u32;
            }
            if w.len() >= 2 && w[0] == "io" {
                r.io = Some(line.get(3..).unwrap_or("").to_string());
            }
            if (w.len() >= 13 && w[0] == "refl")
                || (w.len() >= 6 && w[0] == "reflm")
                || (w.len() >= 7 && w[0] == "refli")
            {
                r.refl.push(line.to_string());
            }
            if w.len() >= 10 && w[0] == "mesh" {
                let mut m = [0i32; 9];
                for i in 0..9 {
                    m[i] = objc_int_value(w[i + 1]);
                }
                r.mesh = Some(m);
            }
            if w.len() >= 3 && w[0] == "tess" {
                r.tess_domain = objc_int_value(w[1]) as u32;
                r.tess_cps = objc_int_value(w[2]) as u32;
            }
            if w.len() >= 2 && w[0] == "nsamp" {
                r.nsamp = objc_int_value(w[1]) as u32;
            }
            if w.len() >= 3 && w[0] == "csamp" {
                r.const_sampler_bits.push(strtoull_hex(w[2]));
            }
            if w.len() >= 3 && w[0] == "cdata" {
                r.cdata_offset = objc_int_value(w[1]) as u32;
                r.cdata_bytes = objc_int_value(w[2]) as u32;
            }
            if w.len() >= 3 && w[0] == "rtread" {
                r.rt_read_dword = (objc_int_value(w[1]) as u32) / 4;
                r.rt_read_mask = strtoull_hex(w[2]) as u32;
            }
        }
        r
    }

    /// `k.nconstSamp = (uint32_t)(tsc.length / 4)` (`NVMTLCompiler.m:1507`).
    pub fn nconst_samp(&self) -> u32 {
        self.const_sampler_bits.len() as u32
    }

    /// `cdataDword = cdOff / 4` (`NVMTLCompiler.m:1511`).
    pub fn cdata_dword(&self) -> u32 {
        self.cdata_offset / 4
    }

    /// `NVMTLCompiler.m:1509-1513`: when the reflection declares constants,
    /// the `.cdata` file must exist with exactly that length.
    pub fn check_cdata_len(&self, actual: Option<usize>) -> Result<(), CacheError> {
        if self.cdata_bytes == 0 {
            return Ok(());
        }
        match actual {
            Some(n) if n == self.cdata_bytes as usize => Ok(()),
            Some(n) => Err(CacheError::CdataLength {
                got: n,
                want: self.cdata_bytes,
            }),
            None => Err(CacheError::MissingCdata),
        }
    }
}

/// `nvKernelForBlock` variant key: `"%u,%u,%u"` (`NVMTLCompiler.m:1523, 1534`).
pub fn kernel_variant_key(x: u32, y: u32, z: u32) -> String {
    format!("{x},{y},{z}")
}

/// `nvKernelForBlock` skip rule (`NVMTLCompiler.m:1521-1533`): the base
/// kernel is used for `256x1x1`, for any zero axis, and for a product above
/// 1024. The product is computed in 64 bits; the C multiplies `uint32_t`s.
pub fn kernel_variant_needed(x: u32, y: u32, z: u32) -> bool {
    if x == 256 && y == 1 && z == 1 {
        return false;
    }
    if x == 0 || y == 0 || z == 0 {
        return false;
    }
    u64::from(x) * u64::from(y) * u64::from(z) <= 1024
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_format_is_stable() {
        let stamp = CacheStamp {
            size: 1234,
            mtime_sec: 1_700_000_000,
        };
        let src = format!("src4|{}|kernel void k() {{}}", stamp.fragment());
        assert_eq!(src, "src4|1234.1700000000|kernel void k() {}");
        assert_eq!(
            glsl_cache_key(stamp, "kernel void k() {}"),
            sha256_hex16(src.as_bytes())
        );
    }
}
