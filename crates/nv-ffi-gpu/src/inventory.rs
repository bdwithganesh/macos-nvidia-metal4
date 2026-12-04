//! Machine-readable inventory of the two GPU headers.
//!
//! `tests/header_agreement.rs` scans `shims/include/nv_accel.h` and
//! `nv_display.h` for `NV_API` declarations and compares that set, name for
//! name, with this list; `tests/support/mod.rs` holds the C declarations and a
//! symbol table, so an export that lost `#[unsafe(no_mangle)]` fails to link.
//!
//! All 74 declarations are implemented. The entries marked
//! [`EntryStatus::ImplementedWithCaveat`] are exported exactly as declared but
//! one value shape or input field is absent from the v1 header; the note says
//! what the wrapper does and what a shim must know.

/// Header an entry belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Header {
    /// `shims/include/nv_accel.h`.
    Accel,
    /// `shims/include/nv_display.h`.
    Display,
}

impl Header {
    /// File name as it appears in `shims/include/`.
    pub const fn file(self) -> &'static str {
        match self {
            Self::Accel => "nv_accel.h",
            Self::Display => "nv_display.h",
        }
    }
}

/// Whether the declaration has an exported implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryStatus {
    /// Exported and implemented exactly as declared.
    Implemented,
    /// Exported, but a v1 struct cannot express one of the values and the
    /// wrapper documents a convention.
    ImplementedWithCaveat,
    /// Declared but not exported; the note says why.
    Missing,
}

/// One `NV_API` declaration.
#[derive(Clone, Copy, Debug)]
pub struct Entry {
    /// Exported symbol name.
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

/// Every declaration from the two headers, in header order.
pub const INVENTORY: &[Entry] = &[
    // ----- nv_accel.h (42) --------------------------------------------------
    done("nv_accel_abi_info", Header::Accel),
    done("nv_accel_function_count", Header::Accel),
    caveat(
        "nv_accel_start",
        Header::Accel,
        "nv_accel_property has no dictionary kind; start()'s DictBools \
         (IOAccelDisplayPipeCapabilities) is published with the additive kind 5 \
         (key\\0value member pairs). The port->start return code is mapped \
         0->Ok, 8->NoStampMemory, everything else->FamilyStartFailed because the \
         header states no per-code meaning.",
    ),
    done("nv_accel_launch_create", Header::Accel),
    done("nv_accel_launch_destroy", Header::Accel),
    done("nv_accel_launch_step", Header::Accel),
    done("nv_accel_launch_on_go", Header::Accel),
    caveat(
        "nv_accel_launch_failure",
        Header::Accel,
        "*out_failure is 0xffffffff when there is no failure; 0 is the code for \
         the Disabled failure, so it cannot double as 'none'.",
    ),
    done("nv_accel_crash_create", Header::Accel),
    done("nv_accel_crash_destroy", Header::Accel),
    done("nv_accel_crash_boot", Header::Accel),
    done("nv_accel_crash_arm", Header::Accel),
    done("nv_accel_crash_disarm", Header::Accel),
    done("nv_accel_crash_armed", Header::Accel),
    caveat(
        "nv_accel_agdc_size",
        Header::Accel,
        "also answers 0x3 -> 4 and 0x2001 -> 0, which the header comment omits; \
         unknown attributes return NV_ERR_UNSUPPORTED.",
    ),
    done("nv_accel_agdc_vendor_info", Header::Accel),
    done("nv_accel_agdc_gpu_capability", Header::Accel),
    done("nv_accel_agdc_flag_word", Header::Accel),
    done("nv_accel_agdc_framebuffers", Header::Accel),
    caveat(
        "nv_accel_agdc_fb_flag",
        Header::Accel,
        "the reply buffer is not zeroed (preserved source quirk); the caller \
         must initialise it. A count above 2 is rejected before the crate's \
         1u64 << n shift.",
    ),
    caveat(
        "nv_accel_agdc_711",
        Header::Accel,
        "there is no request input, so the wrapper does not reproduce \
         query_711's request echo; the shim can pre-fill out. A non-empty \
         override replaces bytes 8.. and must fit 0x1964 bytes.",
    ),
    caveat(
        "nv_accel_prop_lookup",
        Header::Accel,
        "the type/disposition numbers are not in the header: they are the crate \
         enum declaration order (Bool..Opaque = 0..7; Published/Consumed/Deferred \
         = 0..2).",
    ),
    caveat(
        "nv_accel_publish_start",
        Header::Accel,
        "same dictionary encoding as nv_accel_start. A table with no publish \
         callback is refused with NV_ERR_BAD_ARGUMENT, because the function \
         exists only to publish.",
    ),
    done("nv_accel_queue_create", Header::Accel),
    done("nv_accel_queue_destroy", Header::Accel),
    done("nv_accel_queue_submit", Header::Accel),
    done("nv_accel_queue_take", Header::Accel),
    done("nv_accel_queue_pending", Header::Accel),
    done("nv_accel_presenter_create", Header::Accel),
    done("nv_accel_presenter_destroy", Header::Accel),
    caveat(
        "nv_accel_presenter_note",
        Header::Accel,
        "kind 1 advances Presenter::note_presented (copies/stats); the \
         FlipQueue async counter and the CE policy have no kind here, so \
         async_flips/ce_flips/ce_fails only move if a future ABI adds a \
         trigger. The gamma kind keeps the exact gamma_result as the \
         -gamma-last diagnostic in addition to classifying it; unknown kinds \
         are refused.",
    ),
    done("nv_accel_presenter_pending", Header::Accel),
    caveat(
        "nv_accel_presenter_report",
        Header::Accel,
        "the crate's vblank counters are u64 and the header's are u32; they \
         saturate at 0xffffffff. copy_ns, vblank_waits/vblank_timeouts and \
         ce_flips/ce_fails have no setter in this ABI and stay 0: the C++ \
         updates them around calls the header does not expose. The presenter's \
         embedded FlipQueue also has no submit entry point in this ABI; use \
         nv_accel_queue_* for the queue.",
    ),
    done("nv_accel_presenter_rings", Header::Accel),
    done("nv_accel_presenter_publish", Header::Accel),
    done("nv_accel_stamp_create", Header::Accel),
    done("nv_accel_stamp_destroy", Header::Accel),
    caveat(
        "nv_accel_stamp_begin",
        Header::Accel,
        "an index outside 0..2 returns NV_ERR_BAD_ARGUMENT instead of the \
         crate's silent no-op.",
    ),
    caveat(
        "nv_accel_stamp_record",
        Header::Accel,
        "an index outside 0..2 returns NV_ERR_BAD_ARGUMENT instead of the \
         crate's silent no-op.",
    ),
    done("nv_accel_stamp_observe", Header::Accel),
    done("nv_accel_stamp_retire", Header::Accel),
    caveat(
        "nv_accel_stamp_watchdog",
        Header::Accel,
        "values[] is the forced floor only for kind 2; it is zero for\
         kind 0/1. base[] is updated in every case.",
    ),
    // ----- nv_display.h (32) -----------------------------------------------
    done("nv_display_abi_info", Header::Display),
    done("nv_display_function_count", Header::Display),
    done("nv_display_edid_parse", Header::Display),
    caveat(
        "nv_display_head_create",
        Header::Display,
        "a parse failure yields an empty Info instead of failing the create \
         (NVDisplay keeps the previous/empty table); nv_display_edid_parse is \
         the call that reports the error. The header has no fRefresh, \
         fRefreshOverride or fDefaultMode input, so 60 Hz/no-override are used \
         and the default mode is derived from the EDID. A boot raster above \
         8192 in either dimension is refused (the scaled-table arithmetic is \
         u32).",
    ),
    done("nv_display_head_destroy", Header::Display),
    caveat(
        "nv_display_head_replace_edid",
        Header::Display,
        "a parse failure keeps the current table and returns the parser error; \
         no partial EDID is installed.",
    ),
    done("nv_display_head_mode_count", Header::Display),
    done("nv_display_head_fill_modes", Header::Display),
    caveat(
        "nv_display_head_mode_info",
        Header::Display,
        "flags.default is derived from the EDID default because the ABI has no \
         fDefaultMode input; an NVRAM override passed to nv_display_head_default \
         is not reflected in the flag.",
    ),
    done("nv_display_head_timing_info", Header::Display),
    done("nv_display_head_pixel_info", Header::Display),
    done("nv_display_head_default", Header::Display),
    done("nv_display_head_set_mode", Header::Display),
    caveat(
        "nv_display_head_validate_timing",
        Header::Display,
        "nv_display_os_timing has one active-size pair and a reserved flags \
         word: h_active/v_active are read as the requested scan-out size, the \
         boot raster supplies OsTiming.h_active/v_active, and flags must be 0.",
    ),
    caveat(
        "nv_display_head_add_scaled",
        Header::Display,
        "same timing interpretation as nv_display_head_validate_timing. A \
         refused timing returns NV_ERR_UNSUPPORTED rather than a silent no-op.",
    ),
    done("nv_display_head_scaled_needed", Header::Display),
    caveat(
        "nv_display_probe_decide",
        Header::Display,
        "the facts have no GOP console base or depth: bar1.start and 32 bpp are \
         used. native615_valid == 0 passes no native615 facts. The native615 \
         byte count is row_bytes * height (0 on overflow).",
    ),
    done("nv_display_probe_scores", Header::Display),
    done("nv_display_refresh_override", Header::Display),
    done("nv_display_gamma_os", Header::Display),
    done("nv_display_gamma_identity", Header::Display),
    caveat(
        "nv_display_gamma_program",
        Header::Display,
        "the status struct is written even when programming fails; because \
         this ABI keeps no GammaStats between calls, a failed call reports \
         verified=0/mismatch=0 rather than the previous success. A null \
         read_lut or write_lut is refused before any call.",
    ),
    done("nv_display_hotplug_create", Header::Display),
    done("nv_display_hotplug_destroy", Header::Display),
    caveat(
        "nv_display_hotplug_step",
        Header::Display,
        "the sample has no display id (a non-zero substitute id is used) and no \
         transport-error case (the caller must skip the call on a failed AUX \
         read). present == 0 is NoDevice; the wrapper remembers the 20 ms retry \
         so the next call uses poll_after_retry. edid_read_ok/edid_blocks feed \
         on_edid_result.",
    ),
    caveat(
        "nv_display_cursor_create",
        Header::Display,
        "the header has no opt-in/GSP gate fields: opt_in is true and gsp_gate \
         is true only when cursor_probe is non-null. The table is copied into \
         the handle, so it need not outlive the create call (ctx still must).",
    ),
    done("nv_display_cursor_destroy", Header::Display),
    done("nv_display_cursor_probe", Header::Display),
    caveat(
        "nv_display_cursor_image",
        Header::Display,
        "the callback's out_submit is not used by the policy (the C++ branches \
         on the call result and coreException); out_exception maps to \
         CursorSubmit::exception. converted == 0 means no submit. The policy \
         never calls the image callback: the shim performs nvgsp-cursor-image \
         and passes its result, exactly as the header describes.",
    ),
    done("nv_display_cursor_state", Header::Display),
    done("nv_display_surface_fits", Header::Display),
    done("nv_display_surface_bytes", Header::Display),
];

/// Declarations in `nv_accel.h`.
pub const ACCEL_DECLARED: usize = 42;
/// Declarations in `nv_display.h`.
pub const DISPLAY_DECLARED: usize = 32;
/// Declarations across both headers.
pub const DECLARED_TOTAL: usize = ACCEL_DECLARED + DISPLAY_DECLARED;
/// Exported symbols (all of them, this pass).
pub const EXPORTED_TOTAL: usize = DECLARED_TOTAL;
/// Declarations with no export.
pub const MISSING: &[&str] = &[];
/// Exported symbols whose behaviour carries a documented header caveat.
pub const CAVEAT_TOTAL: usize = 22;

/// Iterates the entries of one header.
pub fn for_header(header: Header) -> impl Iterator<Item = &'static Entry> {
    INVENTORY.iter().filter(move |entry| entry.header == header)
}
