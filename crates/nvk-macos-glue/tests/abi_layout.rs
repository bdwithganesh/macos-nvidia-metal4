//! Byte layout and reply decoding of the NVGspControl user-client calls.
//!
//! Every expected word below is transcribed from `nvkmd_macos.c`; the mock
//! boundary records exactly what a shim would hand to `IOConnectCallMethod`.

use nvk_macos_glue::abi::{
    EXEC_NO_PREFETCH, Engine, ExecSegment, GRAN, KernReturn, Kext, KextAbi, KextPresentError,
    KextUserClient, MemDomain, MemInfoReply, PresentParams, Request, Selector, WAIT_CHUNK_US,
    WaitError, bind_window, legacy_unbind_pages, map_type, ptimer_from_samples,
};

#[derive(Clone, Debug)]
struct Call {
    selector: Selector,
    scalars: Vec<u64>,
    struct_in: Vec<u8>,
}

struct MockClient {
    reply: KernReturn,
    scalars: Vec<u64>,
    struct_out: Vec<u8>,
    calls: Vec<Call>,
}

impl MockClient {
    fn new() -> Self {
        Self {
            reply: KernReturn::Success,
            scalars: Vec::new(),
            struct_out: Vec::new(),
            calls: Vec::new(),
        }
    }

    fn replying(mut self, raw: KernReturn) -> Self {
        self.reply = raw;
        self
    }

    fn with_scalars(mut self, scalars: &[u64]) -> Self {
        self.scalars = scalars.to_vec();
        self
    }

    fn with_struct(mut self, bytes: &[u8]) -> Self {
        self.struct_out = bytes.to_vec();
        self
    }
}

impl KextUserClient for MockClient {
    fn call(
        &mut self,
        selector: Selector,
        scalars_in: &[u64],
        struct_in: &[u8],
        scalars_out: &mut [u64],
        struct_out: &mut [u8],
    ) -> KernReturn {
        self.calls.push(Call {
            selector,
            scalars: scalars_in.to_vec(),
            struct_in: struct_in.to_vec(),
        });
        for (dst, src) in scalars_out.iter_mut().zip(self.scalars.iter()) {
            *dst = *src;
        }
        for (dst, src) in struct_out.iter_mut().zip(self.struct_out.iter()) {
            *dst = *src;
        }
        self.reply
    }
}

#[test]
fn selector_numbers_are_the_kext_contract() {
    let expected = [
        (Selector::PeekBar0, 8u32),
        (Selector::GrSubmitAsync, 17),
        (Selector::GrFenceWait, 18),
        (Selector::VaBind, 20),
        (Selector::ExecSegments, 21),
        (Selector::MemAlloc, 22),
        (Selector::MemFree, 23),
        (Selector::VaBindObject, 24),
        (Selector::VaUnbind, 25),
        (Selector::MemInfo, 26),
        (Selector::Present, 27),
        (Selector::PresentStop, 28),
        (Selector::CeFenceWait, 29),
        (Selector::CtxStateLost, 36),
    ];
    assert_eq!(Selector::ALL.len(), expected.len());
    for (selector, raw) in expected {
        assert_eq!(selector.raw(), raw);
        assert_eq!(Selector::from_raw(raw), Some(selector));
    }
}

#[test]
fn request_scalar_and_struct_sizes() {
    // (request, selector, scalar words, struct-in bytes, out words, out struct bytes)
    let cases: Vec<(Request, Selector, usize, usize, usize, usize)> = vec![
        (
            Request::PeekBar0 {
                offset: 0x9410,
                count: 1,
            },
            Selector::PeekBar0,
            2,
            0,
            0,
            4,
        ),
        (
            Request::FenceWait {
                engine: Engine::Gr,
                seq: 9,
                timeout_us: 1,
            },
            Selector::GrFenceWait,
            2,
            0,
            1,
            0,
        ),
        (
            Request::VaBind {
                va: 1,
                phys: 2,
                bytes: 3,
                flags: 0,
            },
            Selector::VaBind,
            4,
            0,
            0,
            0,
        ),
        (
            Request::VaBindObject {
                handle: 1,
                va: 2,
                kind: 0,
                mem_offset: 3,
                range: 4,
            },
            Selector::VaBindObject,
            5,
            0,
            0,
            0,
        ),
        (
            Request::VaUnbind { va: 1, bytes: 2 },
            Selector::VaUnbind,
            2,
            0,
            0,
            0,
        ),
        (
            Request::MemAlloc {
                bytes: 0x20_0000,
                domain: MemDomain::Sys,
            },
            Selector::MemAlloc,
            2,
            0,
            2,
            0,
        ),
        (
            Request::MemFree { handle: 4 },
            Selector::MemFree,
            1,
            0,
            0,
            0,
        ),
        (Request::MemInfo, Selector::MemInfo, 0, 0, 3, 0),
        (
            Request::ExecSegments {
                engine: Engine::Ce,
                segments: vec![
                    ExecSegment::new(0x1000, 4, 0),
                    ExecSegment::new(0x2000, 8, EXEC_NO_PREFETCH),
                ],
            },
            Selector::ExecSegments,
            1,
            32,
            1,
            0,
        ),
        (
            Request::Present {
                params: PresentParams {
                    handle: 3,
                    offset: 0,
                    pitch: 15360,
                    width: 3840,
                    height: 2160,
                    wnd_format: 0xCF,
                },
                system_memory: false,
            },
            Selector::Present,
            6,
            0,
            0,
            0,
        ),
        (Request::PresentStop, Selector::PresentStop, 0, 0, 0, 0),
        (Request::CtxStateLost, Selector::CtxStateLost, 0, 0, 1, 0),
    ];

    for (request, selector, scalars, struct_in, out_scalars, out_struct) in cases {
        let encoded = request.encode();
        assert_eq!(encoded.selector, selector, "{request:?}");
        assert_eq!(encoded.scalars.len(), scalars, "{request:?} scalars");
        assert_eq!(encoded.struct_in.len(), struct_in, "{request:?} struct");
        assert_eq!(encoded.out_scalars, out_scalars, "{request:?} out words");
        assert_eq!(encoded.out_struct, out_struct, "{request:?} out struct");
    }
}

#[test]
fn va_bind_object_field_order_is_exact() {
    let encoded = Request::VaBindObject {
        handle: 0x1234,
        va: 0x28_0000_0000,
        kind: 7,
        mem_offset: 0x20_0000,
        range: 0x40_0000,
    }
    .encode();
    assert_eq!(
        encoded.scalars,
        vec![0x1234, 0x28_0000_0000, 7, 0x20_0000, 0x40_0000]
    );
    assert_eq!(encoded.scalars.len() * 8, 40);
}

#[test]
fn present_payload_is_six_words() {
    let encoded = Request::Present {
        params: PresentParams {
            handle: 0x42,
            offset: 0x1000,
            pitch: 3840 * 4,
            width: 3840,
            height: 2160,
            wnd_format: 0xD5,
        },
        system_memory: false,
    }
    .encode();
    assert_eq!(encoded.selector, Selector::Present);
    assert_eq!(encoded.scalars, vec![0x42, 0x1000, 15360, 3840, 2160, 0xD5]);
    assert_eq!(encoded.scalars.len() * 8, 48);
}

#[test]
fn exec_segment_bytes_and_engine_scalar() {
    let encoded = Request::ExecSegments {
        engine: Engine::Gr,
        segments: vec![
            ExecSegment::new(0x28_0000_1000, 18, 0),
            ExecSegment::new(0x28_0000_2000, 0x20, EXEC_NO_PREFETCH),
        ],
    }
    .encode();
    assert_eq!(encoded.scalars, vec![0]);
    assert_eq!(encoded.struct_in.len(), 32);

    let mut expected = Vec::new();
    expected.extend_from_slice(&0x28_0000_1000u64.to_le_bytes());
    expected.extend_from_slice(&18u32.to_le_bytes());
    expected.extend_from_slice(&0u32.to_le_bytes());
    expected.extend_from_slice(&0x28_0000_2000u64.to_le_bytes());
    expected.extend_from_slice(&0x20u32.to_le_bytes());
    expected.extend_from_slice(&1u32.to_le_bytes());
    assert_eq!(encoded.struct_in, expected);
}

#[test]
fn fence_wait_is_clamped_and_engine_selects_selector() {
    let gr = Request::FenceWait {
        engine: Engine::Gr,
        seq: 12,
        timeout_us: 12_000_000,
    }
    .encode();
    assert_eq!(gr.selector, Selector::GrFenceWait);
    assert_eq!(gr.scalars, vec![12, WAIT_CHUNK_US]);

    let ce = Request::FenceWait {
        engine: Engine::Ce,
        seq: 12,
        timeout_us: 2_000,
    }
    .encode();
    assert_eq!(ce.selector, Selector::CeFenceWait);
    assert_eq!(ce.scalars, vec![12, 2_000]);
}

#[test]
fn fence_wait_result_mapping() {
    let client = MockClient::new().replying(KernReturn::Timeout);
    let mut kext = Kext::new(client);
    assert_eq!(
        kext.fence_wait_once(Engine::Gr, 1, 0),
        Err(WaitError::Timeout)
    );

    let client = MockClient::new().replying(KernReturn::NoMemory);
    let mut kext = Kext::new(client);
    assert_eq!(
        kext.fence_wait_once(Engine::Gr, 1, 0),
        Err(WaitError::DeviceLost)
    );
}

#[test]
fn peek_requires_exactly_four_bytes() {
    let client = MockClient::new().with_struct(&0x1234_5678u32.to_le_bytes());
    let mut kext = Kext::new(client);
    assert_eq!(kext.peek(0x9410), Some(0x1234_5678));
    assert_eq!(kext.client().calls[0].selector, Selector::PeekBar0);
    assert_eq!(kext.client().calls[0].scalars, vec![0x9410, 1]);

    // The request fixes the out-struct size at the ABI's 4 bytes, so an IOKit
    // short write is the only way the C `size == 4` check can fail; the port
    // rejects a failed call and never invents a value.
    let client = MockClient::new().replying(KernReturn::IoError);
    let mut kext = Kext::new(client);
    assert_eq!(kext.peek(0x9410), None);
}

#[test]
fn mem_alloc_decodes_handle_and_phys() {
    let client = MockClient::new().with_scalars(&[0x1_0000_0005, 0xDEAD_BEEF_0000]);
    let mut kext = Kext::new(client);
    let reply = kext.mem_alloc(0x20_0000, MemDomain::CpuVram).unwrap();
    assert_eq!(reply.handle, 5, "handle is truncated to 32 bits");
    assert_eq!(reply.phys, 0xDEAD_BEEF_0000);
    assert_eq!(kext.client().calls[0].scalars, vec![0x20_0000, 2]);

    let client = MockClient::new().replying(KernReturn::NoMemory);
    let mut kext = Kext::new(client);
    assert!(kext.mem_alloc(0x20_0000, MemDomain::Vram).is_none());
}

#[test]
fn mem_info_reply_layout() {
    let client = MockClient::new().with_scalars(&[0x3_C000_0000, 0x1000, 0x2000]);
    let mut kext = Kext::new(client);
    assert_eq!(
        kext.mem_info(),
        Some(MemInfoReply {
            heap_bytes: 0x3_C000_0000,
            vram_used_bytes: 0x1000,
            sys_used_bytes: 0x2000,
        })
    );
    assert!(kext.client().calls[0].scalars.is_empty());
}

#[test]
fn exec_returns_sequence_number() {
    let client = MockClient::new().with_scalars(&[0x1_0000_0007]);
    let mut kext = Kext::new(client);
    let seq = kext
        .exec_segments(Engine::Gr, &[ExecSegment::new(0x1000, 4, 0)])
        .unwrap();
    assert_eq!(seq, 7);
    assert_eq!(kext.client().calls[0].selector, Selector::ExecSegments);
    assert_eq!(kext.client().calls[0].scalars, vec![0]);
    assert_eq!(kext.client().calls[0].struct_in.len(), 16);
}

#[test]
fn present_mapping_matches_source() {
    let params = PresentParams {
        handle: 3,
        offset: 0,
        pitch: 15360,
        width: 3840,
        height: 2160,
        wnd_format: 0xCF,
    };

    let mut kext = Kext::new(MockClient::new());
    assert_eq!(
        kext.present(params, true),
        Err(KextPresentError::SurfaceLost)
    );
    assert!(
        kext.client().calls.is_empty(),
        "system memory is refused before the kext call"
    );

    let mut kext = Kext::new(MockClient::new().replying(KernReturn::BadArgument));
    assert_eq!(
        kext.present(params, false),
        Err(KextPresentError::OutOfDate)
    );

    let mut kext = Kext::new(MockClient::new().replying(KernReturn::IoError));
    assert_eq!(
        kext.present(params, false),
        Err(KextPresentError::SurfaceLost)
    );

    let mut kext = Kext::new(MockClient::new());
    assert_eq!(kext.present(params, false), Ok(()));
    assert_eq!(kext.client().calls[0].selector, Selector::Present);
}

#[test]
fn present_stop_takes_no_arguments() {
    let mut kext = Kext::new(MockClient::new());
    kext.present_stop();
    let call = &kext.client().calls[0];
    assert_eq!(call.selector, Selector::PresentStop);
    assert!(call.scalars.is_empty());
    assert!(call.struct_in.is_empty());
}

#[test]
fn ctx_state_lost_reads_other_client_flag() {
    let mut kext = Kext::new(MockClient::new().with_scalars(&[1]));
    assert!(kext.ctx_state_lost());
    let mut kext = Kext::new(MockClient::new().with_scalars(&[0]));
    assert!(!kext.ctx_state_lost());
    let mut kext = Kext::new(MockClient::new().replying(KernReturn::Unsupported));
    assert!(
        !kext.ctx_state_lost(),
        "an unsupported query is not state loss"
    );
}

#[test]
fn va_unbind_reports_unsupported_for_fallback() {
    let mut kext = Kext::new(MockClient::new().replying(KernReturn::Unsupported));
    assert_eq!(
        kext.va_unbind(0x1000_0000, GRAN),
        Err(nvk_macos_glue::abi::KernReturn::Unsupported)
    );
    let mut kext = Kext::new(MockClient::new());
    assert_eq!(kext.va_unbind(0x1000_0000, GRAN), Ok(()));
}

#[test]
fn bind_window_and_legacy_unbind_are_exposed() {
    let window = bind_window(0x1000_0000, 0, 0, GRAN, GRAN, 4 * GRAN, 8 * GRAN).unwrap();
    assert_eq!(window.addr, 0x1000_0000);
    assert_eq!(window.range, GRAN);
    assert_eq!(
        legacy_unbind_pages(0x1000_0000, 2 * GRAN, GRAN),
        vec![0x1000_0000, 0x1020_0000]
    );
}

#[test]
fn timestamp_and_map_helpers() {
    assert_eq!(ptimer_from_samples(3, 4, 3), Some((3 << 32) | 4));
    assert_eq!(ptimer_from_samples(3, 4, 5), None);
    assert_eq!(map_type(2), 0x1002);
    assert_eq!(map_type(0x2000), 0x4000_2000);
}

#[test]
fn abi_levels_gate_optional_selectors() {
    assert!(KextAbi::new(109).has_mem_info());
    assert!(!KextAbi::new(108).has_mem_info());
    assert!(KextAbi::new(110).has_present());
    assert!(KextAbi::new(112).has_ce());
    assert!(!KextAbi::new(122).has_cpu_vram());
    assert!(KextAbi::new(123).has_cpu_vram());
    assert!(
        KextAbi::new(123).has_fence_sem_va(),
        "code gates sem-va on 123 although the comment says 0.128"
    );
    assert!(KextAbi::new(145).has_ctx_state_query());
    assert_eq!(KextAbi::new(145).bind_granularity(), 0x1_0000);
    assert_eq!(KextAbi::new(113).bind_granularity(), GRAN);
}
