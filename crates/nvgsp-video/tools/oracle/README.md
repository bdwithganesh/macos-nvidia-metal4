# Golden-vector oracle

`oracle.c` is the reference implementation for `tests/data/oracle.golden`. It
links the *shipped C sources* (`nvdec/h264_parse.c`, `nvdec/hevc_parse.c`,
`nvdec/nvdec_h264.c`, `nvdec/nvdec_hevc.c`, `nvenc/nvenc_h264.c`) and prints:

| line | what |
|---|---|
| `SIZES` | `sizeof` of the C structures the port serializes |
| `CFG` | SPS/layout derived values per vector |
| `SPSSCALE` / `PPSCALE` | FNV-1a of the parsed scaling matrices |
| `PIC` | per picture: surface, POC, field flags, reference marks, `refs`, FNV of the 764/276-byte picture setup, FNV of the method dwords, slice/stream counts, `CurrPicIdx`, `pic_init_qp_minus26` |
| `OUT` | output (display) order |
| `TOTAL` | picture count, max slices per picture, MMCO count |
| `SETUP` / `SF` | NVENC picture setup, field by field |
| `PUSH` | NVENC method dwords for the bring-up `push_skip` combinations |
| `HEADERS` | NVENC SPS/PPS bytes |
| `PACK` | FNV of the packed NV12 block-linear surface |
| `RESULT` | NVENC status decoding (valid slice + each rejection) |

`tests/oracle_golden.rs` replays the same driving loop through the Rust port and
compares line by line.

## Regenerate

```powershell
pwsh -File crates/nvgsp-video/tools/oracle/regen.ps1
```

Optional arguments: `-Src <driver source root>`, `-Vectors <tests root>`.
The script needs `clang` (from the LLVM install) and a vectors directory that
contains the `.h264`/`.h265` files listed in `oracle.c`'s `pairs[]`.

## Target ABI

`oracle.c` runs on Windows, where MSVC's bit-field rules make
`nvenc_h264_drv_pic_setup_s` 524 bytes instead of the macOS 512 (the comment at
the top of `nvenc_h264.c` warns about exactly this). Therefore:

* the NVENC setup is compared **field by field** (`SF` lines), not as bytes;
* the five `*_control_offset` values that the C code derives with `offsetof` are
  not part of the golden - `lp64_layout.c` pins them for the real target and
  `tests/units.rs` asserts the port uses 512/640/832/960/1152.

Everything else in the golden is ABI independent (integers, method dwords, byte
streams). The 764-byte NVDEC H.264 setup is compared as bytes because its LP64
and MSVC layouts agree; that comparison is what caught no differences at all,
which is itself evidence that the port's packing is right.

## LP64 assertions

```powershell
clang -target x86_64-apple-darwin -ffreestanding -std=c99 -fsyntax-only `
      -I <dir with nvdec_drv.h/venc_drv.h/nvenc_h264.h> lp64_layout.c
```

Every `offsetof` the Rust serializers use must equal the constant in
`src/*/pic_setup.rs` / `src/nvenc/h264.rs`.
