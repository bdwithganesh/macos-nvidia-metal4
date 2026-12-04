//! Machine-readable inventory of the three headers wired in this pass.
//!
//! The integration test `tests/header_agreement.rs` scans `shims/include/` for
//! `NV_API` declarations and compares that set, name for name, with this list.
//! `tests/abi_calls.rs` holds a generated table of exported symbol addresses
//! and compares it with the entries marked [`EntryStatus::Implemented`] or
//! [`EntryStatus::ImplementedWithCaveat`]. A missing export is therefore a
//! test failure unless it is explicitly listed here as [`EntryStatus::Missing`]
//! with a note.
//!
//! This is deliberately *not* a `function_count` table: `nv_*_function_count`
//! reports the number of declarations the header contains, exactly as its
//! comment says. The export ledger is this module plus the tests.

/// Header file an entry belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Header {
    /// `shims/include/nv_gsp_fw.h`.
    GspFw,
    /// `shims/include/nv_gsp_control.h`.
    GspControl,
    /// `shims/include/nv_mtl_caps.h`.
    MtlCaps,
}

impl Header {
    /// File name as it appears in `shims/include/`.
    pub const fn file(self) -> &'static str {
        match self {
            Self::GspFw => "nv_gsp_fw.h",
            Self::GspControl => "nv_gsp_control.h",
            Self::MtlCaps => "nv_mtl_caps.h",
        }
    }
}

/// Whether the declaration has an exported implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryStatus {
    /// Exported and implemented exactly as declared.
    Implemented,
    /// Exported, but the header declaration is ambiguous or misnamed and the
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
    // ----- nv_gsp_fw.h (21) -------------------------------------------------
    done("nv_gsp_fw_abi_info", Header::GspFw),
    done("nv_gsp_fw_function_count", Header::GspFw),
    done("nv_gsp_fw_package_parse", Header::GspFw),
    done("nv_gsp_fw_package_component", Header::GspFw),
    done("nv_gsp_fw_booter_parse", Header::GspFw),
    done("nv_gsp_fw_booter_signature", Header::GspFw),
    done("nv_gsp_fw_fwsec_parse", Header::GspFw),
    done("nv_gsp_fw_fwsec_signature", Header::GspFw),
    Entry {
        name: "nv_gsp_fw_fwsec_patch_frts",
        header: Header::GspFw,
        status: EntryStatus::Missing,
        note: "needs the bytes behind view->image, but the declaration passes only \
               nv_range values relative to the buffer given to nv_gsp_fw_fwsec_parse. \
               Unblock with an additive v2 symbol taking `nv_cbuf image` \
               (docs/PORT-nv-ffi.md section 3).",
    },
    done("nv_gsp_fw_vbios_fwsec_parse", Header::GspFw),
    done("nv_gsp_fw_sequencer_validate", Header::GspFw),
    done("nv_gsp_fw_sequencer_instruction", Header::GspFw),
    done("nv_gsp_fw_gmc_build_init", Header::GspFw),
    done("nv_gsp_fw_gmc_parse_response", Header::GspFw),
    done("nv_gsp_fw_gmc_mmu_notice", Header::GspFw),
    done("nv_gsp_fw_wpr_build_meta", Header::GspFw),
    done("nv_gsp_fw_wpr_plan_fb", Header::GspFw),
    done("nv_gsp_fw_wpr_radix_layout", Header::GspFw),
    done("nv_gsp_fw_initargs_build", Header::GspFw),
    done("nv_gsp_fw_staging_check", Header::GspFw),
    done("nv_gsp_fw_unload_blob", Header::GspFw),
    // ----- nv_gsp_control.h (22) -------------------------------------------
    done("nv_gsp_control_abi_info", Header::GspControl),
    done("nv_gsp_control_function_count", Header::GspControl),
    done("nv_gsp_control_build", Header::GspControl),
    done("nv_gsp_control_decode_reply", Header::GspControl),
    caveat(
        "nv_gsp_control_msgq_write",
        Header::GspControl,
        "the v2 wire header (MsgqV2Header) has no write_ptr/rx_head fields. \
         The wrapper writes the production header and requires both pointer \
         arguments to be zero; non-zero values return NV_ERR_BAD_ARGUMENT \
         instead of being silently dropped.",
    ),
    caveat(
        "nv_gsp_control_msgq_parse",
        Header::GspControl,
        "the v2 wire header has no producer/consumer pointers, so write_ptr and \
         rx_head are reported as 0; use nv_gsp_control_status_view with the \
         absolute indices for the compatibility view.",
    ),
    done("nv_gsp_control_status_view", Header::GspControl),
    done("nv_gsp_control_enqueue_plan", Header::GspControl),
    done("nv_gsp_control_queue_plan", Header::GspControl),
    done("nv_gsp_control_queue_write", Header::GspControl),
    done("nv_gsp_control_status_entry", Header::GspControl),
    done("nv_gsp_control_publish_status_read", Header::GspControl),
    done("nv_gsp_control_record_build_rpc", Header::GspControl),
    done("nv_gsp_control_record_build_control", Header::GspControl),
    caveat(
        "nv_gsp_control_element_parse",
        Header::GspControl,
        "nv_gsp_control_element names its six words owner/type/size/flags/status/\
         reserved, while NVGspInitAbi.hpp:73-80 (and the crate) name them \
         mctp_magic/mctp_payload_size/mctp_header/nvdm_header/\
         nvdm_payload_size/reserved. Same 24-byte layout, so the words are \
         copied positionally; the shim must read the mctp_* meaning.",
    ),
    done("nv_gsp_control_registry_build", Header::GspControl),
    done("nv_gsp_control_registry_nvkv", Header::GspControl),
    done("nv_gsp_control_sequence_next", Header::GspControl),
    done("nv_gsp_control_init_queue_reset", Header::GspControl),
    done("nv_gsp_control_aux_read", Header::GspControl),
    done("nv_gsp_control_aux_reply_decode", Header::GspControl),
    done("nv_gsp_control_diagnostic_request", Header::GspControl),
    // ----- nv_mtl_caps.h (11) ----------------------------------------------
    done("nv_mtl_caps_abi_info", Header::MtlCaps),
    done("nv_mtl_caps_function_count", Header::MtlCaps),
    done("nv_mtl_caps_decide", Header::MtlCaps),
    done("nv_mtl_caps_decide_process", Header::MtlCaps),
    done("nv_mtl_caps_supports_family", Header::MtlCaps),
    done("nv_mtl_caps_resolve", Header::MtlCaps),
    done("nv_mtl_caps_working_set", Header::MtlCaps),
    done("nv_mtl_caps_family_name", Header::MtlCaps),
    done("nv_mtl_caps_env_flag", Header::MtlCaps),
    done("nv_mtl_caps_feature_profile", Header::MtlCaps),
    done("nv_mtl_caps_receipt_honored", Header::MtlCaps),
];

/// Declarations in `nv_gsp_fw.h` (the value `nv_gsp_fw_function_count` returns).
pub const GSP_FW_DECLARED: usize = 21;
/// Declarations in `nv_gsp_control.h`.
pub const GSP_CONTROL_DECLARED: usize = 22;
/// Declarations in `nv_mtl_caps.h`.
pub const MTL_CAPS_DECLARED: usize = 11;
/// Declarations across the three headers.
pub const DECLARED_TOTAL: usize = GSP_FW_DECLARED + GSP_CONTROL_DECLARED + MTL_CAPS_DECLARED;
/// Exported symbols (implemented plus caveats).
pub const EXPORTED_TOTAL: usize = DECLARED_TOTAL - MISSING.len();
/// Exported symbols whose behaviour carries a documented header caveat.
pub const CAVEAT_TOTAL: usize = 3;

/// The declarations that have no export, with the reason recorded in
/// [`INVENTORY`].
pub const MISSING: &[&str] = &["nv_gsp_fw_fwsec_patch_frts"];

/// Iterates the entries of one header.
pub fn for_header(header: Header) -> impl Iterator<Item = &'static Entry> {
    INVENTORY.iter().filter(move |entry| entry.header == header)
}
