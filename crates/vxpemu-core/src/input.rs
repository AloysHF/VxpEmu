//! Feature-phone keypad model.
//!
//! The MRE/VRE platforms expose a numeric keypad plus soft keys; touch
//! phones additionally report pen/touch coordinates through the same event
//! loop. Frontends map host buttons onto these keys.

/// A feature-phone key press event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VxpKey {
    Up,
    Down,
    Left,
    Right,
    /// Center OK / Enter key.
    Ok,
    /// Left soft key.
    Lsk,
    /// Right soft key.
    Rsk,
    N(u8),
    Star,
    Pound,
}

/// Keypad state: which keys are currently held down.
#[derive(Debug, Default, Clone)]
pub struct Keypad {
    held: Vec<VxpKey>,
}

impl Keypad {
    /// Record a key press. Repeated presses for the same key are ignored.
    pub fn press(&mut self, key: VxpKey) {
        if !self.held.contains(&key) {
            self.held.push(key);
        }
    }

    /// Record a key release.
    pub fn release(&mut self, key: VxpKey) {
        self.held.retain(|k| *k != key);
    }

    /// Whether the key is currently held.
    pub fn is_down(&self, key: VxpKey) -> bool {
        self.held.contains(&key)
    }

    /// Keys pressed since the last drain, in press order.
    pub fn drain_pressed(&mut self) -> Vec<VxpKey> {
        std::mem::take(&mut self.held)
    }
}
