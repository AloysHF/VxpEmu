//! Phone screen model shared by both frontends.

use std::path::Path;

/// Smallest and largest edge length accepted from a device-profile hint.
///
/// The bounds keep a date or a build number in a file name from being taken
/// for a resolution while still covering every feature-phone panel.
const MIN_EDGE: u32 = 96;
const MAX_EDGE: u32 = 1024;

/// Size of the emulated panel.
///
/// MRE packages are resolution-independent: the panel is a property of the
/// device, so `.vxp` files carry no width or height. Titles compiled for a
/// fixed panel (the SoYou and Gameloft frameworks do this) write straight
/// past a smaller canvas, so the size has to match the build the package
/// came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScreenSize {
    pub width: u16,
    pub height: u16,
}

impl Default for ScreenSize {
    fn default() -> Self {
        Self {
            width: 240,
            height: 320,
        }
    }
}

impl ScreenSize {
    /// Environment variable that overrides the detected panel, as `240x400`.
    pub const ENV: &'static str = "VXP_SCREEN";

    /// Parse `240x400`, `240X400`, `240*400` or `240_400`.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        for separator in ['x', 'X', '*', '×', '_'] {
            if let Some((left, right)) = text.split_once(separator) {
                return Self::from_pair(left, right);
            }
        }
        None
    }

    /// Resolution named anywhere in a package path.
    ///
    /// Collections keep one directory per device profile and name each
    /// package after its panel (`妄撮._240x400_CHS.vxp`), which is the only
    /// record of the device a package was built for. The package's own file
    /// name wins over the directories enclosing it.
    pub fn from_path(path: &Path) -> Option<Self> {
        if let Some(size) = path
            .file_name()
            .and_then(|name| Self::from_component(&name.to_string_lossy()))
        {
            return Some(size);
        }
        path.ancestors()
            .skip(1)
            .filter_map(|parent| parent.file_name())
            .find_map(|name| Self::from_component(&name.to_string_lossy()))
    }

    /// Resolution the current run should use: the environment override when
    /// set and usable, otherwise the one named by `path`, otherwise the
    /// 240x320 baseline.
    pub fn resolve(path: Option<&Path>) -> Self {
        if let Ok(text) = std::env::var(Self::ENV) {
            if let Some(size) = Self::parse(&text) {
                return size;
            }
            if !text.trim().is_empty() {
                log::warn!("ignoring {text:?} in {}: expected WIDTHxHEIGHT", Self::ENV);
            }
        }
        path.and_then(Self::from_path).unwrap_or_default()
    }

    fn from_pair(left: &str, right: &str) -> Option<Self> {
        let width: u32 = left.trim().parse().ok()?;
        let height: u32 = right
            .trim_end_matches(|c: char| !c.is_ascii_digit())
            .parse()
            .ok()?;
        if !(MIN_EDGE..=MAX_EDGE).contains(&width) || !(MIN_EDGE..=MAX_EDGE).contains(&height) {
            return None;
        }
        Some(Self {
            width: width as u16,
            height: height as u16,
        })
    }

    /// Find a `NNNxNNN` (or `NNN_NNN`) run inside one path component.
    ///
    /// Only digit runs standing on their own count, so a version such as
    /// `v1.2` or `2011_05_20` yields nothing.
    fn from_component(component: &str) -> Option<Self> {
        let bytes = component.as_bytes();
        let mut best = None;
        for index in 0..bytes.len() {
            let Some((width, after_width)) = Self::digits_at(bytes, index) else {
                continue;
            };
            if after_width >= bytes.len() || !b"xX*_".contains(&bytes[after_width]) {
                continue;
            }
            let Some((height, after_height)) = Self::digits_at(bytes, after_width + 1) else {
                continue;
            };
            if !Self::standalone(bytes, index, after_height) {
                continue;
            }
            if let Some(size) = Self::from_pair(&width, &height) {
                best = Some(size);
            }
        }
        best
    }

    /// Digits starting at `start`, with the index just past them.
    fn digits_at(bytes: &[u8], start: usize) -> Option<(String, usize)> {
        let mut end = start;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end == start || end - start > 4 {
            return None;
        }
        Some((
            String::from_utf8_lossy(&bytes[start..end]).into_owned(),
            end,
        ))
    }

    /// Whether the digit run `start..end` is not glued to other digits or
    /// letters, so `mp4_320_480` counts but `a1x2b` does not.
    fn standalone(bytes: &[u8], start: usize, end: usize) -> bool {
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end >= bytes.len() || !bytes[end].is_ascii_alphanumeric();
        left_ok && right_ok
    }
}

/// The guest renders into an RGB565 framebuffer.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Screen {
    width: u16,
    height: u16,
    pixels: Vec<u16>,
    /// Set when the guest changed pixels since the last presentation.
    dirty: bool,
}

impl Screen {
    /// Create a blank screen of the given size.
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            width,
            height,
            pixels: vec![0; usize::from(width) * usize::from(height)],
            dirty: false,
        }
    }

    pub fn width(&self) -> u16 {
        self.width
    }

    pub fn height(&self) -> u16 {
        self.height
    }

    /// RGB565 pixels in row-major order.
    pub fn pixels(&self) -> &[u16] {
        &self.pixels
    }

    /// Whether the guest drew since the last `mark_presented`.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Clear the dirty flag after the frontend presented a frame.
    pub fn mark_presented(&mut self) {
        self.dirty = false;
    }

    /// Render a text line at (x, y) with the given RGB565 color using the
    /// embedded 16-px unifont glyphs (covers CJK).
    pub fn draw_text(&mut self, text: &str, x: u16, y: u16, color: u16) {
        let mut cx = x;
        for ch in text.chars() {
            let Some(glyph) = unifont::get_glyph(ch).or_else(|| unifont::get_glyph('?')) else {
                continue;
            };
            let width = glyph.get_width() as u16;
            if cx.saturating_add(width) > self.width {
                break;
            }
            for row in 0..16u16 {
                for col in 0..width {
                    if glyph.get_pixel(col as usize, row as usize) {
                        let px = cx + col;
                        let py = y.saturating_add(row);
                        if px < self.width && py < self.height {
                            let idx = usize::from(py) * usize::from(self.width) + usize::from(px);
                            self.pixels[idx] = color;
                            self.dirty = true;
                        }
                    }
                }
            }
            cx += width;
        }
    }

    pub(crate) fn fill(&mut self, color: u16) {
        self.pixels.fill(color);
        self.dirty = true;
    }

    /// Replace the whole framebuffer (guest-side redraw).
    pub fn blit(&mut self, pixels: &[u16]) {
        self.pixels.clear();
        self.pixels.extend_from_slice(pixels);
        self.dirty = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_usual_separators() {
        for text in ["240x400", "240X400", "240*400", "240_400", " 240x400 "] {
            assert_eq!(
                ScreenSize::parse(text),
                Some(ScreenSize {
                    width: 240,
                    height: 400
                }),
                "{text}"
            );
        }
    }

    #[test]
    fn rejects_sizes_outside_the_panel_range() {
        assert_eq!(ScreenSize::parse("12x12"), None);
        assert_eq!(ScreenSize::parse("4096x4096"), None);
        assert_eq!(ScreenSize::parse("abc"), None);
    }

    #[test]
    fn reads_the_panel_from_a_package_path() {
        let path = Path::new("/games/vxp_240x400/妄撮._240x400_CHS.vxp");
        assert_eq!(
            ScreenSize::from_path(path),
            Some(ScreenSize {
                width: 240,
                height: 400
            })
        );
    }

    #[test]
    fn ignores_version_like_components() {
        let path = Path::new("/games/build_2011_05_20/game.vxp");
        assert_eq!(ScreenSize::from_path(path), None);
    }
}
