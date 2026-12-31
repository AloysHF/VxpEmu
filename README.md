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

VxpEmu is a Rust emulator for the 沃勤 (Vogins) VRE and 联发科 (MediaTek) MRE
application platforms — the download-and-run ecosystem operated on MTK-based
feature phones from 2009 through the early 2020s. Applications ship as `.vxp`
packages (or VRE 1.x `.axf` ELF containers) containing position-independent ARM
machine code that resolves platform APIs at load time through
`vm_get_sym_entry`, run on 128×160 through 480×800 RGB565 screens, and store
their text in UCS-2. VxpEmu runs them on the desktop and in RetroArch.

## Features

- **Package format detection** — regular, compressed, and ELF `.vxp` layouts plus VRE 1.x `.axf`, reconstructing compressed firmware images from zlib or raw LZMA1 streams
- **ARMv5TE interpreter** — user-mode ARM and Thumb states with data processing, load/store, multiply, branch family, and typed halts for unimplemented encodings
- **ELF loading and boot protocols** — `ET_EXEC`/`ET_DYN` images, `PT_LOAD` mapping, ARM dynamic relocations, segment mapping, boot argument blocks, and VRE static-base relocation
- **`vm_` API bridge and event loop** — symbol resolution (`vm_get_sym_entry`), screen geometry, time, vsprintf, GB2312→UCS-2 conversion, in-memory file and heap families, graphics with embedded CJK glyphs, CREATE/PAINT events, keypad transitions, and guest timers
- **Rendering and resources** — RGB565 layer composition, transparent/tiled blits, canvas rotation, VRE text clipping, resource-ID drawing, and lookup of images/strings/assets in ELF and compressed packages
- **Guest file system and persistence** — drive-letter paths over in-memory storage, `--persist-dir` save persistence, and guest file selection with the keypad or pen
- **Frontends** — standalone `vxpemu` binary with `--scale`, `--remap`, `--virtual-keypad`, headless inspection, CPU traces, and PNG capture; libretro core with RetroPad (including L3 number layer), keyboard, pen input, and content-bound save states (bincode + LZ4 + CRC32)

## Quick Start

Requires [Rust](https://www.rust-lang.org/tools/install) (stable). Application packages are not included; supply legally obtained `.vxp` or `.axf` files separately.

```bash
cargo run --release -p vxpemu -- path/to/app.vxp
```

- **Desktop**: [Standalone Emulator](docs/Standalone-Emulator.md) — keypad controls, virtual keypad, headless inspection, screenshots, and `--press`/`--tap` schedules
- **RetroArch**: [RetroArch Core](docs/RetroArch-Core.md) — installation, RetroPad mapping, and core options

## Documentation

- [Architecture](docs/architecture.md) — crate layout, core structure, execution pipeline, frontends, testing, and roadmap
- [VXP Package Format](docs/Vxp-Format.md) — package layouts and resource archives
- [Game Compatibility](docs/Game-Compatibility.md) — tested packages, controls, and known limitations
- [Standalone Emulator](docs/Standalone-Emulator.md) and [RetroArch Core](docs/RetroArch-Core.md)
- [Android Libretro Core](docs/Android-Libretro-Core.md), [iOS Libretro Core](docs/iOS-Libretro-Core.md), [EmulatorJS Core](docs/EmulatorJS-Core.md)
- [Release Process](docs/Release-Process.md) and [Contributing](docs/CONTRIBUTING.md)

## License

VxpEmu is licensed under the [GPL-3.0-or-later](LICENSE).
