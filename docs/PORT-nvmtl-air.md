# PORT — nvmtl-air

Rust port of the `.metallib` container parser used by `NVMTLDriver`'s AIR path.

* Crate: `crates/nvmtl-air`
* Sources (read-only): `C:\hw\src\drivers\nvidia-metal-drivers-macos\NVMTLDriver\`
* Ported: container format (plain `MTLB`, `0xcafebabe` universal wrapper, function
  list, tagged entries, module/bitcode ranges, bitcode wrapper header) and the
  container half of the compiler's linked-module lookup.
* The LLVM bitstream reader (`bitstream.c`) and the AIR IR builder (`airir.c`)
  are now ported in the sibling crate `nvmtl-airir` (34 tests, 19 golden modules);
  the `nakc` text reflection remains deferred. See `docs/PORT-nvmtl-airir.md`.
* Status: host-tested on Windows; no GPU or Metal runtime is involved.

## 1. Sources read

| File | Lines | Read | Ported | Notes |
|---|---:|---|---:|---|
| `air/metallib.c` | 105 | full | 105 | every function and branch |
| `air/metallib.h` | 26 | full | 26 | `MTL_FN_*`, `mtllib_function`, `mtllib` |
| `air/bitstream.c` | 306 | full | 13 | only the wrapper prologue (244–256) |
| `air/bitstream.h` | 45 | full | 0 | block API/IDs, deferred with the reader |
| `air/airir.c` | 827 | full | 0 | IR builder; no container code |
| `air/airir.h` | 117 | full | 0 | IR types/API, deferred |
| `NVMTLCompiler.m` | 1546 | targeted | ~16 | gates + container half of `nvExtractLinkedAir` |
| `NVMTLDevice.m` | 8736 | targeted | ~2 | `nvNoteMetallib`/`nvAirFor:` byte gates |

Targeted ranges in `NVMTLCompiler.m`: 1074–1099 (`sha256Hex`, `nvSaveMetallib`,
`nvSaveAir`), 1187–1202 (`nvVisibleArguments`), 1230–1285
(`nvExtractLinkedAir`, `nvExtractLinkedAirFromCache`), 1321–1338 (cache key),
1480–1520 (`refl`/`abi` consumption). In `NVMTLDevice.m`: 5320–5461 (visible
function reflection), 6636–6683 (`nvNoteMetallib`, library entry points),
6949–7027 (`nvAirFor:`, pipeline reflection).

`airir.c` contains no metallib code; it decodes the LLVM bitstream tree built by
`bitstream.c`. It was read in full to confirm that boundary.

## 2. Source map

### Container (`metallib.c`, `metallib.h`)

| C | Rust |
|---|---|
| `MTL_FN_*` enum (metallib.h:8–9) | `metallib::FunctionType` |
| `mtllib_function` (11–17) | `metallib::Function` (name, type, hash, module offset/size, module slice) |
| `mtllib` (19–22) | `metallib::Metallib` |
| `mtllib_parse` (24, .c:19–103) | `Metallib::parse` → `parse_at` / `parse_universal` / `parse_plain` |
| `mtllib_free` (25, .c:105) | not needed; `Drop` on `String`/`Vec` |
| `le` (.c:6–10) | `format::le_u16`, `le_u32`, `le_u64` |
| `be32` (.c:12) | `format::be_u32` |
| `is_bitcode` (.c:14–17) | `bitcode::is_bitcode` |
| universal branch (.c:26–42) | `Metallib::parse_universal` |
| header gate (.c:44) | `parse_plain` (length, then magic) |
| section fields (.c:45–46) | `format::{FUNCTION_LIST_OFFSET_FIELD, FUNCTION_LIST_LENGTH_FIELD, BITCODE_OFFSET_FIELD, BITCODE_LENGTH_FIELD}` |
| section bounds (.c:51–56) | `parse_plain`, checked u64 arithmetic |
| count checks (.c:57–63) | `parse_plain` + `Error::FunctionCount*` |
| entry loop (.c:64–98) | `parse_plain` |
| `goto fail` (.c:100–102) | `Result` drops the partial table |

### Bitcode header (`bitstream.c`)

| C | Rust |
|---|---|
| wrapper detection + `offset`/`size` + range check (244–252) | `bitcode::unwrap_bitcode` → `Error::WrapperOutOfRange` |
| `BC 0xc0 0xde` check (253–256) | `bitcode::unwrap_bitcode` → `Error::NotBitcode` |
| block/record/abbreviation reader (257–306) | deferred (separate lane) |

### Compiler/driver byte gates

| C | Rust |
|---|---|
| `nvSaveMetallib` (`NVMTLCompiler.m:1082–1090`) | `device::is_cacheable_metallib` (≥16 bytes, `MTLB` or `0xcafebabe`) |
| `nvSaveAir` (`NVMTLCompiler.m:1093–1099`) | `device::is_cacheable_air` (≥8 bytes) |
| `nvAirFor:` bitcode path (`NVMTLDevice.m:6953–6967`) | `device::is_function_bitcode` (>8 bytes, strict) |
| `nvExtractLinkedAir` container part (`NVMTLCompiler.m:1230–1257`) | `lookup::find_linked_module` (memmem fast reject, parse, ordered module predicate) |
| `nvNoteMetallib` (`NVMTLDevice.m:6636–6656`) | gate above; dictionary/cache side stays in the shim |

## 3. Layout reference

All values are the constants in `src/format.rs`; none is inferred.

### Plain `MTLB`

| Offset | Size | Meaning |
|---:|---:|---|
| 0x00 | 4 | `"MTLB"` |
| 0x18 | 8 | function-list offset, little-endian u64 |
| 0x20 | 8 | entry-region length, little-endian u64, **excludes** the 4-byte count |
| 0x48 | 8 | bitcode-section offset, little-endian u64 |
| 0x50 | 8 | bitcode-section length, little-endian u64 |
| 0x58 | 4 | function count, little-endian u32 (at the list offset) |
| +4 | — | entries, back to back |

Minimum file: 0x58 bytes. The parser reads no other header word; the module and
other section tables that real Apple files keep between the function list and
the bitcode section are not parsed.

### Entry and tag

| Field | Size | Meaning |
|---|---:|---|
| entry length | 4 | little-endian u32, counts itself, all tags and `ENDT`; must be ≥4 |
| tag name | 4 | ASCII, e.g. `NAME` |
| payload length | 2 | little-endian u16 |
| payload | n | tag value |
| `ENDT` | 4 | terminator (a missing terminator is tolerated when the entry ends exactly) |

| Tag | Required payload | Stored |
|---|---|---|
| `NAME` | any (0 allowed) | `snprintf("%.*s")` rules: first NUL ends it, max 255 bytes |
| `TYPE` | ≥1 | first byte (`FunctionType`) |
| `HASH` | ≥32 | first 32 bytes; zero when absent |
| `MDSZ` | ≥8 | little-endian u64 module size |
| `OFFT` | ≥24 | third little-endian u64 (at +16) is the module offset |

Unknown tags (real files carry `VERS`) are skipped. Duplicate tags: last wins.
A malformed tag stream stops the scan; if `OFFT` was not seen, the entry fails
with `BadBitcodeRange` (`offset == u64::MAX`), matching C.

### Universal (`0xcafebabe`)

| Offset | Size | Meaning |
|---:|---:|---|
| 0x00 | 4 | `ca fe ba be` (big-endian magic) |
| 0x04 | 4 | architecture count, big-endian u32 |
| 0x08 + 20·i | 4 | cputype, big-endian |
|  | 4 | cpusubtype, big-endian |
|  | 4 | slice offset, big-endian u32 |
|  | 4 | slice size, big-endian u32 |
|  | 4 | alignment, big-endian |

Slices are scanned in order (at most 4096, C's cap). A slice is selected when
it parses and its **first** function's module starts with `BC c0 de` or the
wrapper magic. A slice with invalid bounds is skipped. The 64-bit fat magic
`0xcafebabf` is **not** accepted because `metallib.c` does not accept it; the
port preserves that and a test pins it.

### Bitcode wrapper

| Offset | Size | Meaning |
|---:|---:|---|
| 0x00 | 4 | `de c0 17 0b` |
| 0x08 | 4 | payload offset, little-endian u32 |
| 0x0C | 4 | payload size, little-endian u32 |

Recognised only when at least 20 bytes exist (`bitstream.c:244`). The payload
must then start with `BC c0 de`. Real `gfx.metallib` modules use this wrapper.

## 4. Errors

`metallib::Error` has one variant per C rejection. `Display` prints the exact C
`snprintf` text where C has one.

| C text / condition | Rust variant |
|---|---|
| `not a metallib` (len < 0x58) | `TooShort { len, minimum }` |
| `not a metallib` (magic) | `NotMetallib` |
| `universal metallib without an AIR slice` | `UniversalWithoutAirSlice` |
| universal table runs out (C breaks, same message) | `UniversalTableTruncated { index, claimed, offset, len }` |
| — (C recurses without bound) | `UniversalNestingTooDeep { depth }` |
| `metallib sections out of range` | `SectionsOutOfRange { list, list_len, bitcode, bitcode_len, len }` |
| `function count %u too large` | `FunctionCountTooLarge { count }` |
| `function count exceeds entry region` | `FunctionCountExceedsEntryRegion { count, list_len }` |
| `function list truncated` | `FunctionListTruncated { index, position, list_end }` |
| `function entry out of range` | `FunctionEntryOutOfRange { index, entry, remaining }` |
| `%s: bad bitcode range` | `BadBitcodeRange { index, name, offset, size, section_len }` |
| `wrapper out of range` | `WrapperOutOfRange { offset, size, len }` |
| `not LLVM bitcode` | `NotBitcode` |

Not representable in Rust: the `!d || !out` guard (inputs are slices), and
`calloc` failure (allocation abort). C's dead branch `function table allocation
failed` has no counterpart.

## 5. Reflection and the compiler path

The container itself carries no structured reflection beyond `NAME`, `TYPE` and
`HASH`. The compiler's pipeline reflection is `nakc` text (`.abi` `refl`/`reflm`/
`refli` lines and `.varg5` `varg`/`vmem`/`vret` lines), which is not in the
metallib and is out of scope for a container parser.

What the container path actually consumes is the module bytes. `nvExtractLinkedAir`
does:

1. `memmem` fast reject over the whole file;
2. `mtllib_parse`;
3. for each entry, `air_read` and a `strcmp` over inner function names;
4. write the selected module to `link-<pid>-<name>.air`.

`lookup::find_linked_module` implements 1, 2 and the container side of 3/4: the
caller supplies the inner-function predicate and gets the module slice. The
lookup order, fast reject and "first match wins" behaviour are identical. The
predicate boundary is the `air_read` dependency (see unresolved item 1).

## 6. Deliberate differences

Each is documented in the Rust code and pinned by a test where observable.

1. **No upfront `calloc` of the declared count.** C allocates up to 2^20 records
   (≈300 MB) before reading the first entry. Rust grows the table as entries
   validate. Acceptance is unchanged; a lying count can no longer force a large
   allocation.
2. **No u32 truncation of the module size.** C validates `size` as u64 and then
   stores it in `uint32_t`. The accessor is `u64` and the slice uses the full
   validated size. Real containers are far below 4 GiB.
3. **Names are lossily decoded as UTF-8.** C copies raw bytes up to the first
   NUL. ASCII names (all real ones) are identical; the test pins `a\xffb` →
   `a\u{fffd}b`.
4. **Universal nesting depth cap (8).** A self-referential slice (`offset = 0`,
   `size = file length`) makes the C parser recurse until stack exhaustion; the
   port returns `UniversalNestingTooDeep`.
5. **Table truncation is a typed error.** C breaks the scan and reports "without
   an AIR slice"; the port reports `UniversalTableTruncated`, which is a strict
   refinement of the same rejection.
6. **Length/magic split.** C returns "not a metallib" for both; the port returns
   `TooShort` or `NotMetallib`. `Display` keeps the C string.

## 7. Tests

`cargo test -p nvmtl-air` → **64 tests**: 27 synthetic-container, 12 universal,
9 real-fixture, 8 bitcode/gates, 7 lookup, 1 doctest. Run on Windows,
x86_64-pc-windows-msvc, Rust 1.100.0.

Synthetic fixtures are built byte by byte in `tests/common/mod.rs` with the
constants above: a 14-function compute container (`k_c00`…`k_c13`, type 2) and
a 5-function graphics container (3 vertex, 2 fragment).

| Required case | Tests |
|---|---|
| 14-function compute container | `compute_container_with_fourteen_functions` |
| 5-function graphics container | `graphics_container_with_five_functions` |
| wrapped universal container | `universal_wrapping_an_air_container_selects_it`, `real_fixture_in_a_universal_wrapper`, `universal_nested_twice_is_accepted` |
| truncated headers | `truncated_headers_are_rejected`, `real_truncated_input_is_rejected` |
| count that cannot fit | `count_above_the_hard_cap_is_rejected`, `count_that_cannot_fit_the_entry_region_is_rejected`, `real_count_must_fit_the_entry_region` |
| exact "entry out of range" fix | `last_entry_ends_exactly_at_the_declared_region_boundary`, `last_entry_one_byte_too_long_is_rejected`, `real_last_entry_ends_at_the_declared_region_boundary`, `real_last_entry_cannot_cross_the_declared_region` |
| bitcode range overflow | `bitcode_range_overflow_is_rejected`, `real_bitcode_range_overflow_is_rejected` |
| sections out of range | `section_and_bitcode_bounds_are_checked_with_checked_arithmetic`, `real_header_field_overflow_is_rejected` |
| universal without AIR / bad table | `universal_without_an_air_slice_is_rejected`, `universal_table_truncation_is_rejected`, `universal_self_reference_is_rejected_instead_of_recursing_forever`, `sixty_four_bit_fat_magic_is_not_accepted` |
| tag/reflection edge cases | `name_follows_c_printf_rules`, `duplicate_tags_take_the_last_value`, `type_tag_without_a_payload_is_ignored`, `hash_tag_shorter_than_32_bytes_is_ignored`, `unknown_tags_and_a_missing_endt_are_tolerated`, `a_truncated_tag_header_stops_the_scan`, `a_tag_payload_past_the_entry_stops_the_scan`, `function_type_mapping_matches_the_mtl_fn_enum` |
| bitcode wrapper header | `wrapper_header_is_unwrapped`, `wrapper_range_outside_the_image_is_rejected`, `short_wrapper_magic_is_not_bitcode`, `empty_wrapped_payload_is_not_bitcode`, `wrapped_non_bitcode_payload_is_rejected` |
| cache gates | `cache_gates_match_the_driver_checks` |
| linked-module lookup | `finds_the_module_accepted_by_the_predicate`, `predicate_is_called_in_entry_order_until_it_matches`, `absent_name_does_not_even_parse`, `unparsable_container_returns_none_even_when_the_name_is_present`, `real_fixture_linked_lookup_finds_visible_names` |
| malformed input safety | `mutated_inputs_never_panic` (3000 mutated seeds + 800 random buffers) |
| C error strings | `error_messages_keep_the_c_strings` |

`tests/real_gfx.rs` mirrors `C:\hw\src\tests\test_metallib_parser.py` on the real
`gfx.metallib`: 5 functions, exact names/types/hashes, cumulative module offsets,
`list_len = 621` excluding the count, last entry ending at `0x58 + 4 + 621`,
header-field overflow, last-entry crossing, whole-section entry, count overflow,
`MDSZ`/`OFFT` overflow, truncation at 0/87/len−1, and the fat wrapper.

Real fixture provenance and SHA-256: `crates/nvmtl-air/tests/data/README.md`
(project-owned `tools/nvaccel/air/gfx.metal`, 16,253 bytes,
`fd84cb33…274c`).

## 8. Coverage

| Layer | C lines in scope | Ported | Deferred |
|---|---:|---:|---:|
| Container (`metallib.c` + `.h`) | 131 | 131 | 0 |
| Bitcode header (`bitstream.c` 244–256) | 13 | 13 | 0 |
| Bitstream reader (`bitstream.c` 257–306, `bitstream.h`) | 338 | 0 | 338 |
| AIR IR (`airir.c` + `.h`) | 944 | 0 | 944 |
| Compiler/driver gates | ~20 | ~18 | ~2 |
| `nvExtractLinkedAir` container part | 28 | ~20 | ~8 (inner scan) |
| `nakc` text reflection (`refl*`, `varg*`) | ~35 | 0 | ~35 |
| Cache key / SHA-256 / cache files | ~20 | 0 | ~20 |

Rust implementation: 893 lines across 7 modules. Tests: 1,386 lines.

The `nvmtl-air` row in `docs/COVERAGE.md` (currently `0 / 0 / pending`) should be
updated by the integration owner to: **1,529 read / 182 ported / 64 tests /
container complete, AIR IR deferred** — this lane was restricted to
`crates/nvmtl-air/**` and `docs/PORT-nvmtl-air.md`.

## 9. Unresolved

1. **`air_read` inner-function scan.** `nvExtractLinkedAir` needs it to decide
   whether a module defines `prefixPrimary_f`-style names. `find_linked_module`
   takes that decision as a predicate; a full port needs the bitstream + IR lane,
   or a shim that still calls the C `air_read`.
2. **LLVM bitstream reader** (`bitstream.c:257–306`, `bitstream.h` block API).
   Not started here. This is the next dependency for both the inner-function scan
   and any IR consumer.
3. **AIR IR builder** (`airir.c`, `airir.h`). 944 lines, not ported.
4. **`nakc` text reflection** (`.abi` `refl`/`reflm`/`refli`, `.varg5`
   `varg`/`vmem`/`vret`) and the `MTLBinding*` object construction in
   `NVMTLDevice.m`. Not container data; remains in the compiler/device shim.
5. **Cache key and cache-file safety** (`sha256Hex`, `nvSafeCacheFile`, `O_EXCL`
   publication). Not container parsing.
6. **`nvExtractLinkedAirFromCache`**: scans cached `.air` files. Deferred with the
   cache work.
7. **64-bit universal magic (`0xcafebabf`).** Not accepted by the C parser and
   therefore not by this port. Adding it would be a behaviour change, not a port.
8. No GPU, Metal runtime, `nakc` or hardware validation was performed. This is a
   host-side parser port only; readiness unchanged.

## 10. Reproduce

```powershell
cd D:\macos-all-drivers-rust
cargo test -p nvmtl-air
cargo clippy -p nvmtl-air --all-targets -- -D warnings
cargo fmt -p nvmtl-air -- --check
```
