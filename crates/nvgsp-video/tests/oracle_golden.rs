//! Compares the port against `tests/data/oracle.golden`, which the *shipped C
//! code* produced (`tools/oracle/oracle.c` + `nvdec/*.c` + `nvenc_h264.c`).
//!
//! One line at a time, so a disagreement names the exact picture.
#![allow(
    clippy::field_reassign_with_default,
    clippy::drop_non_drop,
    clippy::unnecessary_map_or
)]

mod common;

#[test]
fn golden_oracle_output_matches() {
    let mut out: Vec<String> = Vec::new();
    out.push(format!(
        "SIZES h264pic {} hevcpic {} status {} dpb {} pic_stat {} slice_stat {}",
        nvgsp_video::h264::PIC_SETUP_BYTES,
        nvgsp_video::hevc::PIC_SETUP_BYTES,
        nvgsp_video::h264::NVDEC_STATUS_BYTES,
        nvgsp_video::h264::DPB_ENTRY_BYTES,
        nvgsp_video::nvenc::PIC_STAT_BYTES,
        nvgsp_video::nvenc::SLICE_STAT_BYTES
    ));
    let pairs = [
        ("base_ip", "hevc_ip"),
        ("high_cqm", "main_b_scaling"),
        ("mbaff_tff", "hevc_ip"),
        ("main_b", "hevc_b"),
    ];
    for (h264, hevc) in pairs {
        common::h264_run(h264, &mut out);
        common::hevc_run(hevc, &mut out);
    }
    common::nvenc_run(&mut out);

    let golden = common::golden_lines();
    let n = golden.len().min(out.len());
    for i in 0..n {
        assert_eq!(
            out[i],
            golden[i],
            "line {} differs from the C oracle\n  rust:   {}\n  oracle: {}",
            i + 1,
            out[i],
            golden[i]
        );
    }
    assert_eq!(
        out.len(),
        golden.len(),
        "line count: rust {} vs oracle {}",
        out.len(),
        golden.len()
    );
}
