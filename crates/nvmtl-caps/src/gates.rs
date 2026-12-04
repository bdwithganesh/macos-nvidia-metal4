//! Gate inputs and the `nvMTLFamilyAllowed()` policy.
//!
//! Three input channels feed the family bits:
//!
//! * per-process environment flags (`NVMTL_METAL3`, `NVMTL_METAL4`,
//!   `NVMTL_METAL4_FAMILY`), read by `nvM4EnvFlag()` in `NVMTL4.m:66-69`;
//! * the persistent NVRAM receipts (`nvmtl-metal3`, `nvmtl-metal4`), read by
//!   `nvM4NvramFlag()` in `NVMTL4.m:71-98`;
//! * `NVMTL_MESH`, which gates mesh pipeline construction (not a family bit) in
//!   `NVMTLDevice.m:8289-8292`.
//!
//! `FamilyGates` is the Rust form of `NVMTLFamilyGates`
//! (`NVMTLFamilyGate.h:38-42`) and [`FamilyGates::allowed`] is a line-for-line
//! port of `nvMTLFamilyAllowed()` (`NVMTLFamilyGate.h:57-68`).

use crate::family::GpuFamily;

/// `NVMTL_METAL3`: per-process Metal 3 opt-in (`NVMTL4.m:107`).
pub const ENV_METAL3: &str = "NVMTL_METAL3";
/// `NVMTL_METAL4`: per-process MTL4 object graph switch (`NVMTL4.m:109`).
pub const ENV_METAL4: &str = "NVMTL_METAL4";
/// `NVMTL_METAL4_FAMILY`: per-process family receipt (`NVMTL4.m:111`).
pub const ENV_METAL4_FAMILY: &str = "NVMTL_METAL4_FAMILY";
/// `NVMTL_MESH`: mesh pipeline construction gate (`NVMTLDevice.m:8289`).
pub const ENV_MESH: &str = "NVMTL_MESH";
/// `NVMTL_UNIFIED`: reports unified memory for A/B runs (`NVMTLDevice.m:8720`).
pub const ENV_UNIFIED: &str = "NVMTL_UNIFIED";
/// `NVMTL_OPENGL`: `0` disables the OpenGL bridge (`NVMTLDevice.m:6281-6283`).
pub const ENV_OPENGL: &str = "NVMTL_OPENGL";
/// `NVMTL_FEATURE_PROFILE`: overrides the feature profile (`NVMTLDevice.m:6171`).
pub const ENV_FEATURE_PROFILE: &str = "NVMTL_FEATURE_PROFILE";

/// Persistent Metal 3 receipt name (`NVMTL4.m:108`).
pub const RECEIPT_METAL3: &str = "nvmtl-metal3";
/// Persistent Metal 4 receipt name (`NVMTL4.m:110-112`).
pub const RECEIPT_METAL4: &str = "nvmtl-metal4";
/// Directory of the receipt-file fallback for non-persistent NVRAM
/// (`NVMTL4.m:92-95`).
pub const RECEIPT_FILE_DIR: &str = "/Library/Preferences";

/// Default feature profile (`NVMTLDevice.m:6172`): AMD Polaris.
pub const DEFAULT_FEATURE_PROFILE: u32 = 0x2711;
/// Paravirt feature profile (`NVMTLDevice.m:6206-6208`): Mac2/Common3 off.
pub const PARAVIRT_FEATURE_PROFILE: u32 = 0x2710;

/// `nvM4EnvFlag()` (`NVMTL4.m:66-69`): the variable is set, non-empty, and its
/// first byte is not `'0'`.
///
/// Note the literal consequences: `"1"` and `"true"` are on, `"0"` and `"01"`
/// are off, and `""` is off.
pub fn env_flag(value: Option<&str>) -> bool {
    matches!(value, Some(v) if !v.is_empty() && !v.starts_with('0'))
}

/// State of one NVRAM receipt property.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ReceiptState {
    /// Property absent (and no valid receipt file).
    #[default]
    Absent,
    /// Property present but its first byte is not `'1'`, e.g. `nvram ...=0`.
    Off,
    /// First byte is exactly `'1'`.
    On,
}

impl ReceiptState {
    /// `nvM4NvramFlag()` CFData branch (`NVMTL4.m:78-80`) and generic branch
    /// (`NVMTL4.m:80`): the first byte must be `'1'`.
    pub fn from_bytes(bytes: Option<&[u8]>) -> Self {
        match bytes {
            None => Self::Absent,
            Some([]) => Self::Off,
            Some([b'1', ..]) => Self::On,
            Some(_) => Self::Off,
        }
    }

    /// CFString branch (`NVMTL4.m:81-84`): the first character must be `'1'`.
    pub fn from_string(value: Option<&str>) -> Self {
        Self::from_bytes(value.map(str::as_bytes))
    }

    /// `true` only for [`ReceiptState::On`].
    pub const fn is_on(self) -> bool {
        matches!(self, Self::On)
    }

    /// `true` when the property exists, on or off.
    pub const fn is_present(self) -> bool {
        !matches!(self, Self::Absent)
    }
}

/// Receipt-file fallback predicate (`NVMTL4.m:91-96`).
///
/// A VM whose NVRAM is not persistent keeps the receipt as
/// `/Library/Preferences/<key>`. The driver honours it only if it is a regular
/// file, owned by root, and not group- or other-writable (`st_mode & 022`).
pub const fn receipt_file_honored(is_regular_file: bool, owner_uid: u32, mode: u32) -> bool {
    is_regular_file && owner_uid == 0 && mode & 0o022 == 0
}

/// The two persistent receipts, as read from NVRAM or the file fallback.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct NvramReceipts {
    /// `nvmtl-metal3`.
    pub metal3: ReceiptState,
    /// `nvmtl-metal4` (feeds both the object gate and the family gate).
    pub metal4: ReceiptState,
}

impl NvramReceipts {
    /// Neither receipt present.
    pub const NONE: Self = Self {
        metal3: ReceiptState::Absent,
        metal4: ReceiptState::Absent,
    };

    /// Both receipts present and on.
    pub const ALL_ON: Self = Self {
        metal3: ReceiptState::On,
        metal4: ReceiptState::On,
    };
}

/// `NVMTLFamilyGates` (`NVMTLFamilyGate.h:38-42`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FamilyGates {
    /// `NVMTL_METAL3=1` or `nvram nvmtl-metal3=1`.
    pub metal3_opt_in: bool,
    /// MTL4 objects enabled (`NVMTL_METAL4` or `nvmtl-metal4`).
    pub metal4_opt_in: bool,
    /// Metal 4 conformance receipt (`NVMTL_METAL4_FAMILY` or `nvmtl-metal4`).
    pub metal4_family: bool,
}

impl FamilyGates {
    /// Null gate set: baseline only.
    pub const NONE: Self = Self {
        metal3_opt_in: false,
        metal4_opt_in: false,
        metal4_family: false,
    };
    /// `NVMTL_METAL3=1` only.
    pub const METAL3_OPT_IN: Self = Self {
        metal3_opt_in: true,
        metal4_opt_in: false,
        metal4_family: false,
    };
    /// `NVMTL_METAL4=1` only: objects on, family off.
    pub const METAL4_OBJECTS_ONLY: Self = Self {
        metal3_opt_in: false,
        metal4_opt_in: true,
        metal4_family: false,
    };
    /// Objects and family both on.
    pub const METAL4_FULL: Self = Self {
        metal3_opt_in: false,
        metal4_opt_in: true,
        metal4_family: true,
    };

    /// Build a gate set from the three raw bits.
    pub const fn new(metal3_opt_in: bool, metal4_opt_in: bool, metal4_family: bool) -> Self {
        Self {
            metal3_opt_in,
            metal4_opt_in,
            metal4_family,
        }
    }

    /// `nvMTLGateObjectsEnabled()` (`NVMTL4.m:117-119`).
    pub const fn objects_enabled(self) -> bool {
        self.metal4_opt_in
    }

    /// `nvMTLFamilyAllowed()` (`NVMTLFamilyGate.h:57-68`).
    ///
    /// Baseline families are allowed without any gate. Metal3 ignores the
    /// Metal4 bits. Metal4 needs the object graph *and* the family receipt.
    /// Everything else — including every Apple family and unknown values — is
    /// refused. The feature profile is deliberately *not* consulted here; that
    /// is device-level policy in [`crate::decision`].
    pub const fn allowed(self, family: GpuFamily) -> bool {
        if family.is_baseline() {
            return true;
        }
        match family {
            GpuFamily::Metal3 => self.metal3_opt_in,
            GpuFamily::Metal4 => self.metal4_opt_in && self.metal4_family,
            GpuFamily::Mac1
            | GpuFamily::Mac2
            | GpuFamily::Common1
            | GpuFamily::Common2
            | GpuFamily::Common3 => true,
            GpuFamily::Apple1 | GpuFamily::Apple9 => false,
        }
    }

    /// Resolve the gates the way `nvMTLGateFamilyInputs()` does
    /// (`NVMTL4.m:103-115`): environment flag OR receipt for each bit.
    ///
    /// This is the shipping C behaviour. The `nvmtl-metal4` receipt feeds both
    /// `metal4OptIn` and `metal4Family`, and `nvmtl-metal3` feeds `metal3OptIn`;
    /// see `docs/PORT-nvmtl-caps.md` §5 for the disagreement with the porting
    /// brief on this point.
    pub fn from_sources(flags: &PerProcessFlags, receipts: &NvramReceipts) -> Self {
        Self {
            metal3_opt_in: flags.metal3 || receipts.metal3.is_on(),
            metal4_opt_in: flags.metal4 || receipts.metal4.is_on(),
            metal4_family: flags.metal4_family || receipts.metal4.is_on(),
        }
    }

    /// Gates from per-process flags only. Receipts are deliberately ignored, so
    /// a process can reason about itself without trusting system-wide state.
    /// This is *not* what `nvMTLGateFamilyInputs()` does.
    pub fn from_process_only(flags: &PerProcessFlags) -> Self {
        Self {
            metal3_opt_in: flags.metal3,
            metal4_opt_in: flags.metal4,
            metal4_family: flags.metal4_family,
        }
    }
}

/// `nvMTLFamilyAllowed(family, gates)` with an explicit null gate pointer.
///
/// `None` reproduces the C `!g` branch: baseline families stay allowed and
/// everything else is refused.
pub const fn family_allowed(family: GpuFamily, gates: Option<&FamilyGates>) -> bool {
    family_allowed_raw(family.raw(), gates)
}

/// Raw-value form of [`family_allowed`], for values that do not name a family.
///
/// Unknown values are refused, matching `nvMTLFamilyAllowed(42, ...) == 0`.
pub const fn family_allowed_raw(family: u32, gates: Option<&FamilyGates>) -> bool {
    if is_baseline_raw(family) {
        return true;
    }
    let Some(gates) = gates else {
        return false;
    };
    if family == GpuFamily::Metal3.raw() {
        return gates.metal3_opt_in;
    }
    if family == GpuFamily::Metal4.raw() {
        return gates.metal4_opt_in && gates.metal4_family;
    }
    false
}

const fn is_baseline_raw(family: u32) -> bool {
    family == GpuFamily::Mac1.raw()
        || family == GpuFamily::Mac2.raw()
        || family == GpuFamily::Common1.raw()
        || family == GpuFamily::Common2.raw()
        || family == GpuFamily::Common3.raw()
}

/// `NVMTL_MESH` tri-state (`NVMTLDevice.m:8289-8292`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MeshOptIn {
    /// Variable unset: mesh pipelines are built on native615 only.
    #[default]
    Default,
    /// `NVMTL_MESH` is exactly `"0"`.
    ForceOff,
    /// Any other value, including `"1"` and the empty string.
    ForceOn,
}

impl MeshOptIn {
    /// Parse `NVMTL_MESH`.
    ///
    /// The C code compares with `strcmp(meshEnv, "0")`, not with the
    /// first-byte rule of `nvM4EnvFlag()`, so `""` and `"00"` mean on.
    pub fn parse(value: Option<&str>) -> Self {
        match value {
            None => Self::Default,
            Some("0") => Self::ForceOff,
            Some(_) => Self::ForceOn,
        }
    }

    /// Whether `newRenderPipelineStateWithMeshDescriptor:` may build a mesh
    /// pipeline on this device.
    pub const fn pipeline_enabled(self, native_gsp_615: bool) -> bool {
        match self {
            Self::Default => native_gsp_615,
            Self::ForceOff => false,
            Self::ForceOn => true,
        }
    }
}

/// Per-process inputs: the opt-in environment flags and capability switches.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PerProcessFlags {
    /// `NVMTL_METAL3` via [`env_flag`].
    pub metal3: bool,
    /// `NVMTL_METAL4` via [`env_flag`].
    pub metal4: bool,
    /// `NVMTL_METAL4_FAMILY` via [`env_flag`].
    pub metal4_family: bool,
    /// `NVMTL_MESH`.
    pub mesh: MeshOptIn,
    /// `NVMTL_UNIFIED`: `getenv(...) != NULL`, so even `NVMTL_UNIFIED=0` is on.
    pub unified_memory: bool,
    /// `NVMTL_OPENGL != "0"`; unset means on.
    pub opengl: bool,
    /// `NVMTL_FEATURE_PROFILE`, parsed with base-0 `strtoul` semantics.
    pub feature_profile: u32,
}

impl Default for PerProcessFlags {
    fn default() -> Self {
        Self {
            metal3: false,
            metal4: false,
            metal4_family: false,
            mesh: MeshOptIn::Default,
            unified_memory: false,
            opengl: true,
            feature_profile: DEFAULT_FEATURE_PROFILE,
        }
    }
}

impl PerProcessFlags {
    /// All three family gates on, everything else at its default.
    pub const ALL_OPT_INS: Self = Self {
        metal3: true,
        metal4: true,
        metal4_family: true,
        mesh: MeshOptIn::ForceOn,
        unified_memory: true,
        opengl: true,
        feature_profile: DEFAULT_FEATURE_PROFILE,
    };

    /// Read the flags through a caller-supplied lookup.
    ///
    /// The `None` result means the variable is unset; `Some("")` means it is
    /// set to the empty string, which two of the parsers treat differently from
    /// unset. Order of lookups matches the C reader: metal3, metal4, family,
    /// mesh, unified, OpenGL, feature profile.
    pub fn from_lookup<F>(mut lookup: F) -> Self
    where
        F: FnMut(&str) -> Option<String>,
    {
        let metal3 = env_flag(lookup(ENV_METAL3).as_deref());
        let metal4 = env_flag(lookup(ENV_METAL4).as_deref());
        let metal4_family = env_flag(lookup(ENV_METAL4_FAMILY).as_deref());
        let mesh = MeshOptIn::parse(lookup(ENV_MESH).as_deref());
        let unified_memory = lookup(ENV_UNIFIED).is_some();
        let opengl = lookup(ENV_OPENGL).as_deref() != Some("0");
        // `NVMTLDevice.m:6168-6172`: the default is 0x2711, and only a set
        // variable goes through strtoul().
        let feature_profile = match lookup(ENV_FEATURE_PROFILE) {
            Some(value) => parse_feature_profile(Some(&value)),
            None => DEFAULT_FEATURE_PROFILE,
        };
        Self {
            metal3,
            metal4,
            metal4_family,
            mesh,
            unified_memory,
            opengl,
            feature_profile,
        }
    }

    /// Read the flags from the live process environment.
    pub fn from_env() -> Self {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// `NVMTL_FEATURE_PROFILE=0x2710`.
    pub const fn is_paravirt(&self) -> bool {
        self.feature_profile == PARAVIRT_FEATURE_PROFILE
    }
}

/// `strtoul(value, NULL, 0)` for `NVMTL_FEATURE_PROFILE`
/// (`NVMTLDevice.m:6167-6175`).
///
/// Accepts decimal, `0x`/`0X` hexadecimal and leading-zero octal, with leading
/// whitespace. A missing or unparsable value yields `0`, like the C call. Signs
/// and overflow are not modelled: both yield `0`, and the only values that
/// change behaviour are `0x2710` and `0x2711`.
pub fn parse_feature_profile(value: Option<&str>) -> u32 {
    let Some(text) = value else {
        return 0;
    };
    let text = text.trim_start_matches([' ', '\t', '\n', '\r', '\u{b}', '\u{c}']);
    let (radix, digits) =
        if let Some(rest) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
            (16, rest)
        } else if text.starts_with('0') {
            (8, text)
        } else {
            (10, text)
        };
    let end = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    let prefix = &digits[..end];
    if prefix.is_empty() {
        return 0;
    }
    u32::from_str_radix(prefix, radix).unwrap_or(0)
}
