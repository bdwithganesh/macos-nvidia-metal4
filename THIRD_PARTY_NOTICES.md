# Third-party notices

This repository is original work licensed under MIT OR Apache-2.0, except for
the files listed below, which keep their own copyright headers and licences.

| Path | Origin | Licence |
|---|---|---|
| `shims/objc/spi/CMBaseObjectSPI.h` | WebKit (Apple Inc.) | BSD-2-Clause (header retained) |
| `shims/objc/spi/VTVideoDecoderSPI.h` | WebKit (Apple Inc.) | BSD-2-Clause (header retained) |

## Projects consulted

The following projects were used as public references for hardware behaviour
and interfaces. Where code follows one of them closely, a comment at that spot
says so.

| Project | Licence |
|---|---|
| nouveau (Linux kernel DRM driver) | MIT |
| NVIDIA open-gpu-kernel-modules / open-gpu-doc | MIT / CC |
| Mesa (NVK, NAK) | MIT |
| envytools | MIT |

## Not included

No NVIDIA firmware (GSP-RM, booters, FWSEC, VBIOS), no NVIDIA driver binaries,
and no Apple binaries or proprietary source are distributed here. Tests that
need firmware read the user's own copy at run time and skip otherwise.

## Trademarks

NVIDIA, GeForce and RTX are trademarks of NVIDIA Corporation. Apple, macOS and
Metal are trademarks of Apple Inc. This project is not affiliated with either.
