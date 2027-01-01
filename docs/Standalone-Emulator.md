# Standalone Emulator

The `vxpemu` binary is the standalone desktop frontend. By default it opens
an interactive window; headless modes provide deterministic inspection and
capture for the compatibility corpus.

## Building

```bash
cargo build --release -p vxpemu
```

The frontend needs a Rust stable toolchain plus the desktop window system
libraries required by `minifb` (X11/ALSA on Linux). The libretro core does
not pull these in, which is why the workspace `default-members` points at
the core for cross-compilation.

## GUI launcher

Starting `vxpemu` with **no arguments** opens a launcher window instead of
printing a CLI error. It lets you pick a `.vxp`/`.axf` application package,
shows the equivalent command line (`vxpemu.exe …`) live as you edit the form,
and spawns the same executable with explicit CLI arguments. Dropping a file
sets the package, and a copy button puts the equivalent command line on the
clipboard.

An optional extra-arguments field appends additional CLI flags (for example
`--scale 3`) to both the preview and the launched process. The `添加参数` list
is generated from the real `vxpemu` CLI definition, so every available option
is listed with its Chinese description, value placeholder and default;
clicking an entry inserts it. Typing `--` shows matching completions, and the
field checks the input live: unknown options, missing values, duplicates and
stray positional arguments are reported and block launching until fixed.

The emulator has no firmware or system directory, so the launcher hides the
system-directory controls.

Passing **any** argument — including `--help`, `--version`, a package path,
or a headless flag — bypasses the launcher and keeps the command-line
behaviour described below. The launcher remembers the last package and recent
packages in the platform config directory (`%APPDATA%\vxpemu` on Windows,
`~/Library/Application Support/vxpemu` on macOS, `$XDG_CONFIG_HOME/vxpemu` or
`~/.config/vxpemu` on Linux). Child output goes to
`%TEMP%\vxpemu-last-launch.log` and its tail is shown if the emulator exits
with an error. When started by double-click on Windows, the short-lived
console window is hidden; a terminal you opened yourself stays open.

The launcher UI lives in the shared [`emu-shell`](https://github.com/AloysHF/emu-shell)
crate so future emulator projects can reuse the same shell instead of copying
the window code.

## Interactive window

```bash
vxpemu path/to/app.vxp
vxpemu path/to/app.vxp --scale 3
```

The presented RGB565 framebuffer is scaled by `--scale` (integer, default 2)
and shown in a window. The guest clock runs at the platform frame rate
(30 fps). Press **Escape** or close the window to exit. If the guest halts
on an unsupported instruction or `vm_` call, a warning is logged once and
the last frame stays on screen.

The frontend reads display hints such as `240x400` from the package name or
its parent directories. Set `--screen WIDTHxHEIGHT` or `VXP_SCREEN` to choose
another panel. The default is 240×320.

### Keyboard

Every guest key has exactly one host key and there are no aliases:

| Host key | Guest key |
|---|---|
| Arrow keys | Up / Down / Left / Right |
| Enter | OK / confirm |
| X | Left soft key |
| Z | Right soft key |
| S | `*` (Star) |
| A | `#` (Pound) |
| 0–9 | Digits 0–9 |
| Q, W, Right Shift | Not used |

The `--remap` option rebinds a guest key to any host key using
`GUEST_KEY:KEY` syntax. Guest key names are `0`–`9`, `q` (left soft key),
`e` (right soft key), `enter` (OK), `left`, `right`, `up`, `down`, `n`
(`*`), and `m` (`#`); host keys use names such as `space`, `x`, `f1`, or
`backspace`. Escape is always reserved for exiting:

```bash
# Confirm with Space instead of Enter
vxpemu path/to/app.vxp --remap enter:space

# Put the dpad on function keys
vxpemu path/to/app.vxp --remap up:f1 --remap down:f2 --remap left:f3 --remap right:f4
```

### Gamepad

A connected physical gamepad uses the same RetroPad layout as the libretro
core. Keyboard, gamepad and the optional keypad dock combine as a logical OR
per guest key:

| RetroPad / gamepad button | Guest key |
|---|---|
| D-pad, left/right sticks | Direction keys |
| Start | OK / confirm |
| South (A) | Left soft key |
| East (B) | Right soft key |
| North (X) | `*` (Star) |
| West (Y) | `#` (Pound) |
| Hold L3 + D-pad/sticks | Digits 1–4 (up, down, left, right) |
| Hold L3 + South/East/North/West | Digits 5 / 6 / 7 / 8 |
| Hold L3 + Start | Digit 9 |
| Hold L3 + LeftTrigger (L) | Digit 0 |
| L alone, R, Select, L2, R2, R3 | Not used |

L3 (left stick click) is a pure modifier: while held the normal pad keys are
suppressed and the chords type the numeric keypad; L3 alone sends nothing.

Press and drag with the left mouse button to send pen events in guest
screen coordinates.

### Virtual keypad

`--virtual-keypad` draws a phone-style keypad around the guest screen:

```bash
vxpemu path/to/app.vxp --virtual-keypad
```

The layout follows the guest screen orientation. A portrait screen keeps a
3x7 dock below the game; a landscape screen splits the keys into two 3x4 side
rails flanking the centred guest — soft keys, d-pad and OK on the left, the
T9 digits plus `*`/`#` on the right — with each rail vertically centred. The
keys cover the soft keys, d-pad, OK, digits 0–9, and `*`/`#`, plus decorative
green answer and red hang-up handset keys in the two outer cells of the down
row that emit no guest key. Click or drag on them with the left mouse button;
the pressed key stays held until the pointer is released or dragged off the
button. Pressing on the guest screen still sends pen events to the guest.
The window grows to fit the keypad area, and `--screenshot` captures the
screen and keypad together.

## Package inspection

```bash
vxpemu path/to/app.vxp --info
```

Prints the detected format variant, payload size, and any tag block
metadata:

```
kind:      Elf
payload:   184909 bytes
app name:  None
dimension: None
```

## Persistence

`--persist-dir DIR` keeps guest-created files on disk: files under DIR
load into the guest file system at boot and every guest write lands on
disk immediately, so save data (high scores, settings) survives across
runs. Without the flag the machine runs on a purely in-memory file
system. The RetroArch core persists under the frontend save directory
automatically.

For NesGo, place your `.nes` file directly in the persistence directory
and select it when the guest file picker opens. Use the arrow keys and
Enter or tap the file name. The right soft key cancels. Both tested builds
show more of the cartridge display with a 320×240 landscape panel.

```bash
vxpemu path/to/NesGo.vxp --persist-dir path/to/roms --screen 320x240
```

## Headless runs

```bash
# Frame statistics, no window
vxpemu path/to/app.vxp --headless --frames 60

# PNG capture with scripted input
vxpemu path/to/app.vxp --screenshot shot.png --screenshot-frames 200 \
  --press 30:lsk --press 65:ok --tap 90:120:160

# CPU trace for bring-up diagnosis
vxpemu path/to/app.vxp --exec-steps 200 --trace
```

- `--headless --frames N` advances N frames without a window and prints
  frame/instruction statistics
- `--screenshot-frames N` advances the machine N frames deterministically
- `--screenshot FILE` (or `-S FILE`) writes the presented frame as an RGB
  PNG and reports the guest halt reason when execution stops
- `--press frame:key,...` presses keys on the given frames. Keys: `up`,
  `down`, `left`, `right`, `ok`, `lsk`, `rsk`, `0`-`9`, `star`, `pound`
- `--tap frame:x:y,...` sends a pen press and release at each screen position
- `--exec-steps N` runs a CPU-level diagnosis; `--trace` prints each frame's
  registers

To capture a whole corpus, run `scripts/batch-screenshots.ps1
-GameDirectory <dir>`; it builds the release binary when `-Binary` is
omitted. Captures go to `tmp/work/batch-screenshots` by default. Set
`-OutputDirectory` to choose another directory and `-ReportPath` to write
a JSON report with the capture, input schedule, pixel counts, and halt reason.
Use `-Press` and `-Tap` to supply keypad and touch schedules for games
without their own capture recipe.

## Key mapping

| Guest key | Meaning |
|---|---|
| `up` / `down` / `left` / `right` | Directional pad |
| `ok` | Center OK / Enter key |
| `lsk` / `rsk` | Left / right soft keys |
| `0`-`9`, `star`, `pound` | Numeric keypad |

Every guest key has exactly one default host key (see the Keyboard table
above); `*` and `#` are bound to S and A by default.
