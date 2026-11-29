# Architecture

VxpEmu is a Rust workspace with three crates, mirroring the layout of the
sibling emulator repositories in this workspace family.

## Crate layout

```
crates/
  vxpemu-core/       Platform-independent emulator core
  vxpemu/            Standalone desktop frontend (headless today; minifb window planned)
  vxpemu-libretro/   Libretro core for RetroArch (cdylib named `vxpemu`)
```

The workspace `default-members` is set to the libretro core so the libretro
buildbot's bare `cargo build --release --target <triple>` builds only the
core; the standalone frontend needs desktop system libraries (X11/ALSA) that
cross-compilation targets do not provide.

## Core structure (`vxpemu-core`)

| Module | Responsibility |
|---|---|
| `format` | Package format detection (regular / compressed / ELF `.vxp`, VRE 1.x `.axf`), zlib inflate for compressed packages, tag block parsing (`VDE10` TLV) |
| `emulator` | `VxpMachine`: package + screen + keypad + files, advanced one frame at a time |
| `display` | RGB565 framebuffer with dirty tracking |
| `input` | Feature-phone keypad model (`VxpKey`) |
| `vfs` | In-memory guest file system with case-insensitive, slash-normalized paths |
| `error` | Shared `thiserror` error enum |

### Planned execution pipeline

```
.vxp/.axf bytes
   │ format::read_package_info  (detect kind, inflate)
   ▼
payload (ARM ELF image + resources + tag block)
   │ ELF loader        (program headers, PIC segments, entry point)
   ▼
address space
   │ ARMv5TE interpreter (user mode, position-independent code)
   │ vm_get_sym_entry    (runtime symbol resolution to the API bridge)
   ▼
vm_ API bridge      (display, input, audio, files, lifecycle events)
   ▼
Screen / Keypad / Vfs state   → frontends present one frame per tick
```

Key properties, following the house rules from the sibling projects:

- The core stays platform-independent and drivable headlessly; windows,
  audio devices, and libretro details live in the frontends only
- Both frontends advance the guest clock at 30 frames per second
- Error handling uses `thiserror` enums in the core and `anyhow` at the
  frontend boundaries

## Platform background

Applications are native ARM machine code (ARMv5TE, EABI5, position
independent), dynamically loaded into RAM without an MMU behind them. The
runtime resolves platform symbols at load time via `vm_get_sym_entry` and
drives the application through an event loop (`vm_main`,
`vm_reg_sysevt_callback`, `VM_MSG_CREATE/PAINT/ACTIVE/INACTIVE/HIDE`). Text
is UCS-2. See [VXP Package Format](Vxp-Format.md) for the on-disk layouts.

## Frontends

- **Standalone** (`crates/vxpemu`): the `vxpemu` binary. Headless modes
  (`--info`, `--screenshot-frames`/`--screenshot` with `--press`
  schedules) drive deterministic package inspection and corpus captures;
  the interactive window lands with the interpreter.
- **Libretro** (`crates/vxpemu-libretro`): implements the libretro 1 ABI
  surface; RetroPad buttons map onto the phone keypad.

## Testing

- Unit tests cover format detection, the inflate path, path normalization,
  and the machine scaffold
- Regression tests for runtime bugs assert the semantic outcome of the fix
  and are verified by temporarily reverting the fix
- Compatibility verification uses the deterministic headless capture
  pipeline (`scripts/batch-screenshots.ps1`) against the local corpus;
  see [Game Compatibility](Game-Compatibility.md) for the criteria
