#!/usr/bin/env python3
"""Disassemble ARM / Thumb code inside a `.vxp` package.

Debug helper for bring-up work: it locates the ELF (or flat compressed)
payload, then disassembles a window of guest addresses with Capstone. Guest
virtual addresses are mapped the same way the loader maps them, so the
addresses printed by `--trace` can be pasted straight in.

Usage:
    python scripts/disasm.py <package> <addr> [--count N] [--arm|--thumb]
    python scripts/disasm.py <package> 0x110abc --count 24

Requires `capstone` (`pip install capstone`).
"""

from __future__ import annotations

import argparse
import struct
import sys
from pathlib import Path

try:
    import capstone
except ImportError:  # pragma: no cover - developer convenience only
    sys.exit("capstone is required: pip install capstone")

PT_LOAD = 1
SHT_PROGBITS = 1
SHF_EXECINSTR = 0x4

#: Address the machine maps the guest image at; `--trace` prints RAM-absolute
#: program counters, so this is also the bias to strip from them.
RAM_BASE = 0x0010_0000


def find_elf(data: bytes) -> int:
    """Offset of the ELF header inside the package payload."""
    offset = data.find(b"\x7fELF")
    return offset


def reconstruct_compressed(data: bytes) -> bytes | None:
    """Rebuild the flat image of a Gameloft-toolchain compressed package.

    Those packages keep the code in two zlib streams described by a 36-byte
    `compress_ads_elf_info` record just before the tag block; the result is a
    flat binary the machine maps at [`RAM_BASE`], with no ELF header at all.
    """
    import zlib

    try:
        tags_offset = struct.unpack_from("<I", data, len(data) - 12)[0]
        if tags_offset < 40 or tags_offset > len(data):
            return None
        if struct.unpack_from("<I", data, tags_offset - 4)[0] != 36:
            return None
        words = struct.unpack_from("<9I", data, tags_offset - 40)
        ro_off, ro_size, org_ro, rw_off, rw_size, org_rw, zi_size = words[:7]
        ro = zlib.decompressobj().decompress(data[ro_off:ro_off + ro_size])
        rw = zlib.decompressobj().decompress(data[rw_off:rw_off + rw_size])
    except (struct.error, zlib.error):
        return None
    if len(ro) != org_ro or len(rw) != org_rw:
        return None
    return ro + rw + b"\x00" * zi_size


def map_segments(data: bytes, elf: int) -> list[tuple[int, int, int]]:
    """Return `(vaddr, file_offset, file_size)` for every PT_LOAD segment."""
    phoff = struct.unpack_from("<I", data, elf + 28)[0]
    phentsize = struct.unpack_from("<H", data, elf + 42)[0]
    phnum = struct.unpack_from("<H", data, elf + 44)[0]
    segments = []
    for index in range(phnum):
        base = elf + phoff + index * phentsize
        p_type, p_offset, p_vaddr = struct.unpack_from("<III", data, base)
        p_filesz = struct.unpack_from("<I", data, base + 16)[0]
        if p_type != PT_LOAD:
            continue
        segments.append((p_vaddr, p_offset, p_filesz))
    return segments


def exec_sections(data: bytes, elf: int) -> list[tuple[int, int, int]]:
    shoff = struct.unpack_from("<I", data, elf + 32)[0]
    shentsize = struct.unpack_from("<H", data, elf + 46)[0]
    shnum = struct.unpack_from("<H", data, elf + 48)[0]
    if shnum == 0 or shentsize != 40:
        return []
    sections = []
    for index in range(shnum):
        base = elf + shoff + index * shentsize
        kind, flags = struct.unpack_from("<II", data, base + 4)
        addr, offset, size = struct.unpack_from("<III", data, base + 12)
        if kind == SHT_PROGBITS and flags & SHF_EXECINSTR:
            sections.append((addr, offset, size))
    return sections


def to_file_offset(addr: int, elf: int, segments, sections) -> int | None:
    for vaddr, offset, size in sections:
        if vaddr <= addr < vaddr + size:
            return elf + offset + (addr - vaddr)
    for vaddr, offset, size in segments:
        if vaddr <= addr < vaddr + size:
            return elf + offset + (addr - vaddr)
    return None


def disassemble(image: bytes, offset: int, addr: int, args, flat: bool = False) -> int:
    """Print `args.count` instructions starting at `offset` in `image`."""
    if args.thumb:
        thumb = True
    elif args.arm:
        thumb = False
    elif flat:
        # A flat image has no entry word to consult; every compressed package
        # in the corpus starts in ARM state.
        thumb = False
    else:
        thumb = (entry_state & 1) == 1
    mode = capstone.CS_MODE_THUMB if thumb else capstone.CS_MODE_ARM
    engine = capstone.Cs(capstone.CS_ARCH_ARM, mode)
    engine.detail = False
    print(f"# {args.package.name} addr={addr:#x} mode={'thumb' if thumb else 'arm'}")
    code = image[offset : offset + args.count * 4]
    for insn in engine.disasm(code, addr):
        print(f"{insn.address:08x}  {insn.bytes.hex():8s}  {insn.mnemonic:8s} {insn.op_str}")
    return 0


entry_state = 0


def main() -> int:
    global entry_state
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("package", type=Path)
    parser.add_argument("addr", type=str, help="guest virtual address (0x...)")
    parser.add_argument("--count", type=int, default=20)
    parser.add_argument("--arm", action="store_true", help="ARM state (default)")
    parser.add_argument("--thumb", action="store_true", help="Thumb state")
    args = parser.parse_args()

    data = args.package.read_bytes()
    elf = find_elf(data)
    if elf < 0:
        # Compressed packages carry a flat image with no header; the machine
        # maps it verbatim at RAM_BASE.
        image = reconstruct_compressed(data)
        if image is not None:
            offset = int(args.addr, 0) - RAM_BASE
            if not 0 <= offset < len(image):
                sys.exit(f"{args.addr} is outside the reconstructed image")
            return disassemble(image, offset, offset + RAM_BASE, args, flat=True)
        sys.exit("no ELF payload in this package")
    segments = map_segments(data, elf)
    sections = exec_sections(data, elf)

    addr = int(args.addr, 0)
    offset = to_file_offset(addr, elf, segments, sections)
    if offset is None:
        # The machine maps the image at RAM_BASE, so `--trace` addresses are
        # RAM-absolute. Retry with the base stripped before giving up.
        if addr >= RAM_BASE:
            addr -= RAM_BASE
            offset = to_file_offset(addr, elf, segments, sections)
    if offset is None:
        sys.exit(f"{addr:#x} is not inside a mapped segment")

    entry_state = struct.unpack_from("<I", data, elf + 24)[0]
    return disassemble(data, offset, addr, args)


if __name__ == "__main__":
    raise SystemExit(main())
