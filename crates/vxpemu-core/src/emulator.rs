//! Machine scaffold: package + screen + keypad + files, advanced one frame
//! at a time.

use log::warn;

use crate::display::Screen;
use crate::error::VxpError;
use crate::format::{PackageInfo, PackageKind};
use crate::input::{Keypad, VxpKey};
use crate::vfs::Vfs;

/// Frames advanced per second; both frontends pace the guest clock by this.
pub const FRAME_RATE: u32 = 30;

/// One loaded VRE/MRE application machine.
pub struct VxpMachine {
    screen: Screen,
    keypad: Keypad,
    vfs: Vfs,
    package: PackageInfo,
    /// Frames advanced since boot.
    frames: u64,
}

impl VxpMachine {
    /// Build a machine around a parsed package.
    ///
    /// The resolution comes from the tag block when present; packages
    /// without tags get the classic 240x320 feature-phone screen.
    pub fn new(package: PackageInfo) -> Result<Self, VxpError> {
        let (width, height) = match (package.width, package.height) {
            (Some(w), Some(h)) if w > 0 && h > 0 => (w, h),
            _ => (240, 320),
        };
        if width > 800 || height > 1280 {
            return Err(VxpError::UnsupportedResolution(width, height));
        }
        if package.kind == PackageKind::LegacyAxf {
            warn!("VRE 1.x .axf packages load for inspection only; the legacy API bridge is not implemented yet");
        }
        Ok(Self {
            screen: Screen::new(width, height),
            keypad: Keypad::default(),
            vfs: Vfs::new(),
            package,
            frames: 0,
        })
    }

    /// The screen the guest draws into.
    pub fn screen(&self) -> &Screen {
        &self.screen
    }

    /// Mutable keypad state for frontends.
    pub fn keypad_mut(&mut self) -> &mut Keypad {
        &mut self.keypad
    }

    /// Guest file system.
    pub fn vfs(&self) -> &Vfs {
        &self.vfs
    }

    /// Guest file system, mutable.
    pub fn vfs_mut(&mut self) -> &mut Vfs {
        &mut self.vfs
    }

    /// Parsed package metadata.
    pub fn package(&self) -> &PackageInfo {
        &self.package
    }

    /// Frames advanced since boot.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Advance the guest by one frame.
    ///
    /// Placeholder until the ARM interpreter and the `vm_` API bridge land:
    /// the screen content stays unchanged while the frame clock advances so
    /// frontends and tests have a deterministic no-op baseline.
    pub fn run_frame(&mut self) {
        let _ = self.keypad.drain_pressed();
        self.frames += 1;
    }

    /// Convenience for tests: press, advance `frames_total` frames, release.
    pub fn tap(&mut self, key: VxpKey, frames_total: u32) {
        self.keypad.press(key);
        for _ in 0..frames_total {
            self.run_frame();
        }
        self.keypad.release(key);
    }
}
