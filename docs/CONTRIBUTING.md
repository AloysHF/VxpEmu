# Contributing

## Development workflow

- Rust stable, edition 2021
- `cargo build --workspace` builds the core and both frontends; a plain
  `cargo build` builds only the libretro core (the workspace default)
- CI enforces `cargo fmt --check` and `cargo clippy --workspace
  --all-targets --all-features -- -D warnings`, plus the test suite
- Run `cargo test -p vxpemu-libretro --test smoke` to exercise the
  libretro ABI, video, and input

## House rules

- The core (`crates/vxpemu-core`) stays platform-independent: no window,
  audio-device, or libretro dependencies inside it
- Error handling: `thiserror` enums in the core, `anyhow::Result` at the
  frontend boundaries; `log` facade for diagnostics, never `println!`
- No C dependencies; the ARM interpreter is pure Rust
- Do not claim application compatibility without a reproducible test
- Do not silently ignore unimplemented `vm_` API calls or unknown package
  structures — record the symbol/index and log it
- Do not hardcode application-specific paths or resource names in core
  logic

## Tests

- Add unit tests for loader/parser behavior next to the code
- Every fixed runtime bug gets a deterministic regression test asserting
  the semantic outcome; verify the test catches the bug by temporarily
  reverting the fix before restoring it

## Commits

Short imperative subjects, conventional-commit prefixes
(`feat(core):`, `fix(libretro):`, `docs:`, `ci:`) matching the sibling
repositories.
