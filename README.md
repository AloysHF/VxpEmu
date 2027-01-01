# VxpEmu — 沃勤 VRE / 联发科 MRE（.vxp）功能机应用模拟器（A VRE/MRE application emulator written in Rust）

<p align="center">
  <img src="res/logo-banner.png" alt="VxpEmu" width="600">
</p>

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

VxpEmu is a Rust emulator for the 沃勤 (Vogins) VRE and 联发科 (MediaTek) MRE application platforms — the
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

> **Experimental (version 0.1.0).** Scripted gameplay is verified for a VRE
> `.axf` title and an MRE `.vxp` title in the standalone and libretro
> builds. The [compatibility list](docs/Game-Compatibility.md) records
> the tested packages, controls, and known limitations.

## Features

### Implemented

- **Package format detection** — regular, compressed, and ELF `.vxp`
  layouts plus VRE 1.x `.axf`. The loader reconstructs compressed firmware
  images directly from zlib or raw LZMA1 streams.
- **ARMv5TE interpreter** — user-mode ARM and Thumb states: data processing,
  word/halfword/signed transfers, doubleword and block transfers, multiply, the branch
  family (B/BL/BX/BLX), long Thumb branches, stack operations, and typed
  halts for unimplemented encodings
- **ELF loading** — `ET_EXEC` and `ET_DYN` images with `PT_LOAD` mapping,
  ARM dynamic relocations (`RELATIVE`/`ABS32`/`JUMP_SLOT`), and explicit
  errors for unresolved imports
- **VRE and MRE boot protocols** — segment mapping, the boot argument
  block, and VRE static-base data relocation
- **`vm_` API bridge** — symbol resolution (`vm_get_sym_entry`), screen
  geometry, time, vsprintf, GB2312→UCS-2 conversion, wstrlen, the file
  family (open/close/read/write/getsize/mkdir over in-memory handles),
  heap (malloc/calloc/free/realloc), and the graphics family
  (layers, fillrect, drawtext with embedded CJK glyphs, string metrics)
- **Event loop** — CREATE and PAINT at startup, with keypad transitions
  and periodic guest timers during execution
- **Rendering** — RGB565 layer composition, transparent and tiled image
  blits, right-angle canvas rotation, VRE text clipping and resource-ID
  drawing, and headless PNG capture of the presented frame
- **Feature-phone screen model** — 240×320 by default, with both frontends
  reading resolution hints such as `480x800` from the package path
- **Package resources** — lookup of images, strings, and other assets in
  ELF and compressed packages, including file-based resource archives and
  both file-relative and resource-section-relative offsets
- **Guest file system** — drive-letter paths over in-memory storage,
  including the executable path used by file-based resource loaders
- **Standalone frontend** — the `vxpemu` binary opens a scaled minifb window
  (`--scale`), maps host keys onto the phone keypad, rebinds any guest key
  with `--remap GUEST_KEY:KEY`, and can draw an optional virtual keypad
  (`--virtual-keypad`); it also offers headless inspection, frame statistics,
  CPU traces, and PNG capture
- **Guest file persistence** — `--persist-dir` loads save files at boot and
  writes guest changes back immediately; the libretro core uses the frontend
  save directory
- **Guest file selection** — applications such as NesGo can open files from
  guest storage with the keypad or by tapping a file name
- **Libretro core** — loads content, dispatches the unified RetroPad layout
  (including analog sticks and the L3 number layer) and the matching direct
  keyboard input (`RETRO_DEVICE_KEYBOARD`), presents the guest framebuffer
  (optionally with a virtual phone keypad), and supports content-bound
  save states (bincode + LZ4 + CRC32)

### Planned (Roadmap)

- **Broader `vm_` surface** — remaining graphics, resource, and device APIs
- **Remaining Thumb coverage** — encodings seen after the first ET_DYN
  bring-up pass still stop with typed halts
- **Package compatibility** — remaining boot, runtime, and display issues
  across both generations
- **Audio** — the `vm_` audio bridge and MIDI/PCM playback (no samples yet)
- **Network services** — the platform's online features

## Usage

### Interactive Window (Standalone Mode)

Running `vxpemu` without any arguments opens a GUI launcher (pick a `.vxp`/`.axf`
package or drag it in; preview and copy the equivalent command line, and add
extra CLI arguments via a picker with completions and live validation).
Passing any argument keeps the command-line behaviour below unchanged.

```bash
cargo run --release -p vxpemu -- path/to/app.vxp
```

Opens the emulated phone screen in a scaled window (`--scale`, default 2).
Arrow keys drive the D-pad, Enter is OK, X/Z are the left/right soft keys,
S/A are `*`/`#`, and 0–9 are the number keys. Rebind any guest key with
`--remap GUEST_KEY:KEY` (for example `--remap enter:space`). A connected
physical gamepad uses the same RetroPad layout as the libretro core, with L3
as the number-layer modifier (see
[Standalone Emulator](docs/Standalone-Emulator.md)).
The left mouse button controls the guest pen. Press Escape to quit. Use
`--screen WIDTHxHEIGHT` to select the device panel explicitly.

`--virtual-keypad` draws an on-screen phone keypad around the guest screen
(a 3x7 dock below in portrait, or two 3x4 side rails in landscape); click or
drag on it to press keys while the guest screen keeps its pen input.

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
  --press 30:lsk --press 65:ok --tap 90:120:160
```

`--press` repeats `frame:key` pairs (`up`, `down`, `left`, `right`, `ok`,
`lsk`, `rsk`, `0`-`9`, `star`, `pound`). `--tap` takes `frame:x:y`
triples in guest coordinates.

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
