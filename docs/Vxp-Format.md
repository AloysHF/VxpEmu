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
| Compressed | zlib header or five-byte LZMA1 properties prefix | Separate compressed code and data streams, with file-backed resources. The loader reconstructs a flat ARM image |
| ELF | `7F 45 4C 46` (ELF) | Raw ELF images used by IoT boards |

The loader uses the zlib header or the LZMA1 properties prefix together with
a valid compressed descriptor. Packages with ELF magic go through the ELF
loader. The `.axf` extension identifies the legacy VRE container. The ELF
section layout determines whether the loader relocates static-base writable
data, including for ELF-based `.vxp` packages.

ELF images may be `ET_EXEC` (fixed virtual addresses) or `ET_DYN`
(position-independent). Both are mapped at the guest RAM base; `ET_DYN`
images additionally carry `DT_REL`/`DT_JMPREL` entries. VxpEmu applies
`R_ARM_RELATIVE`, `R_ARM_ABS32`, and `R_ARM_JUMP_SLOT` with the RAM base as
the load bias. The C++/EH runtime imports
(`__register_frame_info`, `__deregister_frame_info`, `_Jv_RegisterClasses`)
resolve to no-op `BX LR` thunks; any other undefined dynamic symbol is a
hard error rather than a null pointer.

VRE images with static-base-relative writable data reserve the adjoining
BSS in the same writable block, including when its section address is
above the code's link base. The guest heap starts after that block.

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
| `0x05` | application version | raw version payload |
| `0x0F` | RAM requirement | u32 KiB (e.g. 500, 1024) |
| `0x12` | numeric service string | ASCII digits |
| `0x27` | optional vendor service configuration | raw text payload |

String payloads are UCS-2-LE on the vast majority of packages (the
platform default encoding); pure-ASCII payloads are legal in GB18030 as
well, and VxpEmu sniffs the encoding by the position of NUL bytes rather
than trusting a charset flag.

`vm_get_vm_tag` reads the application version and service configuration
from the requested virtual file. With no destination buffer, it reports
the number of bytes required. With a buffer, it copies the raw tag
payload. A package with no service configuration reports an empty string.

## Compressed layout

The first stream contains the read-only code section. The descriptor
identifies the stored and decoded lengths of the separate code and
writable data streams.

| Part | Content |
|---|---|
| `0 .. ro_size` | zlib or LZMA1 stream of the read-only (code) section |
| `rw_offset .. +rw_size` | zlib or LZMA1 stream of the writable data section |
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

Each LZMA1 stream starts with one properties byte and a four-byte
little-endian dictionary size, followed by raw LZMA1 data. The decoded
size comes from the VXP descriptor. The loader checks the section lengths
and caps the reconstructed code, data, and BSS image at 32 MiB.

## Resource section

Packages carry resources in a `.vm_res` blob (observed): bitmaps, audio
clips, and localized strings addressed by resource ids from the code —
as an ELF section in regular packages and as the dedicated resource part
of compressed packages.

An ELF resource directory can point to file-absolute assets beyond the
declared `.vm_res` section. The directory scan is bounded by the section
and the asset reads are bounded by the file.

Named offset lookups return absolute file offsets suitable for file seeks.
`vm_resource_get_data` accepts offsets in the resource directory's own
convention and translates offsets relative to `.vm_res` before reading
the package bytes. Individual asset reads expose the encoded data directly,
with a zero-byte prefix reported by `vm_get_res_header`.

The guest can reopen the running package through the virtual path returned
by `vm_get_exec_filename`. That path includes the `.vxp` or `.axf` suffix
and addresses the original file bytes used for seeking to resource offsets.
Appending `.res` to that path opens a separate view of the embedded
resource directory when a companion file is absent. Its directory offsets
are relative to the start of the resource file.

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
