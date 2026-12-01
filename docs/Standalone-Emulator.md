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

### Keyboard

| Host key | Guest key |
|---|---|
| Arrow keys | D-pad |
| Enter | OK / confirm |
| Z / X | Left / right soft keys |
| 0–9 | Number keys |

Touchscreen/pen input is not mapped in the window yet; scripted headless
runs and the libretro core cover keypad interaction for verification.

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

## Headless runs

```bash
# Frame statistics, no window
vxpemu path/to/app.vxp --headless --frames 60

# PNG capture with scripted input
vxpemu path/to/app.vxp --screenshot shot.png --screenshot-frames 200 \
  --press 30:lsk --press 65:ok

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
- `--exec-steps N` runs a CPU-level diagnosis; `--trace` prints each frame's
  registers

To capture a whole corpus, run `scripts/batch-screenshots.ps1
-GameDirectory <dir>`; it builds the release binary when `-Binary` is
omitted. Captures go to `tmp/work/batch-screenshots` by default. Set
`-OutputDirectory` to choose another directory and `-ReportPath` to write
a JSON report with the capture, input schedule, pixel counts, and halt reason.

## Key mapping

| Guest key | Meaning |
|---|---|
| `up` / `down` / `left` / `right` | Directional pad |
| `ok` | Center OK / Enter key |
| `lsk` / `rsk` | Left / right soft keys |
| `0`-`9`, `star`, `pound` | Numeric keypad |

The `star` and `pound` names apply to scripted headless input; the window
maps the keys listed in the Keyboard table above.
