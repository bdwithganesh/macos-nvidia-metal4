//! The fixed error tables: domains, numeric codes and literal messages.

use nvmtl_core::error::*;
use nvmtl_core::gsp::GspError;
use nvmtl_core::limits::LimitError;
use nvmtl_core::{Error, cache::CacheError, nv4::Mtl4Error};

#[test]
fn archive_error_table() {
    assert_eq!(ARCHIVE_ERRORS.len(), 5);
    for row in ARCHIVE_ERRORS {
        assert_eq!(row.domain, MTL_BINARY_ARCHIVE_DOMAIN);
        assert!(
            matches!(
                row.code,
                ARCHIVE_ERR_IO | ARCHIVE_ERR_DESCRIPTOR | ARCHIVE_ERR_ENCODE
            ),
            "unexpected code {}",
            row.code
        );
    }
    let messages: Vec<&str> = ARCHIVE_ERRORS.iter().map(|r| r.message).collect();
    assert_eq!(
        messages,
        [
            "cannot read binary archive",
            "invalid binary archive",
            "unsupported binary archive format",
            "pipeline descriptor has no function",
            "cannot encode binary archive",
        ]
    );
    assert_eq!(ARCHIVE_ERR_IO, 1);
    assert_eq!(ARCHIVE_ERR_DESCRIPTOR, 3);
    assert_eq!(ARCHIVE_ERR_ENCODE, 4);
}

#[test]
fn metal4_error_table() {
    assert_eq!(MTL4_ERRORS.len(), 3);
    for row in MTL4_ERRORS {
        assert_eq!(row.domain, NVMTL4_ERROR_DOMAIN);
    }
    assert_eq!(MTL4_ERRORS[0].code, MTL4_ERR_DISABLED);
    assert_eq!(MTL4_ERRORS[1].code, MTL4_ERR_UNSUPPORTED);
    assert_eq!(MTL4_ERRORS[2].code, MTL4_ERR_BAD_DESCRIPTOR);
    assert_eq!(
        MTL4_ERRORS[0].message,
        "Metal 4 is disabled; set NVMTL_METAL4=1 for this process or nvram nvmtl-metal4=1 after mtl4_conformance.sh passes"
    );
    assert_eq!(
        MTL4_ERRORS[1].message,
        "Metal 4 %@ is not implemented by NVMTLDriver"
    );
    assert_eq!(
        MTL4_ERRORS[2].message,
        "Metal 4 %@ descriptor is invalid or incomplete"
    );
}

#[test]
fn counter_error_codes() {
    // MTLCounterSampleBufferError order in Metal's header.
    assert_eq!(COUNTER_ERR_OUT_OF_MEMORY, 0);
    assert_eq!(COUNTER_ERR_INVALID, 1);
    assert_eq!(COUNTER_ERR_INTERNAL, 2);
    assert_eq!(MTL_COUNTER_ERROR_DOMAIN, "MTLCounterErrorDomain");
}

#[test]
fn crate_error_wraps_each_module() {
    let cases: Vec<(Error, &str)> = vec![
        (
            Error::from(CacheError::ShortNak { len: 3 }),
            ".nak is 3 bytes, need at least 64",
        ),
        (
            Error::from(LimitError::BufferTooLong(5)),
            "buffer length 5 exceeds the 4 GiB device limit",
        ),
        (
            Error::from(nvmtl_core::method::MethodError::PushTooLarge { words: 300 }),
            "push block of 300 words over 1 KiB",
        ),
        (
            Error::from(nvmtl_core::push::PushError::BufferWithoutAddress(2)),
            "buffer 2 has no GPU address",
        ),
        (Error::from(GspError::MemAlloc), "memAlloc failed"),
        (
            Error::from(Mtl4Error::BadDescriptor("archive URL")),
            "Metal 4 archive URL descriptor is invalid or incomplete",
        ),
    ];
    for (err, want) in cases {
        assert_eq!(err.to_string(), want);
    }
}

#[test]
fn gsp_error_to_failure_kind_mapping() {
    use nvmtl_core::gsp::{GPU_FAILURE_FENCE_TIMEOUT, GPU_FAILURE_REFUSED};
    let table = [
        (GspError::ExecSegments, Some(GPU_FAILURE_REFUSED)),
        (
            GspError::NoCopyEngine { words: 1 },
            Some(GPU_FAILURE_REFUSED),
        ),
        (
            GspError::AsyncSubmit { words: 1, kr: 2 },
            Some(GPU_FAILURE_REFUSED),
        ),
        (GspError::CeFenceWait, Some(GPU_FAILURE_FENCE_TIMEOUT)),
        (GspError::GrFenceWait, Some(GPU_FAILURE_FENCE_TIMEOUT)),
        (
            GspError::WaitSeq { seq: 9, kr: 0 },
            Some(GPU_FAILURE_FENCE_TIMEOUT),
        ),
        (GspError::MemAlloc, None),
        (GspError::VaBind, None),
        (GspError::MapStaging, None),
        (GspError::NoService, None),
    ];
    for (err, kind) in table {
        assert_eq!(err.failure_kind(), kind, "{err}");
    }
}

#[test]
fn cache_error_messages() {
    assert_eq!(
        CacheError::BadMagic { found: 0x414b414e }.to_string(),
        ".nak magic 0x414b414e is not NAK1"
    );
    assert_eq!(
        CacheError::UnalignedCode { bytes: 65 }.to_string(),
        ".nak code size 65 is not 4-byte aligned"
    );
    assert_eq!(
        CacheError::CdataLength { got: 4, want: 8 }.to_string(),
        ".cdata is 4 bytes, reflection says 8"
    );
    assert_eq!(
        CacheError::MissingAbi.to_string(),
        ".nak has no matching .abi"
    );
    assert_eq!(
        CacheError::PathTraversal.to_string(),
        "cache path contains a traversal component"
    );
}

#[test]
fn limit_error_messages() {
    use nvmtl_core::limits::{LimitError, Size3};
    assert_eq!(
        LimitError::UnsupportedSampleCount(3).to_string(),
        "texture sample count 3 unsupported"
    );
    assert_eq!(
        LimitError::SetBytesTooLong(4097).to_string(),
        "setBytes length 4097 > 4096"
    );
    assert_eq!(
        LimitError::CounterSamples(0).to_string(),
        "counter sample count 0 outside 1..=32768"
    );
    let e = LimitError::ThreadgroupProduct {
        groups: Size3::new(2, 2, 2),
        block: Size3::new(1024, 1, 1),
    };
    assert!(e.to_string().starts_with("dispatchThreadgroups rejected"));
}
