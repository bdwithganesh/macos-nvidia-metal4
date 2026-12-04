//! Shared test support: the `extern "C"` declarations of every export and a
//! generated name→address table.
//!
//! The declarations are written by hand from `shims/include/*.h` so a caller
//! in `tests/abi_calls.rs` goes through the real C ABI (not through the safe
//! Rust path). `exported_symbols()` references every one of them, which forces
//! the linker to resolve each symbol from the rlib: a declaration that lost
//! its `#[unsafe(no_mangle)]` export fails the link, and an export missing from
//! the inventory table fails `tests/header_agreement.rs`.

#![allow(dead_code)]

use nv_ffi::common::{NvAbi, NvBuf, NvCbuf, NvRange};
use nv_ffi::gsp_control::{
    NvGspControlAuxParams, NvGspControlAuxReply, NvGspControlElement, NvGspControlEnqueue,
    NvGspControlExpected, NvGspControlLinkState, NvGspControlMsgqV2, NvGspControlReply,
};
use nv_ffi::gsp_fw::{
    NvGspFwBootDma, NvGspFwBootUcodeDesc, NvGspFwBooter, NvGspFwFbLayout, NvGspFwFwsec,
    NvGspFwGmcHeader, NvGspFwInstruction, NvGspFwPackage, NvGspFwSequencer, NvGspFwStagingPlan,
    NvGspFwSystemInfo, NvGspFwVbiosFwsec, NvGspFwWprMeta,
};
use nv_ffi::mtl_caps::{
    NvMtlCapsCapabilities, NvMtlCapsFamilies, NvMtlCapsFlags, NvMtlCapsReceipts,
};

#[allow(non_snake_case)]
pub mod ffi {
    use super::*;

    unsafe extern "C" {
        // ----- nv_gsp_fw.h --------------------------------------------------
        pub fn nv_gsp_fw_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_gsp_fw_function_count() -> i32;
        pub fn nv_gsp_fw_package_parse(bytes: NvCbuf, out: *mut NvGspFwPackage) -> i32;
        pub fn nv_gsp_fw_package_component(
            pkg: *const NvGspFwPackage,
            component_type: u32,
            out: *mut NvRange,
        ) -> i32;
        pub fn nv_gsp_fw_booter_parse(bytes: NvCbuf, out: *mut NvGspFwBooter) -> i32;
        pub fn nv_gsp_fw_booter_signature(
            view: *const NvGspFwBooter,
            fuse_version: u32,
            out: *mut NvRange,
        ) -> i32;
        pub fn nv_gsp_fw_fwsec_parse(bytes: NvCbuf, out: *mut NvGspFwFwsec) -> i32;
        pub fn nv_gsp_fw_fwsec_signature(
            view: *const NvGspFwFwsec,
            fuse_version: u32,
            out: *mut NvRange,
        ) -> i32;
        pub fn nv_gsp_fw_vbios_fwsec_parse(rom: NvCbuf, out: *mut NvGspFwVbiosFwsec) -> i32;
        pub fn nv_gsp_fw_sequencer_validate(message: NvCbuf, out: *mut NvGspFwSequencer) -> i32;
        pub fn nv_gsp_fw_sequencer_instruction(
            message: NvCbuf,
            index: u32,
            out: *mut NvGspFwInstruction,
        ) -> i32;
        pub fn nv_gsp_fw_gmc_build_init(
            system: *const NvGspFwSystemInfo,
            registry: NvCbuf,
            record: NvBuf,
            out_message_bytes: *mut u64,
        ) -> i32;
        pub fn nv_gsp_fw_gmc_parse_response(record: NvCbuf, out: *mut NvGspFwGmcHeader) -> i32;
        pub fn nv_gsp_fw_gmc_mmu_notice(packet: NvCbuf, out: *mut NvGspFwGmcHeader) -> i32;
        pub fn nv_gsp_fw_wpr_build_meta(
            fb: *const NvGspFwFbLayout,
            desc: *const NvGspFwBootUcodeDesc,
            boot_image_bytes: u64,
            fw_image_bytes: u64,
            dma: *const NvGspFwBootDma,
            out: *mut NvGspFwWprMeta,
        ) -> i32;
        pub fn nv_gsp_fw_wpr_plan_fb(
            fb_size: u64,
            workspace_valid: i32,
            workspace_offset: u64,
            bootloader_bytes: u64,
            fw_image_bytes: u64,
            out: *mut NvGspFwFbLayout,
        ) -> i32;
        pub fn nv_gsp_fw_wpr_radix_layout(
            image_bytes: u64,
            pages: *mut u64,
            offsets: *mut u64,
            out_table_bytes: *mut u64,
            out_padded_data_bytes: *mut u64,
        ) -> i32;
        pub fn nv_gsp_fw_initargs_build(
            queue_root_bus: u64,
            bindata_radix: u64,
            bindata_bytes: u64,
            state_monitor_bus: u64,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_fw_staging_check(
            ready: i32,
            has_fw: i32,
            fw_bytes: u64,
            has_signature: i32,
            signature_bytes: u64,
            has_boot: i32,
            boot_bytes: u64,
            desc: *const NvGspFwBootUcodeDesc,
            out: *mut NvGspFwStagingPlan,
        ) -> i32;
        pub fn nv_gsp_fw_unload_blob(out: *mut NvCbuf) -> i32;

        // ----- nv_gsp_control.h ---------------------------------------------
        pub fn nv_gsp_control_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_gsp_control_function_count() -> i32;
        pub fn nv_gsp_control_build(
            client: u32,
            object: u32,
            command: u32,
            params: NvCbuf,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_control_decode_reply(
            record: NvCbuf,
            expected: *const NvGspControlExpected,
            out: *mut NvGspControlReply,
        ) -> i32;
        pub fn nv_gsp_control_msgq_write(
            write_ptr: u32,
            rx_head: u32,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_control_msgq_parse(bytes: NvCbuf, out: *mut NvGspControlMsgqV2) -> i32;
        pub fn nv_gsp_control_status_view(
            v2: *const NvGspControlMsgqV2,
            rx_head: u32,
            status_read_ptr: u32,
            out: *mut NvGspControlLinkState,
        ) -> i32;
        pub fn nv_gsp_control_enqueue_plan(
            write: u32,
            tail: u32,
            record_bytes: u64,
            out: *mut NvGspControlEnqueue,
        ) -> i32;
        pub fn nv_gsp_control_queue_plan(
            write: u32,
            tx_tail: u32,
            record_bytes: u64,
            out: *mut NvGspControlEnqueue,
        ) -> i32;
        pub fn nv_gsp_control_queue_write(
            plan: *const NvGspControlEnqueue,
            record: NvCbuf,
            queue: NvBuf,
        ) -> i32;
        pub fn nv_gsp_control_status_entry(slot: u32, out_offset: *mut u64) -> i32;
        pub fn nv_gsp_control_publish_status_read(
            current: u32,
            requested: u32,
            out_current: *mut u32,
            out_requested: *mut u32,
        ) -> i32;
        pub fn nv_gsp_control_record_build_rpc(
            function: u32,
            sequence: u32,
            payload: NvCbuf,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_control_record_build_control(
            sequence: u32,
            control: NvCbuf,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_control_element_parse(bytes: NvCbuf, out: *mut NvGspControlElement) -> i32;
        pub fn nv_gsp_control_registry_build(
            spec: NvCbuf,
            capacity: u32,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_control_registry_nvkv(
            table: NvCbuf,
            capacity: u32,
            out: NvBuf,
            out_written: *mut u64,
        ) -> i32;
        pub fn nv_gsp_control_sequence_next(counter: *mut u32, out_seq: *mut u32) -> i32;
        pub fn nv_gsp_control_init_queue_reset(
            deadline: u64,
            now: u64,
            read: u32,
            write: u32,
            out_state: *mut u32,
        ) -> i32;
        pub fn nv_gsp_control_aux_read(
            display_id: u32,
            address: u32,
            len: u8,
            command: u32,
            out: NvBuf,
            out_written: *mut u64,
            out_params: *mut NvGspControlAuxParams,
        ) -> i32;
        pub fn nv_gsp_control_aux_reply_decode(
            record: NvCbuf,
            out: *mut NvGspControlAuxReply,
        ) -> i32;
        pub fn nv_gsp_control_diagnostic_request(
            function: u32,
            payload: NvCbuf,
            classes: NvCbuf,
        ) -> i32;

        // ----- nv_mtl_caps.h ------------------------------------------------
        pub fn nv_mtl_caps_abi_info(out: *mut NvAbi) -> i32;
        pub fn nv_mtl_caps_function_count() -> i32;
        pub fn nv_mtl_caps_decide(
            device_present: u32,
            flags: *const NvMtlCapsFlags,
            receipts: *const NvMtlCapsReceipts,
            out: *mut NvMtlCapsFamilies,
        ) -> i32;
        pub fn nv_mtl_caps_decide_process(
            device_present: u32,
            flags: *const NvMtlCapsFlags,
            out: *mut NvMtlCapsFamilies,
        ) -> i32;
        pub fn nv_mtl_caps_supports_family(
            set: *const NvMtlCapsFamilies,
            raw_family: u32,
            out_supported: *mut u32,
        ) -> i32;
        pub fn nv_mtl_caps_resolve(
            device_present: u32,
            flags: *const NvMtlCapsFlags,
            receipts: *const NvMtlCapsReceipts,
            native_gsp_615: u32,
            out: *mut NvMtlCapsCapabilities,
        ) -> i32;
        pub fn nv_mtl_caps_working_set(
            has_total: u32,
            vram_total_mb: i64,
            out_bytes: *mut u64,
        ) -> i32;
        pub fn nv_mtl_caps_family_name(raw_family: u32, out: *mut u8, cap: usize) -> i32;
        pub fn nv_mtl_caps_env_flag(value: *const core::ffi::c_char, out_on: *mut u32) -> i32;
        pub fn nv_mtl_caps_feature_profile(
            value: *const core::ffi::c_char,
            out_profile: *mut u32,
        ) -> i32;
        pub fn nv_mtl_caps_receipt_honored(
            is_regular_file: u32,
            owner_uid: u32,
            mode: u32,
            out_honored: *mut u32,
        ) -> i32;
    }
}

macro_rules! sym {
    ($name:ident) => {
        (stringify!($name), ffi::$name as *const () as usize)
    };
}

/// Every export, by the exact symbol name from the headers.
pub fn exported_symbols() -> Vec<(&'static str, usize)> {
    vec![
        sym!(nv_gsp_fw_abi_info),
        sym!(nv_gsp_fw_function_count),
        sym!(nv_gsp_fw_package_parse),
        sym!(nv_gsp_fw_package_component),
        sym!(nv_gsp_fw_booter_parse),
        sym!(nv_gsp_fw_booter_signature),
        sym!(nv_gsp_fw_fwsec_parse),
        sym!(nv_gsp_fw_fwsec_signature),
        sym!(nv_gsp_fw_vbios_fwsec_parse),
        sym!(nv_gsp_fw_sequencer_validate),
        sym!(nv_gsp_fw_sequencer_instruction),
        sym!(nv_gsp_fw_gmc_build_init),
        sym!(nv_gsp_fw_gmc_parse_response),
        sym!(nv_gsp_fw_gmc_mmu_notice),
        sym!(nv_gsp_fw_wpr_build_meta),
        sym!(nv_gsp_fw_wpr_plan_fb),
        sym!(nv_gsp_fw_wpr_radix_layout),
        sym!(nv_gsp_fw_initargs_build),
        sym!(nv_gsp_fw_staging_check),
        sym!(nv_gsp_fw_unload_blob),
        sym!(nv_gsp_control_abi_info),
        sym!(nv_gsp_control_function_count),
        sym!(nv_gsp_control_build),
        sym!(nv_gsp_control_decode_reply),
        sym!(nv_gsp_control_msgq_write),
        sym!(nv_gsp_control_msgq_parse),
        sym!(nv_gsp_control_status_view),
        sym!(nv_gsp_control_enqueue_plan),
        sym!(nv_gsp_control_queue_plan),
        sym!(nv_gsp_control_queue_write),
        sym!(nv_gsp_control_status_entry),
        sym!(nv_gsp_control_publish_status_read),
        sym!(nv_gsp_control_record_build_rpc),
        sym!(nv_gsp_control_record_build_control),
        sym!(nv_gsp_control_element_parse),
        sym!(nv_gsp_control_registry_build),
        sym!(nv_gsp_control_registry_nvkv),
        sym!(nv_gsp_control_sequence_next),
        sym!(nv_gsp_control_init_queue_reset),
        sym!(nv_gsp_control_aux_read),
        sym!(nv_gsp_control_aux_reply_decode),
        sym!(nv_gsp_control_diagnostic_request),
        sym!(nv_mtl_caps_abi_info),
        sym!(nv_mtl_caps_function_count),
        sym!(nv_mtl_caps_decide),
        sym!(nv_mtl_caps_decide_process),
        sym!(nv_mtl_caps_supports_family),
        sym!(nv_mtl_caps_resolve),
        sym!(nv_mtl_caps_working_set),
        sym!(nv_mtl_caps_family_name),
        sym!(nv_mtl_caps_env_flag),
        sym!(nv_mtl_caps_feature_profile),
        sym!(nv_mtl_caps_receipt_honored),
    ]
}

/// `nv_cbuf` over a byte slice.
pub fn cbuf(bytes: &[u8]) -> NvCbuf {
    NvCbuf {
        data: bytes.as_ptr(),
        len: bytes.len(),
    }
}

/// `nv_buf` over a mutable byte slice.
pub fn buf(bytes: &mut [u8]) -> NvBuf {
    NvBuf {
        data: bytes.as_mut_ptr(),
        len: bytes.len(),
    }
}

/// An empty `nv_cbuf` (NULL, 0), the header's "may be empty" form.
pub fn empty_cbuf() -> NvCbuf {
    NvCbuf {
        data: core::ptr::null(),
        len: 0,
    }
}

/// Writes a little-endian u32.
pub fn put32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

/// Writes a little-endian u16.
pub fn put16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

/// Writes a little-endian u64.
pub fn put64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}
