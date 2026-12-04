//! Registration and bundle metadata: the codec types VideoToolbox sees, the
//! `CMClassImplementations` entries, and the [`CodecSet`] that decides which of
//! them a bundle advertises.
//!
//! The source registers both codecs (`Info.plist:21-85`,
//! `NVVTDecoder.cpp:487-521`), so the default set does too.

use nvvt::PLUGIN_VERSION;
use nvvt::codec::{self, Codec, CodecSet};
use nvvt::osstatus::{self, PropertyKey, PropertyValue};

#[test]
fn codec_fourccs() {
    assert_eq!(codec::CODEC_TYPE_H264, 0x6176_6331);
    assert_eq!(codec::CODEC_TYPE_HEVC, 0x6876_6331);
    assert_eq!(Codec::H264.fourcc(), u32::from_be_bytes(*b"avc1"));
    assert_eq!(Codec::Hevc.fourcc(), u32::from_be_bytes(*b"hvc1"));
    assert_eq!(
        Codec::from_fourcc(u32::from_be_bytes(*b"avc1")),
        Some(Codec::H264)
    );
    assert_eq!(
        Codec::from_fourcc(u32::from_be_bytes(*b"hvc1")),
        Some(Codec::Hevc)
    );
    // `muxa` (HEVC with alpha) is not something the plug-in handles.
    assert_eq!(Codec::from_fourcc(u32::from_be_bytes(*b"muxa")), None);
}

/// The default set is exactly the two dicts of `Info.plist`, in plist order.
#[test]
fn the_default_registration_is_the_source_plist() {
    assert_eq!(CodecSet::default(), CodecSet::SOURCE_DEFAULT);
    let registered = codec::registered();
    assert_eq!(registered.len(), 2);

    let h264 = &registered[0];
    assert_eq!(h264.class_id, "com.apple.videotoolbox.videodecoder");
    assert_eq!(
        h264.implementation_id,
        "org.local.macosdevicelab.videodecoder.h264.nvdec"
    );
    assert_eq!(h264.implementation_name, "H.264 NVDEC Decoder");
    assert_eq!(h264.implementation_version, 1);
    assert_eq!(h264.architectures, &["x86_64"]);
    assert_eq!(h264.factory, "NVVT_H264_CreateInstance");
    assert_eq!(h264.manufacturer, "NVIDIA NVDEC (macosdevicelab)");
    assert_eq!(h264.codec_type, "avc1");
    assert!(h264.hardware_accelerated);
    assert_eq!(h264.rating, 400);
    assert_eq!(h264.rating, codec::RATING_HARDWARE);
    assert_eq!(h264.codec_name, "H.264");
    assert_eq!(h264.decoder_name, "NVIDIA NVDEC H.264");

    let hevc = &registered[1];
    assert_eq!(hevc.class_id, "com.apple.videotoolbox.videodecoder");
    assert_eq!(
        hevc.implementation_id,
        "org.local.macosdevicelab.videodecoder.hevc.nvdec"
    );
    assert_eq!(hevc.implementation_name, "HEVC NVDEC Decoder");
    assert_eq!(hevc.implementation_version, 1);
    assert_eq!(hevc.architectures, &["x86_64"]);
    assert_eq!(hevc.factory, "NVVT_H264_CreateInstance");
    assert_eq!(hevc.manufacturer, "NVIDIA NVDEC (macosdevicelab)");
    assert_eq!(hevc.codec_type, "hvc1");
    assert!(hevc.hardware_accelerated);
    assert_eq!(hevc.rating, 400);
    assert_eq!(hevc.rating, codec::RATING_HARDWARE);
    assert_eq!(hevc.codec_name, "HEVC");
    assert_eq!(hevc.decoder_name, "NVIDIA NVDEC HEVC");
}

/// The crate no longer hard-codes "HEVC is not registered": the source does
/// register it, and the H.264-only mode is a value, not a constant.
#[test]
#[allow(clippy::assertions_on_constants)]
fn hevc_is_registered_by_default_and_optional_by_configuration() {
    assert!(codec::HEVC_REGISTERED, "the source registers hvc1");
    assert_eq!(
        codec::registration_for(Codec::H264),
        Some(&codec::H264_REGISTRATION)
    );
    assert_eq!(
        codec::registration_for(Codec::Hevc),
        Some(&codec::HEVC_REGISTRATION)
    );
    assert!(
        codec::registered().iter().any(|r| r.codec_type == "hvc1"),
        "the default set advertises HEVC"
    );

    // The H.264-only mode is explicit data, and it advertises nothing for
    // `hvc1`.
    let only = CodecSet::H264_ONLY;
    assert!(!only.hevc);
    assert!(only.h264);
    assert_eq!(only.registrations().len(), 1);
    assert_eq!(only.registration_for(Codec::Hevc), None);
    assert_eq!(
        only.registration_for(Codec::H264),
        Some(&codec::H264_REGISTRATION)
    );

    // Every set expands consistently: the slice length equals the flags, and
    // each codec appears exactly when its flag is set.
    for set in [
        CodecSet::SOURCE_DEFAULT,
        CodecSet::H264_ONLY,
        CodecSet::HEVC_ONLY,
        CodecSet::NONE,
    ] {
        assert_eq!(set.registrations().len(), set.count());
        for codec in [Codec::H264, Codec::Hevc] {
            let listed = set
                .registrations()
                .iter()
                .any(|r| r.codec_type == codec.fourcc_string());
            assert_eq!(listed, set.contains(codec), "{set:?} {codec:?}");
        }
    }
}

#[test]
fn the_generated_plist_advertises_the_configured_set() {
    let plist = codec::BUNDLE.to_plist();
    assert_eq!(
        plist.matches("<key>CMClassImplementations</key>").count(),
        1
    );
    assert_eq!(
        plist.matches("<dict>").count(),
        5,
        "root + two implementations + two matching-info dicts"
    );
    assert_eq!(plist.matches("<key>CMClassID</key>").count(), 2);
    assert!(plist.contains("<string>org.local.macosdevicelab.NVVTDecoder</string>"));
    assert!(plist.contains("<string>NVVTDecoder</string>"));
    assert!(plist.contains("<string>BNDL</string>"));
    assert!(plist.contains("<string>avc1</string>"));
    assert!(plist.contains("<string>hvc1</string>"));
    assert!(plist.contains("<string>org.local.macosdevicelab.videodecoder.hevc.nvdec</string>"));
    assert!(plist.contains("<string>NVIDIA NVDEC HEVC</string>"));
    assert!(plist.contains("<string>NVVT_H264_CreateInstance</string>"));
    assert!(plist.contains("<true />"));
    assert!(plist.contains("<integer>400</integer>"));
    assert!(plist.contains("<string>x86_64</string>"));

    // The H.264-only configuration is exactly the old single-dict plist.
    let only = codec::BUNDLE.to_plist_for(CodecSet::H264_ONLY);
    assert_eq!(only.matches("<key>CMClassID</key>").count(), 1);
    assert_eq!(only.matches("<dict>").count(), 3);
    assert!(!only.contains("hvc1"));
    assert!(!only.to_lowercase().contains("hevc"));
}

#[test]
fn bundle_identity_matches_the_source_plist() {
    assert_eq!(
        codec::BUNDLE.identifier,
        "org.local.macosdevicelab.NVVTDecoder"
    );
    assert_eq!(codec::BUNDLE.executable, "NVVTDecoder");
    assert_eq!(codec::BUNDLE.package_type, "BNDL");
    assert_eq!(codec::BUNDLE.short_version, "0.3.3");
    assert_eq!(codec::BUNDLE.version, "0.3.3");
    assert_eq!(PLUGIN_VERSION, "0.3.3");
    assert_eq!(codec::BUNDLE.info_dictionary_version, "6.0");
    assert_eq!(codec::BUNDLE.development_region, "en");
}

#[test]
fn the_debug_description_is_the_c_string() {
    let object = nvvt::Object::new(
        u32::from_be_bytes(*b"avc1"),
        Box::new(nvvt::mock::MockEngine::new()),
        Box::new(nvvt::StdClock::new()),
    )
    .expect("create");
    assert_eq!(object.debug_description(), "NVDEC H.264/HEVC on RTX 4080");
    assert_eq!(codec::DEBUG_DESCRIPTION, object.debug_description());
}

#[test]
fn the_only_supported_property_is_the_hardware_flag() {
    assert_eq!(
        osstatus::copy_property(PropertyKey::UsingHardwareAcceleratedVideoDecoder),
        Ok(PropertyValue::Boolean(true))
    );
    assert_eq!(
        osstatus::copy_property(PropertyKey::Other),
        Err(osstatus::VALUE_NOT_AVAILABLE)
    );
    assert_eq!(osstatus::VALUE_NOT_AVAILABLE.raw(), -12783);
}
