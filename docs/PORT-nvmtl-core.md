# PORT — nvmtl-core

Pure logic carved out of the NVIDIA Metal driver (`NVMTLDriver`).

- Crate: `crates/nvmtl-core`
- Authoritative source (read-only):
  `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVMTLDriver\`
  — `NVMTLCompiler.m`, `NVMTLDevice.m`, `NVMTL4.m`, `NVMTLGsp.m`,
  `NVMTLTexHw.m`
- Verify with: `cargo test -p nvmtl-core`
- Lint: `cargo clippy -p nvmtl-core --all-targets`
- Properties: safe Rust (`#![forbid(unsafe_code)]`), no dependencies, no
  `std::fs`, no environment reads, no ObjC/Metal/IOKit symbols.

The crate does not contain a single framework call. Everything here is the
arithmetic and bit packing that the ObjC driver performs around its object
graph. §10 lists the boundary that stays in the shim.

---

## 1. Source map

Line ranges are for the current Windows export of the sources
(`NVMTLCompiler.m` 1546 lines, `NVMTLDevice.m` 8736, `NVMTL4.m` 1887,
`NVMTLGsp.m` 2994, `NVMTLTexHw.m` 460).

### 1.1 `NVMTLCompiler.m` → `src/cache.rs`

| C lines | C symbol | Rust item |
|---:|---|---|
| 41-46 | `NAKC_PATH`, `NV_AIR_CACHE_SCHEMA`, `GLSLANG_PATH` | `NV_AIR_CACHE_SCHEMA` |
| 71-80 | `nvCompilerStat` (nakc, else bundled `libnakc.dylib`) | input `CacheStamp`; the `stat` call is shim-bound |
| 208-221 | cache comment + `nvSafeCacheFile` | `safe_cache_file`, `CacheError::UnsafeCacheFile` |
| 226-228 | sandbox query constants | `SANDBOX_OP_FILE_WRITE_CREATE`, `SANDBOX_FILTER_PATH`, `SANDBOX_CHECK_NO_REPORT` |
| 230-273 | `nvCacheDir` | `user_cache_dir`, `fallback_cache_dir`, `cache_probe_name`, `CACHE_DIR_MODE`, `CACHE_PROBE_MODE`, `CacheError::NoWritableCacheDir` |
| 275-286 | `cachePath` | `glsl_cache_key`, `cache_file_name`, `cache_path` |
| 288-295 | `compileNak` cache hit | `glsl_cache_reusable` |
| 296-333 | compile, write-back, scratch cleanup | publish/tail rules documented; process work is shim-bound |
| 337-340 | `nvNakLayoutOK` | `nak_layout_ok` |
| 342-357 | `nvBundledKey` | `bundled_cache_key` |
| 370-400 | `nvCompileGLSL` header + magic + alignment | `NakHeader::parse(bytes, true)`, `NAK_MAGIC`, `NAK_HEADER_BYTES` |
| 1316-1338 | `nvCompileAir` key and in-memory cache | `air_cache_key` |
| 1340-1352 | `.nak` + `.nak.abi` pair gate | `air_cache_reusable` |
| 1353-1459 | `nakc` invocation, auto-link, publish order | `PUBLISH_ORDER`, `publish_rename_ok`, `ENOENT`; process work shim-bound |
| 1460-1473 | AIR header, SPH, `sampleShading` | `NakHeader::parse(bytes, false)`, `NakHeader::payload_range` |
| 1480-1513 | `.abi` line parser | `AbiRecord::parse`, `objc_int_value`, `strtoull_hex`, `check_cdata_len`, `cdata_dword`, `nconst_samp` |
| 1520-1545 | `nvKernelForBlock` | `kernel_variant_key`, `kernel_variant_needed` |

### 1.2 `NVMTLTexHw.m` → `src/texhw.rs`

| C lines | C symbol | Rust item |
|---:|---|---|
| 54-58 | `put` | `put_bits` / `get_bits` |
| 60-134 | `kFmts` | `TIC_FORMATS`, `TicFormat`, `PixelFormat` |
| 135-137 | `nvFormatBlockDim` | `format_block_dim` |
| 139-192 | `ticBuild` | `tic_build`, `TicDesc` |
| 201-220 | `nvTicSwizzle` | `tic_apply_swizzle`, `Swizzle` |
| 229-234 | `ufix48` | `ufix48` |
| 236-287 | `nvTscAllocAniso` | `tsc_descriptor`, `TscDesc` |
| 289-298 | `addrMode` | `addr_mode`, `AddressMode` |
| 300-314 | `nvTscAlloc` | `sampler_desc` |
| 323-348 | constexpr sampler word, `half2f`, `nvTscFromAirBits` | `half2f`, `tsc_from_air_bits` |
| 350-387 | `ilog2ceil`, `nvTexLayoutInit` / `nvTexLayoutInitBlk` | `ilog2ceil`, `tex_layout`, `TexLayout` |
| 389-437 | `nvTicAllocBL` | `tic_build_bl`, `TicBlDesc` |
| 439-460 | `nvFormatIntKind` / `nvFormatBytes` | `format_int_kind`, `format_bytes` |

### 1.3 `NVMTLDevice.m` → `src/limits.rs`, `src/texhw.rs`, `src/state.rs`, `src/push.rs`, `src/nv4.rs`

| C lines | C symbol | Rust item |
|---:|---|---|
| 454-462 | `nvBd`, `nvEw`, `nvEh`, `nvTexSpan` | `format_block_dim`; span math in `buffer_2d_span` |
| 468-501 | `nvZetaFormat`, `nvZetaKind`, `nvZetaBytes` | `zeta_format`, `zeta_kind`, `zeta_bytes` |
| 503-517 | `nvSampleLayout` | `sample_layout`, `SampleLayout` |
| 519-533 | `nvTexFormat` | `legacy_format_code` |
| 535-556 | `nvTexRegionFits` | `texture_region_fits`, `texture_region_fits_level` |
| 620-629 | `nvTicType` | `texture_type_tic`, `TextureType` |
| 1035-1036, 1116-1117, 6520-6522, 7320-7336 | texture descriptor gates | `texture_limits_ok`, `texture_allocation_ok`, `texture_sample_count_ok` |
| 1132-1184 | archive error + descriptor key | `ArchiveError`, `ArchiveDescriptor`, `archive_descriptor_key` (in `nv4`) |
| 1186-1302 | `NVMTLBinaryArchive` manifest | `archive_manifest_ok`, `ARCHIVE_KEYS`, `ARCHIVE_MAGIC`, `ARCHIVE_VERSION` |
| 1382-1443 | counter heap / sample buffer / record | `counter_heap_range_ok`, `counter_sample_range_ok`, `counter_index_ok`, `counter_copy_len`, `COUNTER_RECORD_BYTES` |
| 2519-2538 | `nvDispatchSizeOK` | `dispatch_size_ok`, `LimitError::DispatchSize` |
| 2698-2730 | `dispatchThreads` / `dispatchThreadgroups` | `dispatch_threadgroups_grid`, `size_usable` |
| 2759-2765 | `maxTotalThreadsPerThreadgroup`, `threadExecutionWidth` | `max_total_threads_per_threadgroup`, `THREAD_EXECUTION_WIDTH` |
| 2770-2798 | `nvColorTargetFormat` | `color_target_format` |
| 2800-2835 | `nvVertexFormat` | `vertex_format`, `VertexFormat`, `VertexAttr`, `VertexType` |
| 2837-2857 | `nvBlendFactor` / `nvBlendOp` | `blend_factor`, `blend_op`, `BlendFactor`, `BlendOperation` |
| 2920-3008 | `nvStagePush` | `StageShape`, `StagePushLayout`, `stage_push_layout`, `fill_stage_push` |
| 3016-3032 | `nvZetaPitch`, `nvZetaEnsure` | `zeta_pitch`, `zeta_block_height_log2`, `zeta_rows` |
| 3316-3318 | draw topology table | `topology`, `TOPOLOGY`, `TOPOLOGY_PATCH` |
| 3784-3860 | `nvResourcePush`, `nvClearWord`, `nvClearWordFmt` | `ResourcePushLayout`, `TextureInfo`, `TexturePush`, `fill_resource_push`, `clear_word`, `clear_word_fmt` |
| 4733-4746 | `nvCopy2DFrom` span guards | `buffer_2d_span`, `copy_2d_fits` |
| 6273-6274, 6286 | device limits | `MAX_THREADS_PER_THREADGROUP`, `MAX_THREADGROUP_MEMORY_LENGTH`, `device_supports_sample_count` |
| 6305-6319 | counter sample buffer gate | `counter_sample_buffer_ok`, `MAX_COUNTER_SAMPLES` |
| 6343 | `isDepth24Stencil8PixelFormatSupported` | `depth24_stencil8_supported` |
| 6362-6368 | 4 GiB buffer gate | `max_buffer_length_ok`, `MAX_BUFFER_LENGTH` |
| 8698 | `maxBufferLength` | `MAX_BUFFER_LENGTH` |

`nvM4IndexSize` / `nvM4IndexCountFits` / `nvM4IndexRangeFits` live in
`NVMTL4.m` and are mapped to `limits.rs`.

### 1.4 `NVMTL4.m` → `src/nv4.rs`, `src/limits.rs`

| C lines | C symbol | Rust item |
|---:|---|---|
| 121-138 | `nvM4DisabledError`, `nvM4UnsupportedError`, `nvM4BadDescriptorError` | `Mtl4Error` |
| 144-157 | `nvM4ResolveAddress` | `resolve_address`, `resolve_indirect` |
| 159-182 | index size/count/range | `limits::{index_size, index_count_fits, index_range_fits}` |
| 184-187 | `nvM4SizeUsable` | `limits::size_usable` |
| 233-298 | `NVMTL4ArgumentTable` | `ArgumentTable`, `ArgTableError`, `AddressOutcome` |
| 365-375 | compute `setBytes` gate | `limits::set_bytes_ok` |
| 382-405 | `nvApplyTable` | `APPLY_PLAN`, `ApplyPlan` |
| 406-428 | `dispatchThreads` / `dispatchThreadgroups` | `limits::size_usable` |
| 474-511 | indirect argument sizes | `IndirectKind`, `resolve_indirect` |
| 799-834 | draw indirect sizes | `INDIRECT_INDEXED_DRAW_BYTES`, `INDIRECT_DRAW_BYTES` |
| 1284-1317 | counter heap resolve | `counter_destination`, `counter_copy_len` |

`NVMTL4Compiler`'s `newLibrary…` / `new…PipelineState…` methods only check
`metal4OptIn` and forward ObjC descriptors to the Metal 3 compiler; they
contain no layout arithmetic, so there is nothing pure to port. The
argument-table state is the only MTL4 storage the driver owns.

### 1.5 `NVMTLGsp.m` → `src/method.rs`, `src/gsp.rs`, `src/texhw.rs`

| C lines | C symbol | Rust item |
|---:|---|---|
| 19-49 | arena, staging, `mthd`, CE constants | `method::CE_*`, `method::mthd`, `method_header` |
| 36-38 | `nvMapType` | `gsp::map_type` |
| 205-223 | `nv615BlBytes`, `nv615BlOffset` | `texhw::{bl_bytes, bl_offset}`, `Bl` |
| 232-266 | `nv615BlCopy` (gob 4 planar) | `texhw::bl_offset_gob4` |
| 22-23, 590 | selector enum | `gsp::Selector` |
| 306-334 | `nv615Alloc` | `gsp::Native615Alloc`, `kind_word`, `reply_ok` |
| 362-394 | `callMethod` recovery | `gsp::{decide_recovery, Recovery}` |
| 415-430 | `nvGspOwnChannel` | `gsp::OwnChannel` |
| 451-494 | `nvGr615WaitSeq`, `nv615Submit` | `gsp::{Native615Wait, Native615Submit}` |
| 496-515 | `nvGspStaging` | `gsp::{MemAlloc, VaBindObj, Segment}` |
| 588-610 | user VA constants, `nv615WrapCpu` | `gsp::{NVGSP_USER_VA_*, MAX_USER_BUFS}`, `handle_kind`, `handle_index` |
| 700-870 | handle flags, free/reuse | `HANDLE_*`, `HandleKind` |
| 1562-1587 | `ceSubmit` | `gsp::{ExecSegments, CeFenceWait, ENGINE_*}` |
| 1591-1619 | `nvCeCopy` | `method::ce_copy`, `CeCopy` |
| 1621-1650 | `nvCeCopy2DBL` | `method::ce_copy_2d_bl` |
| 1652-1679 | `nvCeCopyBLRegion` | `method::ce_copy_bl_region` |
| 1681-1735 | `nvCeCopySurf` | `method::{ce_copy_surf, CeSurf}` |
| 1738-1849 | `qset`, `buildQmd`, `qmdShared` | `method::{qset, build_qmd, qmd_shared, Qmd}` |
| 1894-1987 | `nvGrLaunch` | `method::{compute_launch_stream, launch_refusal, code_fits_slot}` |
| 2316-2344 | `grQueue` guards | `method::{sm_register_file_ok, queue_refusal, code_fits_batch, batch_push_room}` |
| 2424-2466 | `nvCeFill` | `method::{ce_fill, CeFillPlan, CeFillTail}` |
| 2605-2975 | `nvGr3DDraw` | **not ported** (device state, pools, batches); the fixed tables it uses are in `state.rs` |

---

## 2. Coverage

Line accounting is the sum of the ranges named in §1, not a lexical diff.
"Ported" counts lines whose logic is represented in Rust; a range that also
contains `IOConnectCallMethod`, `NSData`, a dispatch queue or an ObjC property
is split between ported and shim-bound.

| File | Total lines | In-scope lines | Ported logic | Shim-bound in those ranges | Out of scope |
|---|---:|---:|---:|---:|---:|
| `NVMTLCompiler.m` | 1546 | ~430 | ~350 | ~80 | ~1116 |
| `NVMTLTexHw.m` | 460 | ~385 | ~360 | ~25 | ~75 |
| `NVMTLDevice.m` | 8736 | ~815 | ~700 | ~115 | ~7921 |
| `NVMTL4.m` | 1887 | ~380 | ~255 | ~125 | ~1507 |
| `NVMTLGsp.m` | 2994 | ~1010 | ~610 | ~150 (incl. 3D draw 371 not ported) | ~1984 |
| **Total** | **15 623** | **~3 020** | **~2 275** | **~495** | **~12 603** |

The large out-of-scope remainder is the ObjC object graph: protocol
conformance, `MTLDevice`/`MTLBuffer` wrapper classes, IOSurfaces, the render
and compute encoders, the command-buffer executor, and the 3D draw builder.

Rust side:

| Item | Lines |
|---|---:|
| `src/` (10 modules + `lib.rs`) | 5 292 |
| `tests/` (8 files) | 3 004 |
| **Total** | **8 296** |

Test count: **127** (`cargo test -p nvmtl-core`):

| Binary | Tests |
|---|---:|
| unit tests in `src/` | 15 |
| `tests/cache.rs` | 19 |
| `tests/error_mapping.rs` | 7 |
| `tests/gsp.rs` | 12 |
| `tests/limits.rs` | 13 |
| `tests/method_words.rs` | 19 |
| `tests/nv4.rs` | 11 |
| `tests/push.rs` | 8 |
| `tests/tex_layout.rs` | 22 |
| doc-test (`lib.rs`) | 1 |

---

## 3. Cache keys and manifests

### 3.1 Exact key formats

`cachePath` (C:278-285):

```
"src" <NV_AIR_CACHE_SCHEMA> "|" <st_size> "." <st_mtimespec.tv_sec> "|" <glsl>
```

The separator between size and mtime is a **dot**, not a pipe. The digest is
SHA-256 and only the **first 16 bytes** are printed, lowercase, giving 32 hex
characters; the file is `<cache dir>/<32 hex>.nak`.

`nvCompileAir` (C:1322-1325):

```
"air" <schema> "|" <lastPathComponent> "|" <function> "|" <x> "," <y> "," <z>
      "|" <extra joined with ","> "|" <size> "." <mtime>
```

An empty `extra` list yields two consecutive `|`. The `.nak` name is
`SHA-256(key)[0..16]`; the reflection sidecar is `<name>.nak.abi`.

`nvBundledKey` (C:350-356):

```
"bundle" "|" <schema> "|" <glsl>
```

Goldens (cross-checked with Python `hashlib` on the exact C format):

| Input | Key |
|---|---|
| `src4\|1234.1700000000\|kernel void k() {}` | `8fa0b0560129248ab88154e6de128f80` |
| `air4\|lib.metallib\|kern\|8,4,1\|link=a@/x.air,fc=1\|1234.1700000000` | `36f294428f2829c6f052784930a156db` |
| `air4\|lib.metallib\|kern\|8,4,1\|\|1234.1700000000` | `c9dd6d31f930e32d2fd486cb52bc436d` |
| `bundle\|4\|kernel void k() {}` | `a44357eb782ffe27d1a7e354fc01c7f1` |

### 3.2 Cache directory policy

* Per-user directory: `~/Library/Caches/org.local.macosdevicelab.NVMTLDriver`,
  created and `chmod`ed `0700` (C:254-263).
* Fallback: `NSTemporaryDirectory()` (or `/tmp` when empty) + `/nvmtl-cache`,
  also `0700` (C:265-270).
* Writability probe: `.probe.<pid>.<uuid>`, created `O_CREAT|O_EXCL|O_WRONLY`
  mode `0600`, then unlinked (C:239-251).
* A sandboxed process asks `sandbox_check(pid, "file-write-create",
  FILTER_PATH | NO_REPORT, dir)` before touching the directory; the query
  itself is shim-bound.

### 3.3 Reuse rules

* GLSL: `lstat` ok, regular file, `st_uid == geteuid`, length ≥ 64, first
  dword `NAK1` (C:217-221, 290-294).
* AIR: `NVMTL_NO_CACHE` unset **and** both `.nak` and `.nak.abi` pass the
  same file check (C:1347-1352). A `.nak` without `.abi` is a miss.
* AIR publish: side files `.cdata`, `.ts`, `.abi` are renamed first, `.nak`
  last; `ENOENT` is tolerated, any other errno aborts the publish
  (C:1447-1456).

### 3.4 `.nak` header

64-byte header, little-endian. Fields read: `h[1]` code bytes, `h[2]` GPRs,
`h[3]` scratch per lane, `h[4]` shared bytes, `h[8]` barriers, `h[10] * 4`
SPH bytes, `sampleShading = h[9] == 4 && h[11] != 0`. `nvNakLayoutOK` is
subtraction-based so a large code/SPH size cannot wrap. The GLSL path also
requires `h[1] & 3 == 0` (C:390); the AIR path does not (C:1473).

Every header word is read through `header_word`, which returns
`CacheError::ShortNak` when the four bytes are absent, so the 64-byte guard is no
longer a precondition for a slice index. The GLSL reuse gate compares the first
four bytes with `starts_with` against the little-endian magic instead of
`try_into().unwrap()`.

### 3.5 `.abi` reflection

Parsed with `componentsSeparatedByString:@" "`, i.e. a double space produces
an empty operand (`intValue` → 0) and a tab is not a separator. `intValue`
is decimal (`0x10` → 0), `strtoull(...,16)` accepts `0x`. Fields:
`nbuf`, `ntex`, `stage`, `io` (everything after the third character),
`refl`/`reflm`/`refli` (raw lines), `mesh` (9 ints), `tess`, `nsamp`,
`csamp`, `cdata`, `rtread` (`dword = operand/4`, hex mask). `csamp` stores
the raw 64-bit AIR sampler word: the C converts it to a TSC pool index while
parsing, and "no room for a sampler" is pool exhaustion, not a property of
the bits.

---

## 4. Limits and validation

All values copied from the C:

| Limit | Value | Source |
|---|---:|---|
| `maxThreadsPerThreadgroup` | `(1024, 1024, 64)` | D:6273 |
| total threads per group | 1024 | D:2536 |
| `maxThreadgroupMemoryLength` | 32768 | D:6274 |
| `maxBufferLength` | `4 << 30` | D:8698, gate 6362-6368 |
| sample counts | `1, 2, 4, 8` | D:6286 |
| texture width/height | 16384 | D:1035, 7321 |
| texture depth | 2048 | D:1036, 7322 |
| texture array length | 2048 | D:1036, 7322 |
| mip levels | 16 | D:1036 |
| texture samples | ≤ 8 and power of two | D:7335 |
| `setBytes` | 4096 | D:2591 |
| counter samples | 1..32768 | D:6306 |
| `cdataDword` | ≤ 1022 | D:2938 |
| push block | ≤ 1024 dwords | D:2951 |

Boundary tests cover each exact edge and the overflow guards:

* `dispatch_size_ok` rejects `block.width > 1024`, `block.height > 1024`,
  `block.depth > 64`, `block.volume > 1024`, grid components above `u32::MAX`,
  and `grid > u32::MAX - (block - 1)`.
* `dispatch_threadgroups_grid` checks the `groups * block` multiplication
  before the same validation.
* `texture_region_fits` uses subtraction (`size > dim - origin`), so a region
  near `u64::MAX` cannot wrap.
* `index_range_fits` checks `count * size` overflow, the declared length and
  the owning buffer; `offset == buffer_length` is allowed only for a zero
  count.
* `buffer_2d_span` / `copy_2d_fits` reproduce the C's
  `pitch > (MAX - rb) / (rows - 1)` gate.
* Zeta geometry: pitch rounding (64 bytes, 128 for paired `ZF32_X24S8` on
  native615, D:3017), block-height log2 `0..=4`, rows rounded to the block.

`nvSampleLayout` maps `0/1 → 1X1`, `2 → 2X1`, `4 → 2X2`, `8 → 4X2` (NIL
layouts, D:504-517). The `SET_ANTI_ALIAS` mode is 0..3.

---

## 5. Method words, QMD and copy-engine streams

### 5.1 Header formats

```
mthd(sub, m, count) = (1 << 29) | (count << 16) | (sub << 13) | (m >> 2)
IMMD(GR)            = (4 << 29) | (count << 16) | (1 << 13) | (m >> 2)
M3(m, n)            = (1 << 29) | (n << 16) | (0 << 13) | (m >> 2)
```

`0x20000000` is `1 << 29`, so `M3` is opcode 1 with subchannel 0;
`immd_3d` therefore equals `mthd(0, ...)`. This was verified against
`NVMTLGsp.m:2629`.

### 5.2 Copy engine (`subchannel 4`)

| Builder | C | Words per chunk |
|---|---|---:|
| `ce_copy` | 1591-1619 | 10 per 128 KiB |
| `ce_fill` | 2424-2466 | 7-word preamble + 8 per rectangle |
| `ce_copy_2d_bl` | 1621-1650 | 19 |
| `ce_copy_bl_region` | 1652-1679 | 19 |
| `ce_copy_surf` | 1681-1735 | 19 (both pitch), 26 (both BL) |

Constants: subchannel 4, `OFF_IN_UP 0x400`, `LINE_LEN 0x418`, `LAUNCH 0x300`,
`PITCH_IN 0x410`, `REMAP_CONST_A 0x700`, `REMAP_COMPONENTS 0x708`,
`REMAP_ALL_CONST_A_4B 0x34444`, `LAUNCH_PITCH_COPY 0x385`, fill flags `0x585`
(+ `0x200` multi-line), `CE_CHUNK` 128 KiB, fill `maxDim` 32768.

Subchannel 0 is never used by the copy helpers: the kext's fence tail owns it
(G:30-33).

### 5.3 QMD

`build_qmd` writes 256 bytes / 64 dwords. Version `v03_00` at bits 580-583,
grid at 384-463, block at 592-639, program at 1536-1584, GPRs at 648-656,
cb0 at 1024-1072, cb0 size at 1075-1087, constant-buffer-valid at 640, shared
memory at 544-561, two fit heights at 562-567 / 657-662, the fixed `100/4+1`
at 569-574, barriers at 763-767, scratch size at 736-759.

`qmd_shared` adds 255-byte rounding and, for `0 < sm < 99 KiB`, 2 KiB of
slack capped at 99 KiB. The fit heights come from `{0,8,16,32,64,100}` KiB
against `sm` and `sm * warps_per_sm`. Tests pin the exact `sm=1024` case
(`fit1=8`, `fitn=32`), the zero case (`1,1`), the 98 KiB → 99 KiB cap and
the fact that 100 KiB is **not** capped (the C's `sm < kMaxCta` guard).

### 5.4 Compute launch

`compute_launch_stream` emits the exact `nvGrLaunch` sequence:
`SET_OBJECT 0xC9C0`, the two window methods, `INVALIDATE_SHADER_CACHES 0x1011`,
optional scratch (`0x790`, `0x2E4`), optional TIC/TSC pools (`0x1574`,
`0x155C`) and the three cache invalidations, `IMMD(0x298)`,
`SET_QMD 0x2B4` (`qmd_va >> 8`), and `IMMD(0x2C0, 3)`.

**Unresolved:** the C appends only the `IMMD(0x2C0, 3)` header (one word)
although the count field declares three payload dwords (G:1953). The Rust
builder reproduces the C word-for-word and a golden test pins the stream
length. Whether the kernel/hardware ignores the missing payload or the C
relies on zeroed staging is not answered by the source; it is listed in §11.

### 5.5 Launch guards

* `sm_register_file_ok`: `threads ≤ 1024` and `warps * 32 * align8(regs) ≤
  65536` (G:2321-2330).
* `code_fits_slot`: `code*4 + 1024 ≤ 64 KiB` (G:1905).
* `code_fits_batch`: `code*4 + 1024 + 256 + 8192 ≤ NVB_BYTES - NVB_PUSH_MAX`
  (G:2339).
* `batch_push_room`: `cursor + 64 ≤ NVB_PUSH_MAX/4` (G:2349). `NVB_PUSH_MAX`
  is 512 KiB **bytes**, so the word limit is 131072.
* Refusal strings reproduce `nvGrWhy` exactly: `"no code"`, `"empty grid"`,
  `"push block over 1 KiB"`, `"no GPU mapping"`, `"code larger than the batch
  area"`, `"scratch (slm) allocation"`.
* The GSP empty-grid check is only `!grid[0] || !block[0]` (G:1907, 2343).
  A `(1, 0, 1)` grid is not refused here; the encoder-side
  `nvDispatchSizeOK` is what rejects it. The port keeps the first-axis check
  and a test pins that `(1,0,1)` passes.

---

## 6. TIC/TSC descriptors and layouts

### 6.1 Formats

`TIC_FORMATS` has 64 rows, exactly the `kFmts` entries. `PixelFormat` keeps
Metal's spelling but **not** Metal's numeric values: the SDK enum → crate
enum mapping belongs to the shim, so no invented `MTLPixelFormat` integers
appear here. Fields per row: `comp`, `type` (1 SNORM, 2 UNORM, 3 SINT,
4 UINT, 7 FLOAT), four component sources, `srgb`, `swap`.

Derived tables: block dimension (BC1..BC7 → 4), `nvFormatIntKind`,
`nvFormatBytes`, the compiler's legacy `(code, bpp)` table, zeta
format/kind/bytes, and the clear-word conversions for the copy engine
(`RGBA8`, `BGRA8`, `RG16F`, `R32F`, `R32Uint`, `RGBA8Uint`, plus the
format-only variants for integer/unorm targets).

### 6.2 Linear TIC

`tic_build` writes the exact bit fields and gate order: format known,
`w,h != 0`, `va & 31 == 0`, `pitch & 31 == 0`, `pitch < 2^21`, `w ≤ 65536`,
`h ≤ 131072`, `va < 2^48`. The golden for `R8Unorm va=0x1000 pitch=0x100
64x32` is `[0x7012491D, 0x00001000, 0x00400000, 0x00070008, 0xE380003F,
0x8000001F, 0x03000000, 0]`; the test also round-trips the split VA.
`Depth32Float_Stencil8` overrides G's type to UINT (stencil) while R/B/A stay
FLOAT.

### 6.3 Block-linear TIC

`tic_build_bl` needs `va & 511 == 0` and `va < 2^48`; it reads `y0`, `z0`,
`levels`, `w`, `h`, `depth`, `layers` from `TexLayout`. Header version 3,
`RES_VIEW_MIN_MIP 0`, `RES_VIEW_MAX_MIP = levels-1`. `DEPTH_MINUS_ONE` is
`depth-1` for 3D, `layers-1` for arrays, `layers/6-1` for cube arrays, and 0
otherwise; for types 0/4 `HEIGHT_MINUS_ONE` is forced to 0. Tests cover
2DArray, 1DArray, cube array, 3D and the alignment/48-bit gates.

### 6.4 Tile / block layout

`tex_layout` reproduces `nvTexLayoutInitBlk`:

* `blk` defaults 1; `d` is 1 for non-3D; layers/levels default 1; levels
  clamp at 16.
* `y0 = min(5, ilog2ceil(ceil(ceil(h/blk)/8)))`, `z0 = min(5,
  ilog2ceil(d))` for 3D, 0 otherwise.
* Per level: `max(w>>i,1)`, `max(h>>i,1)`, `max(d>>i,1)`; `ly`/`lz` clamped by
  the level's GOB counts; `row_bytes = align64(ceil(tw/blk)*bpp)`;
  `rows = ceil(lh/(8<<ly))*(8<<ly)`; `depth = ceil(ld/(1<<lz))*(1<<lz)`.
* `array_stride = align(off, 64*(8<<y0)*(1<<z0))`; `size = stride*layers`.

Goldens: 256×256 RGBA8 (row 1024, rows 256, stride/size 262144), 64³ 3D
(y0=3, z0=5, stride 1 MiB), BC 8×8 (2×2 blocks, row 64), 16-level clamp.

`Bl` / `bl_bytes` / `bl_offset` reproduce the native615 GOB math including
the measured inner-byte permutations: `gob 1` = Z16 `(x[3:0], y0, y1, x4,
x5)`, `gob 2` = S8 `((x&7)|y<<3|(x>>3)<<6) ^ ((x>>3)&1)<<5`, and the generic
`(x[3:0], y0, x4, y1, y2, x5)`. Tests enumerate every texel of several
shapes and assert a bijection onto the byte range. `bl_offset_gob4` ports the
planar `ZF32_X24S8` byte mapping, including the `byte_x % 8 > 4` hole; the
test requires an even GOB width (two blocks per 1 KiB pair) because
`nv615BlBytes` does not pad a lone GOB.

### 6.5 Samplers

`tsc_descriptor` writes: address modes at 0-8, compare enable at 9 and
compare-1 at 10-12, `SRGB_CONVERSION` at 13, mag/min/mip at 32-39,
`CUBEMAP_INTERFACE_FILTERING` 2 at 40-41, `FLOAT_COORD_NORMALIZATION` at 57
(**0 for normalized**, 1 otherwise), anisotropic fields at 20-22 / 36-37 /
58-62 for `aniso > 1 && min_filter == 2`, LOD clamps as 4.8 fixed point at
64-87, and border colours in words 4-7 (white = four `1.0f`, black = alpha
only, transparent = zero).

`tsc_from_air_bits` decodes the compiler word: address table
`{3,2,0,1,5,2,2,2}`, compare table `{1,2,4,5,7,3,6,8,0}`, LOD halves decoded
with the C's own `half2f`. `ufix48` clamps to 15.99 → 4093 (the C's float
arithmetic yields 4093, not 4094).

---

## 7. Push constant layouts

### 7.1 `nvStagePush` (hardware TIC handles)

Layout: `<nbuf×2>` buffer addresses, `<ntex×2>` 64-bit TIC handles,
`<nsamp>` sampler words, `<nconstSamp>` constexpr sampler words, then
`baseVertex` + `baseInstance`, optional 64-bit cdata pointer at
`cdataDword`, optional framebuffer-fetch handles at `rtReadDword + 2*i`.
Bounds: `nbuf,ntex ≤ 256`, `nsamp,nconstSamp ≤ 64`, `cdataDword ≤ 1022`,
`rtReadDword ≤ 1024`, `2*bits ≤ 1024 - rtReadDword`, total ≤ 1024.

Unbound buffers use the driver's null-page VA; unbound textures/samplers
write zero; a declared but unusable attachment writes zero (the C logs).

### 7.2 `nvResourcePush` (legacy linear textures)

`<nbuf×2>` addresses, then per texture `<va lo, va hi, pitch, w, h, fcode>`
(2 + 4 dwords), then `<nsamp>` sampler modes. Total must fit `max`.

Goldens pin both record shapes and the `baseVertex` two's-complement word.

---

## 8. `NVGspControl` requests and errors

Selectors: 18 (GR fence wait), 21 `execSegments`, 22 `memAlloc`, 23
`memFree`, 24 `vaBindObject`, 29 `ceFenceWait`, 33 `userMemBind`, 37
generation, 38 `memAdopt`, 40 own channel, 45 native615 create, 47 native615
alloc, 48 native615 submit/wait.

| Request | Scalar input | Reply |
|---|---|---|
| `ExecSegments` | `[engine]` (0 GR, 1 CE) | `[fence]` |
| | struct `Segment { u64 va; u32 dw; u32 pad }` | |
| `CeFenceWait` / selector 18 | `[fence, timeout_us]` | `[0]` |
| `MemAlloc` | `[bytes, align]` (align 1 for staging/chunks) | `[handle, ?]` |
| `VaBindObj` | `[handle, va, kind]` | – |
| `UserMemBind` | `[cpu, len, va, flags]`; `0x200` = L2-cacheable | `[handle]` |
| `Native615Create` | `[3]` | `[slot, va, size]` |
| `Native615Alloc` | `[0, bytes \| ((kind & 0x17) << 56)]` | `[slot, va, size]` |
| `Native615Submit` | `[va, words, flags]`; flag 1 = async | `[seq, completed, ?]` |
| `Native615Wait` | `[seq, 0, 2]` | `[seq, completed, ?]` |
| `OwnChannel` | `[1]` | `[chid]` |

`Segment` is 16 bytes with `va@0`, `dw@8`, `pad@12`; tests pin the size and
offsets. Handle flags: `0x80000000` kext SYS object, `0x40000000` wrapped
IOSurface/NoCopy pages, `0x20000000` native615 suballocation; `nvMapType`
uses `0x1000 | h` below 0x1000 and `0x40000000 | h` above.

### 8.1 Error mapping

`kern_return_t` values (IOKit `IOReturn.h`, `0xE0000000 | code`): success 0,
bad argument `0xE00002C2`, busy `0xE00002D5`, timeout `0xE00002D6`, offline
`0xE00002D7`, not ready `0xE00002D8`, no space `0xE00002DB`, unsupported
`0xE00002C7`.

`decide_recovery` reproduces `callMethod`:

1. success → `Ok`;
2. `NotReady` + reset busy → `RetryWhileResetBusy` (caller bounds at 400 ×
   20 ms);
3. `Offline`, or `NotReady` with reset finished and the generation moved,
   while not encoding → `ReopenAndRetry` (the encoder's `execSegments` is
   never replayed);
4. otherwise `Fail`.

Failure kinds: 1 = refused/launch (`execSegments`, `submit`, no copy engine,
outside mapped memory), 2 = fence/sequence timeout. `GpuFailures` keeps the
maximum kind and `reset()` clears the kind only, matching
`nvGpuFailureReset`.

Every fixed `NSLog` message is reproduced by `GspError`'s `Display`; the test
asserts the exact strings (including `"native615 has no copy engine (%u words
refused)"` and `"no GPU VA left for %llu bytes"`).

---

## 9. Metal 4, counters and archives

### 9.1 Argument table

31 buffer slots (`addr`, `len`, `stride`, `resource`), 128 texture IDs, 16
sampler IDs. Storing an address with `length > 0xffffffff` clamps and reports
`AddressOutcome::LengthClamped`; a plain address clears the attribute stride;
an attribute binding clears the length; a zero address means "not bound".
`nvApplyTable` order (addresses, resources, textures, samplers) and the four
loop counts are constants.

`resolve_address` accepts an interior address, rejects `off == buffer_len`
even for `length == 0`, and checks `length <= buffer_len - off`.

The Metal 3 encoder's `useResource:usage:` / `useHeap:` methods are empty in
the driver (D:2631-2634); there is no usage-tracking table to port. The only
resource tables are the argument table above, the push records (§7) and the
`NVUserBuf` heap table, whose ownership stays shim-bound (§10).

### 9.2 Counters

Records are 8-byte uptime stamps. Heap ranges require `length != 0`; sample
buffer ranges allow zero. `counter_destination` implements the
`MTL4BufferRange` math: `buffer_range_len == UINT64_MAX` means "to the end",
the copy length is `min(data, room)`, `off == buffer_len` yields no copy, and
`MTLFence` arguments are ignored by the synchronous path.

### 9.3 Archive

The driver writes a property list, not Apple GPU binaries:
`magic = "NVMTLArchive"`, `version = 1`, `device`, `records`. Keys are
`<kind>|c:<name>|v:<name>|f:<name>|t:<name>|o:<name>|m:<name>|rs:<n>|
d:<fmt>|st:<fmt>|c<i>:<fmt>...` in that fixed order, joined with `|`; `kind`
defaults to `pipeline`. Error codes: 1 I/O or format, 3 descriptor, 4 encode,
domain `MTLBinaryArchiveDomain`.

Metal 4 errors: domain `NVMTL4ErrorDomain`, code 1 disabled, 2 unsupported,
4 bad descriptor; messages reproduced verbatim.

---

## 10. What stays shim-bound

These are deliberately **not** in the crate. Each needs a kernel object, a
framework object, a process or a device.

**Compiler / cache**

* `stat`/`lstat`, `geteuid`, `mkdir`, `chmod`, `open(O_CREAT|O_EXCL)`,
  `unlink`, `rename`, `mkdtemp`, `NSData` reads/writes.
* `sandbox_check` (private libsandbox), `NSHomeDirectory`,
  `NSTemporaryDirectory`.
* `dladdr`, `dlopen`/`dlsym` of `libnakc.dylib`, `NSTask` / in-process
  `nakc_main`, glslang, the auto-link retry, `NVMTL_LINK_STRICT`, the
  `NVMTL_KCACHE_EXPORT` write-out, `air_read`/`mtllib` lookups (those live in
  `nvmtl-air`).
* The actual `NAK1` byte copy into an `NVMTLKernel` object.

**Device / Metal**

* Every `MTLDevice`/`MTLBuffer`/`MTLTexture`/`MTLSamplerState` protocol
  method, `IOSurface` locks and seeds, the aligned-copy surface cache,
  `objc_msgSend`, swizzling a live descriptor.
* The push memory itself: the crate returns words, the shim writes them into
  the staging object or cbuf.
* The CE/GR submission: `execSegments`, `ceFenceWait`, selector 48, the
  kernel's fence tail, `gpuMtx`, slabs, batches, `nvNativeDrain`.
* The 3D draw stream (`nvGr3DDraw`, 371 lines): it interleaves pool VAs,
  batch cursors, the GPU-time ring and per-pass state; the fixed tables it
  consumes are in `state.rs`. Porting it needs a device-state struct that
  does not exist yet.
* `nvTicAlloc`/`nvTscAlloc` pool allocation, free lists, `poolEnsure`,
  `nvTicRead` cache dumps, the descriptor pool memory.
* `MTL4` object graph: argument table binding to a live encoder, indirect
  command buffers, presentation, allocator generations, residency sets.
* `MTLBinaryArchive` serialization (`NSPropertyListSerialization`).

**NVGspControl**

* `IOServiceOpen`, `IOConnectCallMethod`, `IOConnectMapMemory64`,
  `mach_vm_allocate`, the mirror window, `IOServiceClose`, the recovery
  reopen.
* All memory ownership: `NVUserBuf` table, VA allocator, slabs, free spans,
  wrapped surfaces, native615 slabs/VRAM kinds.
* Timestamps (`mach_absolute_time`, `clock_gettime_nsec_np`) and fences.

---

## 11. Unresolved and deliberate deviations

1. **`IMMD(0x2C0, 3)` with no payload.** `nvGrLaunch` (G:1953) and
   `grQueue` (G:2411) append the header word only, although the count field
   says three data dwords. The following words in the staging push area are
   whatever the previous launch left. Either the method ignores the count,
   or the C relies on zeroed staging (which is only guaranteed on first use).
   The port is word-for-word faithful; a golden test pins the stream and this
   item needs a hardware/probe answer before the shim changes it.
2. **`NVMTL_Z0` override not ported.** `nvTexLayoutInitBlk` reads it for 3D
   level-0 depth log2 (T:364). Environment access is shim-side; the crate
   always uses 5, the default. A caller that needs the override can pass a
   different layout or patch `z0` afterwards.
3. **`nvTscFromAirBits` side effect.** C converts the AIR word into a TSC
   *pool index* while parsing `.abi`; index 0 means "no room for a sampler".
   The crate keeps the raw 64-bit word and the descriptor decoder; pool
   exhaustion is reported by the allocator, not by the parser.
4. **`handle_index` normalization.** C masks `handle & 0x7fffffff` only for
   handles without the native615 bit. The crate masks all three flag bits so
   the accessor is total; values for handles the C would pass are identical.
5. **`PixelFormat` has no Metal numeric values.** The SDK enum numbers are
   not in the source and are not invented; the ObjC shell maps the enum to
   the crate type. The same applies to `MTLVertexFormat`, `MTLBlendFactor`
   and `MTLBlendOperation`: the crate carries the driver's own table rows,
   keyed by named variants.
6. **Undefined-input differences.** The C has undefined behaviour for
   `u32` shifts at/above 32 (`ilog2ceil` for `v > 2^31`), for float→integer
   casts outside range (`clear_word`), and for `w-1`/`h-1` with zero
   dimensions. The Rust code saturates, returns 32, or refuses the descriptor
   (`tic_build_bl` with `width == 0`/`levels == 0`). Valid driver inputs are
   unaffected; tests cover the saturated edges. `CC_SHA256` takes a
   `CC_LONG` length, so the C truncates a source over 4 GiB; the crate hashes
   the full slice. GLSL text never approaches that.
7. **`gob 4` needs a pair.** `nv615BlBytes` is the C formula and does not pad
   a lone 64-byte GOB column, while `nv615BlOffset`'s planar mapping uses the
   1 KiB pair base. A gob-4 surface therefore needs an even GOB width (or
   `ylog > 0`); the test documents that constraint. This matches the C, which
   would write outside the allocation for the same input.
8. **`ce_fill` capacity edge.** C allows a push capacity below one fill
   rectangle and would call `ceSubmit(0)` on an empty stream; the crate
   returns `MethodError::CapacityTooSmall`. The constant capacity is 32768
   words, so the difference is unreachable in the driver. Zero-byte or
   zero-dimension requests are `MethodError::Empty`; the C returns `false`
   before writing a word.
9. **Archive "no function" check is dead.** `nvAdd:` rejects an empty record
   key, but `nvArchiveDescriptorKey` always includes at least `pipeline`, so
   the code-3 error is unreachable unless the descriptor is nil. The crate
   keeps the key builder and the error row; it does not claim the check can
   fire.
10. **Two texture gate variants.** D:1035-1036 checks width, height, depth,
    array length **and** mip count; D:7321-7322 omits mip count and has a
    separate nonzero-width/height check. The crate exposes both
    (`texture_limits_ok`, `texture_allocation_ok`) and tests the difference;
    the shim must pick the call site.
11. **No `kInit3D`/`nvGr3DDraw`.** The fixed init blob (G:2485-2506) and the
    draw builder are not in this crate. `state.rs` ports the tables they
    consume; the draw stream is a separate lane.
12. **`.cdata` error split.** The C treats a missing `.cdata` exactly like a
    length mismatch (both return nil). The crate distinguishes
    `MissingCdata` from `CdataLength`; callers that want the C's single
    message can map both to the same log.
13. **Line accounting is range-based.** §2 sums the ranges listed in §1;
    it is not a token-level diff of the five files. Ranges that mix ObjC
    object work with pure logic are split by judgement (the shim-bound column
    makes that explicit).

---

## 12. Test inventory

| File | What it pins |
|---|---|
| `src/*` unit tests | header words, SHA key format, 16-byte `Segment`, table row coverage, f16 basics, stage layout, archive key order, QMD/copy header values |
| `tests/cache.rs` | four key goldens, determinism/field sensitivity, hex shape, path traversal, directory layout, ownership predicate, `.nak` layout edges, every short header length (0..64 is `ShortNak`, no index), GLSL vs AIR header rules, reuse gates, publish order, `.abi` fixture and `NSString` splitting, cdata length, variant rules |
| `tests/limits.rs` | every dispatch/block/zeta/index/copy/sample/buffer/counter boundary, error text |
| `tests/method_words.rs` | `mthd`/IMMD goldens, CE copy/fill/2DBL/BL-region/surf full word arrays, chunking and capacity split, empty-request refusal, compute launch with and without optional state, QMD bit fields, `qmdShared` cases, register guard, batch fit, refusal strings, cb0 sizing |
| `tests/tex_layout.rs` | 256² and 64³ layout goldens, mip monotonicity, defaults/clamps, BC layout, `ilog2ceil`, BL bijection for gob 0/1/2, gob-4 planar bijection, linear/BL TIC goldens and gates, swizzle, sampler descriptor goldens, AIR sampler decode, `half2f`/`ufix48`, format tables, zeta tables, clear words |
| `tests/push.rs` | both push layouts, cdata/framebuffer-fetch extension, limits, fill goldens, unbound/zero-address errors |
| `tests/gsp.rs` | selector numbers, `Segment` bytes, every request scalar array, kind bits, handle kinds, `mapType`, `kern_return` classification, recovery table, failure accumulator, exact log strings, address constants |
| `tests/nv4.rs` | argument table capacity/rule set, address and indirect sizes, counter ranges/destination math, Metal 4 and archive error rows, manifest identity, descriptor key order |
| `tests/error_mapping.rs` | static error tables (domains, codes, messages), crate `Error` wrapping, GSP failure-kind mapping, cache/limit messages |

Run:

```
cargo test -p nvmtl-core
cargo clippy -p nvmtl-core --all-targets
```

Panic audit (`scripts/audit-symbols.ps1`): **0 production occurrences** (the two
`cache.rs` `unwrap`s listed by the H5 audit are gone) and **0 allowlist
entries** for this crate.
