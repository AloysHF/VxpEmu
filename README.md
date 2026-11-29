# VxpEmu — A VRE/MRE (.vxp) application emulator written in Rust

<p align="center">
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

> **Experimental (version 0.1.0).** Package format detection, the compressed
> package inflate path, and the screen/input/filesystem scaffolding are in
> place. The ARM interpreter and the `vm_` API bridge are under active
> development; applications do not render yet. See
> [Game Compatibility](docs/Game-Compatibility.md) for the verification
> criteria.

## Features

### Implemented

- **Package format detection** — regular, compressed (Gameloft-toolchain
  zlib), and ELF `.vxp` layouts plus VRE 1.x `.axf`, with the compressed
  inflate path
- **Feature-phone screen model** — RGB565 framebuffer sized from the
  package tags with a 240×320 default
- **Guest file system** — drive-letter style paths over in-memory storage
- **Headless frontend** — the `vxpemu` binary inspects packages, runs
  deterministic frame schedules, and captures PNG screenshots

### Planned (Roadmap)

- **ARM interpreter** — ARMv5TE user-mode execution for position-independent
  package code
- **`vm_` platform API bridge** — display, input, audio, files, and
  `vm_get_sym_entry` symbol resolution
- **VRE 1.x (`.axf`) API bridge** — the legacy generation behind the MRE
  loader
- **Standalone window** — the minifb desktop frontend
- **Libretro core** — RetroArch integration with RetroPad keypad mapping
- **Save states and guest file persistence**
- **Audio** — MIDI and PCM playback
- **Network services** — the platform's online features

## Usage

### Package Inspection (Standalone Mode)

```bash
cargo run --release -p vxpemu -- path/to/app.vxp --info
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

## Documentation

- [Architecture](docs/architecture.md)
- [VXP Package Format](docs/Vxp-Format.md)
- [Game Compatibility](docs/Game-Compatibility.md)
- [Contributing](docs/CONTRIBUTING.md)

## License

VxpEmu is licensed under the [GPL-3.0-or-later](LICENSE).
