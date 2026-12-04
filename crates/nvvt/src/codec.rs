//! Codec types and the plug-in registration metadata.
//!
//! Sources:
//! - `NVVTDecoder/Info.plist` — the `CMClassImplementations` array that
//!   VideoToolbox reads when the bundle is loaded from
//!   `/Library/Video/Plug-Ins`.
//! - `NVVTDecoder.cpp:460-521` — `baseClass` / `decoderClass` versions, the
//!   `create` factory, `NVVT_H264_CreateInstance` and the two
//!   `VTRegisterVideoDecoder*` entry points.
//!
//! # HEVC
//!
//! The C snapshot registers **both** codecs: `Info.plist:21-85` has one
//! `CMClassImplementations` dict for `avc1` and one for `hvc1`, and
//! `NVVTDecoder.cpp:487-521` exports `NVVTRegisterH264Decoder()` *and*
//! `NVVTRegisterHEVCDecoder()` (both with `VTIsHardwareAccelerated = true`,
//! `VTRating = 400` and the same factory `NVVT_H264_CreateInstance`).
//!
//! That registration is [`CodecSet::SOURCE_DEFAULT`], and it is what
//! [`registered`] and [`BundleMetadata::to_plist`] answer. Nothing is
//! hard-coded to one codec any more: [`CodecSet`] is the single source of
//! truth for "what does this bundle advertise", [`CodecSet::H264_ONLY`] is the
//! interim mode D4 described, and `session::Config::codecs` selects the set a
//! shim runs with.
//!
//! `drivers/nvidia-metal-drivers-macos/README.md:398` still says "H.264 only;
//! HEVC not registered", which contradicts the plist and the `.cpp` in the
//! same directory; `docs/PORT-nvvt.md` §6 keeps that evidence table.

use core::fmt;

/// `kCMVideoCodecType_H264` — `'avc1'`.
pub const CODEC_TYPE_H264: u32 = 0x6176_6331;
/// `kCMVideoCodecType_HEVC` — `'hvc1'`.
pub const CODEC_TYPE_HEVC: u32 = 0x6876_6331;
/// `kCMVideoCodecType_HEVCWithAlpha` — `'muxa'`, not handled by the plug-in
/// (listed so a shim can tell it apart from an unknown type).
pub const CODEC_TYPE_HEVC_WITH_ALPHA: u32 = 0x6d75_7861;

/// A codec the plug-in's `create` accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codec {
    /// `kCMVideoCodecType_H264` — `'avc1'`.
    H264,
    /// `kCMVideoCodecType_HEVC` — `'hvc1'`; ported and registered by default
    /// since the source registers it (`Info.plist:54-84`, `:506-521`).
    Hevc,
}

impl Codec {
    /// `FourCharCode` of the codec, as `CMFormatDescriptionGetMediaSubType`
    /// returns it.
    pub const fn fourcc(self) -> u32 {
        match self {
            Codec::H264 => CODEC_TYPE_H264,
            Codec::Hevc => CODEC_TYPE_HEVC,
        }
    }

    /// `'avc1'` / `'hvc1'`.
    pub const fn fourcc_string(self) -> &'static str {
        match self {
            Codec::H264 => "avc1",
            Codec::Hevc => "hvc1",
        }
    }

    /// Inverse of [`Codec::fourcc`]; `None` for `'muxa'` and everything else
    /// (`create` answers `kVTParameterErr`).
    pub const fn from_fourcc(fourcc: u32) -> Option<Self> {
        match fourcc {
            CODEC_TYPE_H264 => Some(Codec::H264),
            CODEC_TYPE_HEVC => Some(Codec::Hevc),
            _ => None,
        }
    }

    /// `"H.264"` / `"HEVC"`, as the plug-in logs it.
    pub const fn name(self) -> &'static str {
        match self {
            Codec::H264 => "H.264",
            Codec::Hevc => "HEVC",
        }
    }
}

impl fmt::Display for Codec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// `CMClassID` — the class both implementations belong to.
pub const CM_CLASS_ID: &str = "com.apple.videotoolbox.videodecoder";

/// `CMFactoryFunction` — the one exported symbol the bundle's plist names.
///
/// C: `NVVT_H264_CreateInstance` (`NVVTDecoder.cpp:480`), which forwards to
/// `create` and therefore also serves the HEVC entry when a plist asks for it.
pub const FACTORY_FUNCTION: &str = "NVVT_H264_CreateInstance";

/// One entry of `CMClassImplementations`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registration {
    /// `CMClassID`.
    pub class_id: &'static str,
    /// `CMClassImplementationID`.
    pub implementation_id: &'static str,
    /// `CMClassImplementationName`.
    pub implementation_name: &'static str,
    /// `CMClassImplementationVersion`.
    pub implementation_version: u32,
    /// `CMExecutableArchitectures`.
    pub architectures: &'static [&'static str],
    /// `CMFactoryFunction`.
    pub factory: &'static str,
    /// `CMManufacturer`.
    pub manufacturer: &'static str,
    /// `CMMatchingInfo` → `VTCodecType`.
    pub codec_type: &'static str,
    /// `CMMatchingInfo` → `VTIsHardwareAccelerated`.
    pub hardware_accelerated: bool,
    /// `CMMatchingInfo` → `VTRating`.
    pub rating: i32,
    /// `CMMatchingInfo` → `VTCodecName`.
    pub codec_name: &'static str,
    /// `CMMatchingInfo` → `VTDecoderName`.
    pub decoder_name: &'static str,
}

/// `Info.plist` lines 23-53 — `org.local.macosdevicelab.videodecoder.h264.nvdec`.
pub const H264_REGISTRATION: Registration = Registration {
    class_id: CM_CLASS_ID,
    implementation_id: "org.local.macosdevicelab.videodecoder.h264.nvdec",
    implementation_name: "H.264 NVDEC Decoder",
    implementation_version: 1,
    architectures: &["x86_64"],
    factory: FACTORY_FUNCTION,
    manufacturer: "NVIDIA NVDEC (macosdevicelab)",
    codec_type: "avc1",
    hardware_accelerated: true,
    rating: 400,
    codec_name: "H.264",
    decoder_name: "NVIDIA NVDEC H.264",
};

/// `Info.plist` lines 54-84 — `org.local.macosdevicelab.videodecoder.hevc.nvdec`.
///
/// `NVVTDecoder.cpp:506-521` (`NVVTRegisterHEVCDecoder`) carries the same
/// matching info: `hvc1`, hardware, rating 400.
pub const HEVC_REGISTRATION: Registration = Registration {
    class_id: CM_CLASS_ID,
    implementation_id: "org.local.macosdevicelab.videodecoder.hevc.nvdec",
    implementation_name: "HEVC NVDEC Decoder",
    implementation_version: 1,
    architectures: &["x86_64"],
    factory: FACTORY_FUNCTION,
    manufacturer: "NVIDIA NVDEC (macosdevicelab)",
    codec_type: "hvc1",
    hardware_accelerated: true,
    rating: 400,
    codec_name: "HEVC",
    decoder_name: "NVIDIA NVDEC HEVC",
};

/// Old name of [`HEVC_REGISTRATION`], kept so out-of-tree callers compile.
///
/// The name stopped being true when the HEVC path was ported: the C source
/// registers `hvc1`, and so does [`CodecSet::SOURCE_DEFAULT`].
#[deprecated(note = "renamed to HEVC_REGISTRATION; the source registers HEVC")]
pub const HEVC_UNREGISTERED: Registration = HEVC_REGISTRATION;

/// The set of codecs a bundle (and a session) advertises.
///
/// The C plug-in has no such value: VideoToolbox reads the two
/// `CMClassImplementations` dicts and calls the matching factory. The port
/// keeps the pair as data so registration and `start` cannot disagree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CodecSet {
    /// Advertise `avc1` ([`H264_REGISTRATION`]).
    pub h264: bool,
    /// Advertise `hvc1` ([`HEVC_REGISTRATION`]).
    pub hevc: bool,
}

impl CodecSet {
    /// What the C snapshot registers: `Info.plist:21-85` plus
    /// `NVVTRegisterH264Decoder`/`NVVTRegisterHEVCDecoder` (`:487-521`).
    pub const SOURCE_DEFAULT: Self = Self {
        h264: true,
        hevc: true,
    };
    /// The interim mode D4 recorded: one `avc1` dict, no `hvc1`.
    pub const H264_ONLY: Self = Self {
        h264: true,
        hevc: false,
    };
    /// `hvc1` only. Not a configuration the C can express (it always registers
    /// H.264 first); modelled because the set is plain data.
    pub const HEVC_ONLY: Self = Self {
        h264: false,
        hevc: true,
    };
    /// No decoder at all; a bundle with that set is inert.
    pub const NONE: Self = Self {
        h264: false,
        hevc: false,
    };

    /// Whether `codec` is in the set.
    pub const fn contains(self, codec: Codec) -> bool {
        match codec {
            Codec::H264 => self.h264,
            Codec::Hevc => self.hevc,
        }
    }

    /// Number of registrations the set expands to (0..=2).
    pub const fn count(self) -> usize {
        self.h264 as usize + self.hevc as usize
    }

    /// The `CMClassImplementations` entries, in plist order (H.264 first).
    pub const fn registrations(self) -> &'static [Registration] {
        match (self.h264, self.hevc) {
            (true, true) => &BOTH_REGISTRATIONS,
            (true, false) => &H264_REGISTRATIONS,
            (false, true) => &HEVC_REGISTRATIONS,
            (false, false) => &NO_REGISTRATIONS,
        }
    }

    /// The registration for `codec`, if the set advertises it.
    pub const fn registration_for(self, codec: Codec) -> Option<&'static Registration> {
        match (codec, self.h264, self.hevc) {
            (Codec::H264, true, _) => Some(&H264_REGISTRATION),
            (Codec::Hevc, _, true) => Some(&HEVC_REGISTRATION),
            _ => None,
        }
    }
}

impl Default for CodecSet {
    /// [`CodecSet::SOURCE_DEFAULT`] — the C source's registration.
    fn default() -> Self {
        Self::SOURCE_DEFAULT
    }
}

const BOTH_REGISTRATIONS: [Registration; 2] = [H264_REGISTRATION, HEVC_REGISTRATION];
const H264_REGISTRATIONS: [Registration; 1] = [H264_REGISTRATION];
const HEVC_REGISTRATIONS: [Registration; 1] = [HEVC_REGISTRATION];
const NO_REGISTRATIONS: [Registration; 0] = [];

/// `true`: the C source's default registration includes `hvc1`.
///
/// This is the *default* set only; use [`CodecSet`] for the set actually
/// configured. Replaces the old hard-coded `false`.
pub const HEVC_REGISTERED: bool = CodecSet::SOURCE_DEFAULT.hevc;

/// The registrations this crate represents by default
/// ([`CodecSet::SOURCE_DEFAULT`]): `avc1` then `hvc1`, in plist order.
pub const fn registered() -> &'static [Registration] {
    CodecSet::SOURCE_DEFAULT.registrations()
}

/// The default-set registration for `codec`, if any.
pub const fn registration_for(codec: Codec) -> Option<&'static Registration> {
    CodecSet::SOURCE_DEFAULT.registration_for(codec)
}

/// `VTRegisterVideoDecoderWithInfo`'s rating for both C entry points.
pub const RATING_HARDWARE: i32 = 400;

/// `CFBundle*` keys of `Info.plist` lines 5-20.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BundleMetadata {
    pub development_region: &'static str,
    pub executable: &'static str,
    pub identifier: &'static str,
    pub info_dictionary_version: &'static str,
    pub name: &'static str,
    pub package_type: &'static str,
    pub short_version: &'static str,
    pub version: &'static str,
}

/// The bundle this crate's plist describes.
pub const BUNDLE: BundleMetadata = BundleMetadata {
    development_region: "en",
    executable: "NVVTDecoder",
    identifier: "org.local.macosdevicelab.NVVTDecoder",
    info_dictionary_version: "6.0",
    name: "NVVTDecoder",
    package_type: "BNDL",
    short_version: "0.3.3",
    version: "0.3.3",
};

/// `copyDebugDescription` of the base object (`NVVTDecoder.cpp:180`).
///
/// The C string names both codecs because the object is shared; the crate now
/// implements both paths. Kept verbatim so a shim's `CFSTR` matches.
pub const DEBUG_DESCRIPTION: &str = "NVDEC H.264/HEVC on RTX 4080";

/// `kCMBaseObject_ClassVersion_1` (`spi/CMBaseObjectSPI.h:37`).
pub const CM_BASE_OBJECT_CLASS_VERSION: u32 = 1;
/// `kVTVideoDecoder_ClassVersion_1` (`spi/VTVideoDecoderSPI.h:53`).
pub const VT_VIDEO_DECODER_CLASS_VERSION: u32 = 1;
/// `CMDerivedObjectCreate` allocates `sizeof(Storage)` — one pointer
/// (`NVVTDecoder.cpp:167`, `spi/CMBaseObjectSPI.h:87`).
pub const DERIVED_STORAGE_BYTES: usize = size_of::<usize>();

/// The vtable slots the C code fills in (`NVVTDecoder.cpp:460-468`).
pub const FILLED_SLOTS: &[&str] = &[
    "CMBaseClass.invalidate",
    "CMBaseClass.finalize",
    "CMBaseClass.copyDebugDescription",
    "CMBaseClass.copyProperty",
    "VTVideoDecoderClass.startSession",
    "VTVideoDecoderClass.decodeFrame",
];

/// The vtable slots that stay `NULL`.
///
/// Two matter for behaviour:
/// - `VTVideoDecoderClass.finishDelayedFrames` is `NULL`, so VideoToolbox never
///   asks this decoder to flush: every picture is emitted from inside
///   `decodeFrame`. [`crate::session::Session::finish_delayed_frames`] exists
///   for a shim that wants an answer anyway and returns `noErr`.
/// - `CMBaseClass.setProperty` is `NULL`, so `VTSessionSetProperty` cannot
///   reach the plug-in at all.
pub const NULL_SLOTS: &[&str] = &[
    "CMBaseClass.equal",
    "CMBaseClass.setProperty",
    "CMBaseClass.notificationBarrier",
    "CMBaseClass.protocolTable",
    "VTVideoDecoderClass.copySupportedPropertyDictionary",
    "VTVideoDecoderClass.setProperties",
    "VTVideoDecoderClass.copySerializableProperties",
    "VTVideoDecoderClass.canAcceptFormatDescription",
    "VTVideoDecoderClass.finishDelayedFrames",
    "VTVideoDecoderClass.reserved7",
    "VTVideoDecoderClass.reserved8",
    "VTVideoDecoderClass.reserved9",
];

impl BundleMetadata {
    /// Render the `Info.plist` this crate represents with the default set
    /// ([`CodecSet::SOURCE_DEFAULT`]): two `CMClassImplementations` dicts,
    /// `avc1` then `hvc1`, exactly as `Info.plist:21-85`.
    ///
    /// Formatting mirrors the C plist (tab indentation, DTD line) so the two
    /// can be diffed.
    pub fn to_plist(&self) -> String {
        self.to_plist_for(CodecSet::SOURCE_DEFAULT)
    }

    /// The same plist for an explicit [`CodecSet`]. `H264_ONLY` emits one
    /// `avc1` dict and nothing for `hvc1`.
    pub fn to_plist_for(&self, codecs: CodecSet) -> String {
        let mut s = String::new();
        s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
        s.push_str("<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n");
        s.push_str("<plist version=\"1.0\">\n<dict>\n");
        push_string(
            &mut s,
            1,
            "CFBundleDevelopmentRegion",
            self.development_region,
        );
        push_string(&mut s, 1, "CFBundleExecutable", self.executable);
        push_string(&mut s, 1, "CFBundleIdentifier", self.identifier);
        push_string(
            &mut s,
            1,
            "CFBundleInfoDictionaryVersion",
            self.info_dictionary_version,
        );
        push_string(&mut s, 1, "CFBundleName", self.name);
        push_string(&mut s, 1, "CFBundlePackageType", self.package_type);
        push_string(&mut s, 1, "CFBundleShortVersionString", self.short_version);
        push_string(&mut s, 1, "CFBundleVersion", self.version);
        s.push_str("\t<key>CMClassImplementations</key>\n\t<array>\n");
        for r in codecs.registrations() {
            r.push_plist(&mut s);
        }
        s.push_str("\t</array>\n</dict>\n</plist>\n");
        s
    }
}

impl Registration {
    fn push_plist(&self, s: &mut String) {
        s.push_str("\t\t<dict>\n");
        push_string(s, 3, "CMClassID", self.class_id);
        push_string(s, 3, "CMClassImplementationID", self.implementation_id);
        push_string(s, 3, "CMClassImplementationName", self.implementation_name);
        push_int(
            s,
            3,
            "CMClassImplementationVersion",
            self.implementation_version as i64,
        );
        s.push_str("\t\t\t<key>CMExecutableArchitectures</key>\n\t\t\t<array>\n");
        for a in self.architectures {
            s.push_str(&format!("\t\t\t\t<string>{a}</string>\n"));
        }
        s.push_str("\t\t\t</array>\n");
        push_string(s, 3, "CMFactoryFunction", self.factory);
        push_string(s, 3, "CMManufacturer", self.manufacturer);
        s.push_str("\t\t\t<key>CMMatchingInfo</key>\n\t\t\t<dict>\n");
        push_string(s, 4, "VTCodecType", self.codec_type);
        s.push_str("\t\t\t\t<key>VTIsHardwareAccelerated</key>\n");
        s.push_str(&format!(
            "\t\t\t\t<{} />\n",
            if self.hardware_accelerated {
                "true"
            } else {
                "false"
            }
        ));
        push_int(s, 4, "VTRating", self.rating as i64);
        push_string(s, 4, "VTCodecName", self.codec_name);
        push_string(s, 4, "VTDecoderName", self.decoder_name);
        s.push_str("\t\t\t</dict>\n\t\t</dict>\n");
    }
}

fn push_string(s: &mut String, depth: usize, key: &str, value: &str) {
    let pad = "\t".repeat(depth);
    s.push_str(&format!(
        "{pad}<key>{key}</key>\n{pad}<string>{value}</string>\n"
    ));
}

fn push_int(s: &mut String, depth: usize, key: &str, value: i64) {
    let pad = "\t".repeat(depth);
    s.push_str(&format!(
        "{pad}<key>{key}</key>\n{pad}<integer>{value}</integer>\n"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourcc_round_trip() {
        assert_eq!(Codec::H264.fourcc(), CODEC_TYPE_H264);
        assert_eq!(Codec::Hevc.fourcc(), CODEC_TYPE_HEVC);
        assert_eq!(Codec::from_fourcc(0x6176_6331), Some(Codec::H264));
        assert_eq!(Codec::from_fourcc(0x6876_6331), Some(Codec::Hevc));
        assert_eq!(Codec::from_fourcc(CODEC_TYPE_HEVC_WITH_ALPHA), None);
        assert_eq!(Codec::from_fourcc(0), None);
        assert_eq!(Codec::H264.fourcc_string(), "avc1");
        assert_eq!(Codec::H264.name(), "H.264");
        assert_eq!(Codec::Hevc.fourcc_string(), "hvc1");
        assert_eq!(Codec::Hevc.name(), "HEVC");
    }

    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn the_default_set_is_the_source_registration() {
        // `Info.plist:21-85` has both dicts; `NVVTDecoder.cpp:487-521` exports
        // both register functions.
        assert_eq!(CodecSet::default(), CodecSet::SOURCE_DEFAULT);
        assert!(HEVC_REGISTERED, "the source registers hvc1");
        assert_eq!(registered().len(), 2);
        assert_eq!(registered()[0].codec_type, "avc1");
        assert_eq!(registered()[1].codec_type, "hvc1");
        assert_eq!(
            registered()[0].implementation_id,
            "org.local.macosdevicelab.videodecoder.h264.nvdec"
        );
        assert_eq!(
            registered()[1].implementation_id,
            "org.local.macosdevicelab.videodecoder.hevc.nvdec"
        );
        assert_eq!(registration_for(Codec::H264), Some(&H264_REGISTRATION));
        assert_eq!(registration_for(Codec::Hevc), Some(&HEVC_REGISTRATION));
        // The matching info of `NVVTRegisterHEVCDecoder` (`:512-517`).
        assert_eq!(HEVC_REGISTRATION.codec_name, "HEVC");
        assert_eq!(HEVC_REGISTRATION.decoder_name, "NVIDIA NVDEC HEVC");
        assert_eq!(HEVC_REGISTRATION.rating, RATING_HARDWARE);
        assert!(HEVC_REGISTRATION.hardware_accelerated);
        assert_eq!(HEVC_REGISTRATION.factory, FACTORY_FUNCTION);
    }

    #[test]
    fn the_h264_only_set_advertises_one_codec() {
        let set = CodecSet::H264_ONLY;
        assert_eq!(set.count(), 1);
        assert!(set.contains(Codec::H264));
        assert!(!set.contains(Codec::Hevc));
        assert_eq!(set.registrations(), &[H264_REGISTRATION]);
        assert_eq!(set.registration_for(Codec::H264), Some(&H264_REGISTRATION));
        assert_eq!(set.registration_for(Codec::Hevc), None);
        // The data still exists; the *set* is what excludes it.
        assert_eq!(HEVC_REGISTRATION.codec_type, "hvc1");
        assert_ne!(
            HEVC_REGISTRATION.implementation_id,
            H264_REGISTRATION.implementation_id
        );
    }

    #[test]
    fn every_codec_set_expands_consistently() {
        for set in [
            CodecSet::SOURCE_DEFAULT,
            CodecSet::H264_ONLY,
            CodecSet::HEVC_ONLY,
            CodecSet::NONE,
        ] {
            assert_eq!(set.count(), set.registrations().len());
            assert_eq!(set.count(), set.h264 as usize + set.hevc as usize);
            for codec in [Codec::H264, Codec::Hevc] {
                let listed = set
                    .registrations()
                    .iter()
                    .any(|r| r.codec_type == codec.fourcc_string());
                assert_eq!(listed, set.contains(codec), "{set:?} {codec:?}");
                assert_eq!(listed, set.registration_for(codec).is_some());
            }
        }
        assert_eq!(CodecSet::NONE.registrations().len(), 0);
        assert_eq!(CodecSet::HEVC_ONLY.registrations()[0].codec_type, "hvc1");
    }

    #[test]
    fn plist_has_one_implementation_per_registered_codec() {
        let p = BUNDLE.to_plist();
        assert_eq!(p.matches("<key>CMClassImplementations</key>").count(), 1);
        assert_eq!(p.matches("<key>CMClassID</key>").count(), 2);
        assert_eq!(p.matches("<string>avc1</string>").count(), 1);
        assert_eq!(p.matches("<string>hvc1</string>").count(), 1);
        assert_eq!(
            p.matches("<string>NVVT_H264_CreateInstance</string>")
                .count(),
            2
        );
        assert!(p.contains("<string>org.local.macosdevicelab.NVVTDecoder</string>"));
        assert!(p.contains("<string>HEVC NVDEC Decoder</string>"));
        assert!(p.contains("<string>NVIDIA NVDEC HEVC</string>"));
        assert!(p.contains("<integer>400</integer>"));
        assert!(p.contains("<string>x86_64</string>"));
        assert!(p.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"));
        assert!(p.trim_end().ends_with("</plist>"));

        // The H.264-only configuration emits exactly the old, single-dict
        // plist and no HEVC text at all.
        let q = BUNDLE.to_plist_for(CodecSet::H264_ONLY);
        assert_eq!(q.matches("<key>CMClassID</key>").count(), 1);
        assert!(!q.contains("hvc1"));
        assert!(!q.to_lowercase().contains("hevc"));
    }

    #[test]
    fn vtable_metadata_matches_the_c_tables() {
        assert_eq!(CM_BASE_OBJECT_CLASS_VERSION, 1);
        assert_eq!(VT_VIDEO_DECODER_CLASS_VERSION, 1);
        assert_eq!(DERIVED_STORAGE_BYTES, 8);
        assert!(FILLED_SLOTS.contains(&"VTVideoDecoderClass.startSession"));
        assert!(FILLED_SLOTS.contains(&"VTVideoDecoderClass.decodeFrame"));
        assert!(NULL_SLOTS.contains(&"VTVideoDecoderClass.finishDelayedFrames"));
        assert!(NULL_SLOTS.contains(&"CMBaseClass.setProperty"));
        assert_eq!(FILLED_SLOTS.len() + NULL_SLOTS.len(), 18);
    }
}
