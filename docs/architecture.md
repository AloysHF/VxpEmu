# Architecture

VxpEmu is a Rust workspace with three crates, mirroring the layout of the
sibling emulator repositories in this workspace family.

## Crate layout

```
crates/
  vxpemu-core/       Platform-independent emulator core
  vxpemu/            Standalone desktop frontend (minifb window + headless modes)
  vxpemu-libretro/   Libretro core for RetroArch (cdylib named `vxpemu`)
```

The workspace `default-members` is set to the libretro core so the libretro
buildbot's bare `cargo build --release --target <triple>` builds only the
core; the standalone frontend needs desktop system libraries (X11/ALSA) that
cross-compilation targets do not provide.

## Core structure (`vxpemu-core`)

| Module | Responsibility |
|---|---|
| `format` | Package format detection (regular / compressed / ELF `.vxp`, VRE 1.x `.axf`), zlib inflate, compressed-layout reconstruction |
| `tags` | `VDE10` TLV tag block parsing and UCS-2 / GB18030 name decoding |
| `loader` | ELF32/ARM header validation, PT_LOAD segments, and ARM dynamic relocations for `ET_DYN` images |
| `memory` | Flat little-endian guest address space (RAM, API slot region, idle marker) |
| `cpu` | ARMv5TE user-mode interpreter: ARM and Thumb states, data processing, load/store, multiply, branches, API slot traps |
| `api` | `vm_get_sym_entry` symbol-to-slot resolution table |
| `emulator` | `VxpMachine`: package + CPU + screen + keypad + files + API bridge, boot protocol, event loop, `vm_` dispatch |
| `display` | RGB565 framebuffer with dirty tracking, CJK text and blitting |
| `input` | Feature-phone keypad model (`VxpKey`) |
| `vfs` | Guest file system with case-insensitive, slash-normalized paths and host persistence |
| `vsprintf` | C-style formatted string engine for guest `vm_vsprintf` |
| `save_state` | Versioned, CRC-checked, content-bound machine snapshots (bincode + LZ4) |
| `error` | Shared `thiserror` error enum |

## Execution pipeline

```
.vxp/.axf bytes
   │ format::read_package_info  (detect kind, inflate)
   ▼
payload (ARM ELF image + resources + tag block)
   │ loader + tag parser       (program headers, relocations, RAM size, entry)
   ▼
address space
   │ ARMv5TE interpreter (user mode, position-independent code)
   │ vm_get_sym_entry    (runtime symbol resolution to the API bridge)
   ▼
vm_ API bridge      (display, input, files, heap, events, time)
   ▼
Screen / Keypad / Vfs state   → frontends present one frame per tick
```

Key properties, following the house rules from the sibling projects:

- The core stays platform-independent and drivable headlessly; windows,
  audio devices, and libretro details live in the frontends only
- Both frontends advance the guest clock at 30 frames per second
- Error handling uses `thiserror` enums in the core and `anyhow` at the
  frontend boundaries
- Unsupported `vm_` calls and unimplemented encodings are logged and reported
  as halts, never silently ignored

## Platform background

Applications are native ARM machine code (ARMv5TE, EABI5, position
independent), dynamically loaded into RAM without an MMU behind them. The
runtime resolves platform symbols at load time via `vm_get_sym_entry` and
drives the application through an event loop (`vm_main`,
`vm_reg_sysevt_callback`, `VM_MSG_CREATE/PAINT/ACTIVE/INACTIVE/HIDE`). Text
is UCS-2. See [VXP Package Format](Vxp-Format.md) for the on-disk layouts.

## Frontends

- **Standalone** (`crates/vxpemu`): the `vxpemu` binary. Without flags it opens
  a scaled minifb window and maps host keys onto the phone keypad. Headless
  modes (`--info`, `--headless`/`--frames`, `--exec-steps` with optional
  `--trace`, and `--screenshot-frames`/`--screenshot` with `--press`
  schedules) drive deterministic package inspection and corpus captures;
  guest files persist via `--persist-dir`.
- **Libretro** (`crates/vxpemu-libretro`): implements the libretro 1 ABI
  surface; RetroPad buttons map onto the phone keypad. The staticlib target
  also feeds the EmulatorJS/WASM build.

## Testing

- 61 unit tests cover format detection, the inflate path, ELF parsing and
  relocations, tag block decoding, memory, path normalization, the vsprintf
  engine, save states, and ARM/Thumb CPU instruction semantics
- Regression tests for runtime bugs assert the semantic outcome of the fix
  and are verified by temporarily reverting the fix
- Compatibility verification uses the deterministic headless capture
  pipeline (`scripts/batch-screenshots.ps1`) against the local corpus;
  see [Game Compatibility](Game-Compatibility.md) for the criteria
