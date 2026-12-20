//! Physical gamepad-to-guest-key mapping via gilrs.
//!
//! The layout mirrors the libretro core's RetroPad mapping one-to-one: D-pad
//! and sticks move, Start confirms, South/East/North/West are the left soft
//! key, right soft key, `*` and `#`, and holding the left stick click (L3)
//! engages the number layer. Unused buttons have no aliases.

use gilrs::{Axis, Button, EventType, Gilrs};
use vxpemu_core::VxpKey;

const STICK_DEADZONE: f32 = 0.5;

/// Polls the first connected physical gamepad and maps it onto phone keys.
pub(crate) struct GamepadMapper {
    gilrs: Option<Gilrs>,
}

impl GamepadMapper {
    pub(crate) fn new() -> Self {
        let gilrs = match Gilrs::new() {
            Ok(gilrs) => {
                log::info!("Gamepad support enabled");
                Some(gilrs)
            }
            Err(error) => {
                log::warn!("Gamepad support unavailable: {error}");
                None
            }
        };
        Self { gilrs }
    }

    /// Guest keys currently held on the first connected pad.
    pub(crate) fn pressed_keys(&mut self) -> Vec<VxpKey> {
        let Some(gilrs) = self.gilrs.as_mut() else {
            return Vec::new();
        };

        while let Some(event) = gilrs.next_event() {
            match event.event {
                EventType::Connected => {
                    log::info!("Gamepad connected: {}", gilrs.gamepad(event.id).name());
                }
                EventType::Disconnected => {
                    log::info!("Gamepad disconnected: {}", event.id);
                }
                _ => {}
            }
        }

        for (_id, gamepad) in gilrs.gamepads() {
            if !gamepad.is_connected() {
                continue;
            }
            return map_guest_keys(
                |button| gamepad.is_pressed(button),
                |axis| gamepad.value(axis),
            );
        }
        Vec::new()
    }
}

/// Maps pad buttons and axes onto guest keys.
fn map_guest_keys(is_pressed: impl Fn(Button) -> bool, axis: impl Fn(Axis) -> f32) -> Vec<VxpKey> {
    let stick_up =
        axis(Axis::LeftStickY) > STICK_DEADZONE || axis(Axis::RightStickY) > STICK_DEADZONE;
    let stick_down =
        axis(Axis::LeftStickY) < -STICK_DEADZONE || axis(Axis::RightStickY) < -STICK_DEADZONE;
    let stick_left =
        axis(Axis::LeftStickX) < -STICK_DEADZONE || axis(Axis::RightStickX) < -STICK_DEADZONE;
    let stick_right =
        axis(Axis::LeftStickX) > STICK_DEADZONE || axis(Axis::RightStickX) > STICK_DEADZONE;

    let up = is_pressed(Button::DPadUp) || stick_up;
    let down = is_pressed(Button::DPadDown) || stick_down;
    let left = is_pressed(Button::DPadLeft) || stick_left;
    let right = is_pressed(Button::DPadRight) || stick_right;

    // Number layer: L3 suppresses the normal keys and turns directions into
    // 1-4 (up, down, left, right), South/East/North/West into 5-8, Start into
    // 9, and L into 0. L3 alone sends nothing.
    if is_pressed(Button::LeftThumb) {
        let mut digits = Vec::new();
        let mut push = |pressed: bool, key: VxpKey| {
            if pressed {
                digits.push(key);
            }
        };
        push(up, VxpKey::N(1));
        push(down, VxpKey::N(2));
        push(left, VxpKey::N(3));
        push(right, VxpKey::N(4));
        push(is_pressed(Button::South), VxpKey::N(5));
        push(is_pressed(Button::East), VxpKey::N(6));
        push(is_pressed(Button::North), VxpKey::N(7));
        push(is_pressed(Button::West), VxpKey::N(8));
        push(is_pressed(Button::Start), VxpKey::N(9));
        push(is_pressed(Button::LeftTrigger), VxpKey::N(0));
        return digits;
    }

    let mut keys = Vec::new();
    if up {
        keys.push(VxpKey::Up);
    }
    if down {
        keys.push(VxpKey::Down);
    }
    if left {
        keys.push(VxpKey::Left);
    }
    if right {
        keys.push(VxpKey::Right);
    }
    if is_pressed(Button::Start) {
        keys.push(VxpKey::Ok);
    }
    if is_pressed(Button::South) {
        keys.push(VxpKey::Lsk);
    }
    if is_pressed(Button::East) {
        keys.push(VxpKey::Rsk);
    }
    if is_pressed(Button::North) {
        keys.push(VxpKey::Star);
    }
    if is_pressed(Button::West) {
        keys.push(VxpKey::Pound);
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_KEYS: [VxpKey; 19] = [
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

    fn none_pressed(_button: Button) -> bool {
        false
    }

    fn zero_axis(_axis: Axis) -> f32 {
        0.0
    }

    #[test]
    fn idle_pad_reports_no_keys() {
        assert!(map_guest_keys(none_pressed, zero_axis).is_empty());
    }

    #[test]
    fn sticks_past_deadzone_map_to_directions() {
        let keys = map_guest_keys(none_pressed, |axis| match axis {
            Axis::LeftStickY => 0.8,
            Axis::LeftStickX => -0.9,
            _ => 0.0,
        });
        assert_eq!(keys, [VxpKey::Up, VxpKey::Left]);
    }

    #[test]
    fn face_buttons_and_start_follow_retropad_layout() {
        assert_eq!(
            map_guest_keys(|b| b == Button::South, zero_axis),
            [VxpKey::Lsk]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::East, zero_axis),
            [VxpKey::Rsk]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::North, zero_axis),
            [VxpKey::Star]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::West, zero_axis),
            [VxpKey::Pound]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::Start, zero_axis),
            [VxpKey::Ok]
        );
    }

    #[test]
    fn unused_buttons_have_no_alias() {
        for button in [
            Button::Select,
            Button::LeftTrigger,
            Button::RightTrigger,
            Button::LeftTrigger2,
            Button::RightTrigger2,
        ] {
            assert!(
                map_guest_keys(|b| b == button, zero_axis).is_empty(),
                "{button:?} must be unused"
            );
        }
    }

    #[test]
    fn number_layer_maps_digits() {
        for (button, digit) in [
            (Button::DPadUp, VxpKey::N(1)),
            (Button::DPadDown, VxpKey::N(2)),
            (Button::DPadLeft, VxpKey::N(3)),
            (Button::DPadRight, VxpKey::N(4)),
            (Button::South, VxpKey::N(5)),
            (Button::East, VxpKey::N(6)),
            (Button::North, VxpKey::N(7)),
            (Button::West, VxpKey::N(8)),
            (Button::Start, VxpKey::N(9)),
            (Button::LeftTrigger, VxpKey::N(0)),
        ] {
            assert_eq!(
                map_guest_keys(|b| b == Button::LeftThumb || b == button, zero_axis),
                [digit],
                "L3 + {button:?} should map to {digit:?}"
            );
        }
    }

    #[test]
    fn number_layer_suppresses_normal_keys_and_l3_is_pure_modifier() {
        assert_eq!(
            map_guest_keys(|b| b == Button::LeftThumb || b == Button::North, zero_axis),
            [VxpKey::N(7)]
        );
        assert_eq!(
            map_guest_keys(|b| b == Button::LeftThumb || b == Button::DPadUp, zero_axis),
            [VxpKey::N(1)]
        );
        assert!(map_guest_keys(|b| b == Button::LeftThumb, zero_axis).is_empty());
    }

    #[test]
    fn every_guest_key_is_reachable_exactly_once_from_the_pad() {
        let singles = [
            Button::DPadUp,
            Button::DPadDown,
            Button::DPadLeft,
            Button::DPadRight,
            Button::Start,
            Button::South,
            Button::East,
            Button::North,
            Button::West,
        ];
        let chords = [
            Button::DPadUp,
            Button::DPadDown,
            Button::DPadLeft,
            Button::DPadRight,
            Button::South,
            Button::East,
            Button::North,
            Button::West,
            Button::Start,
            Button::LeftTrigger,
        ];
        let mut reached = Vec::new();
        for button in singles {
            let keys = map_guest_keys(|b| b == button, zero_axis);
            assert_eq!(keys.len(), 1, "{button:?} should map to one guest key");
            assert!(
                !reached.contains(&keys[0]),
                "{:?} has more than one pad entry",
                keys[0]
            );
            reached.push(keys[0]);
        }
        for button in chords {
            let keys = map_guest_keys(|b| b == Button::LeftThumb || b == button, zero_axis);
            assert_eq!(keys.len(), 1, "L3 + {button:?} should map to one guest key");
            assert!(
                !reached.contains(&keys[0]),
                "{:?} has more than one pad entry",
                keys[0]
            );
            reached.push(keys[0]);
        }
        assert_eq!(reached.len(), ALL_KEYS.len());
        for key in ALL_KEYS {
            assert!(reached.contains(&key), "{key:?} not reachable from the pad");
        }
    }
}
