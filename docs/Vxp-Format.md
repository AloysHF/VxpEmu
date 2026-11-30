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

ELF images may be `ET_EXEC` (fixed virtual addresses) or `ET_DYN`
(position-independent). Both are mapped at the guest RAM base; `ET_DYN`
images additionally carry `DT_REL`/`DT_JMPREL` entries. VxpEmu applies
`R_ARM_RELATIVE`, `R_ARM_ABS32`, and `R_ARM_JUMP_SLOT` with the RAM base as
the load bias. The C++/EH runtime imports
(`__register_frame_info`, `__deregister_frame_info`, `_Jv_RegisterClasses`)
resolve to no-op `BX LR` thunks; any other undefined dynamic symbol is a
hard error rather than a null pointer.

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

## Compressed layout

Packages starting with the byte `0x78` are **not** one whole deflate
stream — the byte is simply the zlib CMF of the first section. The file
is a sequence of parts (verified against 11 real packages):

| Part | Content |
|---|---|
| `0 .. ro_size` | zlib stream of the read-only (code) section |
| `rw_offset .. +rw_size` | zlib stream of the read-write (data) section |
| `res_offset .. +res_size` | `.vm_res` resource blob |
| `tags_offset - 4 - 36` | 36-byte descriptor (`compress_ads_elf_info`-style): ro/rw offset, compressed size, decompressed size, BSS size, res offset/size |
| `tags_offset - 4` | descriptor size, u32 (36) |
| `tags_offset ..` | the tag block, exactly as in ELF-based packages |
| last 12 bytes | tag-block offset word + padding |

The firmware image is rebuilt as: inflate RO at image offset 0, inflate
RW right after it, then the zero-filled BSS tail; the entry point is
image offset 0. The tag block, being at the tail of the on-disk file,
parses the same way as for ELF packages — names and RAM sizes are
available for compressed packages too.

## Resource section

Packages carry resources in a `.vm_res` blob (observed): bitmaps, audio
clips, and localized strings addressed by resource ids from the code —
as an ELF section in regular packages and as the dedicated resource part
of compressed packages.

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
