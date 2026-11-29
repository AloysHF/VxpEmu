# Standalone Emulator

The `vxpemu` binary is the standalone desktop frontend. Today it operates
headlessly; the interactive minifb window arrives with the interpreter.

## Building

```bash
cargo build --release -p vxpemu
```

The frontend needs a Rust stable toolchain. Desktop builds pull in the
screenshot encoder; no window system libraries are required until the
interactive mode lands.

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
vxpemu path/to/app.vxp --screenshot shot.png --screenshot-frames 200 \
  --press 30:lsk --press 65:ok
```

- `--screenshot-frames N` advances the machine N frames deterministically
- `--screenshot FILE` writes the presented frame as an RGB PNG
- `--press frame:key,...` presses keys on the given frames. Keys: `up`,
  `down`, `left`, `right`, `ok`, `lsk`, `rsk`, `0`-`9`, `star`, `pound`

To capture a whole corpus, run `scripts/batch-screenshots.ps1
-GameDirectory <dir>`; it builds the release binary when `-Binary` is
omitted and writes PNGs to `docs/images`.

## Key mapping

| Guest key | Meaning |
|---|---|
| `up` / `down` / `left` / `right` | Directional pad |
| `ok` | Center OK / Enter key |
| `lsk` / `rsk` | Left / right soft keys |
| `0`-`9`, `star`, `pound` | Numeric keypad |

## Interactive window (planned)

Once the ARM interpreter renders frames, the frontend gains a scaled
minifb window with host-key mapping and touchscreen/pointer support
matching the libretro core.
