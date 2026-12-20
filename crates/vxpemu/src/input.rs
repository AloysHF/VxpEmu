//! Standalone keyboard-to-guest-key mapping.
//!
//! The layout and `--remap GUEST_KEY:KEY` syntax cover every guest key
//! exactly once: arrows move, Enter confirms, X/Z are the soft keys, S/A
//! are `*`/`#`, and the number row drives the keypad. It matches the
//! libretro core's `RETRO_DEVICE_KEYBOARD` table.

use std::str::FromStr;

use minifb::Key;
use vxpemu_core::VxpKey;

const DEFAULT_KEY_MAP: &[(VxpKey, &[Key])] = &[
    (VxpKey::N(0), &[Key::Key0]),
    (VxpKey::N(1), &[Key::Key1]),
    (VxpKey::N(2), &[Key::Key2]),
    (VxpKey::N(3), &[Key::Key3]),
    (VxpKey::N(4), &[Key::Key4]),
    (VxpKey::N(5), &[Key::Key5]),
    (VxpKey::N(6), &[Key::Key6]),
    (VxpKey::N(7), &[Key::Key7]),
    (VxpKey::N(8), &[Key::Key8]),
    (VxpKey::N(9), &[Key::Key9]),
    (VxpKey::Lsk, &[Key::X]),
    (VxpKey::Rsk, &[Key::Z]),
    (VxpKey::Ok, &[Key::Enter]),
    (VxpKey::Left, &[Key::Left]),
    (VxpKey::Right, &[Key::Right]),
    (VxpKey::Up, &[Key::Up]),
    (VxpKey::Down, &[Key::Down]),
    (VxpKey::Star, &[Key::S]),
    (VxpKey::Pound, &[Key::A]),
];

/// One `--remap GUEST_KEY:KEY` entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RemapSpec {
    guest_key: VxpKey,
    key: Key,
}

impl std::fmt::Display for RemapSpec {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{}:{}",
            guest_key_name(self.guest_key),
            key_name(self.key)
        )
    }
}

impl FromStr for RemapSpec {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let (guest_key, key) = value
            .split_once(':')
            .ok_or_else(|| "expected GUEST_KEY:KEY, for example enter:space".to_string())?;
        let guest_key = parse_guest_key(guest_key.trim())?;
        let key = parse_key(key.trim())?;
        Ok(Self { guest_key, key })
    }
}

/// Maps host keyboard state onto guest keys using the default table plus
/// any user-supplied remappings.
pub(crate) struct KeyboardMapper {
    mappings: Vec<(VxpKey, Vec<Key>)>,
}

impl KeyboardMapper {
    pub(crate) fn new(remappings: &[RemapSpec]) -> Self {
        let mut mappings: Vec<(VxpKey, Vec<Key>)> = DEFAULT_KEY_MAP
            .iter()
            .map(|&(guest_key, keys)| (guest_key, keys.to_vec()))
            .collect();
        for remapping in remappings {
            if let Some((_, keys)) = mappings
                .iter_mut()
                .find(|(guest_key, _)| *guest_key == remapping.guest_key)
            {
                keys.clear();
                keys.push(remapping.key);
            }
        }
        Self { mappings }
    }

    /// Guest keys currently held on the host keyboard.
    pub(crate) fn pressed_keys(&self, is_key_down: impl Fn(Key) -> bool) -> Vec<VxpKey> {
        let mut keys = Vec::new();
        for &(guest_key, ref host_keys) in &self.mappings {
            if host_keys.iter().any(|&key| is_key_down(key)) {
                keys.push(guest_key);
            }
        }
        keys
    }
}

fn parse_guest_key(name: &str) -> Result<VxpKey, String> {
    match name.to_ascii_lowercase().as_str() {
        "0" => Ok(VxpKey::N(0)),
        "1" => Ok(VxpKey::N(1)),
        "2" => Ok(VxpKey::N(2)),
        "3" => Ok(VxpKey::N(3)),
        "4" => Ok(VxpKey::N(4)),
        "5" => Ok(VxpKey::N(5)),
        "6" => Ok(VxpKey::N(6)),
        "7" => Ok(VxpKey::N(7)),
        "8" => Ok(VxpKey::N(8)),
        "9" => Ok(VxpKey::N(9)),
        "q" => Ok(VxpKey::Lsk),
        "e" => Ok(VxpKey::Rsk),
        "enter" => Ok(VxpKey::Ok),
        "left" => Ok(VxpKey::Left),
        "right" => Ok(VxpKey::Right),
        "up" => Ok(VxpKey::Up),
        "down" => Ok(VxpKey::Down),
        "n" => Ok(VxpKey::Star),
        "m" => Ok(VxpKey::Pound),
        _ => Err(format!(
            "unknown guest key '{name}'; expected 0-9, q, e, enter, left, right, up, down, n, or m"
        )),
    }
}

fn guest_key_name(guest_key: VxpKey) -> &'static str {
    match guest_key {
        VxpKey::N(0) => "0",
        VxpKey::N(1) => "1",
        VxpKey::N(2) => "2",
        VxpKey::N(3) => "3",
        VxpKey::N(4) => "4",
        VxpKey::N(5) => "5",
        VxpKey::N(6) => "6",
        VxpKey::N(7) => "7",
        VxpKey::N(8) => "8",
        VxpKey::N(9) => "9",
        VxpKey::Lsk => "q",
        VxpKey::Rsk => "e",
        VxpKey::Ok => "enter",
        VxpKey::Left => "left",
        VxpKey::Right => "right",
        VxpKey::Up => "up",
        VxpKey::Down => "down",
        VxpKey::Star => "n",
        VxpKey::Pound => "m",
        VxpKey::N(_) => "?",
    }
}

fn key_name(key: Key) -> &'static str {
    match key {
        Key::Key0 => "0",
        Key::Key1 => "1",
        Key::Key2 => "2",
        Key::Key3 => "3",
        Key::Key4 => "4",
        Key::Key5 => "5",
        Key::Key6 => "6",
        Key::Key7 => "7",
        Key::Key8 => "8",
        Key::Key9 => "9",
        Key::A => "a",
        Key::B => "b",
        Key::C => "c",
        Key::D => "d",
        Key::E => "e",
        Key::F => "f",
        Key::G => "g",
        Key::H => "h",
        Key::I => "i",
        Key::J => "j",
        Key::K => "k",
        Key::L => "l",
        Key::M => "m",
        Key::N => "n",
        Key::O => "o",
        Key::P => "p",
        Key::Q => "q",
        Key::R => "r",
        Key::S => "s",
        Key::T => "t",
        Key::U => "u",
        Key::V => "v",
        Key::W => "w",
        Key::X => "x",
        Key::Y => "y",
        Key::Z => "z",
        Key::F1 => "f1",
        Key::F2 => "f2",
        Key::F3 => "f3",
        Key::F4 => "f4",
        Key::F5 => "f5",
        Key::F6 => "f6",
        Key::F7 => "f7",
        Key::F8 => "f8",
        Key::F9 => "f9",
        Key::F10 => "f10",
        Key::F11 => "f11",
        Key::F12 => "f12",
        Key::Up => "up",
        Key::Down => "down",
        Key::Left => "left",
        Key::Right => "right",
        Key::Space => "space",
        Key::Enter => "enter",
        Key::Backspace => "backspace",
        Key::Tab => "tab",
        Key::Delete => "delete",
        Key::Home => "home",
        Key::End => "end",
        Key::PageUp => "pageup",
        Key::PageDown => "pagedown",
        Key::LeftShift => "leftshift",
        Key::RightShift => "rightshift",
        Key::LeftCtrl => "leftctrl",
        Key::RightCtrl => "rightctrl",
        Key::LeftAlt => "leftalt",
        Key::RightAlt => "rightalt",
        _ => "?",
    }
}

fn parse_key(name: &str) -> Result<Key, String> {
    let normalized = name.to_ascii_lowercase();
    let key = match normalized.as_str() {
        "a" => Key::A,
        "b" => Key::B,
        "c" => Key::C,
        "d" => Key::D,
        "e" => Key::E,
        "f" => Key::F,
        "g" => Key::G,
        "h" => Key::H,
        "i" => Key::I,
        "j" => Key::J,
        "k" => Key::K,
        "l" => Key::L,
        "m" => Key::M,
        "n" => Key::N,
        "o" => Key::O,
        "p" => Key::P,
        "q" => Key::Q,
        "r" => Key::R,
        "s" => Key::S,
        "t" => Key::T,
        "u" => Key::U,
        "v" => Key::V,
        "w" => Key::W,
        "x" => Key::X,
        "y" => Key::Y,
        "z" => Key::Z,
        "0" => Key::Key0,
        "1" => Key::Key1,
        "2" => Key::Key2,
        "3" => Key::Key3,
        "4" => Key::Key4,
        "5" => Key::Key5,
        "6" => Key::Key6,
        "7" => Key::Key7,
        "8" => Key::Key8,
        "9" => Key::Key9,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "space" => Key::Space,
        "enter" | "return" => Key::Enter,
        "backspace" => Key::Backspace,
        "tab" => Key::Tab,
        "delete" => Key::Delete,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "leftshift" => Key::LeftShift,
        "rightshift" => Key::RightShift,
        "leftctrl" => Key::LeftCtrl,
        "rightctrl" => Key::RightCtrl,
        "leftalt" => Key::LeftAlt,
        "rightalt" => Key::RightAlt,
        "escape" | "esc" => {
            return Err("escape is reserved for exiting the standalone emulator".to_string());
        }
        _ => return Err(format!("unknown key '{name}'")),
    };
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_GUEST_KEYS: [VxpKey; 19] = [
        VxpKey::Up,
        VxpKey::Down,
        VxpKey::Left,
        VxpKey::Right,
        VxpKey::Ok,
        VxpKey::Lsk,
        VxpKey::Rsk,
        VxpKey::N(0),
        VxpKey::N(1),
        VxpKey::N(2),
        VxpKey::N(3),
        VxpKey::N(4),
        VxpKey::N(5),
        VxpKey::N(6),
        VxpKey::N(7),
        VxpKey::N(8),
        VxpKey::N(9),
        VxpKey::Star,
        VxpKey::Pound,
    ];

    fn remap(value: &str) -> RemapSpec {
        value.parse().unwrap()
    }

    #[test]
    fn default_mapping_covers_every_guest_key_exactly_once() {
        let mapper = KeyboardMapper::new(&[]);
        assert_eq!(DEFAULT_KEY_MAP.len(), ALL_GUEST_KEYS.len());

        let mut seen = Vec::new();
        for &(guest_key, host_keys) in DEFAULT_KEY_MAP {
            assert_eq!(host_keys.len(), 1, "{guest_key:?} must have one host key");
            let host_key = host_keys[0];
            assert_eq!(
                mapper.pressed_keys(|key| key == host_key),
                [guest_key],
                "{host_key:?} should map only to {guest_key:?}"
            );
            assert!(
                !seen.contains(&guest_key),
                "{guest_key:?} has more than one keyboard entry"
            );
            seen.push(guest_key);
        }
        for key in ALL_GUEST_KEYS {
            assert!(seen.contains(&key), "{key:?} missing from the keyboard map");
        }

        assert!(
            mapper
                .pressed_keys(|key| matches!(key, Key::Q | Key::W | Key::RightShift))
                .is_empty(),
            "Q, W and Right Shift are unused"
        );
    }

    #[test]
    fn remapping_rebinds_star_and_pound() {
        let mapper = KeyboardMapper::new(&[remap("n:f1"), remap("m:f2")]);
        assert_eq!(
            mapper.pressed_keys(|key| key == Key::F1 || key == Key::F2),
            [VxpKey::Star, VxpKey::Pound]
        );
        assert!(mapper
            .pressed_keys(|key| key == Key::S || key == Key::A)
            .is_empty());
    }

    #[test]
    fn remapping_replaces_the_default_keys() {
        let mapper = KeyboardMapper::new(&[remap("enter:space")]);
        assert_eq!(mapper.pressed_keys(|key| key == Key::Space), [VxpKey::Ok]);
        assert!(mapper.pressed_keys(|key| key == Key::Enter).is_empty());
    }

    #[test]
    fn last_duplicate_remapping_wins() {
        let mapper = KeyboardMapper::new(&[remap("enter:space"), remap("enter:backspace")]);
        assert!(mapper.pressed_keys(|key| key == Key::Space).is_empty());
        assert_eq!(
            mapper.pressed_keys(|key| key == Key::Backspace),
            [VxpKey::Ok]
        );
    }

    #[test]
    fn parser_accepts_all_guest_key_names() {
        for name in [
            "0", "1", "9", "q", "e", "enter", "left", "right", "up", "down", "n", "m",
        ] {
            assert!(format!("{name}:space").parse::<RemapSpec>().is_ok());
        }
    }

    #[test]
    fn parser_rejects_invalid_specs_and_reserved_escape() {
        assert!("enter".parse::<RemapSpec>().is_err());
        assert!("a:space".parse::<RemapSpec>().is_err());
        assert!("enter:not-a-key".parse::<RemapSpec>().is_err());
        assert!("enter:escape".parse::<RemapSpec>().is_err());
        assert!("enter:esc".parse::<RemapSpec>().is_err());
    }
}
