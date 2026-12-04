//! GSP-RM arguments builder and the `NVGspInitAbi.hpp` struct sizes.

use core::mem::{offset_of, size_of};

use nvgsp_fw::initargs::{
    GSP_ARGUMENTS_BYTES, GSP_ARGUMENTS_FLAG_STACK_IN_DMEM, GSP_ARGUMENTS_MAGIC,
    GSP_ELEMENT_HDR_SIZE, GSP_LOG_COUNT, GSP_LOGS, GSP_QUEUE_BYTES, GSP_QUEUE_PAGE_TABLE_BYTES,
    GSP_QUEUE_PAGES, GSP_RM_STATE_MONITOR_BYTES, GSP_SHARED_BYTES, GspArgumentsCached, GspLogSpec,
    GspStatusRecordSummary, LibosMemoryRegionInitArgument, MSGQ_ENTRY_OFF, MSGQ_MSG_COUNT,
    MSGQ_MSG_SIZE, MSGQ_VERSION_MAJOR, MSGQ_VERSION_MINOR, MessageQueueInitArguments, MsgqTxHeader,
    MsgqTxHeaderV2, NVDM_HEADER, PackedRegistryTable, RpcMessageHeader, build_gsp_arguments,
    init_arg_id,
};

#[test]
fn constants_match_the_cpp() {
    assert_eq!(GSP_QUEUE_BYTES, 0x40000);
    assert_eq!(GSP_QUEUE_PAGE_TABLE_BYTES, 0x1000);
    assert_eq!(GSP_QUEUE_PAGES, 129);
    assert_eq!(GSP_SHARED_BYTES, 0x1000 + 2 * 0x40000);
    assert_eq!(MSGQ_VERSION_MAJOR, 2);
    assert_eq!(MSGQ_VERSION_MINOR, 0);
    assert_eq!(MSGQ_MSG_SIZE, 4096);
    assert_eq!(MSGQ_ENTRY_OFF, 4096);
    assert_eq!(MSGQ_MSG_COUNT, 63);
    assert_eq!(GSP_ELEMENT_HDR_SIZE, 24);
    assert_eq!(NVDM_HEADER, 0x2510_de7e);
    assert_eq!(GSP_ARGUMENTS_MAGIC, 0x2050_5347);
    assert_eq!(GSP_ARGUMENTS_MAGIC.to_le_bytes(), *b"GSP ");
    assert_eq!(GSP_ARGUMENTS_FLAG_STACK_IN_DMEM, 0x02);
    assert_eq!(GSP_RM_STATE_MONITOR_BYTES, 4096);
}

#[test]
fn struct_sizes_and_offsets_match_the_static_asserts() {
    assert_eq!(size_of::<MessageQueueInitArguments>(), 64);
    assert_eq!(size_of::<GspArgumentsCached>(), GSP_ARGUMENTS_BYTES);
    assert_eq!(size_of::<GspArgumentsCached>(), 184);
    assert_eq!(offset_of!(GspArgumentsCached, message_queue), 16);
    assert_eq!(offset_of!(GspArgumentsCached, sr), 80);
    assert_eq!(offset_of!(GspArgumentsCached, gpu_instance), 100);
    assert_eq!(offset_of!(GspArgumentsCached, profiler_args), 104);
    assert_eq!(
        offset_of!(GspArgumentsCached, rm_state_monitor_buffer_args),
        136
    );
    assert_eq!(offset_of!(GspArgumentsCached, bindata_args), 152);
    assert_eq!(offset_of!(GspArgumentsCached, vbios_override_args), 168);
    assert_eq!(size_of::<LibosMemoryRegionInitArgument>(), 32);
    assert_eq!(size_of::<MsgqTxHeaderV2>(), 32);
    assert_eq!(size_of::<MsgqTxHeader>(), 32);
    assert_eq!(size_of::<RpcMessageHeader>(), 32);
    assert_eq!(size_of::<PackedRegistryTable>(), 8);
    assert_eq!(size_of::<GspStatusRecordSummary>(), 44);
}

#[test]
fn log_table_keeps_loginit_first() {
    assert_eq!(GSP_LOG_COUNT, 8);
    assert_eq!(GSP_LOGS[0].id, "LOGINIT");
    assert_eq!(GSP_LOGS[0].bytes, 0x10000);
    assert_eq!(GSP_LOGS[5].id, "LOGDBG");
    assert_eq!(GSP_LOGS[6].id, "LOGROOT");
    assert_eq!(GSP_LOGS[6].bytes, 0x1000);
    assert_eq!(GSP_LOGS[7].id, "LOGRMON");
    assert_eq!(GSP_LOGS[7].bytes, 0x1000);
    let ids: Vec<GspLogSpec> = GSP_LOGS.to_vec();
    assert_eq!(ids.len(), 8);
}

#[test]
fn build_arguments_sets_the_exact_values() {
    let args = build_gsp_arguments(0x10_0000, 0, 0, 0);
    assert_eq!(args.magic, GSP_ARGUMENTS_MAGIC);
    assert_eq!(args.size, 184);
    assert_eq!(args.flags, 0x02);
    assert_eq!(args.message_queue.shared_mem_phys_addr, 0x10_0000);
    assert_eq!(args.message_queue.cmd_queue_offset, 0x1000);
    assert_eq!(args.message_queue.stat_queue_offset, 0x41000);
    assert_eq!(args.message_queue.queue_element_hdr_size, 24);
    assert_eq!(args.message_queue.queue_element_size_min, 4096);
    assert_eq!(args.message_queue.queue_element_size_max, 65536);
    assert_eq!(args.message_queue.queue_header_align, 4);
    assert_eq!(args.message_queue.queue_element_align, 12);
    assert_eq!(args.message_queue.page_table_entry_count, 129);
    assert_eq!(args.bindata_args, (0, 0));
    assert_eq!(args.rm_state_monitor_buffer_args, (0, 0));
    assert_eq!(args.sr, Default::default());
    assert_eq!(args.gpu_instance, 0);

    let args = build_gsp_arguments(0x20_0000, 0x30_0000, 27 * 1024 * 1024, 0x40_0000);
    assert_eq!(args.bindata_args, (0x30_0000, 27 * 1024 * 1024));
    assert_eq!(
        args.rm_state_monitor_buffer_args,
        (0x40_0000, u64::from(GSP_RM_STATE_MONITOR_BYTES))
    );
}

#[test]
fn arguments_round_trip_at_the_cpp_offsets() {
    let args = build_gsp_arguments(0x1122_3344_5566_7788, 0xaabb, 0xccdd, 0xeeff);
    let mut bytes = [0u8; GSP_ARGUMENTS_BYTES];
    assert!(args.write_to(&mut bytes));
    assert_eq!(
        u32::from_le_bytes(bytes[0..4].try_into().unwrap()),
        0x2050_5347
    );
    assert_eq!(u16::from_le_bytes(bytes[4..6].try_into().unwrap()), 184);
    assert_eq!(u64::from_le_bytes(bytes[8..16].try_into().unwrap()), 2);
    assert_eq!(
        u64::from_le_bytes(bytes[24..32].try_into().unwrap()),
        0x1122_3344_5566_7788
    );
    assert_eq!(u32::from_le_bytes(bytes[48..52].try_into().unwrap()), 24);
    assert_eq!(u32::from_le_bytes(bytes[68..72].try_into().unwrap()), 129);
    assert_eq!(
        u64::from_le_bytes(bytes[152..160].try_into().unwrap()),
        0xaabb
    );
    assert_eq!(
        u64::from_le_bytes(bytes[160..168].try_into().unwrap()),
        0xccdd
    );
    assert_eq!(
        u64::from_le_bytes(bytes[136..144].try_into().unwrap()),
        0xeeff
    );
    assert_eq!(GspArgumentsCached::from_bytes(&bytes), Some(args));
    assert!(GspArgumentsCached::from_bytes(&bytes[..183]).is_none());
}

#[test]
fn arguments_writer_rejects_short_buffers() {
    let args = build_gsp_arguments(1, 2, 3, 4);
    let mut short = [0u8; 183];
    assert!(!args.write_to(&mut short));
    let mut exact = [0u8; 184];
    assert!(args.write_to(&mut exact));
    let mut longer = [0u8; 200];
    assert!(args.write_to(&mut longer));
    assert_eq!(GspArgumentsCached::from_bytes(&longer), Some(args));
}

#[test]
fn init_arg_id_packs_eight_bytes() {
    assert_eq!(init_arg_id("LOGINIT").to_be_bytes(), *b"\0LOGINIT");
    assert_eq!(init_arg_id("RMARGS"), 0x0052_4d41_5247_53);
    assert_eq!(init_arg_id(""), 0);
    // Only the first eight bytes are used (`NVGspInitAbi.hpp:144`).
    assert_eq!(init_arg_id("ABCDEFGHIJ"), init_arg_id("ABCDEFGH"));
}
