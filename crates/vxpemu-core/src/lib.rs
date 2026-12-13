//! VxpEmu core — a platform-independent emulator for the Vogins VRE and
//! MediaTek MRE feature-phone application platforms.
//!
//! Applications ship as `.vxp` packages holding position-independent ARM
//! machine code plus packaged resources. The packages resolve platform
//! services at load time through `vm_get_sym_entry` and call `vm_`-prefixed
//! APIs (display, input, files, audio, network) while an event-driven
//! `vm_main` loop drives the screen. VRE 1.x packages use the earlier
//! `.axf` ELF container; both generations run natively (no VM bytecode).
//!
//! # Formats
//!
//! - MRE `.vxp`: ARM EABI5 ELF with a `.vm_res` resource section and a TLV
//!   tag block terminated by `VDE10`; compressed variants store the code
//!   and writable data as zlib or raw LZMA1 streams
//! - VRE 1.x `.axf`: ARM ELF container
//!
//! # Status
//!
//! Experimental. The crate implements package format detection (including
//! zlib and LZMA1 for compressed packages), an ARMv5TE interpreter, the
//! application boot protocol, a `vm_` API bridge covering the common
//! system, graphics, file, heap, and event services, an event-driven frame
//! loop, and a platform-independent RGB565 screen. Thumb code, audio, save
//! states, and network services are not implemented yet; unsupported
//! encodings and `vm_` calls are reported rather than silently ignored.

pub mod api;
pub mod cpu;
pub mod display;
pub mod emulator;
pub mod error;
pub mod format;
pub mod input;
pub mod loader;
pub mod memory;
pub mod resources;
pub mod save_state;
pub mod tags;
pub mod vfs;
pub mod virtual_keypad;
pub mod vsprintf;

pub use cpu::{ApiCall, Cpu, StepOutcome};
pub use display::{Screen, ScreenSize};
pub use emulator::{BootInfo, HaltReason, VxpMachine, FRAME_RATE, INSTRUCTIONS_PER_FRAME};
pub use error::VxpError;
pub use format::{detect_package_kind, read_package_info, PackageInfo, PackageKind};
pub use input::VxpKey;
pub use loader::ElfImage;
pub use tags::TagBlock;
