//! Calls every `nv_gsp_video_*` export through the C ABI.
//!
//! The decoder tests drive the real `base_ip.h264` / `hevc_ip.h265` vectors
//! the crate already uses: parameters go through `param_nal`, the first two
//! access units go through `push_frame`, and the method stream + the 4 MiB
//! input DMA block are compared byte for byte with the crate's own
//! `begin` → `Stream` → `push` path.

// GPU virtual addresses are written as high-part / low-part groups.
#![allow(clippy::unusual_byte_groupings)]

mod support;

use core::mem::size_of;

use nvgsp_video::engine;
use nvgsp_video::h264;
use nvgsp_video::hevc;
use nvgsp_video::nal::{self, Nal};
use nvgsp_video::nvenc::{self, PushSkip};

use nv_ffi_media::common::{
    NV_ERR_BAD_ARGUMENT, NV_ERR_NO_SPACE, NV_ERR_NOT_FOUND, NV_ERR_RANGE, NV_ERR_STATE, NV_OK,
    NvAbi,
};
use nv_ffi_media::video::{
    NvGspVideoAddrs, NvGspVideoEngine, NvGspVideoH264, NvGspVideoHevc, NvGspVideoNvencAddrs,
    NvGspVideoPush, NvGspVideoSlice,
};

use support::ffi;

const INPUT_BUFFER_BYTES: usize = 4 << 20;

fn fresh_abi<T>(value: &mut T) {
    // SAFETY: every output struct begins with `nv_abi`.
    unsafe {
        let abi = value as *mut T as *mut NvAbi;
        (*abi).size = size_of::<T>() as u32;
        (*abi).abi_version = 0;
        (*abi).flags = 0;
        (*abi).crate_id = 0;
        (*abi).crate_version = 0;
    }
}

fn addrs(surface_bytes: u32) -> NvGspVideoAddrs {
    let stride = (u64::from(surface_bytes) + 0xffff) & !0xffff;
    let mut addrs = NvGspVideoAddrs {
        in_va: 0x2b00_0000_00,
        coloc_va: 0x2b00_4000_00,
        mbhist_va: 0x2b00_8000_00,
        history_va: 0x2b00_9000_00,
        subch: 4,
        obj_class: 0xc9b0,
        ..NvGspVideoAddrs::default()
    };
    fresh_abi(&mut addrs);
    for (index, slot) in addrs.surface_va.iter_mut().enumerate() {
        *slot = 0x2c00_0000_00 + index as u64 * stride;
    }
    addrs
}

fn h264_addrs(a: &NvGspVideoAddrs) -> h264::Addrs {
    h264::Addrs {
        in_va: a.in_va,
        coloc_va: a.coloc_va,
        mbhist_va: a.mbhist_va,
        history_va: a.history_va,
        surface_va: a.surface_va,
        subch: a.subch,
        obj_class: a.obj_class,
    }
}

fn hevc_addrs(a: &NvGspVideoAddrs) -> hevc::Addrs {
    let mut surface_va = [0u64; hevc::NVDEC_HEVC_SURFACES];
    surface_va.copy_from_slice(&a.surface_va[..hevc::NVDEC_HEVC_SURFACES]);
    hevc::Addrs {
        in_va: a.in_va,
        coloc_va: a.coloc_va,
        filter_va: a.mbhist_va,
        misc_va: a.history_va,
        surface_va,
        subch: a.subch,
        obj_class: a.obj_class,
    }
}

/// Two access units of an H.264 vector, plus the SPS/PPS NALs.
fn collect_h264(name: &str) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let bytes = support::read_video_fixture(name);
    let mut shadow = h264::H264Decoder::new();
    let mut params = Vec::new();
    let mut pictures: Vec<Vec<Vec<u8>>> = Vec::new();
    let mut current: Vec<Vec<u8>> = Vec::new();
    let mut prev: Option<h264::Slice> = None;
    let mut position = 0usize;
    while let Some(nal) = nal::next_nal(&bytes, &mut position) {
        let is_slice = nal.nal_type == h264::NAL_SLICE || nal.nal_type == h264::NAL_IDR;
        if is_slice {
            let mut slice = h264::Slice::default();
            h264::parse_slice(nal.data, &shadow.sps, &shadow.pps, &mut slice)
                .unwrap_or_else(|error| panic!("{name}: slice parse {error:?}"));
            let new_picture = shadow.new_picture(prev.as_ref(), &slice);
            if new_picture && !current.is_empty() {
                pictures.push(core::mem::take(&mut current));
                if pictures.len() == 2 {
                    break;
                }
            }
            current.push(nal.data.to_vec());
            prev = Some(slice);
        } else {
            let param_break = (h264::NAL_SEI..=h264::NAL_AUD).contains(&nal.nal_type);
            if param_break && !current.is_empty() {
                pictures.push(core::mem::take(&mut current));
                if pictures.len() == 2 {
                    break;
                }
            }
            if nal.nal_type == h264::NAL_SPS || nal.nal_type == h264::NAL_PPS {
                params.push(nal.data.to_vec());
                shadow
                    .param_nal(&nal)
                    .unwrap_or_else(|error| panic!("{name}: param nal {error:?}"));
            }
        }
    }
    if pictures.len() < 2 && !current.is_empty() {
        pictures.push(current);
    }
    assert_eq!(pictures.len(), 2, "{name}: two access units");
    (
        params,
        pictures.into_iter().flatten().collect::<Vec<Vec<u8>>>(),
    )
}

/// Same for HEVC: two access units and the SPS/PPS NALs.
fn collect_hevc(name: &str) -> (Vec<Vec<u8>>, Vec<Vec<u8>>, Vec<usize>) {
    let bytes = support::read_video_fixture(name);
    let mut shadow = hevc::HevcDecoder::new();
    let mut params = Vec::new();
    let mut pictures: Vec<Vec<Vec<u8>>> = Vec::new();
    let mut counts: Vec<usize> = Vec::new();
    let mut current: Vec<Vec<u8>> = Vec::new();
    let mut position = 0usize;
    while let Some(nal) = nal::next_nal(&bytes, &mut position) {
        let kind = (nal.data[0] >> 1) & 0x3f;
        let is_slice = nal.data.len() >= 3 && nal::hevc_is_slice(kind);
        if is_slice {
            let mut slice = hevc::Slice::default();
            hevc::parse_slice(nal.data, &shadow.sps, &shadow.pps, &mut slice)
                .unwrap_or_else(|error| panic!("{name}: slice parse {error:?}"));
            if slice.first_slice_segment_in_pic_flag != 0 && !current.is_empty() {
                counts.push(current.len());
                pictures.push(core::mem::take(&mut current));
                if pictures.len() == 2 {
                    break;
                }
            }
            current.push(nal.data.to_vec());
        } else {
            if !current.is_empty() {
                counts.push(current.len());
                pictures.push(core::mem::take(&mut current));
                if pictures.len() == 2 {
                    break;
                }
            }
            if kind == hevc::NAL_SPS || kind == hevc::NAL_PPS {
                params.push(nal.data.to_vec());
                shadow
                    .param_nal(nal.data)
                    .unwrap_or_else(|error| panic!("{name}: param nal {error:?}"));
            }
        }
    }
    if pictures.len() < 2 && !current.is_empty() {
        counts.push(current.len());
        pictures.push(current);
    }
    assert_eq!(pictures.len(), 2, "{name}: two access units");
    (params, pictures.into_iter().flatten().collect(), counts)
}

fn slice_table(picture: &[Vec<u8>]) -> Vec<NvGspVideoSlice> {
    picture
        .iter()
        .map(|nal| NvGspVideoSlice {
            data: nal.as_ptr(),
            len: nal.len(),
        })
        .collect()
}

#[test]
fn abi_error_codes_and_counts() {
    let mut abi = NvAbi {
        size: 16,
        ..NvAbi::default()
    };
    // SAFETY: `abi` is writable.
    assert_eq!(unsafe { ffi::nv_gsp_video_abi_info(&mut abi) }, NV_OK);
    assert_eq!(abi.crate_id, 7);
    assert_eq!(abi.abi_version, 1);
    // SAFETY: null is the documented invalid argument.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_abi_info(core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );

    // SAFETY: no pointer arguments.
    assert_eq!(unsafe { ffi::nv_gsp_video_function_count() }, 30);

    // nv_status -> parser code, as documented in the inventory.
    for (status, code) in [
        (NV_ERR_BAD_ARGUMENT, -1),
        (nv_ffi_media::common::NV_ERR_TRUNCATED, -1),
        (NV_ERR_RANGE, -1),
        (NV_ERR_STATE, -1),
        (nv_ffi_media::common::NV_ERR_UNSUPPORTED, -2),
        (nv_ffi_media::common::NV_ERR_NO_MEMORY, -4),
        (NV_ERR_NO_SPACE, -5),
        (0, 0),
        (7, 7),
        (NV_ERR_NOT_FOUND, NV_ERR_NOT_FOUND),
    ] {
        // SAFETY: no pointers.
        assert_eq!(
            unsafe { ffi::nv_gsp_video_error_code(status) },
            code,
            "status {status}"
        );
    }
}

#[test]
fn h264_decoder_matches_the_crate() {
    let (params, picture_nals) = collect_h264("base_ip.h264");
    assert!(params.len() >= 2, "SPS + PPS");
    assert!(!picture_nals.is_empty());

    // A fresh handle has no SPS: the depth gate reports STATE.
    let mut dec: *mut NvGspVideoH264 = core::ptr::null_mut();
    // SAFETY: `dec` is writable.
    assert_eq!(unsafe { ffi::nv_gsp_video_h264_create(&mut dec) }, NV_OK);
    assert!(!dec.is_null());
    let mut depth = 0u32;
    // SAFETY: handle and output are valid.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_h264_depth(dec, &mut depth) },
        NV_ERR_STATE
    );

    // Puppet decoder: same parameters through the crate.
    let mut shadow = h264::H264Decoder::new();
    for parameter in &params {
        // SAFETY: the parameter bytes are live; the handle is valid.
        assert_eq!(
            unsafe { ffi::nv_gsp_video_h264_param_nal(dec, support::cbuf(parameter)) },
            NV_OK
        );
        let nal = Nal {
            data: parameter,
            nal_type: parameter[0] & 0x1f,
            ref_idc: (parameter[0] >> 5) & 3,
        };
        shadow
            .param_nal(&nal)
            .expect("crate accepts the parameter set");
    }
    // SAFETY: handle and output are valid.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_h264_depth(dec, &mut depth) },
        NV_OK
    );
    assert_eq!(depth, 8);

    // Derive the layout from the SPS the first slice references.
    let first = Nal {
        data: &picture_nals[0],
        nal_type: picture_nals[0][0] & 0x1f,
        ref_idc: (picture_nals[0][0] >> 5) & 3,
    };
    let mut first_slice = h264::Slice::default();
    h264::parse_slice(first.data, &shadow.sps, &shadow.pps, &mut first_slice)
        .expect("first slice parses");
    let sps = shadow.sps[shadow.pps[first_slice.pps_id as usize].sps_id as usize];
    let layout = h264::layout_for(&sps);
    let addrs = addrs(layout.surface_bytes);
    // SAFETY: handle and const input are valid.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_h264_set_addrs(dec, &addrs) },
        NV_OK
    );

    // The C ABI sees all slices of the file as one buffer; split them again
    // into the two access units (the collector knows the picture boundary).
    // First frame through the FFI, expected frame through the crate.
    let first_picture = picture_table(&picture_nals, &mut shadow);
    assert!(first_picture.1 > 0);
    let first_slices = slice_table(&first_picture.0);
    let mut bitstream = vec![0u8; INPUT_BUFFER_BYTES];
    let mut expected_buffer = vec![0u8; INPUT_BUFFER_BYTES];
    let mut words = vec![0u32; h264::PUSH_WORDS];
    let mut push = NvGspVideoPush::default();
    fresh_abi(&mut push);
    // SAFETY: handle, buffers, slice table and output are valid for the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_h264_push_frame(
                dec,
                support::buf(&mut bitstream),
                first_slices.as_ptr(),
                first_slices.len() as u32,
                words.as_mut_ptr(),
                words.len() as u32,
                &mut push,
            )
        },
        NV_OK
    );
    assert_eq!(push.words, h264::PUSH_WORDS as u32);
    assert_eq!(push.fence, 1);
    assert_eq!(push.hdr.crate_id, 7);
    assert!(push.surface >= 0 && push.surface < h264::NVDEC_H264_SURFACES as i32);

    // The same first picture through the crate.
    let mut setup = h264::PicSetup::default();
    let mut crate_slice = h264::Slice::default();
    let first_nal = Nal {
        data: &first_picture.0[0],
        nal_type: first_picture.0[0][0] & 0x1f,
        ref_idc: (first_picture.0[0][0] >> 5) & 3,
    };
    h264::parse_slice(first_nal.data, &shadow.sps, &shadow.pps, &mut crate_slice)
        .expect("first slice");
    let surface = shadow.begin(&crate_slice, &mut setup).expect("crate begin");
    let crate_layout = h264::layout_for(&shadow.sps[shadow.sps_id as usize]);
    let mut stream = h264::Stream::new(&mut expected_buffer);
    for data in &first_picture.0 {
        let nal = Nal {
            data,
            nal_type: data[0] & 0x1f,
            ref_idc: (data[0] >> 5) & 3,
        };
        stream.push_slice(&nal).expect("stream slice");
    }
    stream.end(&mut setup).expect("stream end");
    let mut crate_words = vec![0u32; h264::PUSH_WORDS];
    let count = h264::push::push(
        &h264_addrs(&addrs),
        &crate_layout,
        shadow.pictures,
        shadow.pictures.wrapping_add(1),
        &mut crate_words,
    )
    .expect("crate push");
    assert_eq!(count, h264::PUSH_WORDS);
    assert_eq!(surface, push.surface);
    assert_eq!(words, crate_words);
    assert_eq!(bitstream, expected_buffer, "input DMA block differs");

    // End, then the second access unit: pictures/fence advance together.
    // SAFETY: handle is valid.
    assert_eq!(unsafe { ffi::nv_gsp_video_h264_end(dec) }, NV_OK);
    shadow.end();
    assert_eq!(shadow.pictures, 1);

    let first_len = first_picture.1;
    let second_picture = &picture_nals[first_len..];
    assert!(!second_picture.is_empty(), "second access unit");
    let second_slices = slice_table(second_picture);
    let mut bitstream2 = vec![0u8; INPUT_BUFFER_BYTES];
    let mut expected_buffer2 = vec![0u8; INPUT_BUFFER_BYTES];
    let mut words2 = vec![0u32; h264::PUSH_WORDS];
    // SAFETY: handle, buffers, slice table and output are valid for the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_h264_push_frame(
                dec,
                support::buf(&mut bitstream2),
                second_slices.as_ptr(),
                second_slices.len() as u32,
                words2.as_mut_ptr(),
                words2.len() as u32,
                &mut push,
            )
        },
        NV_OK
    );
    assert_eq!(push.words, h264::PUSH_WORDS as u32);
    assert_eq!(push.fence, 2);

    let mut setup2 = h264::PicSetup::default();
    let mut second_slice = h264::Slice::default();
    let second_nal = Nal {
        data: &second_picture[0],
        nal_type: second_picture[0][0] & 0x1f,
        ref_idc: (second_picture[0][0] >> 5) & 3,
    };
    h264::parse_slice(second_nal.data, &shadow.sps, &shadow.pps, &mut second_slice)
        .expect("second first slice");
    let surface2 = shadow
        .begin(&second_slice, &mut setup2)
        .expect("crate begin 2");
    let crate_layout2 = h264::layout_for(&shadow.sps[shadow.sps_id as usize]);
    let mut stream2 = h264::Stream::new(&mut expected_buffer2);
    for data in second_picture {
        let nal = Nal {
            data,
            nal_type: data[0] & 0x1f,
            ref_idc: (data[0] >> 5) & 3,
        };
        stream2.push_slice(&nal).expect("stream slice 2");
    }
    stream2.end(&mut setup2).expect("stream end 2");
    let mut crate_words2 = vec![0u32; h264::PUSH_WORDS];
    let count2 = h264::push::push(
        &h264_addrs(&addrs),
        &crate_layout2,
        shadow.pictures,
        shadow.pictures.wrapping_add(1),
        &mut crate_words2,
    )
    .expect("crate push 2");
    assert_eq!(count2, h264::PUSH_WORDS);
    assert_eq!(surface2, push.surface);
    assert_eq!(words2, crate_words2);
    assert_eq!(
        bitstream2, expected_buffer2,
        "second input DMA block differs"
    );

    // SAFETY: handle is valid.
    assert_eq!(unsafe { ffi::nv_gsp_video_h264_end(dec) }, NV_OK);
    shadow.end();
    assert_eq!(shadow.pictures, 2);

    // Short output capacity is refused before the decoder is touched.
    let mut bitstream = vec![0u8; INPUT_BUFFER_BYTES];
    let mut short_words = vec![0u32; h264::PUSH_WORDS - 1];
    // SAFETY: all pointers are valid; capacity is one dword short.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_h264_push_frame(
                dec,
                support::buf(&mut bitstream),
                first_slices.as_ptr(),
                first_slices.len() as u32,
                short_words.as_mut_ptr(),
                short_words.len() as u32,
                &mut push,
            )
        },
        NV_ERR_NO_SPACE
    );
    // SAFETY: zero slices is refused.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_h264_push_frame(
                dec,
                support::buf(&mut bitstream),
                first_slices.as_ptr(),
                0,
                words.as_mut_ptr(),
                words.len() as u32,
                &mut push,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // A truncated SPS is refused as truncated input.
    // SAFETY: the one-byte input is live; the handle is valid.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_h264_param_nal(dec, support::cbuf(&[0x67])) },
        nv_ffi_media::common::NV_ERR_TRUNCATED
    );
    // A fresh handle has no addresses.
    let mut no_addrs: *mut NvGspVideoH264 = core::ptr::null_mut();
    // SAFETY: `no_addrs` is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_h264_create(&mut no_addrs) },
        NV_OK
    );
    for (index, parameter) in params.iter().enumerate() {
        // The first SPS goes in with a 4-byte Annex B start code to exercise
        // the documented tolerance; the rest are plain NAL bytes.
        let prefixed;
        let bytes = if index == 0 {
            prefixed = [&[0u8, 0, 0, 1][..], parameter.as_slice()].concat();
            prefixed.as_slice()
        } else {
            parameter.as_slice()
        };
        // SAFETY: valid handle and input.
        assert_eq!(
            unsafe { ffi::nv_gsp_video_h264_param_nal(no_addrs, support::cbuf(bytes)) },
            NV_OK
        );
    }
    let mut no_addrs_depth = 0u32;
    // SAFETY: handle and output are valid.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_h264_depth(no_addrs, &mut no_addrs_depth) },
        NV_OK
    );
    assert_eq!(no_addrs_depth, 8);
    // SAFETY: all pointers are valid; the handle has no address set.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_h264_push_frame(
                no_addrs,
                support::buf(&mut bitstream),
                first_slices.as_ptr(),
                first_slices.len() as u32,
                words.as_mut_ptr(),
                words.len() as u32,
                &mut push,
            )
        },
        NV_ERR_STATE
    );

    // Destroy and null-argument handling.
    // SAFETY: `no_addrs` is a live handle.
    assert_eq!(unsafe { ffi::nv_gsp_video_h264_destroy(no_addrs) }, NV_OK);
    // SAFETY: `dec` is a live handle.
    assert_eq!(unsafe { ffi::nv_gsp_video_h264_destroy(dec) }, NV_OK);
    // SAFETY: null handle is refused.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_h264_destroy(core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle is refused.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_h264_create(core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null handle is refused.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_h264_end(core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
}

/// Splits the flattened NAL list into the first access unit.
fn picture_table(nals: &[Vec<u8>], decoder: &mut h264::H264Decoder) -> (Vec<Vec<u8>>, usize) {
    let mut picture = Vec::new();
    let mut previous: Option<h264::Slice> = None;
    for data in nals {
        let nal = Nal {
            data,
            nal_type: data[0] & 0x1f,
            ref_idc: (data[0] >> 5) & 3,
        };
        let mut slice = h264::Slice::default();
        h264::parse_slice(nal.data, &decoder.sps, &decoder.pps, &mut slice).expect("slice");
        if decoder.new_picture(previous.as_ref(), &slice) && !picture.is_empty() {
            break;
        }
        picture.push(data.clone());
        previous = Some(slice);
    }
    let count = picture.len();
    (picture, count)
}

#[test]
fn hevc_decoder_matches_the_crate() {
    let (params, flattened, counts) = collect_hevc("hevc_ip.h265");
    assert!(params.len() >= 2, "SPS + PPS");
    assert_eq!(counts.len(), 2);

    let mut dec: *mut NvGspVideoHevc = core::ptr::null_mut();
    // SAFETY: `dec` is writable.
    assert_eq!(unsafe { ffi::nv_gsp_video_hevc_create(&mut dec) }, NV_OK);
    assert!(!dec.is_null());
    let mut depth = 0u32;
    // SAFETY: handle and output are valid.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_hevc_depth(dec, &mut depth) },
        NV_ERR_STATE
    );
    for (index, parameter) in params.iter().enumerate() {
        // The first SPS carries a 3-byte start code.
        let prefixed;
        let bytes = if index == 0 {
            prefixed = [&[0u8, 0, 1][..], parameter.as_slice()].concat();
            prefixed.as_slice()
        } else {
            parameter.as_slice()
        };
        // SAFETY: valid handle and input.
        assert_eq!(
            unsafe { ffi::nv_gsp_video_hevc_param_nal(dec, support::cbuf(bytes)) },
            NV_OK
        );
    }
    // SAFETY: handle and output are valid.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_hevc_depth(dec, &mut depth) },
        NV_OK
    );
    assert_eq!(depth, 8);

    // First access unit.
    let boundary = counts[0];
    assert!(boundary > 0 && boundary < flattened.len());
    let first_unit = &flattened[..boundary];
    let first_slices = slice_table(first_unit);

    // Layout from the active SPS of the first unit.
    let mut shadow = hevc::HevcDecoder::new();
    for parameter in &params {
        shadow.param_nal(parameter).expect("parameter");
    }
    let mut first_slice = hevc::Slice::default();
    hevc::parse_slice(&first_unit[0], &shadow.sps, &shadow.pps, &mut first_slice)
        .expect("first slice");
    let sps = shadow.sps[shadow.pps[first_slice.pps_id as usize].sps_id as usize];
    let layout = hevc::layout_for(&sps);
    let addrs = addrs(layout.surface_bytes);
    // SAFETY: handle and const input are valid.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_hevc_set_addrs(dec, &addrs) },
        NV_OK
    );

    let mut bitstream = vec![0u8; INPUT_BUFFER_BYTES];
    let mut words = vec![0u32; hevc::PUSH_WORDS];
    let mut push = NvGspVideoPush::default();
    fresh_abi(&mut push);
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_hevc_push_frame(
                dec,
                support::buf(&mut bitstream),
                first_slices.as_ptr(),
                first_slices.len() as u32,
                words.as_mut_ptr(),
                words.len() as u32,
                &mut push,
            )
        },
        NV_OK
    );
    assert_eq!(push.words, hevc::PUSH_WORDS as u32);
    assert_eq!(push.fence, 1);
    assert_eq!(push.hdr.crate_id, 7);

    // Crate path for the same unit.
    let mut expected_buffer = vec![0u8; INPUT_BUFFER_BYTES];
    let mut setup = hevc::PicSetup::default();
    let mut slice = hevc::Slice::default();
    hevc::parse_slice(&first_unit[0], &shadow.sps, &shadow.pps, &mut slice).expect("first slice");
    let surface = shadow
        .begin(&slice, &mut expected_buffer, &mut setup)
        .expect("crate begin");
    let crate_layout = hevc::layout_for(&shadow.sps[shadow.sps_id as usize]);
    let mut stream = h264::Stream::new(&mut expected_buffer);
    for data in first_unit {
        let nal = Nal {
            data,
            nal_type: (data[0] >> 1) & 0x3f,
            ref_idc: (data[0] >> 5) & 3,
        };
        stream.push_slice(&nal).expect("stream slice");
    }
    shadow
        .stream_end(&mut stream, &mut setup)
        .expect("stream end");
    let mut crate_words = vec![0u32; hevc::PUSH_NEED];
    let count = hevc::push::push(
        &hevc_addrs(&addrs),
        &crate_layout,
        shadow.pictures,
        shadow.pictures.wrapping_add(1),
        &mut crate_words,
    )
    .expect("crate push");
    assert_eq!(count, hevc::PUSH_WORDS);
    assert_eq!(surface, push.surface);
    assert_eq!(words, crate_words[..hevc::PUSH_WORDS]);
    assert_eq!(bitstream, expected_buffer, "input DMA block differs");
    shadow.end();

    // End is a no-op when no picture is open; both allow it.
    // SAFETY: handle is valid.
    assert_eq!(unsafe { ffi::nv_gsp_video_hevc_end(dec) }, NV_OK);
    shadow.end();

    // Guards.
    let mut bitstream = vec![0u8; INPUT_BUFFER_BYTES];
    let mut short = vec![0u32; hevc::PUSH_WORDS - 1];
    // SAFETY: valid pointers, one dword short.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_hevc_push_frame(
                dec,
                support::buf(&mut bitstream),
                first_slices.as_ptr(),
                first_slices.len() as u32,
                short.as_mut_ptr(),
                short.len() as u32,
                &mut push,
            )
        },
        NV_ERR_NO_SPACE
    );
    // SAFETY: a two-byte non-slice is refused by the NAL check.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_hevc_param_nal(dec, support::cbuf(&[0x42])) },
        NV_ERR_BAD_ARGUMENT
    );

    // Destroy.
    // SAFETY: `dec` is a live handle.
    assert_eq!(unsafe { ffi::nv_gsp_video_hevc_destroy(dec) }, NV_OK);
}

#[test]
fn engine_payloads_match_the_crate() {
    for index in 0..engine::VIDEO_ENGINE_COUNT {
        let mut descriptor = NvGspVideoEngine::default();
        fresh_abi(&mut descriptor);
        // SAFETY: output is writable.
        assert_eq!(
            unsafe { ffi::nv_gsp_video_engine_descriptor(index as u32, &mut descriptor) },
            NV_OK
        );
        let expected = engine::VIDEO_ENGINES[index];
        let name = &descriptor.name;
        let end = name
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(name.len());
        assert_eq!(&name[..end], expected.name.as_bytes());
        assert_eq!(descriptor.engine_type, expected.engine_type);
        assert_eq!(descriptor.obj_class, expected.obj_class);
        assert_eq!(descriptor.eng_desc, expected.eng_desc);
        assert_eq!(descriptor.handle_base, expected.handle_base);
        assert_eq!(descriptor.chid, expected.chid);
    }
    let mut descriptor = NvGspVideoEngine::default();
    // SAFETY: output is writable; index 3 does not exist.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_engine_descriptor(3, &mut descriptor) },
        NV_ERR_NOT_FOUND
    );

    // Channel allocation payload.
    let mut bytes = [0u8; 368];
    let mut written = 0u64;
    // SAFETY: output and count are writable.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_channel_params(
                engine::H_VASPACE,
                0,
                0x1000,
                512,
                engine::ENGINE_TYPE_NVDEC0,
                support::buf(&mut bytes),
                &mut written,
            )
        },
        NV_OK
    );
    assert_eq!(written, 368);
    assert_eq!(
        bytes,
        engine::build_channel_alloc_params(
            engine::H_VASPACE,
            0,
            0x1000,
            512,
            engine::ENGINE_TYPE_NVDEC0,
        )
        .expect("valid channel params")
        .to_bytes()
    );
    // SAFETY: invalid vaspace handle is refused.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_channel_params(
                0,
                0,
                0x1000,
                512,
                engine::ENGINE_TYPE_NVDEC0,
                support::buf(&mut bytes),
                &mut written,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    let mut short = [0u8; 367];
    // SAFETY: output is one byte short.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_channel_params(
                engine::H_VASPACE,
                0,
                0x1000,
                512,
                engine::ENGINE_TYPE_NVDEC0,
                support::buf(&mut short),
                &mut written,
            )
        },
        NV_ERR_NO_SPACE
    );

    // Falcon promote, all three variants.
    for variant in 0..3u32 {
        let mut bytes = [0u8; 560];
        let mut written = 0u64;
        // SAFETY: output and count are writable.
        assert_eq!(
            unsafe {
                ffi::nv_gsp_video_falcon_promote(
                    engine::ENGINE_TYPE_NVDEC0,
                    engine::H_CLIENT,
                    5,
                    0xc0d2_006f,
                    0x200000,
                    0x200000,
                    0x10000,
                    variant,
                    support::buf(&mut bytes),
                    &mut written,
                )
            },
            NV_OK
        );
        assert_eq!(written, 560);
        let mut expected = [0u8; 560];
        assert!(engine::build_falcon_promote(
            engine::ENGINE_TYPE_NVDEC0,
            engine::H_CLIENT,
            5,
            0xc0d2_006f,
            0x200000,
            0x200000,
            0x10000,
            &mut expected,
            engine::PromoteVariant::ALL[variant as usize],
        ));
        assert_eq!(bytes, expected);
    }
    // SAFETY: variant 3 does not exist.
    let mut promote = [0u8; 560];
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_falcon_promote(
                1,
                1,
                1,
                1,
                0x1000,
                0x1000,
                0x1000,
                3,
                support::buf(&mut promote),
                &mut written,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // Zero size is refused by the builder.
    // SAFETY: output is large enough; size 0 is invalid.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_falcon_promote(
                1,
                1,
                1,
                1,
                0x1000,
                0x1000,
                0,
                2,
                support::buf(&mut promote),
                &mut written,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );

    // Video object parameters.
    let mut object = [0u8; 12];
    // SAFETY: output and count are writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_object_params(1, support::buf(&mut object), &mut written) },
        NV_OK
    );
    assert_eq!(written, 12);
    assert_eq!(object, engine::build_video_object_params(1));

    // DEVICE_INFO2 walk.
    let make = |ty: u32, inst: u32, runlist: u32| -> [u32; 3] {
        [
            (ty << 24) | (inst << 16) | 0x8000_0000,
            0x8000_0000,
            runlist,
        ]
    };
    let mut rows = Vec::new();
    rows.extend_from_slice(&make(0x10, 0, 0x0020_0000));
    rows.extend_from_slice(&make(0x0e, 0, 0x0020_0800));
    rows.extend_from_slice(&make(0x16, 0, 0x0020_1000));
    for (dev_type, expected) in [
        (0x10u32, Some(0x0020_0000u32)),
        (0x0e, Some(0x0020_0800)),
        (0x16, Some(0x0020_1000)),
        (0x13, None),
    ] {
        let mut runlist = 0u32;
        // SAFETY: rows and output are valid.
        let status = unsafe {
            ffi::nv_gsp_video_find_runlist(
                rows.as_ptr(),
                rows.len() as u32,
                dev_type,
                0,
                &mut runlist,
            )
        };
        match expected {
            Some(value) => {
                assert_eq!(status, NV_OK);
                assert_eq!(runlist, value);
                assert_eq!(engine::find_runlist(&rows, dev_type, 0), Some(value));
            }
            None => assert_eq!(status, NV_ERR_NOT_FOUND),
        }
    }
    // A truncated row list has no complete record.
    let mut runlist = 0u32;
    // SAFETY: two rows are readable; the third would be incomplete.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_find_runlist(rows.as_ptr(), 2, 0x10, 0, &mut runlist) },
        NV_ERR_NOT_FOUND
    );

    // CHRAM / runlist tokens.
    let chcfg = 0x0080_0004 | 4;
    let mut entry = 0u32;
    // SAFETY: output is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_chram_entry(chcfg, 5, &mut entry) },
        NV_OK
    );
    assert_eq!(entry, engine::chram_entry(chcfg, 5).unwrap());
    // SAFETY: output is writable; channel 16 is out of range.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_chram_entry(chcfg, 16, &mut entry) },
        NV_ERR_NOT_FOUND
    );
    let dbcfg = 3 << 16;
    let mut token = 0u32;
    // SAFETY: output is writable.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_runlist_token(dbcfg, 5, &mut token) },
        NV_OK
    );
    assert_eq!(token, engine::runlist_token(dbcfg, 5));
    assert_eq!(token, 0x0003_0005);
}

fn nvenc_addrs() -> NvGspVideoNvencAddrs {
    let mut addrs = NvGspVideoNvencAddrs {
        setup: 0x2b00_0000_00,
        status: 0x2b00_1000_00,
        bitstream: 0x2b00_2000_00,
        input: 0x2b01_0000_00,
        recon: 0x2b02_0000_00,
        history: 0x2b03_0000_00,
        coloc: 0x2b04_0000_00,
        scratch: 0x2b05_0000_00,
        mepred: 0x2b06_0000_00,
        subchannel: 3,
        reserved: 0,
        ..NvGspVideoNvencAddrs::default()
    };
    fresh_abi(&mut addrs);
    addrs
}

fn crate_nvenc_addrs(a: &NvGspVideoNvencAddrs) -> nvenc::Addresses {
    nvenc::Addresses {
        setup: a.setup,
        status: a.status,
        bitstream: a.bitstream,
        input: a.input,
        recon: a.recon,
        history: a.history,
        coloc: a.coloc,
        scratch: a.scratch,
        mepred: a.mepred,
        subchannel: a.subchannel,
    }
}

#[test]
fn encoder_matches_the_crate() {
    let mut enc: *mut nv_ffi_media::video::NvGspVideoEncoder = core::ptr::null_mut();
    // SAFETY: `enc` is writable.
    assert_eq!(unsafe { ffi::nv_gsp_video_encoder_create(&mut enc) }, NV_OK);
    assert!(!enc.is_null());

    // Unconfigured handles refuse a push.
    let mut words = [0u8; 52 * 4];
    let mut count = 0u32;
    // SAFETY: all pointers are valid; no configuration yet.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_encoder_push(
                enc,
                0,
                7,
                &nvenc_addrs(),
                0,
                support::buf(&mut words),
                52,
                &mut count,
            )
        },
        NV_ERR_STATE
    );

    // Configure 320x240, the oracle's NVENC configuration.
    // SAFETY: handle is valid.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_encoder_configure(enc, 320, 240, 26, 30, 0, 0) },
        NV_OK
    );
    // qp 52 is outside 0..=51.
    // SAFETY: handle is valid.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_encoder_configure(enc, 320, 240, 52, 30, 0, 0) },
        NV_ERR_BAD_ARGUMENT
    );

    let config = nvenc::Config {
        width: 320,
        height: 240,
        qp: 26,
        fps: 30,
        ipcm: 0,
        block_height: 0,
    };
    let layout = nvenc::layout_init(&config).expect("valid NVENC config");
    let addrs = nvenc_addrs();

    // words_cap is the header's 52, not the crate's 64-dword scratch bound.
    let mut words = [0u8; 52 * 4];
    let mut count = 0u32;
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_encoder_push(
                enc,
                0,
                7,
                &addrs,
                0,
                support::buf(&mut words),
                52,
                &mut count,
            )
        },
        NV_OK
    );
    assert_eq!(count, 52);
    let mut expected = [0u32; 64];
    let expected_count = nvenc::push(
        &crate_nvenc_addrs(&addrs),
        &layout,
        0,
        7,
        PushSkip(0),
        &mut expected,
    )
    .expect("crate push");
    assert_eq!(expected_count, 52);
    for (index, word) in expected[..expected_count].iter().enumerate() {
        assert_eq!(support::get32(&words, index * 4), *word);
    }

    // Skip bits flow through unchanged (header value 3).
    let mut skipped = [0u8; 52 * 4];
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_encoder_push(
                enc,
                1,
                8,
                &addrs,
                3,
                support::buf(&mut skipped),
                52,
                &mut count,
            )
        },
        NV_OK
    );
    let mut expected = [0u32; 64];
    let expected_count = nvenc::push(
        &crate_nvenc_addrs(&addrs),
        &layout,
        1,
        8,
        PushSkip(3),
        &mut expected,
    )
    .expect("crate push with skip");
    for (index, word) in expected[..expected_count].iter().enumerate() {
        assert_eq!(support::get32(&skipped, index * 4), *word);
    }

    // A fence of zero is refused by the crate.
    // SAFETY: all pointers are valid; fence 0 is invalid.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_encoder_push(
                enc,
                0,
                0,
                &addrs,
                0,
                support::buf(&mut words),
                52,
                &mut count,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // Capacity below the written count is refused.
    // SAFETY: all pointers are valid; capacity is one word short.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_encoder_push(
                enc,
                0,
                7,
                &addrs,
                0,
                support::buf(&mut words),
                51,
                &mut count,
            )
        },
        NV_ERR_NO_SPACE
    );

    // Status decode: the crate's unit-test status block, one 3-byte-start
    // code IDR slice of 8 bytes.
    let mut status = [0u8; 4096];
    support::put32(&mut status, 0, 7);
    support::put32(&mut status, 8, 8 * 8);
    support::put16(&mut status, 16, 3);
    support::put16(&mut status, 18, 1);
    support::put32(&mut status, 128, 0);
    support::put32(&mut status, 132, 8);
    let bitstream = [0u8, 0, 1, 0x65, 1, 2, 3, 4];
    let mut bytes = 0u32;
    let mut slices = 0u32;
    // SAFETY: all pointers are valid for the call.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_encoder_result(
                status.as_ptr(),
                status.len(),
                7,
                bitstream.as_ptr(),
                bitstream.len(),
                &mut bytes,
                &mut slices,
            )
        },
        NV_OK
    );
    let (expected_bytes, expected_slices) =
        nvenc::result(&status, 7, &bitstream).expect("crate result");
    assert_eq!(bytes as usize, expected_bytes);
    assert_eq!(slices as usize, expected_slices);
    assert_eq!(slices, 8);

    // Wrong picture index is refused.
    // SAFETY: all pointers are valid; picture 6 does not match the status.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_encoder_result(
                status.as_ptr(),
                status.len(),
                6,
                bitstream.as_ptr(),
                bitstream.len(),
                &mut bytes,
                &mut slices,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );

    // Null/short argument handling.
    // SAFETY: null handle is refused.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_encoder_configure(core::ptr::null_mut(), 16, 16, 0, 1, 0, 0) },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null out_count is refused.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_encoder_push(
                enc,
                0,
                7,
                &addrs,
                0,
                support::buf(&mut words),
                52,
                core::ptr::null_mut(),
            )
        },
        NV_ERR_BAD_ARGUMENT
    );
    // SAFETY: null outputs are refused.
    assert_eq!(
        unsafe {
            ffi::nv_gsp_video_encoder_result(
                status.as_ptr(),
                status.len(),
                7,
                bitstream.as_ptr(),
                bitstream.len(),
                core::ptr::null_mut(),
                &mut slices,
            )
        },
        NV_ERR_BAD_ARGUMENT
    );

    // Destroy.
    // SAFETY: `enc` is a live handle.
    assert_eq!(unsafe { ffi::nv_gsp_video_encoder_destroy(enc) }, NV_OK);
    // SAFETY: null handle is refused.
    assert_eq!(
        unsafe { ffi::nv_gsp_video_encoder_destroy(core::ptr::null_mut()) },
        NV_ERR_BAD_ARGUMENT
    );
}

#[test]
fn null_arguments_are_refused() {
    let mut empty = [0u8; 0];
    // SAFETY: every pointer here is null.
    unsafe {
        assert_eq!(
            ffi::nv_gsp_video_h264_param_nal(core::ptr::null_mut(), support::empty_cbuf()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            ffi::nv_gsp_video_hevc_destroy(core::ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            ffi::nv_gsp_video_engine_descriptor(0, core::ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            ffi::nv_gsp_video_chram_entry(0, 0, core::ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            ffi::nv_gsp_video_runlist_token(0, 0, core::ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
        assert_eq!(
            ffi::nv_gsp_video_object_params(0, support::buf(&mut empty), core::ptr::null_mut()),
            NV_ERR_BAD_ARGUMENT
        );
    }
}
