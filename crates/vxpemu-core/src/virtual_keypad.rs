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
//!
//! The layout adapts to the screen orientation: a portrait screen draws the
//! 3x7 grid in a dock below the game, a landscape screen splits the keys into
//! two side rails flanking the centred game. By default the guest screen's own
//! aspect ratio picks the orientation; a frontend that knows the host display
//! orientation (a phone held sideways while a portrait game runs) can override
//! it with [`KeypadOrientation`].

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
    /// Decorative keys render like any other key but never emit a guest key.
    pub decorative: bool,
}

const LABEL_ANSWER: &str = "A";
const LABEL_HANGUP: &str = "H";

const fn button(key: VxpKey, label: &'static str) -> Option<KeypadButton> {
    Some(KeypadButton {
        key,
        label,
        decorative: false,
    })
}

/// A phone handset key that renders for visual parity but emits no guest key.
const fn ornament(label: &'static str) -> Option<KeypadButton> {
    Some(KeypadButton {
        key: VxpKey::Ok,
        label,
        decorative: true,
    })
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
    [
        ornament(LABEL_ANSWER),
        button(VxpKey::Down, "v"),
        ornament(LABEL_HANGUP),
    ],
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

/// Columns in each landscape side rail.
const LANDSCAPE_COLUMNS: usize = 3;
/// Rows in each landscape side rail.
const LANDSCAPE_ROWS: usize = 4;

/// Left side rail of the landscape layout: the four directions, soft keys and
/// OK in a 3x4 grid. The call/hang-up slots stay empty because the guest has
/// no such key codes.
const LANDSCAPE_LEFT: [[Option<KeypadButton>; LANDSCAPE_COLUMNS]; LANDSCAPE_ROWS] = [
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
    [
        ornament(LABEL_ANSWER),
        button(VxpKey::Down, "v"),
        ornament(LABEL_HANGUP),
    ],
    [EMPTY, EMPTY, EMPTY],
];

/// Right side rail of the landscape layout: the T9 digit pad plus `*`/`#` in
/// a 3x4 grid.
const LANDSCAPE_RIGHT: [[Option<KeypadButton>; LANDSCAPE_COLUMNS]; LANDSCAPE_ROWS] = [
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

/// Number of leading rows a landscape rail actually uses.
fn rail_used_rows(rail: &[[Option<KeypadButton>; LANDSCAPE_COLUMNS]; LANDSCAPE_ROWS]) -> i32 {
    rail.iter()
        .rposition(|row| row.iter().any(Option::is_some))
        .map_or(0, |row| row as i32 + 1)
}

/// Every guest key the keypad can press.
pub fn keys() -> impl Iterator<Item = VxpKey> {
    BUTTONS.iter().flatten().filter_map(|slot| {
        slot.as_ref()
            .filter(|button| !button.decorative)
            .map(|button| button.key)
    })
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
const COLOR_PANEL: u16 = rgb565(0x08_0C_12);
/// Light rule marking the top edge of the dock.
const COLOR_PANEL_RULE: u16 = rgb565(0x22_31_47);
/// Dark line under the rule, so the dock edge reads as inset.
const COLOR_PANEL_INNER_SHADOW: u16 = rgb565(0x03_05_08);
/// Idle chip face.
const COLOR_CHIP: u16 = rgb565(0x20_2C_3E);
/// One-pixel light along the top of an idle chip.
const COLOR_CHIP_HIGHLIGHT: u16 = rgb565(0x32_43_5C);
/// One-pixel shade along the bottom of an idle chip.
const COLOR_CHIP_SHADOW: u16 = rgb565(0x13_1B_27);
/// Idle label on a digit key.
const COLOR_LABEL_DIGIT: u16 = rgb565(0xF0_F6_FF);
/// Idle label on a soft key.
const COLOR_LABEL_SOFT: u16 = rgb565(0xFF_C4_82);
/// Idle label on a direction key.
const COLOR_LABEL_DPAD: u16 = rgb565(0x74_D6_FF);
/// Idle label on OK.
const COLOR_LABEL_OK: u16 = rgb565(0x5E_E8_A4);
/// Idle label on `*` and `#`.
const COLOR_LABEL_SYMBOL: u16 = rgb565(0xCD_B4_FF);
/// Text drawn on a lit chip.
const COLOR_LABEL_INK: u16 = rgb565(0x0A_0E_15);
/// Lit face for a soft key.
const COLOR_SOFT_PRESSED: u16 = rgb565(0xF2_91_4A);
/// Lit face for OK.
const COLOR_OK_PRESSED: u16 = rgb565(0x2F_D1_83);
/// Lit face for a direction key.
const COLOR_DPAD_PRESSED: u16 = rgb565(0x2A_A9_E0);
/// Lit face for a digit key; digits stay neutral instead of tinted.
const COLOR_DIGIT_PRESSED: u16 = rgb565(0x52_6A_8A);
/// Lit face for `*` and `#`.
const COLOR_SYMBOL_PRESSED: u16 = rgb565(0xA2_7A_E8);

/// Tuned surface color: key rim.
const COLOR_KEY_RIM: u16 = rgb565(0x3D_4F_6A);
/// Tuned surface color: key lip.
const COLOR_KEY_LIP: u16 = rgb565(0x05_08_0D);
/// Tuned surface color: caption.
const COLOR_CAPTION: u16 = rgb565(0x9B_B0_CF);
/// Tuned surface color: white.
const COLOR_WHITE: u16 = rgb565(0xFF_FF_FF);
/// Tuned surface color: divider.
const COLOR_DIVIDER: u16 = rgb565(0x1B_26_36);

const COLOR_LABEL_ANSWER: u16 = rgb565(0x6E_F0_7A);
const COLOR_ANSWER_PRESSED: u16 = rgb565(0x36_D0_4A);
const COLOR_LABEL_HANGUP: u16 = rgb565(0xFF_82_88);
const COLOR_HANGUP_PRESSED: u16 = rgb565(0xE8_4A_5C);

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
fn style(button: &KeypadButton) -> ChipStyle {
    let (label, pressed) = match button.label {
        LABEL_ANSWER => (COLOR_LABEL_ANSWER, COLOR_ANSWER_PRESSED),
        LABEL_HANGUP => (COLOR_LABEL_HANGUP, COLOR_HANGUP_PRESSED),
        _ => match button.key {
            VxpKey::Lsk | VxpKey::Rsk => (COLOR_LABEL_SOFT, COLOR_SOFT_PRESSED),
            VxpKey::Ok => (COLOR_LABEL_OK, COLOR_OK_PRESSED),
            VxpKey::Up | VxpKey::Down | VxpKey::Left | VxpKey::Right => {
                (COLOR_LABEL_DPAD, COLOR_DPAD_PRESSED)
            }
            VxpKey::Star | VxpKey::Pound => (COLOR_LABEL_SYMBOL, COLOR_SYMBOL_PRESSED),
            VxpKey::N(_) => (COLOR_LABEL_DIGIT, COLOR_DIGIT_PRESSED),
        },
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

/// Resolved keypad geometry for one guest screen size, in canvas coordinates.
///
/// Portrait layouts place a 3x7 dock below the guest screen; landscape layouts
/// place two side rails flanking a centred guest screen. The layout knows its
/// orientation from the guest aspect ratio, so front ends only pass the guest
/// screen size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// Guest screen width, in pixels.
    guest_width: i32,
    /// Guest screen height, in pixels.
    guest_height: i32,
    /// Whether this is a landscape (side-rail) layout.
    landscape: bool,
    /// Canvas width: guest width (portrait) or guest width plus both rails.
    canvas_width: i32,
    /// Canvas height: guest height plus dock (portrait) or guest height.
    canvas_height: i32,
    /// Left offset of the guest screen inside the canvas (rail width on the
    /// left when landscape, zero otherwise).
    guest_x: i32,
    /// Margin around the key area.
    margin: i32,
    /// Gap between adjacent keys.
    gap: i32,
    /// Left edge of the portrait grid, or zero in landscape.
    origin_x: i32,
    /// Top edge of the portrait dock, or zero in landscape.
    dock_y: i32,
    /// Chip width.
    key_width: i32,
    /// Chip height.
    key_height: i32,
    /// Top edge of the left and right landscape rails. Each rail is vertically
    /// centred in the guest height, so a rail with fewer used rows (the left
    /// one) sits in the middle instead of hugging the top edge.
    rail_top: [i32; 2],
}

/// Which way the keypad layout faces.
///
/// [`Auto`](Self::Auto) follows the guest screen aspect ratio. Frontends that
/// know the host display orientation (for example a phone held sideways while
/// a portrait game runs) override it so the keypad follows the phone instead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeypadOrientation {
    /// Pick from the guest screen aspect ratio.
    #[default]
    Auto,
    /// Bottom dock, as on a portrait phone.
    Portrait,
    /// Side rails, as on a landscape phone.
    Landscape,
}

impl Layout {
    /// Build the layout for a guest screen of `width` x `height` pixels,
    /// choosing the orientation from the guest aspect ratio.
    ///
    /// A landscape screen (`width > height`) places keys in two side rails; a
    /// portrait screen keeps the classic dock below the game.
    pub fn new(width: u32, height: u32) -> Self {
        Self::with_orientation(width, height, KeypadOrientation::Auto)
    }

    /// Build the layout for a guest screen with an explicit orientation.
    ///
    /// `KeypadOrientation::Auto` keeps the guest-aspect choice of
    /// [`Layout::new`]; the other variants let the host display orientation
    /// decide how the keypad sits around the guest.
    pub fn with_orientation(width: u32, height: u32, orientation: KeypadOrientation) -> Self {
        let width = width.max(3) as i32;
        let height = height.max(3) as i32;
        let landscape = match orientation {
            KeypadOrientation::Auto => width > height,
            KeypadOrientation::Portrait => false,
            KeypadOrientation::Landscape => true,
        };
        if landscape {
            Self::landscape(width, height)
        } else {
            Self::portrait(width, height)
        }
    }

    /// Portrait geometry: a 3x7 grid in a dock below the guest screen.
    fn portrait(guest_width: i32, guest_height: i32) -> Self {
        let metrics = Metrics::for_width(guest_width as u32);
        // Never let the dock grow taller than the guest screen it sits under.
        let available = guest_height - 2 * metrics.margin - (ROWS as i32 - 1) * metrics.gap;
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
            guest_width,
            guest_height,
            landscape: false,
            canvas_width: guest_width,
            canvas_height: guest_height + dock_height,
            guest_x: 0,
            margin: metrics.margin,
            gap: metrics.gap,
            origin_x: ((guest_width - grid_width) / 2).max(metrics.margin),
            dock_y: guest_height,
            key_width,
            key_height,
            rail_top: [0, 0],
        }
    }

    /// Landscape geometry: two 3x4 side rails flanking the centred guest
    /// screen.
    fn landscape(guest_width: i32, guest_height: i32) -> Self {
        // Each rail is a 3x4 grid. Size chips from the guest screen height so
        // the four rows fit without overflowing, then keep them near-square so
        // the rails stay compact and readable.
        let margin = (guest_height / 40).clamp(2, 8);
        let gap = (guest_height / 80).clamp(1, 4);
        let rows = LANDSCAPE_ROWS as i32;
        let available = guest_height - 2 * margin - (rows - 1) * gap;
        let key_height = if available > 0 {
            (available / rows).clamp(10, 44)
        } else {
            10
        };
        // Near-square chips; the three columns must fit inside a rail that
        // stays a small fraction of the guest screen width.
        let key_width = key_height.clamp(14, 48).min((guest_height / 2) - margin);

        let rail_grid_width =
            LANDSCAPE_COLUMNS as i32 * key_width + (LANDSCAPE_COLUMNS as i32 - 1) * gap;
        let rail_width = 2 * margin + rail_grid_width;
        let canvas_width = guest_width + 2 * rail_width;

        // Centre each rail's used rows vertically so a shorter rail (the left
        // one, which has no fourth row) floats in the middle instead of
        // bunching up at the top.
        let rail_top = |rows: i32| -> i32 {
            if rows <= 0 {
                0
            } else {
                let used = rows * key_height + (rows - 1) * gap;
                ((guest_height - used) / 2).max(margin)
            }
        };
        let left_top = rail_top(rail_used_rows(&LANDSCAPE_LEFT));
        let right_top = rail_top(rail_used_rows(&LANDSCAPE_RIGHT));

        Self {
            guest_width,
            guest_height,
            landscape: true,
            canvas_width,
            canvas_height: guest_height,
            guest_x: rail_width,
            margin,
            gap,
            origin_x: 0,
            dock_y: 0,
            key_width,
            key_height,
            rail_top: [left_top, right_top],
        }
    }

    /// Height of the keypad dock for a guest `width` x `height`.
    ///
    /// In landscape there is no dock; the returned value is zero and the
    /// canvas grows sideways instead.
    pub fn dock_height(width: u32, display_height: u32) -> u32 {
        Self::new(width, display_height).height().max(1) as u32
    }

    /// Canvas width that fits the guest screen plus the keypad area.
    pub fn canvas_width(width: u32, height: u32) -> u32 {
        Self::new(width, height).canvas_width as u32
    }

    /// Canvas height that fits the guest screen plus the keypad dock.
    pub fn canvas_height(width: u32, height: u32) -> u32 {
        Self::new(width, height).canvas_height as u32
    }

    /// Canvas size (width, height) that fits the guest screen plus the keypad
    /// area for this layout's orientation.
    pub fn canvas_size(&self) -> (u32, u32) {
        (self.canvas_width as u32, self.canvas_height as u32)
    }

    /// Left offset of the guest screen inside the canvas. Zero in portrait;
    /// the left rail width in landscape.
    pub fn guest_x(&self) -> i32 {
        self.guest_x
    }

    /// Top edge of the guest screen inside the canvas. Always zero.
    pub fn guest_y(&self) -> i32 {
        0
    }

    /// Whether this layout places keys in side rails (landscape).
    pub fn is_landscape(&self) -> bool {
        self.landscape
    }

    /// Top edge of the dock in canvas coordinates (portrait only).
    pub fn dock_y(&self) -> i32 {
        self.dock_y
    }

    /// Dock height in pixels (portrait only).
    pub fn height(&self) -> i32 {
        self.canvas_height - self.guest_height
    }

    /// Width of the canvas this layout was built for.
    pub fn width(&self) -> i32 {
        self.canvas_width
    }

    /// Rectangle occupied by the button at `row`/`column` in the portrait grid.
    /// Returns `None` in landscape layouts.
    pub fn button_rect(&self, row: usize, column: usize) -> Option<Rect> {
        if self.landscape {
            return None;
        }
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

    /// Rectangle of the button at `row`/`column` in the left landscape rail.
    fn landscape_left_rect(&self, row: usize, column: usize) -> Option<Rect> {
        if row >= LANDSCAPE_ROWS || column >= LANDSCAPE_COLUMNS {
            return None;
        }
        Some(Rect {
            x: self.margin + column as i32 * (self.key_width + self.gap),
            y: self.rail_top[0] + row as i32 * (self.key_height + self.gap),
            width: self.key_width,
            height: self.key_height,
        })
    }

    /// Rectangle of the button at `row`/`column` in the right landscape rail.
    fn landscape_right_rect(&self, row: usize, column: usize) -> Option<Rect> {
        if row >= LANDSCAPE_ROWS || column >= LANDSCAPE_COLUMNS {
            return None;
        }
        let right_origin_x = self.guest_x + self.guest_width + self.margin;
        Some(Rect {
            x: right_origin_x + column as i32 * (self.key_width + self.gap),
            y: self.rail_top[1] + row as i32 * (self.key_height + self.gap),
            width: self.key_width,
            height: self.key_height,
        })
    }

    /// Resolve a canvas point to the button under it, if any.
    pub fn button_at(&self, x: i32, y: i32) -> Option<KeypadButton> {
        if self.landscape {
            return self.landscape_button_at(x, y);
        }
        if y < self.dock_y || y >= self.dock_y + self.height() {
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
                    return (!button.decorative).then_some(*button);
                }
            }
        }
        None
    }

    /// Hit-test the two landscape rails.
    fn landscape_button_at(&self, x: i32, y: i32) -> Option<KeypadButton> {
        for (row, row_buttons) in LANDSCAPE_LEFT.iter().enumerate() {
            for (column, button) in row_buttons.iter().enumerate() {
                let Some(button) = button else {
                    continue;
                };
                if self
                    .landscape_left_rect(row, column)
                    .is_some_and(|rect| rect.contains(x, y))
                {
                    return (!button.decorative).then_some(*button);
                }
            }
        }
        for (row, row_buttons) in LANDSCAPE_RIGHT.iter().enumerate() {
            for (column, button) in row_buttons.iter().enumerate() {
                let Some(button) = button else {
                    continue;
                };
                if self
                    .landscape_right_rect(row, column)
                    .is_some_and(|rect| rect.contains(x, y))
                {
                    return (!button.decorative).then_some(*button);
                }
            }
        }
        None
    }

    /// Whether `(x, y)` lies inside the keypad area (rail or dock), including
    /// gaps. Front ends use this to decide whether a tap belongs to the keypad
    /// or should fall through to the guest screen.
    pub fn in_keypad_area(&self, x: i32, y: i32) -> bool {
        if self.landscape {
            x < self.guest_x || x >= self.guest_x + self.guest_width
        } else {
            y >= self.dock_y
        }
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

/// Draw the keypad area into `buffer`, which must hold
/// `canvas_width * canvas_height` RGB565 pixels. `guest_width` x
/// `guest_height` is the guest screen size; the guest frame must already be
/// copied into the canvas at [`Layout::guest_x`]/[`Layout::guest_y`]. The
/// keypad area is painted around it, leaving the guest pixels untouched.
pub fn draw(
    buffer: &mut [u16],
    canvas_width: u32,
    canvas_height: u32,
    guest_width: u32,
    guest_height: u32,
    held: Option<VxpKey>,
) {
    draw_with_orientation(
        buffer,
        canvas_width,
        canvas_height,
        guest_width,
        guest_height,
        KeypadOrientation::Auto,
        held,
    );
}

/// Draw the keypad for an explicit orientation.
///
/// [`draw`] picks the orientation from the guest aspect ratio; frontends that
/// know the host display orientation pass it here so the drawn layout matches
/// the canvas and hit-testing layout.
pub fn draw_with_orientation(
    buffer: &mut [u16],
    canvas_width: u32,
    canvas_height: u32,
    guest_width: u32,
    guest_height: u32,
    orientation: KeypadOrientation,
    held: Option<VxpKey>,
) {
    let Some(expected) = (canvas_width as usize).checked_mul(canvas_height as usize) else {
        return;
    };
    if canvas_width == 0 || canvas_height == 0 || buffer.len() < expected {
        return;
    }

    let layout = Layout::with_orientation(guest_width, guest_height, orientation);
    let width_i32 = canvas_width as i32;
    let canvas_height_i32 = canvas_height as i32;

    if layout.landscape {
        draw_landscape(buffer, width_i32, canvas_height_i32, &layout, held);
    } else {
        draw_portrait(buffer, width_i32, canvas_height_i32, &layout, held);
    }
}

fn draw_portrait(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    layout: &Layout,
    held: Option<VxpKey>,
) {
    fill_rect(
        buffer,
        width,
        height,
        0,
        layout.dock_y,
        width,
        layout.height(),
        COLOR_PANEL,
    );
    // A light rule plus a dark line under it makes the dock read as a recess
    // cut below the screen instead of a flat band.
    fill_rect(
        buffer,
        width,
        height,
        0,
        layout.dock_y,
        width,
        1,
        COLOR_PANEL_RULE,
    );
    fill_rect(
        buffer,
        width,
        height,
        0,
        layout.dock_y + 1,
        width,
        1,
        COLOR_PANEL_INNER_SHADOW,
    );

    // A subtle groove splits the navigation keys from the T9 digit pad.
    let divider_y =
        layout.dock_y + layout.margin + 3 * (layout.key_height + layout.gap) - layout.gap / 2;
    fill_rect(
        buffer,
        width,
        height,
        layout.margin,
        divider_y,
        width - 2 * layout.margin,
        1,
        COLOR_DIVIDER,
    );
    fill_rect(
        buffer,
        width,
        height,
        layout.margin,
        divider_y + 1,
        width - 2 * layout.margin,
        1,
        COLOR_CHIP_HIGHLIGHT,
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
                width,
                height,
                rect,
                button.label,
                !button.decorative && held == Some(button.key),
                style(button),
            );
        }
    }
}

fn draw_landscape(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    layout: &Layout,
    held: Option<VxpKey>,
) {
    // Paint both rails' background, leaving the centred guest area untouched.
    fill_rect(
        buffer,
        width,
        height,
        0,
        0,
        layout.guest_x,
        height,
        COLOR_PANEL,
    );
    let right_x = layout.guest_x + layout.guest_width;
    fill_rect(
        buffer,
        width,
        height,
        right_x,
        0,
        width - right_x,
        height,
        COLOR_PANEL,
    );
    // A light rule on the inner edge of each rail marks the boundary with the
    // game view.
    fill_rect(
        buffer,
        width,
        height,
        layout.guest_x - 1,
        0,
        1,
        height,
        COLOR_PANEL_RULE,
    );
    fill_rect(
        buffer,
        width,
        height,
        right_x,
        0,
        1,
        height,
        COLOR_PANEL_RULE,
    );

    for (row, row_buttons) in LANDSCAPE_LEFT.iter().enumerate() {
        for (column, button) in row_buttons.iter().enumerate() {
            let Some(button) = button else {
                continue;
            };
            let Some(rect) = layout.landscape_left_rect(row, column) else {
                continue;
            };
            draw_chip(
                buffer,
                width,
                height,
                rect,
                button.label,
                !button.decorative && held == Some(button.key),
                style(button),
            );
        }
    }
    for (row, row_buttons) in LANDSCAPE_RIGHT.iter().enumerate() {
        for (column, button) in row_buttons.iter().enumerate() {
            let Some(button) = button else {
                continue;
            };
            let Some(rect) = layout.landscape_right_rect(row, column) else {
                continue;
            };
            draw_chip(
                buffer,
                width,
                height,
                rect,
                button.label,
                !button.decorative && held == Some(button.key),
                style(button),
            );
        }
    }
}

/// Blend `num/den` of `b` into `a` in the guest color space.
fn mix(a: u16, b: u16, num: u32, den: u32) -> u16 {
    if den == 0 {
        return a;
    }
    let blend = |x: u32, y: u32| -> u32 { (x * (den - num) + y * num + den / 2) / den };
    let r = blend(((a >> 11) & 0x1F) as u32, ((b >> 11) & 0x1F) as u32).min(0x1F);
    let g = blend(((a >> 5) & 0x3F) as u32, ((b >> 5) & 0x3F) as u32).min(0x3F);
    let bl = blend((a & 0x1F) as u32, (b & 0x1F) as u32).min(0x1F);
    ((r as u16) << 11) | ((g as u16) << 5) | (bl as u16)
}

/// Draw one sculpted keycap into `buffer`.
///
/// Idle caps have a tinted rim, a shaded lower lip and a vertical gradient
/// face with a specular top edge. A held cap flattens into its accent color
/// and shifts the label down a pixel so the press reads as a physical click.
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
    let hero = label == "OK";
    let radius = chip_radius(rect, hero);
    let accent = style.pressed;
    let rim = mix(COLOR_KEY_RIM, accent, 38, 100);
    let lip = (rect.height / 12).clamp(1, 3).min((rect.height - 6).max(1));

    if pressed {
        // The brightened rim and flush accent face make the cap look pushed in.
        fill_rounded_rect(
            buffer,
            width,
            height,
            rect,
            radius,
            mix(rim, COLOR_WHITE, 22, 100),
        );
        let inner = Rect {
            x: rect.x + 1,
            y: rect.y + 1,
            width: rect.width - 2,
            height: rect.height - 2,
        };
        if inner.width > 0 && inner.height > 0 {
            fill_rounded_rect_shaded(
                buffer,
                width,
                height,
                inner,
                (radius - 1).max(0),
                mix(accent, COLOR_WHITE, 38, 100),
                accent,
                accent,
                35,
            );
            draw_key_label(
                buffer,
                width,
                height,
                inner,
                label,
                style.ink,
                mix(style.ink, accent, 40, 100),
                1,
            );
        }
        return;
    }

    // Rim, sunken lip and lifted glossy face.
    fill_rounded_rect(buffer, width, height, rect, radius, rim);
    let inner = Rect {
        x: rect.x + 1,
        y: rect.y + 1,
        width: rect.width - 2,
        height: rect.height - 2,
    };
    if inner.width <= 0 || inner.height <= 0 {
        return;
    }
    fill_rounded_rect(
        buffer,
        width,
        height,
        inner,
        (radius - 1).max(0),
        mix(COLOR_KEY_LIP, accent, 16, 100),
    );
    let face = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: (inner.height - lip).max(1),
    };
    let face_radius = (radius - 1).max(0);
    let top = mix(COLOR_CHIP_HIGHLIGHT, accent, 20, 100);
    let mid = mix(COLOR_CHIP, accent, 14, 100);
    let bottom = mix(COLOR_CHIP_SHADOW, accent, 8, 100);
    fill_rounded_rect_shaded(
        buffer,
        width,
        height,
        face,
        face_radius,
        top,
        mid,
        bottom,
        40,
    );
    // Specular sheen along the top edge and a darker crease above the lip.
    draw_rounded_row(
        buffer,
        width,
        height,
        face,
        face_radius,
        0,
        mix(top, COLOR_WHITE, 24, 100),
    );
    draw_rounded_row(
        buffer,
        width,
        height,
        face,
        face_radius,
        face.height - 1,
        mix(bottom, accent, 18, 100),
    );
    draw_key_label(
        buffer,
        width,
        height,
        face,
        label,
        style.label,
        COLOR_CAPTION,
        0,
    );
}

/// Corner radius: full capsule for the central OK key, soft squircle elsewhere.
fn chip_radius(rect: Rect, hero: bool) -> i32 {
    let short = rect.width.min(rect.height);
    if hero {
        short / 2
    } else {
        (short * 30 / 100).clamp(4, 16).min(short / 2)
    }
}

/// T9 letters shown below digits 2-9, echoing a classic phone keypad.
fn caption(label: &str) -> Option<&'static str> {
    match label {
        "2" => Some("ABC"),
        "3" => Some("DEF"),
        "4" => Some("GHI"),
        "5" => Some("JKL"),
        "6" => Some("MNO"),
        "7" => Some("PQRS"),
        "8" => Some("TUV"),
        "9" => Some("WXYZ"),
        _ => None,
    }
}

/// Whether a label belongs to the T9 digit grid and should reserve space for
/// the caption line, keeping digit baselines aligned across the whole pad.
fn is_t9_key(label: &str) -> bool {
    label.len() == 1 && label.as_bytes()[0].is_ascii_digit() || matches!(label, "*" | "#")
}

/// Integer square root for circular key corners.
fn isqrt(n: i32) -> i32 {
    if n <= 0 {
        return 0;
    }
    let mut x = n;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + n / x) / 2;
    }
    x
}

/// Horizontal inset of `row` inside a rounded rectangle with circular corners.
fn rounded_row_inset(row: i32, height: i32, radius: i32) -> i32 {
    if height <= 0 || radius <= 0 {
        return 0;
    }
    let radius = radius.min(height / 2);
    let depth = if row < radius {
        row
    } else if row >= height - radius {
        height - 1 - row
    } else {
        return 0;
    };
    // Sample the middle of each row against a circle of `radius`.
    let k = 2 * radius - 2 * depth - 1;
    let inner = (4 * radius * radius - k * k).max(0);
    radius - (isqrt(inner) + 1) / 2
}

fn fill_rounded_rect(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    rect: Rect,
    radius: i32,
    color: u16,
) {
    for row in 0..rect.height.max(0) {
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

/// Rounded rectangle shaded from `top` through `mid` (at `split` percent of
/// the height) to `bottom`.
#[allow(clippy::too_many_arguments)]
fn fill_rounded_rect_shaded(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    rect: Rect,
    radius: i32,
    top: u16,
    mid: u16,
    bottom: u16,
    split: i32,
) {
    if rect.height <= 0 {
        return;
    }
    let mid_row = (rect.height * split / 100).clamp(1, rect.height);
    for row in 0..rect.height {
        let color = if row < mid_row {
            mix(top, mid, row as u32, mid_row as u32)
        } else {
            mix(
                mid,
                bottom,
                (row - mid_row) as u32,
                (rect.height - mid_row).max(1) as u32,
            )
        };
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
/// Narrow caption glyph width and height.
const CAPTION_WIDTH: i32 = 3;
const CAPTION_HEIGHT: i32 = 5;
const CAPTION_GAP: i32 = 1;

fn text_width(text: &str, font_width: i32, font_gap: i32, scale: i32) -> i32 {
    let count = text.chars().count() as i32;
    (count * font_width + (count - 1).max(0) * font_gap) * scale
}

#[allow(clippy::too_many_arguments)]
fn draw_text(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    origin_x: i32,
    origin_y: i32,
    text: &str,
    scale: i32,
    color: u16,
    caption_font: bool,
) {
    let font_width = if caption_font {
        CAPTION_WIDTH
    } else {
        GLYPH_WIDTH
    };
    let font_gap = if caption_font { CAPTION_GAP } else { GLYPH_GAP };
    let font_height = if caption_font {
        CAPTION_HEIGHT
    } else {
        GLYPH_HEIGHT
    };
    for (index, character) in text.chars().enumerate() {
        let glyph_rows = if caption_font {
            caption_glyph(character)
        } else {
            glyph(character)
        };
        let Some(glyph_rows) = glyph_rows else {
            continue;
        };
        let glyph_x = origin_x + index as i32 * (font_width + font_gap) * scale;
        for row in 0..font_height {
            let bits = glyph_rows[row as usize];
            for column in 0..font_width {
                if bits & (1 << (font_width - 1 - column)) != 0 {
                    fill_rect(
                        buffer,
                        width,
                        height,
                        glyph_x + column * scale,
                        origin_y + row * scale,
                        scale,
                        scale,
                        color,
                    );
                }
            }
        }
    }
}

/// Draw the label, stacking a digit and its T9 caption when applicable.
/// Draw a curved handset arc: a smile for answer, a frown for hang-up.
#[allow(clippy::too_many_arguments)]
fn draw_handset(buffer: &mut [u16], width: i32, height: i32, rect: Rect, hangup: bool, color: u16) {
    const ANSWER: [u8; 7] = [
        0b0000000, 0b1100011, 0b1100011, 0b0110110, 0b0011100, 0b0000000, 0b0000000,
    ];
    const HANGUP: [u8; 7] = [
        0b0000000, 0b0000000, 0b0011100, 0b0110110, 0b1100011, 0b1100011, 0b0000000,
    ];
    const W: i32 = 7;
    const H: i32 = 7;
    let scale = ((rect.height - 6) / H)
        .min((rect.width - 8) / W)
        .clamp(1, 4);
    let total_w = W * scale;
    let total_h = H * scale;
    let origin_x = rect.x + (rect.width - total_w) / 2;
    let origin_y = rect.y + (rect.height - total_h) / 2;
    let bitmap = if hangup { &HANGUP } else { &ANSWER };
    for row in 0..H {
        for column in 0..W {
            if bitmap[row as usize] & (1 << (W - 1 - column)) != 0 {
                fill_rect(
                    buffer,
                    width,
                    height,
                    origin_x + column * scale,
                    origin_y + row * scale,
                    scale,
                    scale,
                    color,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_key_label(
    buffer: &mut [u16],
    width: i32,
    height: i32,
    rect: Rect,
    label: &str,
    color: u16,
    caption_color: u16,
    drop: i32,
) {
    let rect = Rect {
        y: rect.y + drop,
        ..rect
    };
    if label == LABEL_ANSWER || label == LABEL_HANGUP {
        draw_handset(buffer, width, height, rect, label == LABEL_HANGUP, color);
        return;
    }
    let stack = is_t9_key(label);
    let caption_text = caption(label);
    if stack {
        let gap = if rect.height >= 34 { 3 } else { 1 };
        let digit_scale = ((rect.height - 4 - CAPTION_HEIGHT - gap) / GLYPH_HEIGHT)
            .min((rect.width - 10) / GLYPH_WIDTH)
            .max(1);
        let block_height = GLYPH_HEIGHT * digit_scale + gap + CAPTION_HEIGHT;
        let top = rect.y + (rect.height - block_height) / 2;
        let digit_width = text_width(label, GLYPH_WIDTH, GLYPH_GAP, digit_scale);
        draw_text(
            buffer,
            width,
            height,
            rect.x + (rect.width - digit_width) / 2,
            top,
            label,
            digit_scale,
            color,
            false,
        );
        if let Some(letters) = caption_text {
            let caption_scale = if rect.height >= 34 { 2 } else { 1 };
            let caption_w = text_width(letters, CAPTION_WIDTH, CAPTION_GAP, caption_scale);
            draw_text(
                buffer,
                width,
                height,
                rect.x + (rect.width - caption_w) / 2,
                top + GLYPH_HEIGHT * digit_scale + gap,
                letters,
                caption_scale,
                caption_color,
                true,
            );
        }
        return;
    }

    let count = label.chars().count() as i32;
    if count <= 0 {
        return;
    }
    let columns = count * GLYPH_WIDTH + (count - 1) * GLYPH_GAP;
    let scale = ((rect.height - 4) / GLYPH_HEIGHT)
        .min((rect.width - 8) / columns)
        .clamp(1, 4);
    let text_width_total = columns * scale;
    draw_text(
        buffer,
        width,
        height,
        rect.x + (rect.width - text_width_total) / 2,
        rect.y + (rect.height - GLYPH_HEIGHT * scale) / 2,
        label,
        scale,
        color,
        false,
    );
}

/// 3x5 glyphs for the T9 letter captions, padded to the 5x7 glyph cell height.
#[rustfmt::skip]
fn caption_glyph(character: char) -> Option<[u8; GLYPH_HEIGHT as usize]> {
    let rows: [u8; CAPTION_HEIGHT as usize] = match character {
        'A' => [0b010, 0b101, 0b111, 0b101, 0b101],
        'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'C' => [0b011, 0b100, 0b100, 0b100, 0b011],
        'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'G' => [0b011, 0b100, 0b101, 0b101, 0b011],
        'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'J' => [0b001, 0b001, 0b001, 0b101, 0b010],
        'K' => [0b101, 0b101, 0b110, 0b101, 0b101],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'M' => [0b101, 0b111, 0b111, 0b101, 0b101],
        'N' => [0b101, 0b111, 0b111, 0b111, 0b101],
        'O' => [0b010, 0b101, 0b101, 0b101, 0b010],
        'P' => [0b110, 0b101, 0b110, 0b100, 0b100],
        'Q' => [0b010, 0b101, 0b101, 0b110, 0b011],
        'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
        'S' => [0b011, 0b100, 0b010, 0b001, 0b110],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'U' => [0b101, 0b101, 0b101, 0b101, 0b111],
        'V' => [0b101, 0b101, 0b101, 0b101, 0b010],
        'W' => [0b101, 0b101, 0b111, 0b111, 0b101],
        'X' => [0b101, 0b101, 0b010, 0b101, 0b101],
        'Y' => [0b101, 0b101, 0b010, 0b010, 0b010],
        'Z' => [0b111, 0b001, 0b010, 0b100, 0b111],
        _ => return None,
    };
    Some([rows[0], rows[1], rows[2], rows[3], rows[4], 0, 0])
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
        '*' => Some([0b00000, 0b10101, 0b01110, 0b11111, 0b01110, 0b10101, 0b00000]),
        '#' => Some([0b01010, 0b01010, 0b11111, 0b01010, 0b11111, 0b01010, 0b01010]),
        'C' => Some([0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110]),
        'K' => Some([0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001]),
        'L' => Some([0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111]),
        'M' => Some([0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001]),
        'O' => Some([0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110]),
        'R' => Some([0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001]),
        // Solid triangles: a thin chevron disappears next to the digit keys.
        '<' => Some([0b00010, 0b00110, 0b01110, 0b11110, 0b01110, 0b00110, 0b00010]),
        '>' => Some([0b01000, 0b01100, 0b01110, 0b01111, 0b01110, 0b01100, 0b01000]),
        '^' => Some([0b00100, 0b01110, 0b01110, 0b11111, 0b11111, 0b00000, 0b00000]),
        'v' => Some([0b00000, 0b00000, 0b11111, 0b11111, 0b01110, 0b01110, 0b00100]),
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
                if button.decorative {
                    continue;
                }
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
        draw(&mut frame, 240, canvas, 240, 320, Some(VxpKey::Ok));
        assert!(frame[..240 * 320].iter().all(|&pixel| pixel == 0x1234));
    }

    #[test]
    fn draw_uses_every_pressed_accent() {
        let canvas = Layout::canvas_height(240, 320);
        for key in all_keys() {
            let mut frame = vec![0; 240 * canvas as usize];
            draw(&mut frame, 240, canvas, 240, 320, Some(key));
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
        draw(&mut frame, 240, canvas, 240, 320, None);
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
    fn answer_and_hangup_keys_render_without_emitting_guests() {
        let canvas = Layout::canvas_height(240, 320);
        let mut frame = vec![0; 240 * canvas as usize];
        draw(&mut frame, 240, canvas, 240, 320, None);
        let layout = Layout::new(240, 320);
        let answer = layout.button_rect(2, 0).unwrap();
        let hangup = layout.button_rect(2, 2).unwrap();
        let region_has = |rect: Rect, color| -> bool {
            (rect.y..rect.y + rect.height).any(|y| {
                (rect.x..rect.x + rect.width).any(|x| frame[y as usize * 240 + x as usize] == color)
            })
        };
        assert!(
            region_has(answer, COLOR_LABEL_ANSWER),
            "answer glyph missing"
        );
        assert!(
            region_has(hangup, COLOR_LABEL_HANGUP),
            "hang-up glyph missing"
        );
        // Decorative cells are never hit-testable (Zmaee's answer is its real
        // call key; the hang-up cell stays decorative on every core).
        assert_eq!(
            layout.button_at(hangup.x + hangup.width / 2, hangup.y + hangup.height / 2),
            None
        );
    }

    #[test]
    fn dock_edge_is_marked() {
        let canvas = Layout::canvas_height(240, 320);
        let mut frame = vec![0; 240 * canvas as usize];
        draw(&mut frame, 240, canvas, 240, 320, None);
        assert_eq!(frame[320 * 240], COLOR_PANEL_RULE);
        assert_eq!(frame[321 * 240], COLOR_PANEL_INNER_SHADOW);
    }

    #[test]
    fn tiny_or_short_buffers_are_ignored() {
        let mut short = vec![0x1234; 4];
        draw(
            &mut short,
            240,
            Layout::canvas_height(240, 320),
            240,
            320,
            None,
        );
        assert!(short.iter().all(|&pixel| pixel == 0x1234));

        let mut empty = Vec::new();
        draw(&mut empty, 0, 0, 0, 0, None);
        assert!(empty.is_empty());
    }

    #[test]
    fn wide_canvases_keep_chips_proportional_and_centred() {
        for (width, display_height) in [(240, 320), (320, 480), (480, 800)] {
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
    fn landscape_uses_side_rails_and_centres_the_guest() {
        for (width, height) in [(320u32, 240u32), (400, 240)] {
            let layout = Layout::new(width, height);
            assert!(layout.is_landscape(), "{width}x{height}");
            assert!(layout.guest_x() > 0);
            assert!(layout.width() > width as i32);
            assert_eq!(Layout::canvas_height(width, height), height);
            assert_eq!(Layout::dock_height(width, height), 1);
            for (row, row_buttons) in LANDSCAPE_LEFT.iter().enumerate() {
                for (column, button) in row_buttons.iter().enumerate() {
                    let Some(button) = button else {
                        continue;
                    };
                    if button.decorative {
                        continue;
                    }
                    let rect = layout.landscape_left_rect(row, column).unwrap();
                    let hit = layout
                        .button_at(rect.x + rect.width / 2, rect.y + rect.height / 2)
                        .expect("left rail centre must hit");
                    assert_eq!(hit.key, button.key, "left rail {row} {column}");
                }
            }
            for (row, row_buttons) in LANDSCAPE_RIGHT.iter().enumerate() {
                for (column, button) in row_buttons.iter().enumerate() {
                    let Some(button) = button else {
                        continue;
                    };
                    if button.decorative {
                        continue;
                    }
                    let rect = layout.landscape_right_rect(row, column).unwrap();
                    let hit = layout
                        .button_at(rect.x + rect.width / 2, rect.y + rect.height / 2)
                        .expect("right rail centre must hit");
                    assert_eq!(hit.key, button.key, "right rail {row} {column}");
                }
            }
        }
    }

    #[test]
    fn landscape_rails_are_vertically_centred() {
        for (width, height) in [(320u32, 240u32), (400, 240)] {
            let layout = Layout::new(width, height);
            for (rail, used_rows, top_rect, bottom_rect) in [
                (
                    "left",
                    rail_used_rows(&LANDSCAPE_LEFT),
                    layout.landscape_left_rect(0, 0).unwrap(),
                    layout
                        .landscape_left_rect((rail_used_rows(&LANDSCAPE_LEFT) - 1) as usize, 1)
                        .unwrap(),
                ),
                (
                    "right",
                    rail_used_rows(&LANDSCAPE_RIGHT),
                    layout.landscape_right_rect(0, 0).unwrap(),
                    layout
                        .landscape_right_rect((rail_used_rows(&LANDSCAPE_RIGHT) - 1) as usize, 0)
                        .unwrap(),
                ),
            ] {
                assert!(used_rows > 0);
                let gap_above = top_rect.y;
                let gap_below = height as i32 - (bottom_rect.y + bottom_rect.height);
                assert!(
                    (gap_above - gap_below).abs() <= 1,
                    "{width}x{height} {rail} rail off-centre: {gap_above} above vs {gap_below} below"
                );
                assert!(gap_above >= layout.margin);
            }
            let left_top = layout.landscape_left_rect(0, 0).unwrap().y;
            let right_top = layout.landscape_right_rect(0, 0).unwrap().y;
            assert!(
                left_top > right_top,
                "{width}x{height}: left rail should float lower than the full-height right rail"
            );
        }
    }

    #[test]
    fn orientation_override_follows_the_host_display() {
        // A portrait game on a landscape phone: side rails around the 240x320
        // guest instead of a dock below it.
        let rails = Layout::with_orientation(240, 320, KeypadOrientation::Landscape);
        assert!(rails.is_landscape());
        let (canvas_width, canvas_height) = rails.canvas_size();
        assert!(canvas_width > canvas_height);
        assert!(rails.guest_x() > 0);
        assert_eq!(canvas_height, 320);
        let ok = rails.landscape_left_rect(1, 1).unwrap();
        assert_eq!(
            rails
                .button_at(ok.x + ok.width / 2, ok.y + ok.height / 2)
                .map(|button| button.key),
            Some(VxpKey::Ok)
        );

        // A landscape game on a portrait phone: the dock sits below instead.
        let dock = Layout::with_orientation(320, 240, KeypadOrientation::Portrait);
        assert!(!dock.is_landscape());
        assert_eq!(dock.guest_x(), 0);
        let (canvas_width, canvas_height) = dock.canvas_size();
        assert_eq!(canvas_width, 320);
        assert!(canvas_height > 240);
        let first = dock.button_rect(0, 0).unwrap();
        assert_eq!(
            dock.button_at(first.x + first.width / 2, first.y + first.height / 2)
                .map(|button| button.key),
            Some(VxpKey::Lsk)
        );

        // Auto still follows the guest aspect ratio.
        assert_eq!(
            Layout::with_orientation(240, 320, KeypadOrientation::Auto),
            Layout::new(240, 320)
        );
        assert_eq!(
            Layout::with_orientation(320, 240, KeypadOrientation::Auto),
            Layout::new(320, 240)
        );
    }

    #[test]
    fn landscape_guest_area_is_empty_of_keys() {
        let layout = Layout::new(400, 240);
        let mid_x = layout.guest_x() + layout.guest_width / 2;
        assert_eq!(layout.button_at(mid_x, 120), None);
        assert!(!layout.in_keypad_area(mid_x, 120));
        assert!(layout.in_keypad_area(2, 120));
        assert!(layout.in_keypad_area(layout.width() - 2, 120));
    }

    #[test]
    fn landscape_draw_fills_rails_and_leaves_guest_clear() {
        let (guest_w, guest_h) = (400u32, 240u32);
        let canvas_w = Layout::canvas_width(guest_w, guest_h);
        let canvas_h = Layout::canvas_height(guest_w, guest_h);
        let mut frame = vec![0x1234u16; canvas_w as usize * canvas_h as usize];
        draw(&mut frame, canvas_w, canvas_h, guest_w, guest_h, None);
        let layout = Layout::new(guest_w, guest_h);
        for y in [0, 120, 239] {
            for x in [
                layout.guest_x(),
                layout.guest_x() + layout.guest_width / 2,
                layout.guest_x() + layout.guest_width - 1,
            ] {
                assert_eq!(
                    frame[y as usize * canvas_w as usize + x as usize],
                    0x1234,
                    "guest pixel {x},{y} was painted"
                );
            }
        }
        assert_eq!(frame[0], COLOR_PANEL);
        assert_eq!(frame[(canvas_w - 1) as usize], COLOR_PANEL);
    }

    #[test]
    fn dock_height_is_stable_across_typical_sizes() {
        for (width, display_height) in [(160, 240), (240, 320), (480, 800)] {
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

    #[test]
    fn draw_with_orientation_follows_a_landscape_host() {
        // A portrait guest on a landscape host still gets the side rails.
        let (guest_w, guest_h) = (240u32, 320u32);
        let layout = Layout::with_orientation(guest_w, guest_h, KeypadOrientation::Landscape);
        let (canvas_w, canvas_h) = layout.canvas_size();
        assert!(canvas_w > guest_w);
        let sentinel = 0x5567u16;
        let mut frame = vec![sentinel; canvas_w as usize * canvas_h as usize];
        draw_with_orientation(
            &mut frame,
            canvas_w,
            canvas_h,
            guest_w,
            guest_h,
            KeypadOrientation::Landscape,
            None,
        );
        let gx = layout.guest_x() as usize;
        let gy = layout.guest_y() as usize;
        for y in [gy, gy + guest_h as usize / 2, gy + guest_h as usize - 1] {
            for x in [gx, gx + guest_w as usize / 2, gx + guest_w as usize - 1] {
                assert_eq!(
                    frame[y * canvas_w as usize + x],
                    sentinel,
                    "guest pixel {x},{y} was overwritten"
                );
            }
        }
        let mid = canvas_h as usize / 2;
        assert_eq!(
            frame[mid * canvas_w as usize + 1],
            COLOR_PANEL,
            "left rail not painted"
        );
        assert_eq!(
            frame[mid * canvas_w as usize + canvas_w as usize - 1],
            COLOR_PANEL,
            "right rail not painted"
        );
    }
}
