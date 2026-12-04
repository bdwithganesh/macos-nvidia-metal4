# Real AIR fixtures

Both files are project-owned build outputs copied unmodified from
`C:\hw\src\tools\nvaccel\air\` (inputs `gfx.metal` and `air_kernels.metal` are
in the same directory). They are Apple-produced AIR wrapped in `MTLB`
containers; the modules inside use the bitcode wrapper header.

| File | Bytes | SHA-256 | Modules |
|---|---:|---|---:|
| `gfx.metallib` | 16,253 | `fd84cb335e9d4c451d8211f01bce441d370f4402dab90e5692c7808a7456274c` | 5 |
| `air_kernels.metallib` | 52,641 | `4fd3b2472d0dd68cbc110ea0a03dc01072b889cc2b7136700a268362f579f383` | 14 |

`golden/<module>.txt` is the verbatim output of the shipped C reference
(`airir.c` + `bitstream.c`) through the dumper listed in
`docs/PORT-nvmtl-airir.md`, one file per module. The Rust test compares the full
dump, so a golden change means a parsed field changed.

`golden/synthetic_all_ops.txt` is the same dump for
`synthetic_all_ops.air`, a hand-built module (`tests/ir.rs`,
`synthetic_all_ops()`) that exercises `freeze`, `unop`, `switch`,
`unreachable`, `atomicrmw`, `cmpxchg`, `fence` and `call` — instructions the
project fixtures do not contain. The C oracle accepts it and the dumps match
field for field.

Modules: `v_main`, `v_pull`, `v_depth`, `f_main`, `f_flat`; `k_vadd`,
`k_collatz`, `k_reduce`, `k_hist`, `k_table`, `k_simd`, `k_math`,
`k_tex_copy`, `k_tex_sample`, `k_call`, `k_fconst`, `k_argbuf`, `k_tex_kinds`,
`k_tex3d_write`; plus the synthetic `synthetic_all_ops`.
