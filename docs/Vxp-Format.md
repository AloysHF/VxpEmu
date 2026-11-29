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

Regular and ELF `.vxp` packages carry a tag block of `id: u32`,
`size: u32`, `data: [u8; size]` records terminated by an `id == 0`
record. The block starts at the little-endian u32 offset stored 12 bytes
before end of file; the remaining 8 tail bytes are unspecified padding.

Verified against samples (MRE-era packages): well-known ids observed so
far —

| id | meaning | observed content |
|----|---------|------------------|
| `0x01` | device/IMS string | UCS-2 text |
| `0x04` | application name | UCS-2 or ASCII text, NUL-terminated |
| `0x0F` | RAM requirement | u32 KiB (e.g. 500, 1024) |
| `0x12` | numeric service string | ASCII digits |

String payloads are UCS-2-LE on the vast majority of packages (the
platform default encoding); pure-ASCII payloads are legal in GB18030 as
well, and VxpEmu sniffs the encoding by the position of NUL bytes rather
than trusting a charset flag.

Compressed (Gameloft-toolchain) packages keep their metadata in a
different structure: the inflated payload starts with machine code rather
than an ELF header and the tail words do not carry the same offset, so
the loader treats those packages as tag-less until the compressed layout
is mapped.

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
