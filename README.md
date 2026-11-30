# VxpEmu — A VRE/MRE (.vxp) application emulator written in Rust

<p align="center">
  <a href="https://aloyshf.github.io/VxpEmu/"><img src="https://img.shields.io/badge/Website-VxpEmu-4F8CFF?logo=githubpages&logoColor=white" alt="Website"></a>
  <a href="https://github.com/AloysHF/VxpEmu/actions/workflows/ci.yml"><img src="https://github.com/AloysHF/VxpEmu/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="https://git.libretro.com/libretro/vxpemu/-/pipelines"><img src="https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fgit.libretro.com%2Fapi%2Fv4%2Fprojects%2Flibretro%252Fvxpemu%2Fpipelines%3Fref%3Dmaster%26per_page%3D1&query=%24%5B0%5D.status&label=Pipeline%20Status&logo=gitlab&cacheSeconds=300" alt="Gitlab Pipeline Status" ></a>
  <a href="https://github.com/AloysHF/VxpEmu/releases/latest"><img src="https://img.shields.io/github/v/release/AloysHF/VxpEmu" alt="Release"></a>
  <a href="https://github.com/AloysHF/VxpEmu/releases"><img src="https://img.shields.io/github/downloads/AloysHF/VxpEmu/total" alt="Downloads"></a>
  <a href="https://sonarcloud.io/dashboard?id=AloysHF_VxpEmu"><img src="https://sonarcloud.io/api/project_badges/measure?project=AloysHF_VxpEmu&metric=alert_status" alt="Quality Gate Status"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL%203.0-blue.svg" alt="License: GPL 3.0"></a>
  <a href="https://discord.gg/E4SQjXUkZy"><img src="https://img.shields.io/badge/Discord-Join%20Us-5865F2?logo=discord&logoColor=white" alt="Discord"></a>
  <a href="https://qm.qq.com/q/LAO7DKAWUC"><img src="https://img.shields.io/badge/QQ%E7%BE%A4-Join%20Us-12B7F5?logo=tencent-qq&logoColor=white" alt="QQ Group"></a>
</p>

VxpEmu is a Rust emulator for the VRE and MRE application platforms — the
download-and-run application ecosystem operated by Vogins and MediaTek on
MTK-based feature phones from 2009 through the early 2020s. Applications
ship as `.vxp` packages containing position-independent ARM machine code
that resolves platform APIs at load time through `vm_get_sym_entry`, run on
128×160 through 480×800 RGB565 screens, and store their text in UCS-2. The
earlier VRE 1.x generation uses the `.axf` ELF container. VxpEmu loads both
package formats and, through a pure-Rust high-level emulation of the
platform, aims to run them on the desktop and in RetroArch.

VxpEmu uses the `vxpemu` command, crates and libretro core identifiers.

## Status

> **Experimental (version 0.1.0).** Both package generations load and
> execute: the ARMv5TE interpreter runs real packages through the platform
> boot protocol, the `vm_` API bridge serves symbol resolution, file
> system, heap, text formatting, and graphics calls, and the event loop
> drives guest PAINT handlers — rendering actual frames (verified on an
> MRE title drawn through `vm_graphic_fillrect`/`drawtext`). Compatibility
> is still limited; see [Game Compatibility](docs/Game-Compatibility.md)
> for the verification criteria.

## Features

### Implemented

- **Package format detection** — regular, compressed (Gameloft-toolchain
  zlib), and ELF `.vxp` layouts plus VRE 1.x `.axf`; compressed packages
  rebuild the firmware image from their segmented zlib streams
- **ARMv5TE interpreter** — user-mode ARM and Thumb states: data processing,
  word/halfword/signed transfers, block transfers, multiply, the branch
  family (B/BL/BX/BLX), long Thumb branches, stack operations, and typed
  halts for unimplemented encodings
- **ELF loading** — `ET_EXEC` and `ET_DYN` images with `PT_LOAD` mapping,
  ARM dynamic relocations (`RELATIVE`/`ABS32`/`JUMP_SLOT`), and explicit
  errors for unresolved imports
- **MRE boot protocol** — segment mapping, the argument block, and the
  R9/R0/LR register conventions
- **`vm_` API bridge** — symbol resolution (`vm_get_sym_entry`), screen
  geometry, time, vsprintf, GB2312→UCS-2 conversion, wstrlen, the file
  family (open/close/read/write/getsize/mkdir over in-memory handles),
  heap (malloc/calloc/free/realloc), and the graphics family
  (layers, fillrect, drawtext with embedded CJK glyphs, string metrics)
- **Event loop** — CREATE/PAINT system events drive guest handlers every
  frame; guest timers fire on their period
- **Rendering** — guest graphics compose into the RGB565 screen
  framebuffer, captured headlessly as PNG
- **Feature-phone screen model** — RGB565 framebuffer sized from the
  package tags with a 240×320 default
- **Guest file system** — drive-letter style paths over in-memory storage
- **Standalone frontend** — the `vxpemu` binary opens a scaled minifb window
  (`--scale`), maps host keys onto the phone keypad, and also offers headless
  inspection, frame statistics, CPU traces, and PNG capture
- **Guest file persistence** — `--persist-dir` loads save files at boot and
  writes guest changes back immediately; the libretro core uses the frontend
  save directory
- **Libretro core** — loads content, dispatches RetroPad input, presents the
  guest framebuffer, and supports content-bound save states
    (bincode + LZ4 + CRC32)

### Planned (Roadmap)

- **Broader `vm_` surface** — the remaining graphics/canvas calls and the
  resource family (`vm_res_*`)
- **Remaining Thumb coverage** — encodings seen after the first ET_DYN
  bring-up pass still stop with typed halts
- **VRE stack conventions** — several VRE-era packages dereference pointers
  the current boot/stack model does not supply
- **Audio** — the `vm_` audio bridge and MIDI/PCM playback (no samples yet)
- **Network services** — the platform's online features

## Usage

### Interactive Window (Standalone Mode)

```bash
cargo run --release -p vxpemu -- path/to/app.vxp
```

Opens the emulated phone screen in a scaled window (`--scale`, default 2).
Arrow keys drive the D-pad, Enter is OK, Z/X are the soft keys, and 0–9 are
the number keys. Press Escape to quit.

Use `--persist-dir DIR` to keep guest-created files on disk across runs
(save data loads back at boot); the RetroArch core persists under the
frontend save directory automatically.

### Package Inspection and Headless Runs

```bash
cargo run --release -p vxpemu -- path/to/app.vxp --info
cargo run --release -p vxpemu -- path/to/app.vxp --headless --frames 60
```

Headless runs and PNG captures do not open a window. The command below runs
200 deterministic frames and saves the presented frame:

```bash
vxpemu path/to/app.vxp --screenshot shot.png --screenshot-frames 200 \
  --press 30:lsk --press 65:ok
```

`--press` repeats `frame:key` pairs (`up`, `down`, `left`, `right`, `ok`,
`lsk`, `rsk`, `0`-`9`, `star`, `pound`).

## Building

Requires [Rust](https://www.rust-lang.org/tools/install) (stable); the
workspace uses edition 2021. Use `cargo build --workspace` to build both
frontends and the shared core. A plain `cargo build` builds the libretro
core and its dependencies.

## Architecture

```
crates/
├── vxpemu-core/       Platform-independent emulator core (library)
│   └── src/
│       ├── format.rs      Package detection, inflate, compressed layout
│       ├── tags.rs        VDE10 tag block + UCS-2/GB18030 decoding
│       ├── loader.rs      ELF32/ARM header, PT_LOAD, dynamic relocations
│       ├── memory.rs      Flat little-endian guest address space
│       ├── cpu.rs         ARMv5TE ARM/Thumb interpreter
│       ├── api.rs         vm_get_sym_entry symbol slots
│       ├── emulator.rs    VxpMachine: boot, event loop, vm_ dispatch
│       ├── display.rs     RGB565 framebuffer, text, blitting
│       ├── input.rs       Feature-phone keypad model
│       ├── vfs.rs         Guest file system + host persistence
│       ├── vsprintf.rs    C-style guest string formatting
│       ├── save_state.rs  Versioned, CRC-checked machine snapshots
│       └── error.rs       Shared thiserror enum
├── vxpemu/            Standalone desktop frontend (headless modes)
└── vxpemu-libretro/    Libretro core (cdylib named `vxpemu`)
```

The workspace `default-members` targets the libretro core so cross-target
buildbots do not need desktop GUI libraries. See
[Architecture](docs/architecture.md) for details.

## Documentation

- [Architecture](docs/architecture.md)
- [VXP Package Format](docs/Vxp-Format.md)
- [Game Compatibility](docs/Game-Compatibility.md)
- [Standalone Emulator](docs/Standalone-Emulator.md)
- [RetroArch Core](docs/RetroArch-Core.md)
- [Android Libretro Core](docs/Android-Libretro-Core.md)
- [iOS Libretro Core](docs/iOS-Libretro-Core.md)
- [EmulatorJS Core](docs/EmulatorJS-Core.md)
- [Release Process](docs/Release-Process.md)
- [Contributing](docs/CONTRIBUTING.md)

## License

VxpEmu is licensed under the [GPL-3.0-or-later](LICENSE).
