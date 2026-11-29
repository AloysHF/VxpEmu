# RetroArch Core

VxpEmu ships a libretro core (`vxpemu_libretro`) for RetroArch. The core
currently loads content and advances placeholder frames; presentation and
input become meaningful with the interpreter.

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
`nightly-build` release once execution lands.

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

Touchscreen/pointer mapping to the phone screen lands with the interactive
interpreter, mirroring the standalone frontend.

## Save states

Save states report size 0 while the machine has no serializable execution
state; they will be enabled together with the interpreter.
