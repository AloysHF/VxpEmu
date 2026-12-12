# RetroArch Core

VxpEmu ships a libretro core (`vxpemu_libretro`). The core loads a VRE/MRE
package, drives the guest through the ARM interpreter and `vm_` API bridge,
and presents the emulated RGB565 framebuffer through RetroArch's software
video path.

## Building

```bash
cargo build -p vxpemu-libretro --release
```

The cdylib is named `vxpemu`; copy it into RetroArch as
`vxpemu_libretro.<ext>` (`dll` on Windows, `so` on Linux and Android,
`dylib` on macOS):

```
target/release/vxpemu.dll        → $RETRO_ARCH_HOME/cores/vxpemu_libretro.dll
crates/vxpemu-libretro/vxpemu_libretro.info → $RETRO_ARCH_HOME/info/
```

Prebuilt cores for Windows, macOS, Linux (x86_64, aarch64, i686, armhf),
Android, iOS, webOS, and the browser (EmulatorJS) come from the rolling
`nightly-build` release.

Nintendo Switch 1 and 2 builds (`vxpemu-switch1-libretro.tar.gz`,
`vxpemu-switch2-libretro.tar.gz`) ship in the same release; see
[Switch Libretro Core](Switch-Libretro-Core.md).

## Content

- Extensions: `.vxp` (VRE and MRE), `.axf` (VRE 1.x)
- The core loads content by full path — RetroArch passes the file path and
  the loader needs the extension to pick the ELF layout
- A resolution hint in the filename or parent directory sets the RGB565
  panel dimensions. The default is 240×320.

## Controls

| RetroPad | Guest key |
|---|---|
| D-pad | Direction keys |
| A / B | OK |
| Y | Left soft key |
| X | Right soft key |
| Start | `5` |
| Select | `*` |

The core currently accepts keypad input through RetroPad.

## Guest files

Guest file writes persist under RetroArch's save directory for the content.
Seed save files (for example `score.db`) placed there are loaded at boot.

## Save states

Save states are supported. The whole machine snapshot is encoded with
bincode, compressed with LZ4, and guarded by a versioned header plus a CRC32
checksum. A state is bound to the package it was saved with and is rejected
if loaded into different content. Guest file writes persist separately under
the content save directory (see above).

This build writes save-state format version 5 and also reads version 4.
Version 5 saves the guest file picker and pending HTTPS channel results.

## Audio

The core declares a 44.1 kHz timing rate. Mixed audio calls report playback
unavailable to the guest, which can continue rendering with sound disabled.
