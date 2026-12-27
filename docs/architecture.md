# Architecture

VxpEmu uses the `vxpemu` command, crates and libretro core identifiers. It is a
Rust workspace with a platform-independent core and two frontends.

## Crate layout

```
crates/
├── vxpemu-core/       Platform-independent emulator core (library)
│   └── src/
│       ├── format.rs      Package detection, inflate, compressed layout
│       ├── tags.rs        VDE10 tag block + UCS-2/GB18030 decoding
│       ├── loader.rs      ELF32/ARM header, PT_LOAD, dynamic relocations
│       ├── memory.rs      Flat little-endian guest address space
│       ├── cpu.rs         ARMv5TE ARM/Thumb interpreter
│       ├── api.rs         vm_get_sym_entry symbol slots
│       ├── emulator.rs    VxpMachine: boot, event loop, vm_ dispatch
│       ├── display.rs     RGB565 framebuffer, text, blitting
│       ├── input.rs       Feature-phone keypad model
│       ├── vfs.rs         Guest file system + host persistence
│       ├── vsprintf.rs    C-style guest string formatting
│       ├── save_state.rs  Versioned, CRC-checked machine snapshots
│       └── error.rs       Shared thiserror enum
├── vxpemu/            Standalone desktop frontend (headless modes)
└── vxpemu-libretro/    Libretro core (cdylib named `vxpemu`)
```

The workspace `default-members` is set to the libretro core so the libretro
buildbot's bare `cargo build --release --target <triple>` builds only the
core; the standalone frontend needs desktop system libraries (X11/ALSA) that
cross-compilation targets do not provide.

## Core structure (`vxpemu-core`)

| Module | Responsibility |
|---|---|
| `format` | Package detection, zlib and raw LZMA1 decoding, and compressed firmware image reconstruction |
| `tags` | `VDE10` TLV tag block parsing and UCS-2 / GB18030 name decoding |
| `loader` | ELF32/ARM header validation, PT_LOAD segments, and ARM dynamic relocations for `ET_DYN` images |
| `resources` | Package resource directories and asset lookup |
| `memory` | Flat little-endian guest address space (RAM, API slot region, idle marker) |
| `cpu` | ARMv5TE user-mode interpreter: ARM and Thumb states, data processing, load/store, multiply, branches, API slot traps |
| `api` | `vm_get_sym_entry` symbol-to-slot resolution table |
| `emulator` | `VxpMachine`: package + CPU + screen + keypad + files + API bridge, boot protocol, event loop, `vm_` dispatch |
| `display` | RGB565 framebuffer with dirty tracking, CJK text and blitting |
| `input` | Feature-phone keypad model (`VxpKey`) |
| `virtual_keypad` | Phone-shaped keypad (3x7 dock or 3x4 side rails) shared by both frontends: layout, hit testing, RGB565 drawing |
| `vfs` | Guest file system with case-insensitive, slash-normalized paths and host persistence |
| `vsprintf` | C-style formatted string engine for guest `vm_vsprintf` |
| `save_state` | Versioned, CRC-checked, content-bound machine snapshots (bincode + LZ4) |
| `error` | Shared `thiserror` error enum |

## Execution pipeline

```
.vxp/.axf bytes
   │ format::read_package_info  (detect kind, inflate)
   ▼
payload (ARM ELF or reconstructed flat image, plus package metadata)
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

- The core stays platform-independent and drivable headlessly; windows,
  audio devices, and libretro details live in the frontends only
- Both frontends advance the guest clock at 30 frames per second
- Thumb load-multiple instructions retain the loaded value of the base
  register when the register is also a destination.
- The guest receives CREATE and its initial PAINT after callback
  registration. Key and pen transitions wait when a callback spans multiple
  frames. Paint-driven titles can receive a follow-up PAINT after their
  callback returns. Active guest timers drive their own redraws.
- Layer flushes present the selected canvases in guest-supplied order.
  Flattening merges the selected overlays into the active layer and
  releases merged layers from the top of the layer stack.
  Image draws and direct pixel access share the same RGB565 backing store
  on guest-owned layers. Legacy apps can draw through an implicit primary
  canvas before they create a screen layer. The VRE text clip uses signed
  screen edges with exclusive right and bottom bounds. Resetting it
  restores the full text drawing area. Legacy text and rectangle calls write
  through to borrowed layer buffers. Canvas clears fill the target with the
  supplied RGB565 color. Filled rectangles support separate border and
  interior colors. A resource-ID blit calls the guest's registered provider
  for the encoded bitmap. Direct-draw tiling
  reuses the regular canvas blitter. Canvas rotation and mirroring
  preserve color-key transparency. Extended blits read
  opacity after the frame index. Releasing a detached canvas returns its
  pixel and frame property allocations to the guest heap.
- For fixed-address ELF images, the loader places the boot block and heap
  after the highest mapped segment address, including zero-initialized
  storage. The core provides at least 8 MiB of guest RAM for game assets
  and decode buffers. `vm_get_malloc_stat` returns a guest-readable record
  for the total, used, and free bytes in the current heap.
  Small heap allocations reserve at least 16 bytes.
- `vm_create_service` reports that the handset daemon is unavailable, so
  guests can use their own fallback paths.
- System and removable drive queries return the character values `c` and
  `e` for guest path construction. `vm_safe_wstrcpy` accepts its capacity
  in 16-bit units and returns the number of units copied.
- The emulator runs one guest package at a time. The application manager
  reports an empty installed-package list.
- Opening a new file in a creation mode creates the empty file immediately.
  A read before the first write returns end-of-file.
- The guest file picker lists files in the requested virtual directory.
  It delivers the selected UCS-2 path after the guest returns to idle.
- Legacy HTTPS channel setup returns an asynchronous failure when the
  guest asks to open a channel. The network bridge has no transport.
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
  a scaled minifb window and maps host keys and a physical gamepad (RetroPad
  layout) onto the phone keypad. Headless
  modes (`--info`, `--headless`/`--frames`, `--exec-steps` with optional
  `--trace`, and `--screenshot-frames`/`--screenshot` with `--press` and
  `--tap` schedules) drive deterministic package inspection and corpus
  captures. Guest files persist via `--persist-dir`. `--virtual-keypad`
  adds the keypad around the screen.
- **Libretro** (`crates/vxpemu-libretro`): implements the libretro 1 ABI
  surface and maps RetroPad buttons, analog sticks and the L3 number layer
  onto the phone keypad, alongside matching direct keyboard input; the pointer
  device drives guest pen input and, with the Virtual Phone Keypad core
  option, the on-screen keypad. Both frontends use display dimensions
  declared in the package path when available. The staticlib target also
  feeds the EmulatorJS/WASM build.

## Testing

- Unit tests cover format detection, the inflate path, ELF parsing and
  relocations, tag block decoding, memory, path normalization, the vsprintf
  engine, save states, and ARM/Thumb CPU instruction semantics
- The libretro integration test links the C entry points by symbol name
  and checks package loading, RGB565 video, panel geometry, and the
  RetroPad Start mapping with a synthetic guest
- Regression tests for runtime bugs assert the semantic outcome of the fix
  and are verified by temporarily reverting the fix
- Compatibility verification uses the deterministic headless capture
  pipeline (`scripts/batch-screenshots.ps1`) against the local corpus;
  see [Game Compatibility](Game-Compatibility.md) for the criteria

## Roadmap

- **Broader `vm_` surface** — remaining graphics, resource, and device APIs
- **Remaining Thumb coverage** — encodings seen after the first ET_DYN
  bring-up pass still stop with typed halts
- **Package compatibility** — remaining boot, runtime, and display issues
  across both generations
- **Audio** — the `vm_` audio bridge and MIDI/PCM playback (no samples yet)
- **Network services** — the platform's online features
