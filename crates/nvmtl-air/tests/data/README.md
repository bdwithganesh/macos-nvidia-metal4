# Test data provenance

`gfx.metallib` (16,253 bytes) is a build artifact of this project, not a
third-party binary:

* source: `C:\hw\src\tools\nvaccel\air\gfx.metal` (project-owned, in the same
  repository);
* producer: Apple `metal` toolchain on the project's M1 host, recorded in the
  repository README ("fresh Apple Metal->AIR/metallib->NAK sm89" corpus);
* copy: `C:\hw\src\tools\nvaccel\air\gfx.metallib`;
* SHA-256: `fd84cb335e9d4c451d8211f01bce441d370f4402dab90e5692c7808a7456274c`.

It is kept because it is the container that exposed the function-list length
bug (`list_len` excludes the four-byte count) and it exercises real wrapper
bitcode headers. The synthetic 14-function compute and 5-function graphics
containers in `tests/common/mod.rs` are built from the format constants, so
the suite does not depend on this file for layout coverage.
