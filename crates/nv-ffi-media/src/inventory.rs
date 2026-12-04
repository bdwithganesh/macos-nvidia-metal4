//! Machine-readable inventory of the three media headers.
//!
//! `tests/header_agreement.rs` scans `shims/include/` for `NV_API`
//! declarations and compares that set, name for name, with this list. That
//! test also compares the list with the generated symbol-address table in
//! `tests/support`, so a declaration that lost its export fails and an extra
//! undocumented export fails too.
//!
//! Statuses:
//!
//! * [`EntryStatus::Implemented`] — exported and exactly the declared call.
//! * [`EntryStatus::ImplementedWithCaveat`] — exported, but the header comment
//!   (or the crate API) left an interpretation the note records.
//! * [`EntryStatus::Missing`] — declared but not exported; the note says why.
//!
//! A `*_function_count()` returns the number of declarations in its header,
//! exactly as the header comment says; it is not derived from this ledger.

/// Header file an entry belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Header {
    /// `shims/include/nv_gsp_display.h`.
    GspDisplay,
    /// `shims/include/nv_gsp_video.h`.
    GspVideo,
    /// `shims/include/nv_mtl_air.h`.
    MtlAir,
}

impl Header {
    /// File name as it appears in `shims/include/`.
    pub const fn file(self) -> &'static str {
        match self {
            Self::GspDisplay => "nv_gsp_display.h",
            Self::GspVideo => "nv_gsp_video.h",
            Self::MtlAir => "nv_mtl_air.h",
        }
    }
}

/// Whether the declaration has an exported implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryStatus {
    /// Exported and implemented exactly as declared.
    Implemented,
    /// Exported, but the header declaration/comment is ambiguous and the
    /// wrapper had to choose an interpretation. The note says which.
    ImplementedWithCaveat,
    /// Declared but not exported. The note says why and what would unblock it.
    Missing,
}

/// One `NV_API` declaration.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Exported symbol name (`nv_*`).
    pub name: &'static str,
    /// Header it is declared in.
    pub header: Header,
    /// Implementation status.
    pub status: EntryStatus,
    /// Caveat or missing reason; empty for a plain implementation.
    pub note: &'static str,
}

const fn done(name: &'static str, header: Header) -> Entry {
    Entry {
        name,
        header,
        status: EntryStatus::Implemented,
        note: "",
    }
}

const fn caveat(name: &'static str, header: Header, note: &'static str) -> Entry {
    Entry {
        name,
        header,
        status: EntryStatus::ImplementedWithCaveat,
        note,
    }
}

/// Every declaration from the three headers, in header order.
pub const INVENTORY: &[Entry] = &[
    // ----- nv_gsp_display.h (32) -------------------------------------------
    done("nv_gsp_display_abi_info", Header::GspDisplay),
    done("nv_gsp_display_function_count", Header::GspDisplay),
    done("nv_gsp_display_edid_parse", Header::GspDisplay),
    done("nv_gsp_display_edid_timing", Header::GspDisplay),
    done("nv_gsp_display_edid_refresh", Header::GspDisplay),
    caveat(
        "nv_gsp_display_edid_dtd",
        Header::GspDisplay,
        "the header comments `source` as 0 detailed / 1 standard / 2 established / \
         3 cta / 4 range, while edid::Source (and the `source` field this API writes) \
         is 0 base-dtd / 1 standard / 2 cta-dtd / 3 cta-vic / 4 established. The \
         wrapper accepts the crate numbering, which is the only numbering the \
         returned `nv_gsp_display_timing.source` can carry.",
    ),
    done("nv_gsp_display_edid_vic", Header::GspDisplay),
    done("nv_gsp_display_edid_have", Header::GspDisplay),
    done("nv_gsp_display_mode_validate", Header::GspDisplay),
    done("nv_gsp_display_mode_from_edid", Header::GspDisplay),
    done("nv_gsp_display_mode_vpll", Header::GspDisplay),
    done("nv_gsp_display_surface_valid", Header::GspDisplay),
    done("nv_gsp_display_surface_fits", Header::GspDisplay),
    done("nv_gsp_display_gamma_identity", Header::GspDisplay),
    done("nv_gsp_display_gamma_from_planes", Header::GspDisplay),
    caveat(
        "nv_gsp_display_gamma_bytes",
        Header::GspDisplay,
        "GammaLut::write_bytes_le serialises the LUT the crate itself built; it has \
         no constructor from caller words. The wrapper performs the identical \
         little-endian dword copy over the caller's `words` (verified on the \
         identity LUT against write_bytes_le in tests).",
    ),
    done("nv_gsp_display_gamma_surface", Header::GspDisplay),
    done("nv_gsp_display_cursor_pack", Header::GspDisplay),
    done("nv_gsp_display_cursor_control", Header::GspDisplay),
    done("nv_gsp_display_cursor_move", Header::GspDisplay),
    caveat(
        "nv_gsp_display_dp_lanes",
        Header::GspDisplay,
        "`out_lane0`/`out_lane1` are not specified byte-for-byte. The wrapper \
         reports the decoded lane-0/lane-1 status of the first DPCD byte packed as \
         bit0 clock-recovery, bit1 channel-equalisation, bit2 symbol-lock (the \
         reserved nibble bit is dropped by LaneStatus::from_nibble). The second \
         byte is used for `lanes_trained` only.",
    ),
    done("nv_gsp_display_dp_edid_plan", Header::GspDisplay),
    done("nv_gsp_display_aux_dpcd_read", Header::GspDisplay),
    done("nv_gsp_display_aux_dpcd_write", Header::GspDisplay),
    done("nv_gsp_display_aux_edid_offset", Header::GspDisplay),
    done("nv_gsp_display_aux_edid_read", Header::GspDisplay),
    caveat(
        "nv_gsp_display_aux_set_data",
        Header::GspDisplay,
        "the C image is the decoded 56-byte view (display_id/command/address/size/\
         data[16]), not the crate's private 48-byte AuxParams block. The wrapper \
         copies into `data` with the same 16-byte bound as AuxParams::set_data and \
         leaves `size` untouched; reconstructing AuxParams would drop `size`.",
    ),
    done("nv_gsp_display_mode_method", Header::GspDisplay),
    done("nv_gsp_display_stream", Header::GspDisplay),
    done("nv_gsp_display_imp", Header::GspDisplay),
    done("nv_gsp_display_ramht_hash", Header::GspDisplay),
    done("nv_gsp_display_ramht_ctxdma", Header::GspDisplay),
    // ----- nv_gsp_video.h (30) ---------------------------------------------
    done("nv_gsp_video_abi_info", Header::GspVideo),
    done("nv_gsp_video_function_count", Header::GspVideo),
    caveat(
        "nv_gsp_video_error_code",
        Header::GspVideo,
        "the direction is nv_status -> parser code because the forward direction \
         is many-to-one. NV_ERR_BAD_ARGUMENT/TRUNCATED/RANGE/STATE map to the \
         parser's -1, UNSUPPORTED to -2, NO_SPACE to -5, NO_MEMORY to -4 (no \
         surface); anything else is returned unchanged. The table is asserted in \
         tests/video_calls.rs.",
    ),
    done("nv_gsp_video_h264_create", Header::GspVideo),
    done("nv_gsp_video_h264_destroy", Header::GspVideo),
    done("nv_gsp_video_h264_param_nal", Header::GspVideo),
    done("nv_gsp_video_h264_set_addrs", Header::GspVideo),
    caveat(
        "nv_gsp_video_h264_push_frame",
        Header::GspVideo,
        "`fence` is an output only. The wrapper encodes pictures+1 exactly as the \
         C oracle harness does (Dpb::pictures is the SET_PICTURE_INDEX the stream \
         carries). Each slice's leading 00 00 01 / 00 00 00 01 is tolerated; the \
         Nal handed to the parser starts at the NAL header byte.",
    ),
    done("nv_gsp_video_h264_end", Header::GspVideo),
    done("nv_gsp_video_h264_depth", Header::GspVideo),
    done("nv_gsp_video_hevc_create", Header::GspVideo),
    done("nv_gsp_video_hevc_destroy", Header::GspVideo),
    done("nv_gsp_video_hevc_param_nal", Header::GspVideo),
    caveat(
        "nv_gsp_video_hevc_set_addrs",
        Header::GspVideo,
        "nv_gsp_video_addrs has the H.264 member names; nvdec_hevc_addrs has \
         filter_va/misc_va instead of mbhist_va/history_va. The wrapper maps \
         positionally: mbhist_va -> filter_va, history_va -> misc_va. A v2 \
         header should add a dedicated HEVC address struct.",
    ),
    caveat(
        "nv_gsp_video_hevc_push_frame",
        Header::GspVideo,
        "`fence` is an output only. The wrapper encodes pictures+1 exactly as the \
         C harness does; the crate keeps `pictures` at 0 for HEVC (matching the \
         oracles), so the value is 1. A leading start code is tolerated.",
    ),
    done("nv_gsp_video_hevc_end", Header::GspVideo),
    done("nv_gsp_video_hevc_depth", Header::GspVideo),
    done("nv_gsp_video_engine_descriptor", Header::GspVideo),
    done("nv_gsp_video_channel_params", Header::GspVideo),
    done("nv_gsp_video_falcon_promote", Header::GspVideo),
    done("nv_gsp_video_object_params", Header::GspVideo),
    done("nv_gsp_video_find_runlist", Header::GspVideo),
    done("nv_gsp_video_chram_entry", Header::GspVideo),
    done("nv_gsp_video_runlist_token", Header::GspVideo),
    Entry {
        name: "nv_gsp_video_sem_release",
        header: Header::GspVideo,
        status: EntryStatus::Missing,
        note: "build_video_sem_release needs subchannel and object class (they are \
               encoded in the SET_OBJECT word and its value); the declaration has \
               only sem_va and value. Guessing 4/0xc9b0 would be an invented \
               channel binding. Unblock with an additive v2 taking `subch` and \
               `obj_class` (docs/PORT-nv-ffi-media.md section 4).",
    },
    done("nv_gsp_video_encoder_create", Header::GspVideo),
    done("nv_gsp_video_encoder_destroy", Header::GspVideo),
    done("nv_gsp_video_encoder_configure", Header::GspVideo),
    done("nv_gsp_video_encoder_push", Header::GspVideo),
    done("nv_gsp_video_encoder_result", Header::GspVideo),
    // ----- nv_mtl_air.h (10) -----------------------------------------------
    done("nv_mtl_air_abi_info", Header::MtlAir),
    done("nv_mtl_air_function_count", Header::MtlAir),
    done("nv_mtl_air_is_bitcode", Header::MtlAir),
    done("nv_mtl_air_unwrap_bitcode", Header::MtlAir),
    done("nv_mtl_air_cacheable", Header::MtlAir),
    done("nv_mtl_air_metallib_create", Header::MtlAir),
    done("nv_mtl_air_metallib_destroy", Header::MtlAir),
    done("nv_mtl_air_metallib_count", Header::MtlAir),
    done("nv_mtl_air_metallib_function", Header::MtlAir),
    done("nv_mtl_air_find_linked", Header::MtlAir),
];

/// Declarations in `nv_gsp_display.h` (the value `nv_gsp_display_function_count` returns).
pub const GSP_DISPLAY_DECLARED: usize = 32;
/// Declarations in `nv_gsp_video.h`.
pub const GSP_VIDEO_DECLARED: usize = 30;
/// Declarations in `nv_mtl_air.h`.
pub const MTL_AIR_DECLARED: usize = 10;
/// Declarations across the three headers.
pub const DECLARED_TOTAL: usize = GSP_DISPLAY_DECLARED + GSP_VIDEO_DECLARED + MTL_AIR_DECLARED;

/// The declarations that have no export, with the reason recorded in
/// [`INVENTORY`].
pub const MISSING: &[&str] = &["nv_gsp_video_sem_release"];

/// Exported symbols (implemented plus caveats).
pub const EXPORTED_TOTAL: usize = DECLARED_TOTAL - MISSING.len();

/// Exported symbols whose behaviour carries a documented caveat.
pub const CAVEAT_TOTAL: usize = 8;

/// Iterates the entries of one header.
pub fn for_header(header: Header) -> impl Iterator<Item = &'static Entry> {
    INVENTORY.iter().filter(move |entry| entry.header == header)
}
