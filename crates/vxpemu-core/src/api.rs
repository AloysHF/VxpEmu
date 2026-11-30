//! Host-side API bridge for the `vm_` platform surface.
//!
//! Packages never link the platform statically: at boot they call
//! `vm_get_sym_entry` once per symbol, passing a byte-string name and
//! receiving a callable address. The firmware answer here hands out slot
//! addresses in the magic API region (`API_BASE + slot * 4`); executing a
//! slot address traps back into the bridge, which dispatches to the host
//! implementation for that symbol.
//!
//! Unknown symbols still receive a fresh slot so boot can continue; the
//! first call into such a slot halts the machine with the symbol name,
//! which is exactly the information needed to implement the next API.

use crate::memory::API_BASE;

/// The bootstrap symbol every package resolves first.
pub const SYM_GET_SYM_ENTRY: &str = "vm_get_sym_entry";

/// Slot table: slot index to symbol name. Slot 0 is always the bootstrap
/// symbol; unknown names append new slots on resolve.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ApiBridge {
    slots: Vec<String>,
}

impl ApiBridge {
    pub fn new() -> Self {
        Self {
            slots: vec![SYM_GET_SYM_ENTRY.to_owned()],
        }
    }

    /// Resolve a symbol name to its callable slot address, allocating a
    /// new slot for names the bridge has not seen yet.
    pub fn resolve(&mut self, name: &str) -> Option<u32> {
        if let Some(index) = self.slots.iter().position(|s| s == name) {
            return Some(slot_addr(index as u32));
        }
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic() || b == b'_') {
            return None;
        }
        self.slots.push(name.to_owned());
        log::info!("api: allocated slot {} for {name:?}", self.slots.len() - 1);
        Some(slot_addr((self.slots.len() - 1) as u32))
    }

    /// Symbol name for a slot index.
    pub fn name_of(&self, slot: u32) -> Option<&str> {
        self.slots.get(slot as usize).map(String::as_str)
    }

    /// Number of slots handed out so far.
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }
}

/// Callable address for a slot index.
pub fn slot_addr(slot: u32) -> u32 {
    API_BASE + slot * 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_symbol_is_slot_zero() {
        let mut bridge = ApiBridge::new();
        assert_eq!(bridge.resolve(SYM_GET_SYM_ENTRY), Some(API_BASE));
        assert_eq!(bridge.name_of(0), Some(SYM_GET_SYM_ENTRY));
    }

    #[test]
    fn unknown_symbols_allocate_new_slots() {
        let mut bridge = ApiBridge::new();
        let first = bridge.resolve("vm_graphic_get_screen_width").unwrap();
        let second = bridge.resolve("vm_get_time").unwrap();
        assert_eq!(first, API_BASE + 4);
        assert_eq!(second, API_BASE + 8);
        // Repeat lookups are stable.
        assert_eq!(bridge.resolve("vm_graphic_get_screen_width"), Some(first));
        assert_eq!(bridge.name_of(1), Some("vm_graphic_get_screen_width"));
    }

    #[test]
    fn rejects_empty_or_control_names() {
        let mut bridge = ApiBridge::new();
        assert_eq!(bridge.resolve(""), None);
        assert_eq!(bridge.resolve("a\u{1}b"), None);
    }
}
