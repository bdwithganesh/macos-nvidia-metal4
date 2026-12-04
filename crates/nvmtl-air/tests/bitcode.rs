//! Bitcode identity, wrapper header unwrapping and the driver cache gates.

use nvmtl_air::device::{is_cacheable_air, is_cacheable_metallib, is_function_bitcode};
use nvmtl_air::format::{BITCODE_MAGIC, BITCODE_WRAPPER_MAGIC};
use nvmtl_air::{Error, is_bitcode, unwrap_bitcode};

fn wrapped(offset: u32, size: u32, payload: &[u8]) -> Vec<u8> {
    let mut data = Vec::with_capacity(20 + payload.len());
    data.extend_from_slice(&BITCODE_WRAPPER_MAGIC);
    data.extend_from_slice(&0u32.to_le_bytes()); // version
    data.extend_from_slice(&offset.to_le_bytes());
    data.extend_from_slice(&size.to_le_bytes());
    data.extend_from_slice(&0xffff_ffffu32.to_le_bytes()); // cpu type
    data.extend_from_slice(payload);
    data
}

#[test]
fn bitcode_magic_accepts_both_forms_only() {
    assert!(is_bitcode(&BITCODE_MAGIC));
    assert!(is_bitcode(&BITCODE_WRAPPER_MAGIC));
    assert!(is_bitcode(b"BC\xc0\xde and more"));
    assert!(!is_bitcode(b"BC\xc0"));
    assert!(!is_bitcode(b""));
    assert!(!is_bitcode(b"MTLB"));
}

#[test]
fn plain_bitcode_is_returned_unchanged() {
    let data = [BITCODE_MAGIC, [0, 0, 0, 0]].concat();
    assert_eq!(unwrap_bitcode(&data).unwrap(), &data[..]);
}

#[test]
fn wrapper_header_is_unwrapped() {
    let payload = [BITCODE_MAGIC, [1, 2, 3, 4]].concat();
    let data = wrapped(20, payload.len() as u32, &payload);
    assert_eq!(unwrap_bitcode(&data).unwrap(), &payload[..]);
}

#[test]
fn wrapper_range_outside_the_image_is_rejected() {
    let payload = [BITCODE_MAGIC, [1, 2, 3, 4]].concat();
    let data = wrapped(20, 9, &payload);
    assert_eq!(
        unwrap_bitcode(&data).unwrap_err(),
        Error::WrapperOutOfRange {
            offset: 20,
            size: 9,
            len: data.len()
        }
    );

    let data = wrapped(u32::MAX, u32::MAX, &payload);
    assert!(matches!(
        unwrap_bitcode(&data),
        Err(Error::WrapperOutOfRange { .. })
    ));
}

#[test]
fn short_wrapper_magic_is_not_bitcode() {
    // Fewer than 20 bytes: C does not treat it as a wrapper at all.
    let data = [BITCODE_WRAPPER_MAGIC, [0, 0, 0, 0]].concat();
    assert_eq!(data.len(), 8);
    assert_eq!(unwrap_bitcode(&data).unwrap_err(), Error::NotBitcode);
}

#[test]
fn empty_wrapped_payload_is_not_bitcode() {
    let data = wrapped(20, 0, &[]);
    assert_eq!(unwrap_bitcode(&data).unwrap_err(), Error::NotBitcode);
}

#[test]
fn wrapped_non_bitcode_payload_is_rejected() {
    let data = wrapped(20, 4, b"MTLB");
    assert_eq!(unwrap_bitcode(&data).unwrap_err(), Error::NotBitcode);
}

#[test]
fn cache_gates_match_the_driver_checks() {
    assert!(is_cacheable_metallib(
        &[b"MTLB".as_slice(), &[0u8; 12]].concat()
    ));
    assert!(is_cacheable_metallib(
        &[&[0xca, 0xfe, 0xba, 0xbe][..], &[0u8; 12]].concat()
    ));
    assert!(!is_cacheable_metallib(b"MTLB"));
    assert!(!is_cacheable_metallib(
        &[b"MTLB".as_slice(), &[0u8; 11]].concat()
    ));
    assert!(!is_cacheable_metallib(
        &[b"XXXX".as_slice(), &[0u8; 12]].concat()
    ));

    assert!(!is_cacheable_air(&[0u8; 7]));
    assert!(is_cacheable_air(&[0u8; 8]));

    assert!(!is_function_bitcode(&[0u8; 8]));
    assert!(is_function_bitcode(&[0u8; 9]));
}
