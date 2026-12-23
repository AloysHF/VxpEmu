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

The Vita build is VPK-based; see
[PS Vita Libretro Core](PSV-Libretro-Core.md).
## Content

- Extensions: `.vxp` (VRE and MRE), `.axf` (VRE 1.x)
- The core loads content by full path — RetroArch passes the file path and
  the loader needs the extension to pick the ELF layout
- A resolution hint in the filename or parent directory sets the RGB565
  panel dimensions. The default is 240×320.

## Controls

| RetroPad | Guest key |
|---|---|
| D-pad, left/right sticks | Direction keys |
| Start | OK / confirm |
| A | Left soft key |
| B | Right soft key |
| X | `*` (Star) |
| Y | `#` (Pound) |
| Hold L3 + D-pad/sticks | Digits 1–4 (up, down, left, right) |
| Hold L3 + A/B/X/Y | Digits 5 / 6 / 7 / 8 |
| Hold L3 + Start | Digit 9 |
| Hold L3 + L | Digit 0 |
| L alone, R, Select, L2, R2, R3 | Not used |

L3 is a pure modifier: while held the normal pad keys are suppressed and the
chords type the numeric keypad; L3 alone sends nothing. The input descriptors
registered with the frontend expose the same layout without duplicate entries
for unused buttons.

### Keyboard

Keyboard input is polled through `RETRO_DEVICE_KEYBOARD` and mirrors the
standalone default layout. Every guest key has exactly one host key and there
are no aliases:

| Host key | Guest key |
|---|---|
| `0`–`9` | Digits 0–9 |
| Arrow keys | Direction keys |
| `X` | Left soft key |
| `Z` | Right soft key |
| `S` | `*` (Star) |
| `A` | `#` (Pound) |
| `Enter` | OK / confirm |
| `Q`, `W`, `Right Shift` | Not used |

The direct keyboard table agrees with RetroArch's default keyboard-to-RetroPad
bindings: X maps to RetroPad A (left soft key), Z to B (right soft key), S to
X (`*`), A to Y (`#`), Q to L (unused), Enter to Start (OK), and the arrow
keys to the D-pad. Both routes therefore resolve the same physical key to the
same guest key, so one press never triggers two guest keys. RetroPad, keyboard
and the virtual keypad combine as a logical OR per guest key.

The pointer device (mouse or touchscreen) is guest pen input on the emulated
phone screen, which touch-only titles rely on.

## Core options

| Option | Values | Default |
|---|---|---|
| Virtual Phone Keypad | disabled / enabled | disabled |

### Virtual Phone Keypad

When enabled, the core presents the guest screen with a phone-style keypad
around it: soft keys, the d-pad, OK, digits 0–9, and `*`/`#`. A portrait host
uses a 3x7 dock below the game; a landscape host uses two 3x4 side rails
flanking the centred guest (soft keys, d-pad and OK on the left, the T9
digits plus `*`/`#` on the right), each vertically centred. The layout
follows the host display orientation reported by the frontend through the
private environment command `RETRO_ENVIRONMENT_GET_HOST_ORIENTATION`
(`0x20001`); without that report the core falls back to the guest screen
orientation. The two outer cells of the down row render decorative green
answer and red hang-up handset keys that emit no guest key. The presented
frame grows to fit the keypad area; the core reports the geometry change so
RetroArch resizes instead of stretching the old viewport.

The pointer works in one of two ways depending on where it is pressed:

- On the guest screen it stays guest pen input.
- On the keypad area it presses that key until the pointer is released or
  dragged off the button.

The option can be toggled while content is running. The Android frontend
(RetroDroid) reads the option through `self_drawn_controls_option` and hides
its own overlay while the core's keypad is enabled, so the two controls do
not stack.

## Guest files

Guest file writes persist under RetroArch's save directory for the content.
Seed save files (for example `score.db`) placed there are loaded at boot.

## Save states

Save states are supported. The whole machine snapshot is encoded with
bincode, compressed with LZ4, and guarded by a versioned header plus a CRC32
checksum. A state is bound to the package it was saved with and is rejected
if loaded into different content. Guest file writes persist separately under
the content save directory (see above).

This build writes save-state format version 6 and also reads versions 4 and 5.
Version 6 saves the VRE text clip. Version 5 added the guest file picker and
pending HTTPS channel results.

## Audio

The core declares a 44.1 kHz timing rate. Mixed audio calls report playback
unavailable to the guest, which can continue rendering with sound disabled.
