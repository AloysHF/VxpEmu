# VXP Package Format

This document describes the on-disk layouts VxpEmu parses. It is a working
summary of observed packages; entries marked *observed* come from sample
inspection and may be refined as the loader work proceeds.

## Generations

| Generation | Platform era | Container | Notes |
|---|---|---|---|
| VRE 1.x | 2007–2009 | `.axf` | ARM ELF image; APIs differ from the later generation |
| VRE 2.x/3.x | 2009–2011 | `.vxp` | Introduces the TLV tag block and compressed variant |
| MRE 1.0–3.1 | 2011–2016 | `.vxp` | `vm_`-prefixed API surface; NOT backward compatible with VRE 1.x |

## `.vxp` variants

Three payload layouts exist under the same extension:

| Variant | First bytes | Layout |
|---|---|---|
| Regular | `7F 45 4C 46` (ELF) | ARM ELF image; the `.vm_res` section holds images, audio, and strings unpacked |
| Compressed | `0x78 0x9C` / `0x78 0xDA` (zlib) | A single zlib stream over code and resources; produced by the Gameloft toolchain. Inflate before ELF parsing |
| ELF | `7F 45 4C 46` (ELF) | Raw ELF images used by IoT boards |

The loader distinguishes compressed packages by the zlib CMF byte plus the
header check bits; everything starting with the ELF magic goes down the ELF
path. `.axf` files are the plain ELF container of VRE 1.x — the extension
is the only content-level difference from the ELF `.vxp` variant.

## Tag block

MRE packages carry a trailing tag block terminated by the ASCII marker
`VDE10`. The block is a sequence of 4-byte little-endian fields describing
the application name, package id, target resolution, RAM requirement,
compiler type, and permissions. Parsing of individual tags lands with the
loader work; the field layout is being cross-checked against observed
samples (observed).

## Resource section

Regular packages carry resources in the `.vm_res` section (observed):
bitmaps, audio clips, and localized strings addressed by resource ids from
the code. Compressed packages include the same resources inside the zlib
stream.

## Companion files

| Extension | Role |
|---|---|
| `.vsm` | Shared module loaded by applications (DLL-like runtime component) |
| `.vso` | Shared object |
| `.vpp` | Provider package |
| `.vsp` / `.vtp` | Extensions / skins and plugins |

Applications live under `/vre/` (VRE devices) or `/MRE/` (MRE devices) on
internal storage or the memory card.

## Encoding

User-visible strings are UCS-2. Paths use forward slashes and the device
file systems are case-insensitive.
