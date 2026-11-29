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
//!   tag block terminated by `VDE10`; the Gameloft variant zlib-compresses
//!   code and resources
//! - VRE 1.x `.axf`: ARM ELF container
//!
//! # Status
//!
//! The crate currently implements package format detection, the zlib
//! inflate path for compressed packages, and the screen, input, and virtual
//! file system scaffolding around the execution environment. The ARM
//! interpreter and the `vm_` API bridge are not implemented yet;
//! [`VxpMachine::run_frame`] is a documented placeholder that keeps the
//! screen content unchanged.

pub mod api;
pub mod cpu;
pub mod display;
pub mod emulator;
pub mod error;
pub mod format;
pub mod input;
pub mod loader;
pub mod memory;
pub mod tags;
pub mod vfs;
pub mod vsprintf;

pub use cpu::{ApiCall, Cpu, StepOutcome};
pub use display::Screen;
pub use emulator::{BootInfo, HaltReason, VxpMachine, FRAME_RATE, INSTRUCTIONS_PER_FRAME};
pub use error::VxpError;
pub use format::{detect_package_kind, read_package_info, PackageInfo, PackageKind};
pub use input::VxpKey;
pub use loader::ElfImage;
pub use tags::TagBlock;
