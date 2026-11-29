//! Phone screen model shared by both frontends.

/// The guest renders into an RGB565 framebuffer.
#[derive(Debug, Clone)]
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

    /// Replace the whole framebuffer (guest-side redraw).
    pub fn blit(&mut self, pixels: &[u16]) {
        self.pixels.clear();
        self.pixels.extend_from_slice(pixels);
        self.dirty = true;
    }
}
