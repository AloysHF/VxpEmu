//! Phone screen model shared by both frontends.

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

    /// Replace the whole framebuffer (guest-side redraw).
    pub fn blit(&mut self, pixels: &[u16]) {
        self.pixels.clear();
        self.pixels.extend_from_slice(pixels);
        self.dirty = true;
    }
}
