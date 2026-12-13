//! Interactive virtual phone keypad shared by the standalone frontend and the
//! libretro core.
//!
//! The keypad is a phone-shaped 3x7 grid drawn below the guest screen. It
//! exposes the guest keys the VRE/MRE phone provides: left/right soft keys,
//! the four directions, OK, digits 0-9, and `*`/`#`.
//!
//! Rendering and hit testing use the same [`Layout`], which keeps the
//! standalone window and the libretro framebuffer geometry in lockstep. The
//! module works in the guest's RGB565 color space so both frontends can draw
//! into the same canvas they present.

use crate::input::VxpKey;

/// Number of keypad columns.
pub const COLUMNS: usize = 3;
/// Number of keypad rows.
///
/// Seven rows keep the reference phone's shape: soft keys and up, left/OK/
/// right, down alone on its row, then the three T9 digit rows and `*`/0/`#`.
pub const ROWS: usize = 7;

/// One keypad button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeypadButton {
    /// Guest key written when the button is pressed.
    pub key: VxpKey,
    /// Short ASCII label drawn on the button.
    pub label: &'static str,
}

const fn button(key: VxpKey, label: &'static str) -> Option<KeypadButton> {
    Some(KeypadButton { key, label })
}

/// Empty cell in the grid. The down row keeps its two unused cells empty, so
/// these placeholders keep the table rectangular.
const EMPTY: Option<KeypadButton> = None;

/// Phone-style grid: soft keys and directions on top, T9 digits below.
pub const BUTTONS: [[Option<KeypadButton>; COLUMNS]; ROWS] = [
    [
        button(VxpKey::Lsk, "L"),
        button(VxpKey::Up, "^"),
        button(VxpKey::Rsk, "R"),
    ],
    [
        button(VxpKey::Left, "<"),
        button(VxpKey::Ok, "OK"),
        button(VxpKey::Right, ">"),
    ],
    [EMPTY, button(VxpKey::Down, "v"), EMPTY],
    [
        button(VxpKey::N(1), "1"),
        button(VxpKey::N(2), "2"),
        button(VxpKey::N(3), "3"),
    ],
    [
        button(VxpKey::N(4), "4"),
        button(VxpKey::N(5), "5"),
        button(VxpKey::N(6), "6"),
    ],
    [
        button(VxpKey::N(7), "7"),
        button(VxpKey::N(8), "8"),
        button(VxpKey::N(9), "9"),
    ],
    [
        button(VxpKey::Star, "*"),
        button(VxpKey::N(0), "0"),
        button(VxpKey::Pound, "#"),
    ],
];

/// Every guest key the keypad can press.
pub fn keys() -> impl Iterator<Item = VxpKey> {
    BUTTONS
        .iter()
        .flatten()
        .filter_map(|slot| slot.as_ref().map(|button| button.key))
}

/// Tracks which keypad button the pointer is currently holding.
///
/// This only records the key. Front ends merge the held key into the single
/// input write they perform each frame, so a held button stays a plain held
/// key for the whole press. Writing it as its own pass after the keyboard
/// would release and re-press the key on every frame, and the guest would see
/// a fresh press each time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct KeypadHold {
    held: Option<VxpKey>,
}

impl KeypadHold {
    /// An empty hold, usable in `static` initializers.
    pub const fn new() -> Self {
        Self { held: None }
    }

    /// Key currently held by the keypad.
    pub fn held(&self) -> Option<VxpKey> {
        self.held
    }

    /// Replace the tracked key. Dragging to another button changes it, and
    /// leaving the dock clears it.
    pub fn set(&mut self, target: Option<VxpKey>) {
        self.held = target;
    }

    /// Drop the tracked key, for example when the pointer leaves the window.
    pub fn clear(&mut self) {
        self.held = None;
    }
}

/// Expand 0xRRGGBB to RGB565, matching the guest framebuffer.
const fn rgb565(rgb: u32) -> u16 {
    let r = ((rgb >> 16) & 0xFF) as u16;
    let g = ((rgb >> 8) & 0xFF) as u16;
    let b = (rgb & 0xFF) as u16;
    ((r >> 3) << 11) | ((g >> 2) << 5) | (b >> 3)
}

/// Dock background: near-black so the guest screen keeps the eye.
const COLOR_PANEL: u16 = rgb565(0x0C_1117);
/// Light rule marking the top edge of the dock.
const COLOR_PANEL_RULE: u16 = rgb565(0x26_3345);
/// Dark line under the rule, so the dock edge reads as inset.
const COLOR_PANEL_INNER_SHADOW: u16 = rgb565(0x04_0609);
/// Idle chip face.
const COLOR_CHIP: u16 = rgb565(0x1B_2431);
/// One-pixel light along the top of an idle chip.
const COLOR_CHIP_HIGHLIGHT: u16 = rgb565(0x2C_3B4F);
/// One-pixel shade along the bottom of an idle chip.
const COLOR_CHIP_SHADOW: u16 = rgb565(0x08_0B10);
/// Idle label on a digit key.
const COLOR_LABEL_DIGIT: u16 = rgb565(0xE9_EFF8);
/// Idle label on a soft key.
const COLOR_LABEL_SOFT: u16 = rgb565(0xFF_B168);
/// Idle label on a direction key.
const COLOR_LABEL_DPAD: u16 = rgb565(0x62_CBF7);
/// Idle label on OK.
const COLOR_LABEL_OK: u16 = rgb565(0x4A_DE80);
/// Idle label on `*` and `#`.
const COLOR_LABEL_SYMBOL: u16 = rgb565(0xC6_A8FF);
/// Text drawn on a lit chip.
const COLOR_LABEL_INK: u16 = rgb565(0x09_0D13);
/// Lit face for a soft key.
const COLOR_SOFT_PRESSED: u16 = rgb565(0xE8_833C);
/// Lit face for OK.
const COLOR_OK_PRESSED: u16 = rgb565(0x2F_C46E);
/// Lit face for a direction key.
const COLOR_DPAD_PRESSED: u16 = rgb565(0x2A_9FD0);
/// Lit face for a digit key; digits stay neutral instead of tinted.
const COLOR_DIGIT_PRESSED: u16 = rgb565(0x59_6A81);
/// Lit face for `*` and `#`.
const COLOR_SYMBOL_PRESSED: u16 = rgb565(0xA4_7BE8);

/// How one button is painted when idle and while held.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ChipStyle {
    /// Label color while the chip is idle.
    label: u16,
    /// Face color while the chip is held.
    pressed: u16,
    /// Label color while the chip is held.
    ink: u16,
}

/// Resolve the accent group for a guest key.
fn style(key: VxpKey) -> ChipStyle {
    let (label, pressed) = match key {
        VxpKey::Lsk | VxpKey::Rsk => (COLOR_LABEL_SOFT, COLOR_SOFT_PRESSED),
        VxpKey::Ok => (COLOR_LABEL_OK, COLOR_OK_PRESSED),
        VxpKey::Up | VxpKey::Down | VxpKey::Left | VxpKey::Right => {
            (COLOR_LABEL_DPAD, COLOR_DPAD_PRESSED)
        }
        VxpKey::Star | VxpKey::Pound => (COLOR_LABEL_SYMBOL, COLOR_SYMBOL_PRESSED),
        VxpKey::N(_) => (COLOR_LABEL_DIGIT, COLOR_DIGIT_PRESSED),
    };
    // Digits keep a light label on their lit face; the tinted function keys
    // need dark ink to stay legible.
    let ink = if pressed == COLOR_DIGIT_PRESSED {
        COLOR_LABEL_DIGIT
    } else {
        COLOR_LABEL_INK
    };
    ChipStyle {
        label,
        pressed,
        ink,
    }
}

/// Integer rectangle in canvas coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    /// Left edge.
    pub x: i32,
    /// Top edge.
    pub y: i32,
    /// Width in pixels.
    pub width: i32,
    /// Height in pixels.
    pub height: i32,
}

impl Rect {
    /// Whether `(x, y)` lies inside the rectangle.
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.width && y < self.y + self.height
    }
}

/// Largest chip width-to-height ratio. Without this cap a wide landscape
/// canvas turns the chips into flat bars; capping them centres the grid and
/// keeps the keys close to phone proportions.
const MAX_CHIP_ASPECT: i32 = 7; // 7/2 = 3.5
/// Divisor paired with [`MAX_CHIP_ASPECT`].
const MAX_CHIP_ASPECT_DIVISOR: i32 = 2;

/// Resolved keypad geometry for one canvas width and guest-screen height.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    width: i32,
    dock_y: i32,
    dock_height: i32,
    margin: i32,
    gap: i32,
    origin_x: i32,
    key_width: i32,
    key_height: i32,
}

impl Layout {
    /// Build the layout for a canvas of `width` pixels with the guest screen
    /// occupying everything above `dock_y`.
    pub fn new(width: u32, dock_y: u32) -> Self {
        let metrics = Metrics::for_width(width);
        // Never let the dock grow taller than the guest screen it sits under.
        let available = dock_y as i32 - 2 * metrics.margin - (ROWS as i32 - 1) * metrics.gap;
        let key_height = if available > 0 {
            metrics.key_height.min((available / ROWS as i32).max(20))
        } else {
            metrics.key_height
        };
        let key_width = metrics
            .key_width
            .min(key_height * MAX_CHIP_ASPECT / MAX_CHIP_ASPECT_DIVISOR)
            .max(1);
        let grid_width = COLUMNS as i32 * key_width + (COLUMNS as i32 - 1) * metrics.gap;
        let dock_height =
            2 * metrics.margin + ROWS as i32 * key_height + (ROWS as i32 - 1) * metrics.gap;
        Self {
            width: width.max(3) as i32,
            dock_y: dock_y as i32,
            dock_height,
            margin: metrics.margin,
            gap: metrics.gap,
            origin_x: ((width.max(3) as i32 - grid_width) / 2).max(metrics.margin),
            key_width,
            key_height,
        }
    }

    /// Height of the keypad dock for a canvas `width` and guest height.
    pub fn dock_height(width: u32, display_height: u32) -> u32 {
        Self::new(width, display_height).height().max(1) as u32
    }

    /// Canvas height that fits the guest screen plus the keypad dock.
    pub fn canvas_height(width: u32, display_height: u32) -> u32 {
        display_height.saturating_add(Self::dock_height(width, display_height))
    }

    /// Top edge of the dock in canvas coordinates.
    pub fn dock_y(&self) -> i32 {
        self.dock_y
    }

    /// Dock height in pixels.
    pub fn height(&self) -> i32 {
        self.dock_height
    }

    /// Rectangle occupied by the button at `row`/`column`.
    pub fn button_rect(&self, row: usize, column: usize) -> Option<Rect> {
        if row >= ROWS || column >= COLUMNS {
            return None;
        }
        Some(Rect {
            x: self.origin_x + column as i32 * (self.key_width + self.gap),
            y: self.dock_y + self.margin + row as i32 * (self.key_height + self.gap),
            width: self.key_width,
            height: self.key_height,
        })
    }

    /// Resolve a canvas point to the button under it, if any.
    pub fn button_at(&self, x: i32, y: i32) -> Option<KeypadButton> {
        if y < self.dock_y || y >= self.dock_y + self.dock_height {
            return None;
        }
        for (row, row_buttons) in BUTTONS.iter().enumerate() {
            for (column, button) in row_buttons.iter().enumerate() {
                let Some(button) = button else {
                    continue;
                };
                if self
                    .button_rect(row, column)
                    .is_some_and(|rect| rect.contains(x, y))
                {
                    return Some(*button);
                }
            }
        }
        None
    }

    /// Width of the canvas this layout was built for.
    pub fn width(&self) -> i32 {
        self.width
    }
}

/// Raw metrics derived from the canvas width.
struct Metrics {
    margin: i32,
    gap: i32,
    key_width: i32,
    key_height: i32,
}

impl Metrics {
    fn for_width(width: u32) -> Self {
        let width = width.max(3) as i32;
        let margin = (width / 40).clamp(2, 8);
        let gap = (width / 60).clamp(2, 6);
        let key_width = ((width - 2 * margin - (COLUMNS as i32 - 1) * gap) / COLUMNS as i32).max(1);
        let key_height = ((key_width * 2 + 2) / 5).clamp(26, 40);
        Self {
            margin,
            gap,
            key_width,
            key_height,
        }
    }
}

/// Draw the keypad into `buffer`, which must hold `width * canvas_height`
/// RGB565 pixels. `dock_y` is the guest screen height; pixels above it are
/// left untouched so the game view stays intact.
pub fn draw(buffer: &mut [u16], width: u32, canvas_height: u32, dock_y: u32, held: Option<VxpKey>) {
    let Some(expected) = (width as usize).checked_mul(canvas_height as usize) else {
        return;
    };
    if width == 0 || canvas_height == 0 || buffer.len() < expected {
        return;
    }

    let layout = Layout::new(width, dock_y);
    let width_i32 = width as i32;
    let canvas_height_i32 = canvas_height as i32;

    fill_rect(
        buffer,
        width_i32,
        canvas_height_i32,
        0,
        layout.dock_y,
        width_i32,
        layout.dock_height,
        COLOR_PANEL,
    );
    // A light rule plus a dark line under it makes the dock read as a recess
    // cut below the screen instead of a flat band.
    fill_rect(
        buffer,
        width_i32,
        canvas_height_i32,
        0,
        layout.dock_y,
        width_i32,
        1,
        COLOR_PANEL_RULE,
    );
    fill_rect(
        buffer,
        width_i32,
        canvas_height_i32,
        0,
        layout.dock_y + 1,
        width_i32,
        1,
        COLOR_PANEL_INNER_SHADOW,
    );

    for (row, row_buttons) in BUTTONS.iter().enumerate() {
        for (column, button) in row_buttons.iter().enumerate() {
            let Some(button) = button else {
                continue;
            };
            let Some(rect) = layout.button_rect(row, column) else {
                continue;
            };
            draw_chip(
                buffer,
                width_i32,
                canvas_height_i32,
                rect,
                button.label,
                held == Some(button.key),
                style(button.key),
            );
        }
    }
}

fn draw_chip(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    rect: Rect,
    label: &str,
    pressed: bool,
    style: ChipStyle,
) {
    if rect.width <= 0 || rect.height <= 0 {
        return;
    }
    let radius = chip_radius(rect);
    fill_rounded_rect(
        buffer,
        width,
        height,
        rect,
        radius,
        if pressed { style.pressed } else { COLOR_CHIP },
    );
    if !pressed {
        // A lit top edge and a shaded bottom edge give the key thickness
        // without an outline, which reads cheap at this size.
        draw_rounded_row(buffer, width, height, rect, radius, 0, COLOR_CHIP_HIGHLIGHT);
        draw_rounded_row(
            buffer,
            width,
            height,
            rect,
            radius,
            rect.height - 1,
            COLOR_CHIP_SHADOW,
        );
    }
    draw_text_centered(
        buffer,
        width,
        height,
        rect,
        label,
        if pressed { style.ink } else { style.label },
    );
}

/// Corner radius for a chip, capped so wide keys never become pills.
fn chip_radius(rect: Rect) -> i32 {
    (rect.height / 5)
        .clamp(2, 6)
        .min(rect.width / 2)
        .min(rect.height / 2)
}

/// Horizontal inset of each row of a quarter-circle corner, outermost row
/// first.
fn corner_insets(radius: i32) -> &'static [i32] {
    match radius {
        0 | 1 => &[0],
        2 => &[1],
        3 => &[2, 1],
        4 => &[3, 1, 1],
        5 => &[3, 2, 1, 1],
        _ => &[4, 3, 2, 1, 1],
    }
}

/// Horizontal inset of `row` inside a rounded rectangle.
fn rounded_row_inset(row: i32, height: i32, radius: i32) -> i32 {
    if height <= 0 {
        return 0;
    }
    let insets = corner_insets(radius);
    let depth = if row < insets.len() as i32 {
        row
    } else if row >= height - insets.len() as i32 {
        height - 1 - row
    } else {
        return 0;
    };
    insets.get(depth.max(0) as usize).copied().unwrap_or(0)
}

fn fill_rounded_rect(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    rect: Rect,
    radius: i32,
    color: u16,
) {
    if rect.width <= 0 || rect.height <= 0 {
        return;
    }
    for row in 0..rect.height {
        let inset = rounded_row_inset(row, rect.height, radius);
        fill_rect(
            buffer,
            width,
            height,
            rect.x + inset,
            rect.y + row,
            rect.width - 2 * inset,
            1,
            color,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_rounded_row(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    rect: Rect,
    radius: i32,
    row: i32,
    color: u16,
) {
    if row < 0 || row >= rect.height {
        return;
    }
    let inset = rounded_row_inset(row, rect.height, radius);
    fill_rect(
        buffer,
        width,
        height,
        rect.x + inset,
        rect.y + row,
        rect.width - 2 * inset,
        1,
        color,
    );
}

#[allow(clippy::too_many_arguments)]
fn fill_rect(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    x: i32,
    y: i32,
    rect_width: i32,
    rect_height: i32,
    color: u16,
) {
    if rect_width <= 0 || rect_height <= 0 || width <= 0 || height <= 0 {
        return;
    }
    for pixel_y in y.max(0)..(y + rect_height).min(height) {
        for pixel_x in x.max(0)..(x + rect_width).min(width) {
            buffer[pixel_y as usize * width as usize + pixel_x as usize] = color;
        }
    }
}

/// Glyph cell width in pixels before scaling.
const GLYPH_WIDTH: i32 = 5;
/// Glyph cell height in pixels before scaling.
const GLYPH_HEIGHT: i32 = 7;
/// Space between two glyph cells, in unscaled pixels.
const GLYPH_GAP: i32 = 1;

fn draw_text_centered(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    rect: Rect,
    text: &str,
    color: u16,
) {
    let count = text.chars().count() as i32;
    if count <= 0 || rect.width <= 0 || rect.height <= 0 {
        return;
    }
    let columns = count * GLYPH_WIDTH + (count - 1) * GLYPH_GAP;
    // Largest integer scale that keeps the label inside the chip; the 4/8 px
    // margins stop a two-letter label from touching the rounded corners.
    let scale = ((rect.height - 4) / GLYPH_HEIGHT)
        .min((rect.width - 8) / columns)
        .max(1);
    let text_width = columns * scale;
    let origin_x = rect.x + (rect.width - text_width) / 2;
    let origin_y = rect.y + (rect.height - GLYPH_HEIGHT * scale) / 2;
    for (index, character) in text.chars().enumerate() {
        let Some(glyph) = glyph(character) else {
            continue;
        };
        let glyph_x = origin_x + index as i32 * (GLYPH_WIDTH + GLYPH_GAP) * scale;
        for (row, bits) in glyph.iter().enumerate() {
            for column in 0..GLYPH_WIDTH {
                if bits & (1 << (GLYPH_WIDTH - 1 - column)) != 0 {
                    fill_rect(
                        buffer,
                        width,
                        height,
                        glyph_x + column * scale,
                        origin_y + row as i32 * scale,
                        scale,
                        scale,
                        color,
                    );
                }
            }
        }
    }
}

/// 5x7 glyph rows, most significant bit leftmost.
#[rustfmt::skip]
fn glyph(character: char) -> Option<[u8; GLYPH_HEIGHT as usize]> {
    match character {
        '0' => Some([0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
        '1' => Some([0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110]),
        '2' => Some([0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111]),
        '3' => Some([0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110]),
        '4' => Some([0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010]),
        '5' => Some([0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110]),
        '6' => Some([0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110]),
        '7' => Some([0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000]),
        '8' => Some([0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110]),
        '9' => Some([0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100]),
        '*' => Some([0b00100, 0b10101, 0b01110, 0b00100, 0b01110, 0b10101, 0b00100]),
        '#' => Some([0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010]),
        'K' => Some([0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001]),
        'L' => Some([0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111]),
        'O' => Some([0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
        'R' => Some([0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001]),
        // Solid triangles: a thin chevron disappears next to the digit keys.
        '<' => Some([0b00010, 0b00110, 0b01110, 0b11110, 0b01110, 0b00110, 0b00010]),
        '>' => Some([0b01000, 0b01100, 0b01110, 0b01111, 0b01110, 0b01100, 0b01000]),
        '^' => Some([0b00100, 0b01110, 0b11111, 0b00100, 0b00100, 0b00100, 0b00000]),
        'v' => Some([0b00000, 0b00100, 0b00100, 0b00100, 0b11111, 0b01110, 0b00100]),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_keys() -> Vec<VxpKey> {
        let mut keys: Vec<VxpKey> = keys().collect();
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    #[test]
    fn pointer_key_tracks_the_button_under_the_pointer() {
        let mut hold = KeypadHold::new();
        assert_eq!(hold.held(), None);

        hold.set(Some(VxpKey::Ok));
        hold.set(Some(VxpKey::Ok));
        assert_eq!(hold.held(), Some(VxpKey::Ok));

        hold.set(Some(VxpKey::Left));
        assert_eq!(hold.held(), Some(VxpKey::Left));

        hold.clear();
        assert_eq!(hold.held(), None);
    }

    #[test]
    fn every_guest_key_appears_once() {
        let key_list = all_keys();
        let mut expected = vec![
            VxpKey::Up,
            VxpKey::Down,
            VxpKey::Left,
            VxpKey::Right,
            VxpKey::Ok,
            VxpKey::Lsk,
            VxpKey::Rsk,
            VxpKey::Star,
            VxpKey::Pound,
        ];
        expected.extend((0..=9).map(VxpKey::N));
        expected.sort_unstable();
        assert_eq!(key_list, expected);

        let mut placed: Vec<VxpKey> = keys().collect();
        placed.sort_unstable();
        let duplicates: Vec<VxpKey> = placed
            .windows(2)
            .filter(|pair| pair[0] == pair[1])
            .map(|pair| pair[0])
            .collect();
        assert!(
            duplicates.is_empty(),
            "duplicate keypad keys: {duplicates:?}"
        );
    }

    #[test]
    fn button_centres_hit_their_own_key() {
        let layout = Layout::new(240, 320);
        for (row, row_buttons) in BUTTONS.iter().enumerate() {
            for (column, button) in row_buttons.iter().enumerate() {
                let Some(button) = button else {
                    continue;
                };
                let rect = layout.button_rect(row, column).unwrap();
                let hit = layout
                    .button_at(rect.x + rect.width / 2, rect.y + rect.height / 2)
                    .expect("button centre must hit");
                assert_eq!(hit.key, button.key, "row {row} column {column}");
            }
        }
    }

    #[test]
    fn down_row_is_a_single_key_with_empty_cells() {
        let layout = Layout::new(240, 320);
        let down = layout.button_rect(2, 1).unwrap();
        assert_eq!(down.width, layout.button_rect(0, 0).unwrap().width);
        assert_eq!(
            layout
                .button_at(down.x + down.width / 2, down.y + down.height / 2)
                .unwrap()
                .key,
            VxpKey::Down
        );
        for column in [0, 2] {
            let cell = layout.button_rect(2, column).unwrap();
            assert_eq!(cell.width, down.width);
            assert_eq!(
                layout.button_at(cell.x + cell.width / 2, cell.y + cell.height / 2),
                None
            );
        }
    }

    #[test]
    fn game_area_margins_and_gaps_do_not_hit() {
        let layout = Layout::new(240, 320);
        assert_eq!(layout.button_at(120, 319), None);
        assert_eq!(layout.button_at(0, 400), None);
        let first = layout.button_rect(0, 0).unwrap();
        let second = layout.button_rect(0, 1).unwrap();
        assert_eq!(layout.button_at(second.x - 1, first.y + 1), None);
    }

    #[test]
    fn draw_leaves_the_guest_area_untouched() {
        let canvas = Layout::canvas_height(240, 320);
        let mut frame = vec![0x1234; 240 * canvas as usize];
        draw(&mut frame, 240, canvas, 320, Some(VxpKey::Ok));
        assert!(frame[..240 * 320].iter().all(|&pixel| pixel == 0x1234));
    }

    #[test]
    fn draw_uses_every_pressed_accent() {
        let canvas = Layout::canvas_height(240, 320);
        for key in all_keys() {
            let mut frame = vec![0; 240 * canvas as usize];
            draw(&mut frame, 240, canvas, 320, Some(key));
            let accent = match key {
                VxpKey::Lsk | VxpKey::Rsk => COLOR_SOFT_PRESSED,
                VxpKey::Ok => COLOR_OK_PRESSED,
                VxpKey::Up | VxpKey::Down | VxpKey::Left | VxpKey::Right => COLOR_DPAD_PRESSED,
                VxpKey::Star | VxpKey::Pound => COLOR_SYMBOL_PRESSED,
                VxpKey::N(_) => COLOR_DIGIT_PRESSED,
            };
            assert!(frame.contains(&accent), "missing accent for key {key:?}");
        }
    }

    #[test]
    fn idle_labels_use_group_colors() {
        let canvas = Layout::canvas_height(240, 320);
        let mut frame = vec![0; 240 * canvas as usize];
        draw(&mut frame, 240, canvas, 320, None);
        for color in [
            COLOR_LABEL_DIGIT,
            COLOR_LABEL_SOFT,
            COLOR_LABEL_DPAD,
            COLOR_LABEL_OK,
            COLOR_LABEL_SYMBOL,
        ] {
            assert!(frame.contains(&color), "missing idle label {color:04X}");
        }
    }

    #[test]
    fn empty_down_row_cells_stay_panel_colored() {
        let canvas = Layout::canvas_height(240, 320);
        let mut frame = vec![0; 240 * canvas as usize];
        draw(&mut frame, 240, canvas, 320, None);
        let layout = Layout::new(240, 320);
        for column in [0, 2] {
            let cell = layout.button_rect(2, column).unwrap();
            for y in cell.y..cell.y + cell.height {
                for x in cell.x..cell.x + cell.width {
                    assert_eq!(
                        frame[y as usize * 240 + x as usize],
                        COLOR_PANEL,
                        "empty cell {column} painted at {x},{y}"
                    );
                }
            }
        }
    }

    #[test]
    fn dock_edge_is_marked() {
        let canvas = Layout::canvas_height(240, 320);
        let mut frame = vec![0; 240 * canvas as usize];
        draw(&mut frame, 240, canvas, 320, None);
        assert_eq!(frame[320 * 240], COLOR_PANEL_RULE);
        assert_eq!(frame[321 * 240], COLOR_PANEL_INNER_SHADOW);
    }

    #[test]
    fn tiny_or_short_buffers_are_ignored() {
        let mut short = vec![0x1234; 4];
        draw(&mut short, 240, Layout::canvas_height(240, 320), 320, None);
        assert!(short.iter().all(|&pixel| pixel == 0x1234));

        let mut empty = Vec::new();
        draw(&mut empty, 0, 0, 0, None);
        assert!(empty.is_empty());
    }

    #[test]
    fn wide_canvases_keep_chips_proportional_and_centred() {
        for (width, display_height) in [(240, 320), (320, 480), (480, 800), (320, 240)] {
            let layout = Layout::new(width, display_height);
            let first = layout.button_rect(0, 0).unwrap();
            let last = layout.button_rect(0, COLUMNS - 1).unwrap();
            assert!(
                first.width <= first.height * MAX_CHIP_ASPECT / MAX_CHIP_ASPECT_DIVISOR + 1,
                "{width}px canvas produced a flat {}x{} chip",
                first.width,
                first.height
            );
            let right_gap = width as i32 - (last.x + last.width);
            assert!(
                (first.x - right_gap).abs() <= 2,
                "{width}px canvas grid is off-centre: {} vs {right_gap}",
                first.x
            );
        }
    }

    #[test]
    fn dock_height_is_stable_across_typical_sizes() {
        for (width, display_height) in [(160, 240), (240, 320), (320, 240), (480, 800)] {
            let dock = Layout::dock_height(width, display_height);
            assert!(dock >= 150, "{width}x{display_height} dock {dock}");
            assert!(
                dock <= display_height,
                "{width}x{display_height} dock {dock} must not dominate the screen"
            );
            assert_eq!(
                Layout::canvas_height(width, display_height),
                display_height + dock
            );
        }
    }
}
