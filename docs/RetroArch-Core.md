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
target/release/vxpemu.dll        → $RETROARCH/cores/vxpemu_libretro.dll
crates/vxpemu-libretro/vxpemu_libretro.info → $RETROARCH/info/
```

Prebuilt cores for Windows, macOS, Linux (x86_64, aarch64, i686, armhf),
Android, iOS, webOS, and the browser (EmulatorJS) come from the rolling
`nightly-build` release.

## Content

- Extensions: `.vxp` (all MRE-era variants), `.axf` (VRE 1.x)
- The core loads content by full path — RetroArch passes the file path and
  the loader needs the extension to pick the ELF layout

## Controls

| RetroPad | Guest key |
|---|---|
| D-pad | Direction keys |
| A / B | OK |
| Y | Left soft key |
| X | Right soft key |
| Start | `5` |
| Select | `*` |

Touchscreen/pointer mapping lands with the interactive input work, mirroring
the standalone frontend.

## Guest files

Guest file writes persist under RetroArch's save directory for the content.
Seed save files (for example `score.db`) placed there are loaded at boot.

## Save states

Not implemented yet. `retro_serialize_size` reports 0 and
`retro_serialize`/`retro_unserialize` return false. Guest file persistence
(see above) is available in the meantime.
