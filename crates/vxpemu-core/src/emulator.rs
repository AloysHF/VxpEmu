//! Machine scaffold: package + address space + CPU + screen + keypad,
//! advanced one frame at a time.

use std::collections::BTreeMap;

use log::{debug, warn};

use crate::cpu::{ApiCall, Cpu, StepOutcome};
use crate::display::Screen;
use crate::error::VxpError;
use crate::format::{PackageInfo, PackageKind};
use crate::input::{Keypad, VxpKey};
use crate::loader::{ElfImage, RelocationKind};
use crate::memory::{Memory, API_BASE, IDLE_ADDR, RAM_BASE};
use crate::vfs::Vfs;

/// Frames advanced per second; both frontends pace the guest clock by this.
pub const FRAME_RATE: u32 = 30;

/// Charset ids of the runtime's `vm_chset_convert`, in its own numbering.
/// They are recovered from the pairs titles ask for: the UTF-8 language
/// files the Nokia builds ship are converted to UCS-2 before drawing, and
/// the GB2312 pair belongs to the older narrow renderer.
const CHSET_GB2312: u32 = 25;
const CHSET_UTF8: u32 = 37;
const CHSET_UCS2: u32 = 38;

/// Guest instructions per frame budget; a stuck title stops on the halt
/// reason instead of hanging the frontend.
pub const INSTRUCTIONS_PER_FRAME: u64 = 2_000_000;
/// Retired instructions worth one millisecond of guest time. Tuned so that a
/// guest which uses its whole frame budget advances [`FRAME_RATE`]-pace
/// (200 000 instructions ≈ 33 ms of guest time).
pub const INSTRUCTIONS_PER_TICK: u64 = 6_000;
/// Layer buffers the platform can hand out, primary canvas included. The
/// reference firmware fails `vm_graphic_create_layer` once they are all in
/// use, and titles rely on that answer instead of releasing their layers.
pub const MAX_LAYERS: usize = 4;
/// Stack region reserved at the top of RAM (matches the firmware-scale
/// 128 KiB the reference runtime uses).
pub const STACK_SIZE: u32 = 128 * 1024;

/// System event ids (vmpromng.h).
/// Keyboard callback event types (vmkeypad.h).
pub mod key_evt {
    pub const UP: u32 = 1;
    pub const DOWN: u32 = 2;
}

/// Pen event types (vmio.h): the touch callback receives one of these.
pub mod pen_evt {
    pub const DOWN: u32 = 1;
    pub const UP: u32 = 2;
    pub const MOVE: u32 = 3;
}

/// Platform key codes (vmkeypad.h): direction and soft keys are negative,
/// the numeric keypad uses its ASCII digit, star and pound their symbols.
pub mod key_code {
    pub const UP: i32 = -1;
    pub const DOWN: i32 = -2;
    pub const LEFT: i32 = -3;
    pub const RIGHT: i32 = -4;
    pub const OK: i32 = -5;
    pub const LSK: i32 = -6;
    pub const RSK: i32 = -7;
    pub const CLEAR: i32 = -8;
    pub const STAR: i32 = 42;
    pub const POUND: i32 = 35;
}

pub mod key_code_unused_placeholder {}
pub mod vm_msg {
    pub const PAINT: u32 = 1;
    pub const ACTIVE: u32 = 2;
    pub const INACTIVE: u32 = 3;
    pub const CREATE: u32 = 4;
    pub const QUIT: u32 = 5;
    pub const HIDE: u32 = 6;
}
/// Size of the platform boot argument block below the data segment.
pub const VRE_BOOT_BLOCK_SIZE: u32 = 0x80;

/// Heap reserved between the data segment and the stack.
pub const HEAP_SIZE: u32 = 256 * 1024;

/// Smallest RAM profile the machine presents, in KiB.
///
/// The tag block declares the *minimum* the package was built for, and later
/// MRE handsets shipped with far more; several repacked titles size their
/// decode buffers from what `vm_malloc` will give them and simply fail on a
/// minimum-sized heap. Presenting a modern handset profile keeps those
/// titles inside their own allocation budget without inventing memory the
/// guest never asks for.
const MIN_RAM_KB: u32 = 8192;

/// Extra RAM above the reported stack top. The tag value is the
/// application's minimum requirement, not the whole physical RAM; real
/// firmware leaves scratch space above the initial SP for positive
/// stack-relative addresses emitted by the compiler.
const STACK_SCRATCH: u32 = 0x1000;

/// Scratch block carved out below the stack for platform-owned strings and
/// buffers handed to the guest (UCS-2 conversions, file names, ...).
const API_SCRATCH_SIZE: u32 = 0x1000;

/// Largest image stream offered to the decoders when the guest supplies only
/// a pointer. Feature-phone resources stay far below this.
const MAX_GUEST_IMAGE_BYTES: usize = 4 * 1024 * 1024;

/// Search limit for the C runtime's NUL-terminated string primitives.
///
/// The guest is responsible for termination; the cap only keeps a missing
/// terminator from walking the whole address space. Longest strings the
/// firmware handles are localized labels, so a 4 KiB window covers them.
const STRING_SCAN_LIMIT: u32 = 4096;

/// Upper bound for one `memcpy`/`memset` the C runtime performs on the
/// guest's behalf, so a bogus size cannot allocate arbitrary host memory.
const MEMORY_MOVE_LIMIT: u32 = 1024 * 1024;

/// How many nested call sites `VXP_BT` keeps before a fault discards the
/// oldest. Deep enough for a menu callback chain, short enough to read.
const CALL_RING_DEPTH: usize = 64;

/// Draw entry points that may target the screen before any layer exists.
///
/// VRE 1.x titles draw straight to the framebuffer with handle 0 and never
/// call `vm_graphic_create_layer`. Without a canvas those pixels are
/// dropped and the frame stays blank, so the primary canvas is materialised
/// ahead of the first such call. Titles that do create layers are
/// unaffected: the list is only consulted while none exists.
const DRAWS_TO_SCREEN: &[&str] = &[
    "vm_graphic_fillrect",
    "vm_graphic_fill_rect",
    "vm_graphic_fill_rect_ex",
    "vm_graphic_drawtext",
    "vm_graphic_textout",
    "vm_graphic_textout_to_layer",
    "vm_graphic_textout_to_layer_by_baseline",
    "vm_graphic_set_pixel",
    "vm_graphic_line",
    "vm_graphic_line_ex",
    "vm_graphic_rect",
    "vm_graphic_rect_ex",
    "vm_graphic_roundrect",
    "vm_graphic_roundrect_ex",
    "vm_graphic_fill_roundrect",
    "vm_graphic_fill_roundrect_ex",
    "vm_graphic_polygon",
    "vm_graphic_fill_polygon",
    "vm_graphic_gradient_paint_rect",
    "vm_graphic_clear_layer_bg",
    "vm_graphic_blt",
    "vm_graphic_bitblt",
    "vm_graphic_blt_ex",
    "vm_dd_blt",
    "vm_dd_fillrect",
    "vm_dd_line",
    "vm_graphic_drawrect",
    "vm_graphic_fill_ellipse_ex",
    "vm_graphic_fill_ellipse",
    "vm_graphic_draw_image_from_memory",
    "vm_graphic_draw_gif",
    "vm_graphic_draw_image",
    "vm_graphic_draw_image_ex",
];

/// Colour key reserved for transparent image pixels. RGB565 has no alpha
/// channel, so the blitter compares against this marker instead.
const TRANSPARENT_KEY: u16 = 0xF81F;
/// Distance from a canvas pointer to its first pixel, per `vmgraph.h`.
const VM_CANVAS_DATA_OFFSET: u32 = 32;

/// Buffers below this value are layer handles rather than guest pointers:
/// layer 0 is also the "screen" value the blitter accepts, and real guest
/// canvases never live in the first 4 KiB of RAM.
const SURFACE_HANDLE_LIMIT: u32 = 0x1000;

/// Fill the polygon enclosed by `points` on an RGB565 canvas.
///
/// Scanline fill with the even-odd rule: for every row the edge crossings are
/// collected, sorted, and the spans between consecutive pairs painted. This is
/// what the firmware's GDI does for the shaded panels and pie charts the titles
/// draw through `vm_graphic_fill_polygon`.
fn fill_polygon(buffer: &mut [u16], width: u16, height: u16, points: &[(i32, i32)], color: u16) {
    if points.len() < 3 {
        return;
    }
    let (width, height) = (i32::from(width), i32::from(height));
    let top = points.iter().map(|p| p.1).min().unwrap_or(0).max(0);
    let bottom = points
        .iter()
        .map(|p| p.1)
        .max()
        .unwrap_or(0)
        .min(height - 1);
    for y in top..=bottom {
        let mut crossings = Vec::new();
        for index in 0..points.len() {
            let (x0, y0) = points[index];
            let (x1, y1) = points[(index + 1) % points.len()];
            if y0 == y1 {
                continue;
            }
            // Half-open rule so a shared vertex is counted once.
            let inside = (y >= y0 && y < y1) || (y >= y1 && y < y0);
            if !inside {
                continue;
            }
            let t = (y - y0) as f32 / (y1 - y0) as f32;
            crossings.push(x0 as f32 + t * (x1 - x0) as f32);
        }
        crossings.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        #[allow(clippy::chunks_exact_to_as_chunks)]
        for pair in crossings.chunks_exact(2) {
            let start = pair[0].round().max(0.0) as i32;
            let end = (pair[1].round() as i32).min(width);
            for x in start..end {
                let index = (y * width + x) as usize;
                if let Some(slot) = buffer.get_mut(index) {
                    *slot = color;
                }
            }
        }
    }
}

/// Convert 8-bit RGB to RGB565.
fn rgb565(r: u8, g: u8, b: u8) -> u16 {
    ((u16::from(r) & 0xF8) << 8) | ((u16::from(g) & 0xFC) << 3) | (u16::from(b) >> 3)
}

/// ARM `BX LR`, used for no-op dynamic-import thunks.
const BX_LR: u32 = 0xE12F_FF1E;

/// Dynamic imports that are safe to resolve to a no-op thunk. These are
/// GCC/C++ exception-registration helpers; the guest never links a real
/// runtime for them, and the flat platform ABI does not use them.
const NOOP_DYNAMIC_IMPORTS: &[&str] = &[
    "__register_frame_info",
    "__deregister_frame_info",
    "_Jv_RegisterClasses",
];

/// Apply the dynamic relocations collected from an ELF image.
///
/// `RAM_BASE` is the load bias for both `ET_EXEC` and `ET_DYN` images: every
/// ELF virtual address is mapped at `RAM_BASE + vaddr`. Undefined imports are
/// only accepted when the platform can emulate them as no-ops; anything else
/// is an explicit error rather than a silent zero pointer.
fn apply_dynamic_relocations(
    elf: &ElfImage,
    memory: &mut Memory,
    image_end: u32,
) -> Result<(), VxpError> {
    let mut thunks = BTreeMap::new();
    for reloc in &elf.relocations {
        let Some(symbol) = &reloc.symbol else {
            continue;
        };
        if symbol.defined || thunks.contains_key(&symbol.name) {
            continue;
        }
        if !NOOP_DYNAMIC_IMPORTS.contains(&symbol.name.as_str()) {
            return Err(VxpError::UnsupportedDynamicSymbol(symbol.name.clone()));
        }
        let thunk = RAM_BASE
            .checked_add(image_end)
            .and_then(|base| base.checked_add(0x20))
            .and_then(|base| base.checked_add(4 * thunks.len() as u32))
            .ok_or(VxpError::MalformedDynamicTable("dynamic thunk overflow"))?;
        memory.write32(thunk, BX_LR)?;
        thunks.insert(symbol.name.clone(), thunk);
    }

    for reloc in &elf.relocations {
        let target = RAM_BASE
            .checked_add(reloc.target)
            .ok_or(VxpError::MalformedDynamicTable(
                "relocation target overflow",
            ))?;
        match &reloc.kind {
            RelocationKind::Relative => {
                let addend = memory.read32(target)?;
                memory.write32(target, RAM_BASE.wrapping_add(addend))?;
            }
            RelocationKind::Abs32 | RelocationKind::JumpSlot => {
                let symbol = reloc
                    .symbol
                    .as_ref()
                    .ok_or(VxpError::MalformedDynamicTable(
                        "symbol relocation without a symbol",
                    ))?;
                let value = if symbol.defined {
                    RAM_BASE
                        .wrapping_add(symbol.value)
                        .wrapping_add(reloc.addend)
                } else {
                    thunks
                        .get(&symbol.name)
                        .copied()
                        .ok_or(VxpError::UnsupportedDynamicSymbol(symbol.name.clone()))?
                        .wrapping_add(reloc.addend)
                };
                memory.write32(target, value)?;
            }
        }
    }
    Ok(())
}

enum CanvasTransform {
    Rotate(u32),
    Mirror(u32),
}

/// A drawable RGB565 surface: pixel buffer plus bounds.
///
/// Drawing primitives clip per pixel, so guests may pass coordinates far
/// outside the canvas without faulting.
struct CanvasMut<'a> {
    buffer: &'a mut [u16],
    width: u16,
    height: u16,
}

impl CanvasMut<'_> {
    /// Write one pixel, clipped to the surface.
    fn put(&mut self, x: i32, y: i32, color: u16) {
        if x < 0 || y < 0 {
            return;
        }
        let (x, y) = (x as u32, y as u32);
        if x >= u32::from(self.width) || y >= u32::from(self.height) {
            return;
        }
        let index = y as usize * usize::from(self.width) + x as usize;
        if let Some(slot) = self.buffer.get_mut(index) {
            *slot = color;
        }
    }

    /// Bresenham line between two points.
    /// Paint a two-stop linear gradient across `rect`.
    ///
    /// `vertical` picks the axis the gradient runs along; both channels are
    /// interpolated per pixel in RGB565 space, which is what the firmware's
    /// GDI does for the background bars this is used for.
    #[allow(clippy::too_many_arguments)]
    fn gradient(&mut self, x: i32, y: i32, w: i32, h: i32, from: u16, to: u16, vertical: bool) {
        if w <= 0 || h <= 0 {
            return;
        }
        let span = if vertical { h } else { w };
        for step in 0..span {
            let mix = |a: u16, b: u16, shift: u32, mask: u32| -> u16 {
                let a = u32::from(a >> shift) & mask;
                let b = u32::from(b >> shift) & mask;
                let value = (a * (span - step) as u32 + b * step as u32) / span as u32;
                (value as u16 & mask as u16) << shift
            };
            let color = mix(from, to, 11, 0x1F) | mix(from, to, 5, 0x3F) | mix(from, to, 0, 0x1F);
            if vertical {
                self.fill(x, y + step, w, 1, color);
            } else {
                self.fill(x + step, y, 1, h, color);
            }
        }
    }

    fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u16) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut error = dx + dy;
        let (mut x, mut y) = (x0, y0);
        loop {
            self.put(x, y, color);
            if x == x1 && y == y1 {
                break;
            }
            let doubled = 2 * error;
            if doubled >= dy {
                error += dy;
                x += sx;
            }
            if doubled <= dx {
                error += dx;
                y += sy;
            }
        }
    }

    /// Outlined rectangle.
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u16) {
        let (x2, y2) = (x + w, y + h);
        self.line(x, y, x2, y, color);
        self.line(x, y2, x2, y2, color);
        self.line(x, y, x, y2, color);
        self.line(x2, y, x2, y2, color);
    }

    /// Solid rectangle, clipped to the surface.
    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u16) {
        if w <= 0 || h <= 0 {
            return;
        }
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(i32::from(self.width));
        let y1 = (y + h).min(i32::from(self.height));
        for py in y0..y1 {
            for px in x0..x1 {
                let index = py as usize * usize::from(self.width) + px as usize;
                if let Some(slot) = self.buffer.get_mut(index) {
                    *slot = color;
                }
            }
        }
    }

    /// Filled ellipse inscribed in the `(x, y, w, h)` box.
    ///
    /// Row spans are derived from the ellipse equation with the centre at
    /// half-integer coordinates, so a 1×1 box paints exactly one pixel and
    /// even-sized boxes stay symmetric — the ball and asteroid sprites the
    /// titles draw through `vm_graphic_fill_ellipse*`.
    fn ellipse(&mut self, x: i32, y: i32, w: i32, h: i32, color: u16) {
        if w <= 0 || h <= 0 {
            return;
        }
        let (cx, cy) = (x as f32 + w as f32 / 2.0, y as f32 + h as f32 / 2.0);
        let (rx, ry) = (w as f32 / 2.0, h as f32 / 2.0);
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(i32::from(self.width));
        let y1 = (y + h).min(i32::from(self.height));
        for py in y0..y1 {
            let dy = (py as f32 + 0.5 - cy) / ry;
            let span = 1.0 - dy * dy;
            if span < 0.0 {
                continue;
            }
            let half = rx * span.sqrt();
            let left = (cx - half).round() as i32;
            let right = (cx + half).round() as i32;
            for px in left.max(x0)..right.min(x1) {
                let index = py as usize * usize::from(self.width) + px as usize;
                if let Some(slot) = self.buffer.get_mut(index) {
                    *slot = color;
                }
            }
        }
    }
}

/// Height of the embedded unifont glyph cell, in pixels.
const GLYPH_HEIGHT: u16 = 16;

/// Advance width of `ch` in the embedded font. Unifont is double-width for
/// CJK and single-width for ASCII, which gives the guest the metrics it
/// expects from `vm_graphic_get_character_width`.
fn glyph_advance(ch: char) -> u16 {
    unifont::get_glyph(ch)
        .or_else(|| unifont::get_glyph('?'))
        .map(|glyph| glyph.get_width() as u16)
        .unwrap_or(GLYPH_HEIGHT / 2)
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
struct TextClip {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// Visit every inked pixel of `text` laid out at `(x, y)` on a canvas of
/// `width` x `height`.
///
/// The layout lives here so that the same glyph placement serves both kinds of
/// canvas the firmware exposes: a layer the machine owns, and a guest buffer
/// the title holds a pointer to.
fn for_each_text_pixel(
    (width, height): (u16, u16),
    clip: Option<TextClip>,
    text: &str,
    x: i32,
    y: i32,
    mut put: impl FnMut(u16, u16),
) {
    let (width, height) = (i32::from(width), i32::from(height));
    let (left, top, right, bottom) = match clip {
        Some(clip) => (
            clip.left.max(0),
            clip.top.max(0),
            clip.right.min(width),
            clip.bottom.min(height),
        ),
        None => (0, 0, width, height),
    };
    let mut cx = x;
    for ch in text.chars() {
        // Control characters carry no ink. The bundled font draws the
        // Unicode "control picture" boxes for them, so a title that leaves
        // the line ending of its string table in place would get a `CRLF`
        // stamp in the middle of its menu.
        if ch.is_control() {
            continue;
        }
        let Some(glyph) = unifont::get_glyph(ch).or_else(|| unifont::get_glyph('?')) else {
            continue;
        };
        let gw = glyph.get_width() as i32;
        // A negative x is a string sliding in from the left edge; stop only
        // once the layout has left the canvas on the right.
        if cx >= right {
            break;
        }
        for row in 0..GLYPH_HEIGHT {
            for col in 0..gw {
                if glyph.get_pixel(col as usize, row as usize) {
                    let px = cx + col;
                    let py = y + i32::from(row);
                    if px >= left && py >= top && px < right && py < bottom {
                        put(px as u16, py as u16);
                    }
                }
            }
        }
        cx += gw;
    }
}

/// One queued guest event.
#[derive(Debug, Clone, Copy)]
pub enum GuestEvent {
    /// A system event (CREATE, PAINT, ...) with its parameter.
    Sys(u32, u32),
    /// A keyboard event: type (1 = up, 2 = down) and platform key code.
    Key(u32, i32),
    /// A pen event: type (1 = down, 2 = up, 3 = move) and screen position.
    Pen(u32, i32, i32),
    /// A timer callback: the timer handle and the callback address.
    Timer(u32, u32),
}

#[derive(serde::Serialize, serde::Deserialize)]
enum FileSelection {
    Browsing {
        callback: u32,
        files: Vec<String>,
        index: usize,
    },
    Returning(u32),
}

#[derive(serde::Serialize, serde::Deserialize)]
struct OfflineHttps {
    channel_callback: u32,
    pending_request: Option<u32>,
}

/// A guest timer registered through `vm_create_timer[_ex]`.
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
struct GuestTimer {
    /// Handle returned to the guest; stable for the timer's lifetime.
    id: u32,
    /// Period in milliseconds; clamped away from zero so a bogus period
    /// cannot make the timer fire more than once per frame.
    period: u32,
    /// Guest callback (`VM_TIMERPROC_T`), invoked with the handle.
    callback: u32,
    /// Milliseconds accumulated since the last fire.
    elapsed: u32,
}

/// Outcome of dispatching a guest call into the API bridge.
enum ApiDispatch {
    /// The bridge served the call; execution resumes at LR.
    Continue,
    /// The call needs host work; the machine halts with the reason.
    Halt(HaltReason),
}

/// Why execution stopped; surfaced through the frontends.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum HaltReason {
    /// An encoding the interpreter does not implement yet.
    Unimplemented {
        pc: u32,
        instruction: u32,
        reason: String,
    },
    /// The guest access fell outside the RAM image.
    Fault { addr: u32, kind: String },
    /// The guest asked to exit through `vm_exit_app`.
    Quit,
    /// The guest called a host API slot the bridge cannot serve yet.
    ApiNotImplemented {
        name: String,
        slot: u32,
        r0: u32,
        r1: u32,
    },
}

/// One loaded VRE/MRE application machine.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct VxpMachine {
    screen: Screen,
    keypad: Keypad,
    vfs: Vfs,
    package: PackageInfo,
    memory: Memory,
    cpu: Cpu,
    api: crate::api::ApiBridge,
    /// Open guest file handles: id -> path with a read/write cursor.
    handles: std::collections::BTreeMap<u32, OpenFile>,
    next_handle: u32,
    /// Registered system-event handler (guest code address), if any.
    sysevt_handler: Option<u32>,
    /// Registered keyboard-event handler (guest code address), if any.
    keyboard_handler: Option<u32>,
    /// Registered pen/touch handler (guest code address), if any.
    pen_handler: Option<u32>,
    /// Registered accelerometer/tilt notification handler, if any. No sensor
    /// samples are produced on this host, so the slot only records what the
    /// guest asked to be called.
    sensor_handler: Option<u32>,
    /// Number of daemon-service requests made by the guest.
    service_requests: u32,
    /// Guest timers, keyed by a stable handle.
    timers: Vec<GuestTimer>,
    /// Next timer handle. Handles are never reused so a stale `delete` on an
    /// old id cannot cancel an unrelated timer.
    next_timer_id: u32,
    /// Open `vm_find_first` enumerations: the matched entries and the
    /// cursor of the next one to hand out.
    find_sessions: Vec<(Vec<(String, u32)>, usize)>,
    /// Messages queued through `vm_post_msg`, delivered on the next frame.
    pending_msgs: Vec<(u32, u32)>,
    /// System volume reported by `vm_get_volume`, in 0..=100.
    volume: u32,
    /// Last MIDI handle handed out, so repeated plays stay distinguishable.
    next_midi_id: u32,
    /// Guest pointer registered through `vm_reg_res_provider`: the app's own
    /// `(resid, VMINT* len) -> VMUINT8*` resource getter.
    res_provider: u32,
    /// Bump-allocator cursor within the heap region.
    heap_cursor: u32,
    /// Blocks currently handed to the guest, as `(address, length)`.
    allocations: Vec<(u32, u32)>,
    /// Blocks the guest released, available for reuse. Without this the bump
    /// allocator never reclaims and a title that loads and releases a handful
    /// of full-screen canvases runs out of the 1 MiB of guest RAM.
    freed_blocks: Vec<(u32, u32)>,
    /// Global RGB565 drawing color set by `vm_graphic_setcolor` and used by
    /// the `*_ex` drawing calls that take no explicit color argument.
    global_color: u16,
    /// Current font height in pixels (`vm_graphic_set_font`).
    font_size: u16,
    /// Rotating slot index inside the API scratch block, so nested calls
    /// that each hand the guest a platform-owned string stay independent.
    api_string_slot: u32,
    /// Absolute address of the `vm_get_sym_entry` slot the image's import
    /// stubs read. VRE images relocate their own writable block at startup,
    /// which can clear the slot, so the machine re-asserts it every frame.
    resolver_slot_addr: Option<u32>,
    /// Debug aid: `VXP_BT=1` records the most recent call sites so a fault
    /// prints the chain that led to it. A bare fault address rarely says
    /// which of several callers passed the bad pointer.
    #[serde(skip)]
    call_trace: bool,
    #[serde(skip)]
    call_ring: Vec<(u32, u32)>,

    /// Graphics layers; layer 0 is the primary screen canvas.
    layers: Vec<Layer>,
    /// Layer 0 was materialized by a legacy draw or buffer query.
    implicit_primary: bool,
    /// An explicit flush has presented the framebuffer.
    has_presented: bool,
    /// Images decoded from guest streams, indexed by handle.
    images: Vec<ImageEntry>,
    /// Index of the layer that draw calls target.
    active_layer: usize,
    /// Whether the boot VM_MSG_CREATE has been dispatched.
    create_sent: bool,
    /// Whether the initial VM_MSG_PAINT has been dispatched.
    initial_paint_sent: bool,
    /// Whether the callback currently running is the VM_MSG_PAINT handler.
    paint_active: bool,
    /// Set when the paint handler presented its frame through
    /// `vm_graphic_flush_buffer`; the next frame then gets another
    /// VM_MSG_PAINT, which is how the VRE paint-loop titles animate.
    paint_requested: bool,
    /// Keys held at the end of the previous frame, for change detection.
    last_held: std::collections::BTreeSet<VxpKey>,
    /// Key transitions waiting for the current guest callback to finish.
    pending_keys: Vec<(u32, i32)>,
    /// Scripted key schedule: (frame, key) pairs injected as key events.
    press_schedule: Vec<(u32, VxpKey)>,
    /// Pen transitions waiting for the current guest callback to finish.
    pending_pen: Vec<(u32, i32, i32)>,
    /// Scripted taps: (frame, x, y) injected as a pen down/up pair.
    tap_schedule: Vec<(u32, i32, i32)>,
    /// Where the pen tip is while it is down, for transition filtering.
    pen_pos: Option<(i32, i32)>,
    frames: u64,
    /// Multiply-with-addend state behind `srand`/`rand`.
    rand_state: u32,
    /// Instructions retired since reset. `vm_get_tick_count` derives its
    /// value from this so that a busy-wait loop sees time advance while it
    /// spins, like the reference firmware's millisecond counter does.
    instructions: u64,
    halt: Option<HaltReason>,
    /// Guest metadata captured at load, for frontend display.
    pub boot_info: BootInfo,
    file_selection: Option<FileSelection>,
    offline_https: Option<OfflineHttps>,
    /// Guest text bounds set independently of the graphics primitive clip.
    text_clip: Option<TextClip>,
}

/// A graphics layer: position, size, and an RGB565 pixel buffer.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Layer {
    pub x: i16,
    pub y: i16,
    pub w: u16,
    pub h: u16,
    pub buffer: Vec<u16>,
    pub transparent_color: u32,
    /// Guest RAM address of this layer's RGB565 canvas, allocated at
    /// create_layer time so `vm_graphic_get_layer_buffer` can hand it back.
    pub guest_buf: u32,
    /// Whether the guest actually requested the canvas via
    /// `vm_graphic_get_layer_buffer`; only then is it synced back on frame
    /// composition. Titles that use `flush_layer` keep the host-side buffer.
    pub guest_buf_used: bool,
    /// Layer opacity in 0..=255, set by `vm_graphic_set_layer_opacity`.
    /// Compositing scales each channel by this factor.
    pub alpha: u8,
}

/// A decoded guest image, addressable by the canvas pointer the firmware
/// hands back from `vm_graphic_load_image`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ImageEntry {
    /// Guest address of the canvas block: the value `vm_graphic_load_image`
    /// returns and `vm_graphic_get_canvas_buffer` echoes back. Pixels start
    /// at `canvas + VM_CANVAS_DATA_OFFSET`, matching the firmware layout.
    pub canvas: u32,
    /// Guest address of the `struct frame_prop` describing frame 0, which is
    /// what `vm_graphic_get_img_property` returns.
    pub prop: u32,
    pub width: u16,
    pub height: u16,
    /// RGB565 pixels in row-major order.
    pub pixels: Vec<u16>,
    /// Colour key blitted pixels compare against, settable through
    /// `vm_graphic_canvas_set_trans_color`.
    pub transparent: u16,
    /// Whether this canvas is the decoded image (pixels live on the host) or
    /// a drawing surface the guest fills itself.
    pub decoded: bool,
}

/// An open guest file: path plus the shared read/write cursor.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct OpenFile {
    pub path: String,
    pub pos: u32,
}

/// Load-time facts the frontends can show.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct BootInfo {
    pub entry: u32,
    pub data_base: u32,
    pub heap_base: u32,
    pub stack_top: u32,
    pub ram_size: u32,
}

/// VRE 1.x memory model: writable data is linked at address 0 and addressed
/// through the static base register, so the platform relocates it after the
/// executable image and publishes the symbol resolver in its reserved slot.
struct VreLayout {
    text_end: u32,
    rw_size: u32,
    resolver_slot: Option<u32>,
}

impl VxpMachine {
    fn exec_filename(package: &PackageInfo) -> String {
        let name = package
            .app_name
            .as_deref()
            .filter(|name| !name.is_empty())
            .unwrap_or("app");
        let extension = if package.kind == PackageKind::LegacyAxf {
            "axf"
        } else {
            "vxp"
        };
        if name
            .rsplit_once('.')
            .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case(extension))
        {
            format!("c:\\{name}")
        } else {
            format!("c:\\{name}.{extension}")
        }
    }

    /// Build a machine around a parsed package.
    ///
    /// Maps the ELF image at its virtual addresses above [`RAM_BASE`]
    /// (BSS tails are already zero in the backing buffer) and sets up the
    /// MRE boot protocol: R9 = data base, R0 = the `vm_get_sym_entry`
    /// API slot, LR = the firmware idle marker, and the five-word boot
    /// argument block at `data_base - 0x80` (`SP`, symbol-entry slot,
    /// heap base, heap limit, stack size).
    pub fn new(package: PackageInfo) -> Result<Self, VxpError> {
        Self::with_screen(package, crate::display::ScreenSize::default())
    }

    /// Build a machine with an explicit panel size.
    ///
    /// The panel is a device property, not part of the package, so the
    /// frontend picks it (see [`crate::display::ScreenSize`]).
    pub fn with_screen(
        package: PackageInfo,
        screen_size: crate::display::ScreenSize,
    ) -> Result<Self, VxpError> {
        let ram_size = package
            .tags
            .as_ref()
            .and_then(|t| t.ram_kb())
            .map(|kb| kb.max(MIN_RAM_KB) * 1024)
            .unwrap_or(MIN_RAM_KB * 1024);
        let mut memory = Memory::new(ram_size as usize + 2 * STACK_SCRATCH as usize);

        // Two image layouts:
        // - Compressed (Gameloft toolchain): the payload is already the
        //   flat firmware image (RO at 0, RW right after, BSS zero tail)
        //   and the entry sits at image offset 0.
        // - ELF-based (regular / ELF / .axf): map each PT_LOAD segment at
        //   its virtual address and enter through the ELF entry.
        let mut vre: Option<VreLayout> = None;
        // Initialised part of the VRE RW block: (offset inside the block,
        // bytes), copied to the relocated base once the layout is known.
        let mut rw_image: Vec<(u32, Vec<u8>)> = Vec::new();
        let (entry_rel, image_end) = if package.kind == PackageKind::CompressedVxp {
            memory
                .write_bytes(RAM_BASE, &package.payload)
                .map_err(VxpError::from)?;
            let entry = package.entry_offset.ok_or(VxpError::NotImplemented(
                "compressed image without an entry",
            ))?;
            // A flat image keeps the same shape as the ELF layouts: read-only
            // code at the image base, then the writable block. Its writable
            // block is addressed through R9 exactly like a VRE 1.x image, so
            // it is described the same way — with the initialised part moved
            // to the static base once that is known, and the link-address
            // copy left behind as padding.
            if let Some(flat) = package.flat {
                let ro_end = flat.ro_size as usize;
                let rw_end = ro_end.saturating_add(flat.rw_size as usize);
                if let Some(rw_bytes) = package.payload.get(ro_end..rw_end) {
                    rw_image.push((0, rw_bytes.to_vec()));
                }
                vre = Some(VreLayout {
                    text_end: flat.ro_size,
                    rw_size: flat.rw_size.saturating_add(flat.bss_size),
                    resolver_slot: crate::loader::find_flat_resolver_slot(&package.payload),
                });
            }
            (entry, package.payload.len() as u32)
        } else {
            let elf = ElfImage::parse(&package.payload)?;
            let mut image_end = 0;
            for segment in &elf.segments {
                let data = segment.data(&package.payload)?;
                let addr = RAM_BASE.saturating_add(segment.vaddr);
                let size = segment.mem_size.max(segment.file_size);
                if size as usize > memory.bytes_available(addr) {
                    return Err(VxpError::MemoryFault {
                        addr,
                        size: size as usize,
                        kind: "ELF segment outside RAM",
                    });
                }
                memory.write_bytes(addr, data)?;
                image_end = image_end.max(segment.vaddr + size);
            }
            apply_dynamic_relocations(&elf, &mut memory, image_end)?;
            // VRE 1.x links its writable data at address 0 and reaches it
            // through the static base register. The image top is therefore
            // the RW base, and the RW block sits inside the load segment's
            // zero-filled tail.
            if let (Some(text_end), Some(rw_size)) = (elf.text_end, elf.rw_size) {
                vre = Some(VreLayout {
                    text_end,
                    rw_size,
                    resolver_slot: elf.resolver_slot,
                });
                // The initialised part of that block is still at its link
                // address (inside the load segment, past the code), so it
                // has to be relocated to the RW base once that is known.
                for section in &elf.sections {
                    if section.kind == crate::loader::SHT_PROGBITS
                        && section.is_writable()
                        && section.is_alloc()
                        && section.addr < text_end
                        && section.size > 0
                    {
                        let start = section.offset as usize;
                        let end = start.saturating_add(section.size as usize);
                        if let Some(bytes) = package.payload.get(start..end) {
                            rw_image.push((section.addr, bytes.to_vec()));
                        }
                    }
                }
            }
            (elf.entry, image_end)
        };

        // Bit 0 of the ELF entry selects Thumb state; `Cpu::new` decodes it.
        let entry = RAM_BASE + entry_rel;
        let mut cpu = Cpu::new(entry);

        let vre = vre;
        // The initialised head of the RW block is *not* moved by the loader
        // alone: the image carries a start-up copy stub whose source is an
        // absolute address in the loaded image, and the packer places that
        // source immediately after the code. Leaving the boot block on top of
        // it fed the stub the boot words instead of the data image, which is
        // how the SoYou titles ended up with a screen header of
        // `[0, 0xF0000000, heap_base]`. Reserve the head and put the boot
        // block above it instead.
        let rw_head_end = rw_image
            .iter()
            .map(|(offset, bytes)| offset + bytes.len() as u32)
            .max()
            .unwrap_or(0);
        let data_base = match &vre {
            Some(layout) => {
                let boot = layout.text_end + rw_head_end;
                RAM_BASE + ((boot + 3) & !3) + VRE_BOOT_BLOCK_SIZE
            }
            None => RAM_BASE + ((image_end + 3) & !3) + VRE_BOOT_BLOCK_SIZE,
        };
        let heap_base = match &vre {
            Some(layout) => data_base + layout.rw_size,
            None => data_base,
        };
        // The whole area between the writable image and the platform scratch
        // block is heap; publishing only a fixed 256 KiB slice made titles
        // that size their decode buffer from the reported limit fail with a
        // short allocation while most of RAM sat unused. The value reported
        // here is the same ceiling the allocator enforces.
        let stack_top = RAM_BASE + ram_size + STACK_SCRATCH;
        let scratch_base = stack_top.saturating_sub(STACK_SIZE + API_SCRATCH_SIZE);
        let heap_limit = scratch_base.max(heap_base);
        cpu.regs[9] = data_base;
        cpu.regs[0] = API_BASE; // vm_get_sym_entry slot
        cpu.regs[1] = 0;
        cpu.regs[2] = 0;
        cpu.regs[13] = stack_top;
        cpu.regs[14] = IDLE_ADDR;

        let mut resolver_slot_addr = None;
        if let Some(layout) = &vre {
            // Relocate the initialised head of the RW block to the static
            // base the image addresses through R9.
            for (offset, bytes) in &rw_image {
                memory
                    .write_bytes(data_base + offset, bytes)
                    .map_err(VxpError::from)?;
            }
            // Publish the symbol resolver where the image's import stubs
            // look for it. The image relocates its own writable block during
            // start-up, so this is re-asserted every frame from
            // `run_frame`; `resolver_slot_addr` carries the location.
            if let Some(slot) = layout.resolver_slot {
                resolver_slot_addr = Some(data_base + slot);
                // The linker reserves this word for the firmware, so it is
                // platform-owned: the image's start-up relocation and any
                // BSS clear leave it alone on real hardware.
                memory.protect_word(data_base + slot, API_BASE);
            }
        }
        // Boot argument block five words below the data segment:
        // [SP, vm_get_sym_entry, heap_base, heap_limit, stack_size].
        let args_base = data_base - VRE_BOOT_BLOCK_SIZE;
        for (i, value) in [stack_top, API_BASE, heap_base, heap_limit, STACK_SIZE]
            .into_iter()
            .enumerate()
        {
            memory.write32(args_base + 4 * i as u32, value)?;
        }
        // The firmware enters the image as a function call, so control that
        // returns out of the entry point has somewhere to go: fill the words
        // just above the initial SP with the idle marker. Entries pop a
        // varying number of registers before reaching PC, hence the small
        // run of identical words.
        for index in 0..4u32 {
            memory.write32(stack_top + 4 * index, IDLE_ADDR)?;
        }

        let boot_info = BootInfo {
            entry,
            data_base,
            heap_base,
            stack_top,
            ram_size,
        };
        let heap_cursor = heap_base;

        // VRE 1.x titles treat the package as a file: they open the
        // application name and read the embedded resource directory through
        // it. Publishing the package image under that name is what makes
        // `vm_file_open`, `vm_file_read` and the resource offset queries see
        // the same bytes the firmware hands out.
        //
        // The same file is also reachable as `<name>.vxp` and `<name>.res`:
        // on a handset the executable and its resource archive are one file
        // that the platform publishes under both names, and titles derive the
        // resource path from `vm_get_exec_filename` by swapping the
        // extension.
        let mut vfs = Vfs::new();
        let exe = Self::exec_filename(&package);
        let name = package.app_name.as_deref().filter(|name| !name.is_empty());
        let (stem, _) = exe.rsplit_once('.').expect("executable suffix");
        let aliases = [exe.clone(), format!("{stem}.res")];
        vfs.write_with_aliases(
            name.unwrap_or(&exe),
            &aliases,
            package.resource_bytes().to_vec(),
        );

        Ok(Self {
            screen: Screen::new(screen_size.width, screen_size.height),
            keypad: Keypad::default(),
            vfs,
            package,
            memory,
            cpu,
            api: crate::api::ApiBridge::new(),
            heap_cursor,
            allocations: Vec::new(),
            freed_blocks: Vec::new(),
            global_color: 0,
            font_size: 12,
            api_string_slot: 0,
            resolver_slot_addr,
            call_trace: std::env::var("VXP_BT").is_ok_and(|v| v != "0"),
            call_ring: Vec::new(),
            layers: Vec::new(),
            implicit_primary: false,
            has_presented: false,
            images: Vec::new(),
            active_layer: 0,
            timers: Vec::new(),
            next_timer_id: 1,
            find_sessions: Vec::new(),
            pending_msgs: Vec::new(),
            volume: 80,
            next_midi_id: 0,
            res_provider: 0,
            handles: Default::default(),
            // Handles start at 1: the guest treats a zero handle as the
            // failure marker (CMP R0,#0 after vm_file_open drives the
            // error screen).
            next_handle: 1,
            sysevt_handler: None,
            keyboard_handler: None,
            pen_handler: None,
            sensor_handler: None,
            service_requests: 0,
            create_sent: false,
            initial_paint_sent: false,
            paint_active: false,
            paint_requested: false,
            last_held: Default::default(),
            pending_keys: Vec::new(),
            press_schedule: Vec::new(),
            pending_pen: Vec::new(),
            tap_schedule: Vec::new(),
            pen_pos: None,
            frames: 0,
            rand_state: 1,
            instructions: 0,
            halt: None,
            boot_info,
            file_selection: None,
            offline_https: None,
            text_clip: None,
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

    /// Interpreter CPU state, for traces and tests.
    pub fn cpu(&self) -> &Cpu {
        &self.cpu
    }

    /// Read one guest byte (diagnostic helper for the frontend).
    pub fn cpu_regs_read8(&self, addr: u32) -> u8 {
        self.memory.read8(addr).unwrap_or(0)
    }

    /// Frames advanced since boot.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Why execution stopped, if it has.
    pub fn halt(&self) -> Option<&HaltReason> {
        self.halt.as_ref()
    }

    /// Advance the guest by one frame worth of instructions.
    ///
    /// Stops early on unimplemented encodings, memory faults, or host API
    /// calls; the halt reason stays available via [`VxpMachine::halt`]
    /// and every following frame is a no-op.
    pub fn run_frame(&mut self) {
        if self.halt.is_some() {
            self.frames += 1;
            return;
        }
        // Re-assert the symbol resolver slot. A VRE image relocates its own
        // writable block during start-up, which can clear the slot the
        // import stubs read; the platform owns that word, so it is restored
        // before the guest gets to run again.
        if let Some(addr) = self.resolver_slot_addr {
            let _ = self.memory.write32(addr, crate::memory::API_BASE);
        }
        // Deliver boot events before the first input, then run each callback
        // to the idle marker before dispatching the next event.
        let now_held: std::collections::BTreeSet<VxpKey> =
            self.keypad.held_keys().into_iter().collect();

        let mut queue: std::collections::VecDeque<GuestEvent> = Default::default();
        if self.sysevt_handler.is_some() {
            if !self.create_sent {
                queue.push_back(GuestEvent::Sys(vm_msg::CREATE, 0));
            }
            // A paint-driven guest needs another callback after it flushes.
            // A timer-driven guest schedules its own redraws and may
            // initialize game state inside the first paint.
            let repaint = self.cpu.pc() == IDLE_ADDR && self.paint_requested;
            if !self.initial_paint_sent || (repaint && self.timers.is_empty()) {
                queue.push_back(GuestEvent::Sys(vm_msg::PAINT, 0));
            }
            if repaint {
                self.paint_requested = false;
            }
        }
        queue.extend(
            self.pending_keys
                .drain(..)
                .map(|(event, key)| GuestEvent::Key(event, key)),
        );

        // Scripted presses scheduled for this frame: down + up pair.
        let frame_no = self.frames as u32;
        for (frame, key) in &self.press_schedule {
            if *frame == frame_no {
                queue.push_back(GuestEvent::Key(key_evt::DOWN, key.code()));
                queue.push_back(GuestEvent::Key(key_evt::UP, key.code()));
            }
        }
        queue.extend(
            self.pending_pen
                .drain(..)
                .map(|(evt, x, y)| GuestEvent::Pen(evt, x, y)),
        );
        for (frame, x, y) in &self.tap_schedule {
            if *frame == frame_no {
                queue.push_back(GuestEvent::Pen(pen_evt::DOWN, *x, *y));
                queue.push_back(GuestEvent::Pen(pen_evt::UP, *x, *y));
            }
        }

        // Keyboard change detection against the previous frame.
        if self.keyboard_handler.is_some() || self.file_selection.is_some() {
            for released in self.last_held.difference(&now_held) {
                queue.push_back(GuestEvent::Key(key_evt::UP, released.code()));
            }
            for pressed in now_held.difference(&self.last_held) {
                queue.push_back(GuestEvent::Key(key_evt::DOWN, pressed.code()));
            }
        }
        self.last_held = now_held;

        // Messages the guest posted to itself through `vm_post_msg`.
        for (msg, wparam) in self.pending_msgs.drain(..) {
            queue.push_back(GuestEvent::Sys(msg, wparam));
        }

        // Fire guest timers whose period has elapsed (33 ms per frame).
        let mut timer_events = Vec::new();
        for timer in &mut self.timers {
            timer.elapsed = timer.elapsed.saturating_add(33);
            if timer.elapsed >= timer.period {
                timer.elapsed = 0;
                timer_events.push((timer.id, timer.callback));
            }
        }
        for (id, callback) in timer_events {
            queue.push_back(GuestEvent::Timer(id, callback));
        }

        if !self.has_presented {
            self.flush_guest_canvases(None);
        }

        // Run the frame. An event is only handed over once the guest is
        // parked at the idle marker: dispatching from inside the step loop
        // would restart the handler mid-flight, and its prologue would then
        // push the same frame it already pushed on every restart.
        let mut budget = INSTRUCTIONS_PER_FRAME;
        while budget > 0 {
            if self.cpu.pc() == IDLE_ADDR {
                // Whatever callback was running has returned to the marker.
                self.paint_active = false;
                if let Some(FileSelection::Returning(ptr)) = self.file_selection {
                    self.file_selection = None;
                    self.guest_free(ptr);
                }
                if self.file_selection.is_none() {
                    if let Some((callback, request)) =
                        self.offline_https.as_mut().and_then(|https| {
                            https
                                .pending_request
                                .take()
                                .map(|id| (https.channel_callback, id))
                        })
                    {
                        self.cpu.regs[0] = request;
                        self.cpu.regs[1] = 0;
                        self.cpu.regs[2] = u32::MAX;
                        self.cpu.regs[14] = IDLE_ADDR;
                        self.cpu.set_pc(callback);
                        budget -= 1;
                        continue;
                    }
                }
                let Some(event) = queue.pop_front() else {
                    // Idle with nothing left to deliver: the guest is
                    // waiting for the next frame.
                    if self.call_trace && self.frames == 0 {
                        // A title that parks on the first frame without
                        // having asked for anything did not get far; the
                        // call sites show where its start-up stopped.
                        self.report_call_chain(self.cpu.pc());
                    }
                    break;
                };
                budget = budget.saturating_sub(1);
                if matches!(self.file_selection, Some(FileSelection::Browsing { .. })) {
                    self.select_file(event);
                    continue;
                }
                match event {
                    GuestEvent::Sys(msg, param) => {
                        let Some(handler) = self.sysevt_handler else {
                            continue;
                        };
                        self.create_sent |= msg == vm_msg::CREATE;
                        self.initial_paint_sent |= msg == vm_msg::PAINT;
                        self.paint_active = msg == vm_msg::PAINT;
                        self.cpu.regs[0] = msg;
                        self.cpu.regs[1] = param;
                        self.cpu.set_pc(handler);
                        self.cpu.regs[14] = IDLE_ADDR;
                    }
                    GuestEvent::Key(evt, code) => {
                        let Some(handler) = self.keyboard_handler else {
                            continue;
                        };
                        self.cpu.regs[0] = evt;
                        self.cpu.regs[1] = code as u32;
                        self.cpu.set_pc(handler);
                        self.cpu.regs[14] = IDLE_ADDR;
                    }
                    // vm_pen_handler_t is (event, x, y); a touch title does
                    // everything from this callback, which is why the pen is
                    // the only input a large part of the corpus reacts to.
                    GuestEvent::Pen(evt, x, y) => {
                        let Some(handler) = self.pen_handler else {
                            continue;
                        };
                        self.cpu.regs[0] = evt;
                        self.cpu.regs[1] = x as u32;
                        self.cpu.regs[2] = y as u32;
                        self.cpu.set_pc(handler);
                        self.cpu.regs[14] = IDLE_ADDR;
                    }
                    // A timer callback is a plain function taking the
                    // handle, not a system event: it must not receive
                    // VM_MSG_* in R0.
                    GuestEvent::Timer(id, callback) => {
                        self.cpu.regs[0] = id;
                        self.cpu.regs[1] = 0;
                        self.cpu.set_pc(callback);
                        self.cpu.regs[14] = IDLE_ADDR;
                    }
                }
                continue;
            }

            if self.memory.watching() {
                self.memory.pc_hint = self.cpu.pc();
            }
            let tracing_calls = self.call_trace;
            let (call_pc, call_lr) = if tracing_calls {
                (self.cpu.pc(), self.cpu.regs[14])
            } else {
                (0, 0)
            };
            match self.cpu.step(&mut self.memory) {
                StepOutcome::Ran => {
                    // The budget bounds executed instructions: a guest that
                    // never returns to the idle marker would otherwise spin
                    // inside a single frame forever.
                    budget = budget.saturating_sub(1);
                    self.instructions = self.instructions.saturating_add(1);
                    if tracing_calls {
                        // `bl`/`blx` set LR to the instruction after the call,
                        // so a LR that now points just past this PC marks a
                        // real call. Loading LR from memory (`ldm .., {lr}`)
                        // and `mov lr, rN` leave some other value behind and
                        // are ignored.
                        let return_addr = self.cpu.regs[14] & !1;
                        let called = self.cpu.regs[14] != call_lr
                            && (return_addr == call_pc.wrapping_add(4)
                                || return_addr == call_pc.wrapping_add(2));
                        if called {
                            if self.call_ring.len() >= CALL_RING_DEPTH {
                                self.call_ring.remove(0);
                            }
                            self.call_ring.push((call_pc, self.cpu.pc() & !1));
                        }
                    }
                    if tracing_calls && self.memory.take_watch_flag() {
                        self.report_call_chain(self.memory.pc_hint);
                    }
                }
                StepOutcome::Idle => {}
                StepOutcome::Unimplemented {
                    pc,
                    instruction,
                    reason,
                } => {
                    warn!("halt at {pc:#010x}: {reason} (instruction {instruction:#010x})");
                    self.report_call_chain(pc);
                    self.halt = Some(HaltReason::Unimplemented {
                        pc,
                        instruction,
                        reason: reason.to_owned(),
                    });
                    break;
                }
                StepOutcome::Fault(fault) => {
                    warn!("halt: {fault}");
                    self.report_call_chain(fault.addr);
                    // Register snapshot: a NULL-pointer fault is almost
                    // always a guest register that never received its
                    // boot-time value, so the state at the fault is the
                    // only way to tell which convention went wrong.
                    let slot = self
                        .resolver_slot_addr
                        .map(|a| self.memory.read32(a).unwrap_or(0xDEAD_BEEF))
                        .unwrap_or(0);
                    debug!(
                        "fault regs: pc={:#010x} r0={:#010x} r1={:#010x} r2={:#010x} r3={:#010x} \
                         r4={:#010x} r5={:#010x} r6={:#010x} r7={:#010x} r8={:#010x} r9={:#010x} \
                         r10={:#010x} r11={:#010x} r12={:#010x} sp={:#010x} lr={:#010x} \
                         resolver={slot:#010x}",
                        self.cpu.pc(),
                        self.cpu.regs[0],
                        self.cpu.regs[1],
                        self.cpu.regs[2],
                        self.cpu.regs[3],
                        self.cpu.regs[4],
                        self.cpu.regs[5],
                        self.cpu.regs[6],
                        self.cpu.regs[7],
                        self.cpu.regs[8],
                        self.cpu.regs[9],
                        self.cpu.regs[10],
                        self.cpu.regs[11],
                        self.cpu.regs[12],
                        self.cpu.regs[13],
                        self.cpu.regs[14]
                    );
                    self.halt = Some(HaltReason::Fault {
                        addr: fault.addr,
                        kind: fault.kind.to_owned(),
                    });
                    break;
                }
                StepOutcome::Api(call) => match self.dispatch_api(call) {
                    ApiDispatch::Continue => {}
                    ApiDispatch::Halt(reason) => {
                        self.halt = Some(reason);
                        break;
                    }
                },
            }
        }

        // A title that never parks at the idle marker burns the whole budget
        // every frame and still makes no visible progress; naming the PC it
        // stopped on is the quickest way to tell a slow loader from a
        // spin-wait on an event that will never arrive.
        if budget == 0 && self.cpu.pc() != IDLE_ADDR {
            debug!(
                "frame {} exhausted its budget at pc={:#010x} lr={:#010x}",
                self.frames,
                self.cpu.pc(),
                self.cpu.regs[14]
            );
        }
        for event in queue {
            match event {
                GuestEvent::Key(event, key) => self.pending_keys.push((event, key)),
                GuestEvent::Pen(event, x, y) => self.pending_pen.push((event, x, y)),
                _ => {}
            }
        }
        self.draw_file_selector();
        self.frames += 1;
    }

    fn select_file(&mut self, event: GuestEvent) {
        let rows = usize::from(self.screen.height().saturating_sub(56) / 20).max(1);
        let Some(FileSelection::Browsing {
            callback,
            files,
            index,
        }) = &mut self.file_selection
        else {
            return;
        };
        let selected = match event {
            GuestEvent::Key(key_evt::DOWN, code) if code == VxpKey::Up.code() => {
                *index = index.saturating_sub(1);
                return;
            }
            GuestEvent::Key(key_evt::DOWN, code) if code == VxpKey::Down.code() => {
                *index = (*index + 1).min(files.len().saturating_sub(1));
                return;
            }
            GuestEvent::Key(key_evt::DOWN, code) if code == VxpKey::Rsk.code() => None,
            GuestEvent::Key(key_evt::DOWN, code)
                if code == VxpKey::Ok.code() || code == VxpKey::Lsk.code() =>
            {
                let Some(path) = files.get(*index) else {
                    return;
                };
                Some(path)
            }
            GuestEvent::Pen(pen_evt::UP, _, y) if y >= 30 => {
                let row = (y - 30) as usize / 20;
                let Some(path) = files
                    .get((*index / rows) * rows + row)
                    .filter(|_| row < rows)
                else {
                    return;
                };
                Some(path)
            }
            _ => return,
        };
        let callback = *callback;
        let selected = selected.cloned();
        self.flush_guest_canvases(None);
        let (ptr, len) = selected.map_or((0, 0), |path| {
            let path = format!("e:\\{}", path.replace('/', "\\"));
            let units = path.encode_utf16().chain([0]);
            let bytes: Vec<u8> = units.flat_map(u16::to_le_bytes).collect();
            let ptr = self.publish_block(0, &bytes).unwrap_or(0);
            let len = if ptr != 0 {
                (bytes.len() / 2 - 1) as u32
            } else {
                0
            };
            (ptr, len)
        });
        self.file_selection = Some(FileSelection::Returning(ptr));
        self.cpu.regs[0] = ptr;
        self.cpu.regs[1] = len;
        self.cpu.regs[14] = IDLE_ADDR;
        self.cpu.set_pc(callback);
    }

    fn draw_file_selector(&mut self) {
        let Some(FileSelection::Browsing { files, index, .. }) = &self.file_selection else {
            return;
        };
        let height = self.screen.height();
        let rows = usize::from(height.saturating_sub(56) / 20).max(1);
        let first = (index / rows) * rows;
        self.screen.fill(0x18c5);
        self.screen.draw_text("Select a file", 8, 6, 0xffff);
        if files.is_empty() {
            self.screen
                .draw_text("No files in guest storage", 8, 30, 0xffff);
        }
        for (row, path) in files.iter().skip(first).take(rows).enumerate() {
            let y = 30 + row as u16 * 20;
            if first + row == *index {
                self.screen.draw_text(">", 8, y, 0xffe0);
            }
            self.screen.draw_text(path, 24, y, 0xffff);
        }
        self.screen.draw_text(
            "OK Open    RSK Cancel",
            8,
            height.saturating_sub(20),
            0xffff,
        );
    }

    /// Print the recorded call sites, newest last, when `VXP_BT` is on.
    ///
    /// The last entry is the call that produced the faulting PC, so reading
    /// the list bottom-up reconstructs the decision that went wrong.
    fn report_call_chain(&self, pc: u32) {
        debug!(
            "call chain enabled={} depth={}",
            self.call_trace,
            self.call_ring.len()
        );
        if !self.call_trace || self.call_ring.is_empty() {
            return;
        }
        warn!("call chain into {pc:#010x} (oldest first):");
        for (depth, (site, target)) in self.call_ring.iter().enumerate() {
            warn!("  #{depth:02} {site:#010x} -> {target:#010x}");
        }
    }

    /// Word pushed at `index` above the current stack pointer (5th+ call
    /// arguments live there under the AAPCS).
    fn stack_word(&self, index: u32) -> Option<u32> {
        self.memory
            .read32(self.cpu.regs[13].wrapping_add(index * 4))
            .ok()
    }

    /// Enable guest file persistence: files under `dir` load into the VFS
    /// now and every guest write lands on disk immediately, so save data
    /// survives across runs.
    pub fn set_persist_dir(&mut self, dir: impl Into<std::path::PathBuf>) {
        let dir = dir.into();
        log::debug!("PERSIST: set root {:?}", dir);
        self.vfs.load_persisted(&dir);
        log::debug!("PERSIST: vfs files after load = {}", self.vfs.debug_count());
    }

    /// Low bound of the stack region (stack grows down from the top of RAM).
    fn stack_base(&self) -> u32 {
        self.boot_info.stack_top.saturating_sub(STACK_SIZE)
    }

    /// Millisecond counter the guest reads through `vm_get_tick_count`.
    ///
    /// A large part of the corpus implements its delays and animation pacing
    /// as `while (vm_get_tick_count() - t0 < n) ;`. When the counter only
    /// moved once per host frame those loops never terminated: the guest
    /// burned the whole per-frame instruction budget polling, so nothing was
    /// ever drawn. Deriving the value from retired instructions makes the
    /// counter advance while the guest spins, and the frame term keeps it
    /// moving when the guest is idle.
    ///
    /// One frame is worth [`INSTRUCTIONS_PER_FRAME`] instructions or
    /// 33 milliseconds; the two scales are tied together by
    /// [`INSTRUCTIONS_PER_TICK`] so both terms advance at the same rate when
    /// the guest uses its whole budget.
    fn guest_ticks(&mut self) -> u32 {
        let from_instructions = self.instructions / INSTRUCTIONS_PER_TICK;
        let from_frames = self.frames * 33;
        from_instructions.max(from_frames) as u32
    }

    fn sync_layer_pixels(memory: &Memory, layer: &mut Layer) {
        if layer.guest_buf_used && layer.guest_buf != 0 {
            let mut bytes = vec![0; layer.buffer.len() * 2];
            memory.read_bytes(layer.guest_buf, &mut bytes);
            for (slot, chunk) in layer.buffer.iter_mut().zip(bytes.as_chunks::<2>().0) {
                *slot = u16::from_le_bytes(*chunk);
            }
        }
    }

    /// Read back every guest-owned canvas and compose the layers onto the
    /// screen framebuffer.
    ///
    /// MRE titles draw through raw pointers obtained from
    /// `vm_graphic_get_buffer`/`vm_graphic_get_layer_buffer`, so their pixels
    /// only exist in guest RAM until they are read back here. An implicit
    /// flush composes every layer in creation order.
    fn flush_guest_canvases(&mut self, handles: Option<&[usize]>) {
        for layer in &mut self.layers {
            Self::sync_layer_pixels(&self.memory, layer);
        }
        if log::log_enabled!(log::Level::Debug) {
            for (index, layer) in self.layers.iter().enumerate() {
                let inked = layer.buffer.iter().filter(|pixel| **pixel != 0).count();
                log::debug!(
                    "layer{index}: buf={:#x} used={} {}x{}@{},{} inked={} key={:#x} alpha={}",
                    layer.guest_buf,
                    layer.guest_buf_used,
                    layer.w,
                    layer.h,
                    layer.x,
                    layer.y,
                    inked,
                    layer.transparent_color,
                    layer.alpha
                );
            }
        }
        let width = usize::from(self.screen.width());
        let height = usize::from(self.screen.height());
        let mut composed = vec![0u16; width * height];
        let implicit: Vec<usize> = (0..self.layers.len()).collect();
        let selected = handles.unwrap_or(&implicit);
        for (index, layer) in selected
            .iter()
            .filter_map(|&handle| self.layers.get(handle))
            .enumerate()
        {
            // `transparent_color` above the RGB565 range means the title never
            // named a key. Those layers are overlays whose untouched pixels
            // stay zero, so zero is treated as transparent for them; a layer
            // that did name a key keeps the whole colour range.
            let named_key = layer.transparent_color <= u32::from(u16::MAX);
            let key = if named_key {
                layer.transparent_color as u16
            } else {
                0
            };
            let scale = u32::from(layer.alpha);
            for row in 0..usize::from(layer.h) {
                let py = i32::from(layer.y) + row as i32;
                if py < 0 || py >= height as i32 {
                    continue;
                }
                for col in 0..usize::from(layer.w) {
                    let px = i32::from(layer.x) + col as i32;
                    if px < 0 || px >= width as i32 {
                        continue;
                    }
                    let mut value = layer.buffer[row * usize::from(layer.w) + col];
                    // The bottom layer paints its transparent key as-is;
                    // every layer above it is keyed out where it is
                    // transparent.
                    if index > 0 && (value == key && named_key || value == 0 && !named_key) {
                        continue;
                    }
                    if scale != 0xFF {
                        // Unblended alpha reads as a fade towards black over
                        // the cleared framebuffer.
                        let r = (u32::from(value >> 11) & 0x1F) * scale / 255;
                        let g = (u32::from(value >> 5) & 0x3F) * scale / 255;
                        let b = (u32::from(value) & 0x1F) * scale / 255;
                        value = ((r as u16) << 11) | ((g as u16) << 5) | b as u16;
                    }
                    composed[py as usize * width + px as usize] = value;
                }
            }
        }
        if std::env::var_os("VXP_DUMP_LAYERS").is_some() {
            let summary: Vec<String> =
                self.layers
                    .iter()
                    .enumerate()
                    .map(|(index, layer)| {
                        let live = layer.buffer.iter().filter(|&&p| p != 0).count();
                        format!(
                        "#{index} {}x{} at {},{} guest={:#x}/{} nonzero={live} key={:#x} alpha={}",
                        layer.w, layer.h, layer.x, layer.y, layer.guest_buf, layer.guest_buf_used,
                        layer.transparent_color, layer.alpha
                    )
                    })
                    .collect();
            eprintln!("layers: {}", summary.join(" | "));
            eprintln!(
                "composed: nonzero={} colors={}",
                composed.iter().filter(|&&p| p != 0).count(),
                composed
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
            );
        }
        if !self.layers.is_empty() {
            self.screen.blit(&composed);
        }
    }

    /// Base of the fixed scratch block reserved for API return strings.
    ///
    /// Several `vm_` calls hand the guest a pointer to a string the platform
    /// owns (UCS-2 conversions, file-name queries). Those pointers must stay
    /// valid across calls, so they come from a block carved out below the
    /// stack instead of the guest heap.
    fn api_scratch(&self) -> u32 {
        self.stack_base().saturating_sub(API_SCRATCH_SIZE)
    }

    /// Register a timer and return its handle.
    ///
    /// The period is clamped to at least one frame: a zero or sub-frame
    /// period would otherwise make the host queue a callback on every frame
    /// boundary forever, which starves the event loop.
    fn add_timer(&mut self, period: u32, callback: u32) -> u32 {
        let id = self.next_timer_id;
        self.next_timer_id = self.next_timer_id.wrapping_add(1).max(1);
        self.timers.push(GuestTimer {
            id,
            period: period.max(33),
            callback,
            elapsed: 0,
        });
        id
    }

    /// Drop a timer by handle; reports whether it existed.
    fn remove_timer(&mut self, id: u32) -> bool {
        let before = self.timers.len();
        self.timers.retain(|timer| timer.id != id);
        self.timers.len() != before
    }

    /// `vm_ascii_to_ucs2` / `vm_gb2312_to_ucs2`: `(VMWSTR dst, VMINT size,
    /// VMSTR src)`, where `size` is the destination length in *bytes*.
    ///
    /// Both directions report `VM_CHSET_CONVERT_SUCCESS` rather than a
    /// length, the same as the narrow-direction pair. `ascii` keeps the
    /// mapping to one byte per character and widens the rest to `?`, which is
    /// what the ASCII variant exists for (protocol tokens and log strings).
    fn narrow_to_ucs2(&mut self, dst: u32, size: u32, src: u32, ascii: bool) -> u32 {
        const ERR_PARAM: u32 = u32::MAX; // VM_CHSET_CONVERT_ERR_PARAM
                                         // Two bytes per unit including the terminator.
        let units = (size / 2) as usize;
        if dst == 0 || units == 0 {
            return ERR_PARAM;
        }
        let raw = self.read_guest_bytes(src, 1024);
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let raw = &raw[..end];
        let text = if ascii {
            raw.iter().map(|&b| b as char).collect::<String>()
        } else {
            // GB2312 is a subset of GB18030's decoder, and GBK additionally
            // covers the extension area these titles embed.
            let (decoded, _, _) = encoding_rs::GBK.decode(raw);
            decoded.into_owned()
        };
        let written = self.write_guest_ucs2(dst, &text, units);
        if written == 0 {
            return ERR_PARAM;
        }
        0
    }

    /// `vm_ucs2_to_gb2312` / `vm_ucs2_to_ascii` share the MRE signature
    /// `(VMSTR dst, VMINT size, VMWSTR src)` and both report
    /// `VM_CHSET_CONVERT_SUCCESS` instead of a length.
    ///
    /// `ascii` picks a lossy single-byte mapping: the ASCII variant is what
    /// callers use to compare against protocol tokens, so characters
    /// outside the range become `?` rather than multi-byte GBK.
    fn ucs2_to_narrow(&mut self, dst: u32, size: u32, src: u32, ascii: bool) -> u32 {
        const ERR_PARAM: u32 = u32::MAX; // VM_CHSET_CONVERT_ERR_PARAM
        let cap = size as usize;
        if dst == 0 || cap == 0 {
            return ERR_PARAM;
        }
        let text = self.read_guest_ucs2_path(src, 1024);
        // Encode character by character so a truncation never splits a
        // multi-byte GBK sequence, and always leave room for the NUL.
        let mut out: Vec<u8> = Vec::new();
        for ch in text.chars() {
            if ascii {
                if out.len() + 1 >= cap {
                    break;
                }
                out.push(if ch.is_ascii() { ch as u8 } else { b'?' });
            } else {
                let single = ch.to_string();
                let (bytes, _, _) = encoding_rs::GBK.encode(&single);
                if out.len() + bytes.len() + 1 > cap {
                    break;
                }
                out.extend_from_slice(&bytes);
            }
        }
        if self.memory.write_bytes(dst, &out).is_err()
            || self.memory.write8(dst + out.len() as u32, 0).is_err()
        {
            return ERR_PARAM;
        }
        0
    }

    /// Decode a NUL-terminated guest string in the charset `id`.
    fn decode_chset(&self, id: u32, src: u32, max: usize) -> Option<String> {
        match id {
            CHSET_UTF8 => Some(self.read_guest_cstr(src, max)),
            CHSET_UCS2 => Some(self.read_guest_ucs2_path(src, max / 2)),
            CHSET_GB2312 => {
                let bytes = self.read_guest_bytes(src, max);
                let (text, _, _) = encoding_rs::GBK.decode(&bytes);
                Some(text.into_owned())
            }
            _ => None,
        }
    }

    /// Encode `text` into `dst` in the charset `id`, NUL-terminating it and
    /// never splitting a multi-byte sequence at the size limit.
    fn encode_chset(&mut self, id: u32, dst: u32, size: u32, text: &str) -> u32 {
        if dst == 0 || size == 0 {
            return u32::MAX;
        }
        let cap = size as usize;
        let mut out: Vec<u8> = Vec::new();
        match id {
            CHSET_UCS2 => {
                for unit in text.encode_utf16() {
                    if out.len() + 4 > cap {
                        break;
                    }
                    out.extend_from_slice(&unit.to_le_bytes());
                }
                out.extend_from_slice(&[0, 0]);
            }
            CHSET_UTF8 => {
                for ch in text.chars() {
                    let mut buf = [0u8; 4];
                    let bytes = ch.encode_utf8(&mut buf).as_bytes();
                    if out.len() + bytes.len() + 1 > cap {
                        break;
                    }
                    out.extend_from_slice(bytes);
                }
                out.push(0);
            }
            CHSET_GB2312 => {
                for ch in text.chars() {
                    let single = ch.to_string();
                    let (bytes, _, _) = encoding_rs::GBK.encode(&single);
                    if out.len() + bytes.len() + 1 > cap {
                        break;
                    }
                    out.extend_from_slice(&bytes);
                }
                out.push(0);
            }
            _ => return u32::MAX,
        }
        if self.memory.write_bytes(dst, &out).is_err() {
            return u32::MAX;
        }
        0
    }

    /// Publish `text` as a NUL-terminated UCS-2 string inside the API
    /// scratch block and return its guest address.
    fn publish_wide_string(&mut self, text: &str) -> u32 {
        let ptr = self.next_api_string_slot();
        // A converted string can be several times longer than the narrow
        // source (two bytes per character), so it is clamped to the space
        // left in the scratch window. Running past the end would land in the
        // guest stack directly above it.
        let room = (self.api_scratch() + API_SCRATCH_SIZE).saturating_sub(ptr) as usize;
        let max_units = room.saturating_sub(2) / 2;
        let mut bytes: Vec<u8> = Vec::new();
        for unit in text.encode_utf16().take(max_units) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes.extend_from_slice(&[0, 0]);
        let _ = self.memory.write_bytes(ptr, &bytes);
        ptr
    }

    /// Publish the platform language code (`"zh"`) as a NUL-terminated
    /// narrow string inside the API scratch block.
    fn publish_language_code(&mut self) -> u32 {
        let ptr = self.next_api_string_slot();
        let _ = self.memory.write_bytes(ptr, b"zh\0");
        ptr
    }

    /// Next 256-byte string slot inside the API scratch block.
    fn next_api_string_slot(&mut self) -> u32 {
        const SLOT_SIZE: u32 = 256;
        // The first slot holds the persistent heap statistics record.
        let slots = API_SCRATCH_SIZE / SLOT_SIZE - 1;
        let slot = self.api_string_slot % slots;
        self.api_string_slot = (self.api_string_slot + 1) % slots;
        self.api_scratch() + (slot + 1) * SLOT_SIZE
    }

    /// Reserve `bytes` of guest-visible RAM for an RGB565 canvas.
    ///
    /// Returns 0 when the heap is exhausted; callers surface that as a
    /// failed handle rather than handing out a pointer into the stack.
    fn alloc_guest_canvas(&mut self, bytes: u32) -> u32 {
        let limit = self.api_scratch();
        let ptr = self.guest_alloc(bytes, limit);
        log::trace!(
            "canvas alloc {bytes} -> {ptr:#010x} pc={:#010x}",
            self.cpu.pc()
        );
        ptr
    }

    /// Hand out `bytes` of guest memory below `limit`, reusing a freed block
    /// when one fits.
    ///
    /// The smallest fitting block is used so that a long-lived image does not
    /// get stranded in a corner of a much larger freed region.
    fn guest_alloc(&mut self, bytes: u32, limit: u32) -> u32 {
        // The guest heap reserves a minimum payload even for tiny requests.
        let Some(rounded) = bytes.max(16).checked_add(3) else {
            return 0;
        };
        let aligned = rounded & !3;
        if let Some(index) = self
            .freed_blocks
            .iter()
            .enumerate()
            .filter(|(_, &(_, len))| len >= aligned)
            .min_by_key(|(_, &(_, len))| len)
            .map(|(index, _)| index)
        {
            let (addr, len) = self.freed_blocks.remove(index);
            let claimed = if len > aligned.saturating_add(8) {
                // Split the tail off so the remainder stays usable.
                self.freed_blocks.push((addr + aligned, len - aligned));
                aligned
            } else {
                len
            };
            self.allocations.push((addr, claimed));
            return addr;
        }
        if self.heap_cursor.saturating_add(aligned) > limit {
            return 0;
        }
        let ptr = self.heap_cursor;
        self.heap_cursor += aligned;
        self.allocations.push((ptr, aligned));
        ptr
    }

    /// Release a block the guest returned through `vm_free`.
    ///
    /// Returns false when `ptr` is not the head of a live allocation, which
    /// keeps a stray free from poisoning the free list.
    fn guest_free(&mut self, ptr: u32) -> bool {
        let Some(index) = self
            .allocations
            .iter()
            .position(|&(addr, len)| ptr >= addr && ptr < addr.saturating_add(len))
        else {
            return false;
        };
        let block = self.allocations.remove(index);
        self.freed_blocks.push(block);
        true
    }

    /// The primary canvas, created on demand.
    ///
    /// MRE titles frequently grab a raw pixel pointer without ever calling
    /// `vm_graphic_create_layer`, so the buffer APIs materialise a
    /// full-screen canvas the first time one is asked for.
    fn ensure_primary_canvas(&mut self) -> Option<u32> {
        if self.layers.is_empty() {
            let w = self.screen.width();
            let h = self.screen.height();
            let ptr = self.alloc_guest_canvas(u32::from(w) * u32::from(h) * 2);
            self.layers.push(Layer {
                x: 0,
                y: 0,
                w,
                h,
                buffer: vec![0; usize::from(w) * usize::from(h)],
                transparent_color: u32::MAX,
                guest_buf: ptr,
                // Not `true`: the guest has not been handed this buffer, so
                // the pixels only exist host-side. Reading the (zeroed) guest
                // block back would erase everything drawn through the API.
                guest_buf_used: false,
                alpha: 0xFF,
            });
            self.implicit_primary = true;
            self.active_layer = 0;
        }
        let layer = self.layers.first_mut()?;
        Some(layer.guest_buf)
    }

    /// Make sure the canvas a draw call targets exists.
    ///
    /// Draw calls are keyed by layer handle, and a title that renders through
    /// the primary canvas passes 0 without ever calling
    /// `vm_graphic_create_layer`; materialise it so those draws land
    /// somewhere instead of being dropped.
    fn ensure_layer(&mut self, handle: u32) {
        if self.layers.get(handle as usize).is_none() {
            self.ensure_primary_canvas();
        }
    }

    /// Append a layer, reserving an RGB565 canvas in guest RAM so the guest
    /// can draw into it through the buffer getters.
    ///
    /// Returns the new handle, which is always its index in `layers`; titles
    /// that create a back buffer, a sprite layer and an overlay in sequence
    /// need as many layers as they ask for.
    fn add_layer(
        &mut self,
        x: i16,
        y: i16,
        w: u16,
        h: u16,
        transparent: u32,
        canvas_pixels: Option<u32>,
    ) -> u32 {
        if w == 0 || h == 0 {
            return u32::MAX;
        }
        if self.implicit_primary && canvas_pixels.is_none() {
            let primary = &mut self.layers[0];
            if (x, y, w, h) == (primary.x, primary.y, primary.w, primary.h) {
                self.implicit_primary = false;
                primary.transparent_color = transparent;
                return 0;
            }
        }
        // The firmware keeps a small fixed pool of layer buffers and fails
        // the request once they are in use. Growing the list without bound
        // instead let a title that allocates a layer per scene — and never
        // releases it, because it expects the failure — pile up empty
        // full-screen layers; the newest one was composited last and painted
        // over the real frame with black. Reporting the failure is what the
        // title is written against.
        if self.layers.len() >= MAX_LAYERS {
            return u32::MAX;
        }
        let Some(bytes) = (u32::from(w) * u32::from(h)).checked_mul(2) else {
            return u32::MAX;
        };
        let guest_buf = canvas_pixels.unwrap_or_else(|| self.alloc_guest_canvas(bytes));
        if guest_buf == 0 {
            return u32::MAX;
        }
        let handle = self.layers.len() as u32;
        self.layers.push(Layer {
            x,
            y,
            w,
            h,
            buffer: vec![0; usize::from(w) * usize::from(h)],
            transparent_color: transparent,
            guest_buf,
            guest_buf_used: canvas_pixels.is_some(),
            alpha: 0xFF,
        });
        if handle == 0 {
            self.active_layer = 0;
        }
        handle
    }

    /// Hand the primary canvas pointer to the guest, marking it for read-back.
    ///
    /// Only the buffer getters call this: once a title holds the pointer it
    /// may draw into guest RAM directly, so the next frame has to copy those
    /// pixels back before compositing.
    fn lend_primary_canvas(&mut self) -> u32 {
        let ptr = self.ensure_primary_canvas().unwrap_or(0);
        if let Some(layer) = self.layers.first_mut() {
            layer.guest_buf_used = ptr != 0;
        }
        ptr
    }

    /// Decode an image stream from guest memory and cache it.
    ///
    /// Returns the image handle, or `u32::MAX` when the bytes are not a
    /// container the decoders recognise. The stream length is not passed by
    /// the guest, so the whole remaining RAM is offered to the decoder and
    /// it stops at the end of the image data.
    /// Decode an image stream at `addr`, bounded by `len` when the caller
    /// knows the extent (0 means "to the end of RAM").
    ///
    /// Returns the guest canvas pointer the firmware reports, or 0 when the
    /// stream cannot be decoded. Two blocks are published in guest RAM: the
    /// canvas (with RGB565 pixels at `VM_CANVAS_DATA_OFFSET`, so titles that
    /// read the buffer directly see pixels) and the `frame_prop` header that
    /// `vm_graphic_get_img_property` returns.
    fn load_guest_image_sized(&mut self, addr: u32, len: u32) -> u32 {
        let Some((width, height, pixels)) = self.decode_guest_image(addr, len) else {
            return 0;
        };
        let mut pixel_bytes = Vec::with_capacity(pixels.len() * 2);
        for pixel in &pixels {
            pixel_bytes.extend_from_slice(&pixel.to_le_bytes());
        }
        let Some(canvas) = self.publish_block(VM_CANVAS_DATA_OFFSET, &pixel_bytes) else {
            return 0;
        };
        // struct frame_prop from vmgraph.h: flag(0) pad left(2) top(4)
        // width(6) height(8) delay(10) trans_index(12) pad trans_color(14)
        // offset(16); 20 bytes, naturally aligned.
        let mut prop = vec![0u8; 20];
        prop[6..8].copy_from_slice(&(width as u16).to_le_bytes());
        prop[8..10].copy_from_slice(&(height as u16).to_le_bytes());
        prop[14..16].copy_from_slice(&TRANSPARENT_KEY.to_le_bytes());
        prop[16..20].copy_from_slice(&(pixel_bytes.len() as u32).to_le_bytes());
        let Some(prop_addr) = self.publish_block(0, &prop) else {
            self.guest_free(canvas);
            return 0;
        };

        self.register_image(ImageEntry {
            canvas,
            prop: prop_addr,
            width: width as u16,
            height: height as u16,
            pixels,
            transparent: TRANSPARENT_KEY,
            decoded: true,
        });
        canvas
    }

    /// Decode an image stream from guest memory into RGB565 pixels.
    ///
    /// Transparent pixels keep the shared colour key so a later blit can key
    /// them out. Returns `None` when the bytes are not a container the
    /// decoders recognise, or when the declared size is implausible.
    fn decode_guest_image(&self, addr: u32, len: u32) -> Option<(u32, u32, Vec<u16>)> {
        if addr == 0 {
            return None;
        }
        let mut available = self.memory.bytes_available(addr).min(MAX_GUEST_IMAGE_BYTES);
        if len > 0 {
            available = available.min(len as usize);
        }
        if available < 8 {
            return None;
        }
        let mut data = vec![0u8; available];
        self.memory.read_bytes(addr, &mut data);
        log::debug!(
            "load_image: addr={addr:#x} len={available} head={:02x?}",
            &data[..data.len().min(16)]
        );
        let Ok(decoded) = image::load_from_memory(&data) else {
            log::debug!("load_image: undecodable stream at {addr:#x} ({available} bytes)");
            return None;
        };
        let rgba = decoded.to_rgba8();
        let (width, height) = rgba.dimensions();
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return None;
        }
        let mut pixels = vec![0u16; (width * height) as usize];
        for (index, px) in rgba.pixels().enumerate() {
            let [r, g, b, a] = px.0;
            // Transparent pixels stay colour-keyed to the layer's transparent
            // colour; opaque ones convert to RGB565.
            pixels[index] = if a < 0x40 {
                TRANSPARENT_KEY
            } else {
                rgb565(r, g, b)
            };
        }
        Some((width, height, pixels))
    }

    /// Decode an image stream and composite it onto a layer at `(x, y)`.
    ///
    /// This is what `vm_graphic_draw_image_from_memory` and
    /// `vm_graphic_draw_gif` do: the guest keeps the encoded bytes and asks
    /// the platform to paint them, so no canvas handle is involved.
    /// Colour-keyed pixels are skipped, which is why sprites arrive with
    /// transparent corners.
    fn draw_image_bytes(&mut self, handle: u32, x: i32, y: i32, addr: u32, len: u32) -> bool {
        let Some((width, height, pixels)) = self.decode_guest_image(addr, len) else {
            return false;
        };
        let index = if (handle as i32) < 0 || self.layers.get(handle as usize).is_none() {
            self.active_layer
        } else {
            handle as usize
        };
        if self.layers.get(index).is_none() {
            self.ensure_primary_canvas();
        }
        let Some(layer) = self.layers.get_mut(index) else {
            return false;
        };
        for row in 0..height as i32 {
            let py = y + row;
            if py < 0 || py >= i32::from(layer.h) {
                continue;
            }
            for col in 0..width as i32 {
                let px = x + col;
                if px < 0 || px >= i32::from(layer.w) {
                    continue;
                }
                let value = pixels[(row as u32 * width + col as u32) as usize];
                if value == TRANSPARENT_KEY {
                    continue;
                }
                let pixel = py as usize * usize::from(layer.w) + px as usize;
                layer.buffer[pixel] = value;
                if layer.guest_buf_used && layer.guest_buf != 0 {
                    let _ = self
                        .memory
                        .write16(layer.guest_buf + pixel as u32 * 2, value);
                }
            }
        }
        true
    }

    fn legacy_image_resource(&mut self, id: u32) -> Result<(u32, u32), HaltReason> {
        let saved_cpu = self.cpu.clone();
        let len_ptr = saved_cpu.regs[13].wrapping_sub(8);
        if self.memory.write32(len_ptr, 0).is_err() {
            return Ok((0, 0));
        }
        let provider = std::mem::take(&mut self.res_provider);
        self.cpu.set_pc(provider);
        self.cpu.regs[0] = id;
        self.cpu.regs[1] = len_ptr;
        self.cpu.regs[13] = len_ptr;
        self.cpu.regs[14] = IDLE_ADDR;

        let result = self.run_resource_provider(len_ptr);
        let instructions = self.cpu.instructions;
        self.cpu = saved_cpu;
        self.cpu.instructions = instructions;
        if self.res_provider == 0 {
            self.res_provider = provider;
        }
        result
    }

    fn run_resource_provider(&mut self, len_ptr: u32) -> Result<(u32, u32), HaltReason> {
        for _ in 0..INSTRUCTIONS_PER_FRAME {
            match self.cpu.step(&mut self.memory) {
                StepOutcome::Ran => {}
                StepOutcome::Idle => {
                    return Ok((self.cpu.regs[0], self.memory.read32(len_ptr).unwrap_or(0)));
                }
                StepOutcome::Api(call) => {
                    if let ApiDispatch::Halt(reason) = self.dispatch_api(call) {
                        return Err(reason);
                    }
                }
                StepOutcome::Unimplemented {
                    pc,
                    instruction,
                    reason,
                } => {
                    return Err(HaltReason::Unimplemented {
                        pc,
                        instruction,
                        reason: reason.to_owned(),
                    });
                }
                StepOutcome::Fault(fault) => {
                    return Err(HaltReason::Fault {
                        addr: fault.addr,
                        kind: fault.kind.to_owned(),
                    });
                }
            }
        }
        warn!("legacy resource provider did not return within its instruction budget");
        Ok((0, 0))
    }

    /// Reserve guest RAM for `header` bytes of metadata followed by `body`,
    /// and copy `body` in. Returns the block address.
    fn publish_block(&mut self, header: u32, body: &[u8]) -> Option<u32> {
        let total = header as usize + body.len();
        let ptr = self.alloc_guest_canvas(total as u32);
        if ptr == 0 {
            return None;
        }
        if !body.is_empty() && self.memory.write_bytes(ptr + header, body).is_err() {
            return None;
        }
        Some(ptr)
    }

    /// Reserve a canvas of `width` x `height` RGB565 pixels and register it as
    /// an image, so `vm_graphic_get_canvas_buffer` hands the guest its pixel
    /// block and `vm_graphic_get_img_property` reports its dimensions.
    fn create_canvas(&mut self, width: u16, height: u16) -> u32 {
        if width == 0 || height == 0 {
            return 0;
        }
        let bytes = usize::from(width) * usize::from(height) * 2;
        let Some(canvas) = self.publish_block(VM_CANVAS_DATA_OFFSET, &vec![0u8; bytes]) else {
            return 0;
        };
        let mut prop = vec![0u8; 20];
        prop[6..8].copy_from_slice(&width.to_le_bytes());
        prop[8..10].copy_from_slice(&height.to_le_bytes());
        prop[14..16].copy_from_slice(&TRANSPARENT_KEY.to_le_bytes());
        prop[16..20].copy_from_slice(&(bytes as u32).to_le_bytes());
        let Some(prop_addr) = self.publish_block(0, &prop) else {
            self.guest_free(canvas);
            return 0;
        };
        self.register_image(ImageEntry {
            canvas,
            prop: prop_addr,
            width,
            height,
            pixels: Vec::new(),
            transparent: TRANSPARENT_KEY,
            decoded: false,
        });
        canvas
    }

    /// The resource record for `name`, taken from the running package or,
    /// when the caller names a different package, from that file's own
    /// directory.
    ///
    /// The packaged directory is consulted first because that is what a
    /// guest means by a bare asset name; the file argument of the
    /// `*_from_file` family is usually its own package path, which is not on
    /// the emulated file system at all.
    fn resource_lookup_offset(&self, file: &str, name: &str) -> Option<u32> {
        if let Some(entry) = self.package.resources.get(name) {
            return Some(entry.offset);
        }
        if file.is_empty() {
            return None;
        }
        let bytes = self.container_bytes(file)?;
        Some(
            crate::resources::Resources::locate(&bytes)?
                .get(name)?
                .offset,
        )
    }

    /// Bytes of the resource container `file`.
    ///
    /// A container is either a file the guest created or, for the titles that
    /// keep their assets in a nested `.res` inside the package (`xfgd.res`,
    /// `shell.res`, ...), one of the package's own resources. The guest names
    /// it as a file either way, so both are tried.
    fn container_bytes(&self, file: &str) -> Option<Vec<u8>> {
        if let Ok(bytes) = self.vfs.read(file) {
            return Some(bytes.to_vec());
        }
        self.resource_lookup(file)
    }

    /// Bytes of the packaged asset `name`, copied out so the caller can hand
    /// them to the guest without holding a borrow on the package.
    fn resource_lookup(&self, name: &str) -> Option<Vec<u8>> {
        self.package
            .resources
            .data(self.package.resource_bytes(), name)
            .map(<[u8]>::to_vec)
    }

    /// [`Self::resource_lookup`] against the package named by `file`.
    fn resource_lookup_named_file(&self, file: &str, name: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.resource_lookup(name) {
            return Some(bytes);
        }
        if file.is_empty() {
            return None;
        }
        let bytes = self.container_bytes(file)?;
        let resources = crate::resources::Resources::locate(&bytes)?;
        resources.data(&bytes, name).map(<[u8]>::to_vec)
    }

    /// The image whose canvas starts at `canvas`, or whose 1-based index is
    /// `canvas` (some callers pass a small handle instead of the pointer).
    fn image_by_canvas(&self, canvas: u32) -> Option<&ImageEntry> {
        self.images.get(self.image_index(canvas)?)
    }

    fn image_index(&self, canvas: u32) -> Option<usize> {
        let index = (canvas.checked_sub(1)?) as usize;
        self.images
            .iter()
            .position(|image| image.canvas == canvas)
            .or_else(|| {
                self.images
                    .get(index)
                    .filter(|image| image.canvas != 0)
                    .map(|_| index)
            })
    }

    fn register_image(&mut self, image: ImageEntry) {
        if let Some(slot) = self.images.iter_mut().find(|slot| slot.canvas == 0) {
            *slot = image;
        } else {
            self.images.push(image);
        }
    }

    fn release_image(&mut self, canvas: u32) {
        let Some(index) = self.image_index(canvas) else {
            return;
        };
        let image = &mut self.images[index];
        let pixels = image.canvas + VM_CANVAS_DATA_OFFSET;
        if self.layers.iter().any(|layer| layer.guest_buf == pixels) {
            return;
        }
        let pixel_block = std::mem::take(&mut image.canvas);
        let property_block = std::mem::take(&mut image.prop);
        image.pixels = Vec::new();
        self.guest_free(pixel_block);
        self.guest_free(property_block);
    }

    /// Paint `text` on the canvas named by `buffer`.
    ///
    /// The text calls of the VRE 1.x SDK address their target the way the
    /// blitter does — by the canvas *pointer* handed out for a layer (and
    /// occasionally by the bare `0`/handle spelling the other primitives use),
    /// so both forms resolve here. Pointer targets are written through to
    /// guest RAM: the title keeps drawing into that same block with its own
    /// rasteriser, and the composite reads it back, so a copy kept only in the
    /// host layer would be erased on the next frame.
    fn draw_text_at(&mut self, buffer: u32, text: &str, x: i32, y: i32, color: u16) {
        // Resolve the target to a layer index, or to a bare guest block.
        let owner = if buffer < SURFACE_HANDLE_LIMIT {
            Some(if (buffer as usize) < self.layers.len() {
                buffer as usize
            } else {
                self.active_layer
            })
        } else {
            self.layers.iter().position(|layer| {
                layer.guest_buf == buffer
                    || layer.guest_buf.saturating_add(VM_CANVAS_DATA_OFFSET) == buffer
            })
        };
        let Some(index) = owner else {
            // A block the machine does not know the size of: clip it against
            // the screen, like the blitter does for unknown buffers.
            if buffer == 0 {
                return;
            }
            let (width, height) = (self.screen.width(), self.screen.height());
            let stride = u32::from(width) * 2;
            for_each_text_pixel((width, height), self.text_clip, text, x, y, |px, py| {
                let addr = buffer + u32::from(py) * stride + u32::from(px) * 2;
                let _ = self.memory.write16(addr, color);
            });
            return;
        };
        let layer = &mut self.layers[index];
        // A canvas the guest also writes into is composited from guest RAM, so
        // mirror the same text pixels there before the next flush.
        let guest_buffer =
            (layer.guest_buf_used && layer.guest_buf != 0).then_some(layer.guest_buf);
        for_each_text_pixel((layer.w, layer.h), self.text_clip, text, x, y, |px, py| {
            let index = usize::from(py) * usize::from(layer.w) + usize::from(px);
            if let Some(slot) = layer.buffer.get_mut(index) {
                *slot = color;
            }
            if let Some(ptr) = guest_buffer {
                let _ = self.memory.write16(ptr + index as u32 * 2, color);
            }
        });
    }

    /// The pixel extent of a guest buffer: `(pixel pointer, width, height)`.
    ///
    /// A buffer is either one of the layers (identified by its guest canvas
    /// pointer, or by a small handle), or an arbitrary guest block that only
    /// the caller knows the size of. The former carries its dimensions, the
    /// latter is clipped against the screen.
    fn surface_extent(&mut self, buffer: u32) -> Option<(u32, i32, i32)> {
        if buffer == 0 {
            // Null destination means the screen, which is materialised on
            // demand because titles blit to it without ever creating a layer.
            let ptr = self.ensure_primary_canvas()?;
            let layer = self.layers.first()?;
            return Some((ptr, i32::from(layer.w), i32::from(layer.h)));
        }
        if buffer < SURFACE_HANDLE_LIMIT {
            let layer = self.layers.get(buffer as usize)?;
            return Some((layer.guest_buf, i32::from(layer.w), i32::from(layer.h)));
        }
        let image = self.image_surface_extent(buffer);
        let extent = self.layers.iter_mut().find_map(|layer| {
            let head = layer.guest_buf;
            if head != buffer
                && (image.is_some() || head.saturating_add(VM_CANVAS_DATA_OFFSET) != buffer)
            {
                return None;
            }
            // The guest now owns this canvas: its pixels are read back before
            // compositing.
            layer.guest_buf_used = true;
            Some((head, i32::from(layer.w), i32::from(layer.h)))
        });
        extent.or(image)
    }

    fn image_surface_extent(&self, buffer: u32) -> Option<(u32, i32, i32)> {
        self.images.iter().find_map(|image| {
            if image.canvas == 0 {
                return None;
            }
            let pixels = image.canvas + VM_CANVAS_DATA_OFFSET;
            (buffer == image.canvas || buffer == pixels).then_some((
                pixels,
                i32::from(image.width),
                i32::from(image.height),
            ))
        })
    }

    /// Paint a line of `color` on a guest buffer.
    ///
    /// `vm_dd_line` addresses its target the same way `vm_dd_fillrect` does:
    /// a guest canvas pointer, where null means the active layer.
    #[allow(clippy::too_many_arguments)]
    fn draw_legacy_line(&mut self, buffer: u32, x1: i32, y1: i32, x2: i32, y2: i32, color: u16) {
        if buffer == 0 {
            self.ensure_primary_canvas();
            if let Some(layer) = self.layers.get_mut(self.active_layer) {
                CanvasMut {
                    buffer: &mut layer.buffer,
                    width: layer.w,
                    height: layer.h,
                }
                .line(x1, y1, x2, y2, color);
            }
            return;
        }
        let (ptr, surf_w, surf_h) = match self.surface_extent(buffer) {
            Some(extent) => extent,
            None => (
                buffer,
                i32::from(self.screen.width()),
                i32::from(self.screen.height()),
            ),
        };
        if ptr == 0 {
            return;
        }
        // Bresenham over the surface, writing each pixel through to guest RAM
        // so the guest's own buffer holds the result.
        let dx = (x2 - x1).abs();
        let dy = -(y2 - y1).abs();
        let sx = if x1 < x2 { 1 } else { -1 };
        let sy = if y1 < y2 { 1 } else { -1 };
        let (mut px, mut py, mut err) = (x1, y1, dx + dy);
        loop {
            if px >= 0 && py >= 0 && px < surf_w && py < surf_h {
                let addr =
                    (ptr as i64 + i64::from(py) * i64::from(surf_w) * 2 + i64::from(px) * 2) as u32;
                let _ = self.memory.write16(addr, color);
            }
            if px == x2 && py == y2 {
                break;
            }
            let doubled = err * 2;
            if doubled >= dy {
                err += dy;
                px += sx;
            }
            if doubled <= dx {
                err += dx;
                py += sy;
            }
        }
    }

    /// Paint a clipped rectangle on a layer or a raw RGB565 guest buffer.
    #[allow(clippy::too_many_arguments)]
    fn guest_rect(
        &mut self,
        buffer: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        color: u16,
        fill: bool,
        radius: i32,
    ) {
        if w <= 0 || h <= 0 {
            return;
        }
        let owner = if buffer < SURFACE_HANDLE_LIMIT {
            Some(buffer as usize)
        } else {
            self.layers
                .iter()
                .position(|layer| layer.guest_buf == buffer)
        };
        let raw_extent = self.image_surface_extent(buffer).unwrap_or((
            buffer,
            i32::from(self.screen.width()),
            i32::from(self.screen.height()),
        ));
        let mut layer = owner.and_then(|index| self.layers.get_mut(index));
        let (ptr, surf_w, surf_h) = if let Some(layer) = &layer {
            (layer.guest_buf, i32::from(layer.w), i32::from(layer.h))
        } else {
            if owner.is_some() {
                return;
            }
            raw_extent
        };
        let radius = radius.clamp(0, w.min(h) / 2);
        let inside_corner = |edge_x: i32, edge_y: i32, radius: i32| {
            let r = radius.saturating_sub(1).max(0);
            let dx = (r - edge_x).max(0);
            let dy = (r - edge_y).max(0);
            dx * dx + dy * dy <= r * r
        };
        for py in y.max(0)..(y + h).min(surf_h) {
            let edge_y = (py - y).min(y + h - 1 - py);
            for px in x.max(0)..(x + w).min(surf_w) {
                let edge_x = (px - x).min(x + w - 1 - px);
                if !inside_corner(edge_x, edge_y, radius)
                    || (!fill
                        && edge_x > 0
                        && edge_y > 0
                        && inside_corner(edge_x - 1, edge_y - 1, radius - 1))
                {
                    continue;
                }
                let pixel = (py * surf_w + px) as usize;
                if let Some(layer) = &mut layer {
                    layer.buffer[pixel] = color;
                }
                if ptr != 0 {
                    if let Some(addr) = ptr.checked_add(pixel as u32 * 2) {
                        let _ = self.memory.write16(addr, color);
                    }
                }
            }
        }
    }

    /// Copy a rectangle between two guest pixel blocks.
    ///
    /// Both ends are RGB565 guest memory, which is what the SDK's blitter
    /// works on; the destination is clipped to its own extent and the source
    /// row stride comes from the source surface when it is one this machine
    /// knows. `alpha` below 255 blends towards the destination.
    #[allow(clippy::too_many_arguments)]
    fn guest_blt(
        &mut self,
        dst: u32,
        dx: i32,
        dy: i32,
        src: u32,
        sx: i32,
        sy: i32,
        width: i32,
        height: i32,
        alpha: u8,
    ) {
        let (mut dx, mut dy) = (dx, dy);
        let (mut sx, mut sy) = (sx, sy);
        let (mut width, mut height) = (width, height);
        if src == 0 || width <= 0 || height <= 0 {
            return;
        }
        // A buffer this machine has never seen is still writable; the screen
        // extent is the only clipping bound available for it.
        let (dst_ptr, dst_w, dst_h) = self.surface_extent(dst).unwrap_or((
            dst,
            i32::from(self.screen.width()),
            i32::from(self.screen.height()),
        ));
        if dst_ptr == 0 {
            return;
        }
        let image = self
            .images
            .iter()
            .find(|image| src == image.canvas || src == image.canvas + VM_CANVAS_DATA_OFFSET);
        let (src_ptr, src_stride, src_bounds, color_key) = if let Some(image) = image {
            (
                image.canvas + VM_CANVAS_DATA_OFFSET,
                i32::from(image.width),
                Some((i32::from(image.width), i32::from(image.height))),
                Some(image.transparent),
            )
        } else if let Some((ptr, w, h)) = self.surface_extent(src) {
            (ptr, w, Some((w, h)), None)
        } else {
            // Unregistered buffers retain the caller's packed row stride.
            (src, width, None, None)
        };

        if sx < 0 {
            dx -= sx;
            width += sx;
            sx = 0;
        }
        if sy < 0 {
            dy -= sy;
            height += sy;
            sy = 0;
        }
        if dx < 0 {
            sx -= dx;
            width += dx;
            dx = 0;
        }
        if dy < 0 {
            sy -= dy;
            height += dy;
            dy = 0;
        }
        width = width.min(dst_w - dx);
        height = height.min(dst_h - dy);
        if let Some((src_w, src_h)) = src_bounds {
            width = width.min(src_w - sx);
            height = height.min(src_h - sy);
        }
        if width <= 0 || height <= 0 {
            return;
        }

        let row_bytes = width as usize * 2;
        let mut row = vec![0u8; row_bytes];
        let mut blended = vec![0u8; row_bytes];
        let mut painted = 0usize;
        for line in 0..height {
            let src_addr = (i64::from(src_ptr)
                + i64::from(sy + line) * i64::from(src_stride) * 2
                + i64::from(sx) * 2) as u32;
            let dst_addr = (dst_ptr as i64
                + i64::from(dy + line) * i64::from(dst_w) * 2
                + i64::from(dx) * 2) as u32;
            self.memory.read_bytes(src_addr, &mut row);
            if alpha == 0xFF && color_key.is_none() {
                self.memory.write_bytes(dst_addr, &row).ok();
                continue;
            }
            // Blend towards the destination, which is what a partially
            // transparent layer looks like over the pixels already there.
            self.memory.read_bytes(dst_addr, &mut blended);
            let scale = u32::from(alpha);
            #[allow(clippy::chunks_exact_to_as_chunks)]
            for (dst_chunk, src_chunk) in blended.chunks_exact_mut(2).zip(row.chunks_exact(2)) {
                let under = u16::from_le_bytes([dst_chunk[0], dst_chunk[1]]);
                let over = u16::from_le_bytes([src_chunk[0], src_chunk[1]]);
                if color_key == Some(over) {
                    continue;
                }
                let mix = |a: u32, b: u32, max: u32| -> u16 {
                    (((a * scale) + (b * (255 - scale))) / 255).min(max) as u16
                };
                let r = mix(
                    u32::from(over >> 11) & 0x1F,
                    u32::from(under >> 11) & 0x1F,
                    0x1F,
                );
                let g = mix(
                    u32::from(over >> 5) & 0x3F,
                    u32::from(under >> 5) & 0x3F,
                    0x3F,
                );
                let b = mix(u32::from(over) & 0x1F, u32::from(under) & 0x1F, 0x1F);
                let value = (r << 11) | (g << 5) | b;
                dst_chunk.copy_from_slice(&value.to_le_bytes());
                painted += 1;
            }
            self.memory.write_bytes(dst_addr, &blended).ok();
        }
        if painted == 0 {
            log::debug!(
                "blt painted nothing: src={:#x} ptr={:#x} stride={} key={:?} {}x{} alpha={}",
                src,
                src_ptr,
                src_stride,
                color_key,
                width,
                height,
                alpha
            );
        }
    }

    /// Draw the first frame of a known canvas with a rotation or reflection.
    fn transform_canvas(&mut self, dst: u32, x: i32, y: i32, src: u32, transform: CanvasTransform) {
        let Some((src_ptr, src_w, src_h)) = self.surface_extent(src) else {
            return;
        };
        let Some((dst_ptr, dst_w, dst_h)) = self.surface_extent(dst) else {
            return;
        };
        let transparent = self
            .images
            .iter()
            .find(|image| image.canvas + VM_CANVAS_DATA_OFFSET == src_ptr)
            .map(|image| image.transparent);
        let (width, height) = match transform {
            CanvasTransform::Rotate(90 | 270) => (src_h, src_w),
            _ => (src_w, src_h),
        };
        let mut source = vec![0; src_w as usize * src_h as usize * 2];
        self.memory.read_bytes(src_ptr, &mut source);
        for py in y.max(0)..y.saturating_add(height).min(dst_h) {
            for px in x.max(0)..x.saturating_add(width).min(dst_w) {
                let (dx, dy) = (px - x, py - y);
                let (sx, sy) = match transform {
                    CanvasTransform::Rotate(90) => (dy, src_h - dx - 1),
                    CanvasTransform::Rotate(180) => (src_w - dx - 1, src_h - dy - 1),
                    CanvasTransform::Rotate(270) => (src_w - dy - 1, dx),
                    CanvasTransform::Mirror(1) => (src_w - dx - 1, dy),
                    CanvasTransform::Mirror(2) => (dx, src_h - dy - 1),
                    _ => (dx, dy),
                };
                let src_index = (sy as usize * src_w as usize + sx as usize) * 2;
                let color = u16::from_le_bytes([source[src_index], source[src_index + 1]]);
                if Some(color) != transparent {
                    let dst_index = (py as u32 * dst_w as u32 + px as u32) * 2;
                    let _ = self.memory.write16(dst_ptr + dst_index, color);
                }
            }
        }
    }

    /// Copy the `width` x `height` rectangle at the top-left of `src` onto
    /// `dst` at `(dx, dy)` flipped left-to-right.
    ///
    /// Titles that store one facing of a sprite call this to draw the other
    /// one, so the flip has to keep the destination pixels it does not cover.
    fn mirror_blt(&mut self, dst: u32, dx: i32, dy: i32, src: u32, width: i32, height: i32) {
        if src == 0 || width <= 0 || height <= 0 {
            return;
        }
        let (dst_ptr, dst_w, dst_h) = self.surface_extent(dst).unwrap_or((
            dst,
            i32::from(self.screen.width()),
            i32::from(self.screen.height()),
        ));
        if dst_ptr == 0 {
            return;
        }
        let source = self
            .images
            .iter()
            .find(|image| src == image.canvas || src == image.canvas + VM_CANVAS_DATA_OFFSET)
            .map(|image| (image.canvas + VM_CANVAS_DATA_OFFSET, i32::from(image.width)));
        let (src_ptr, src_w) = match source {
            Some(found) => found,
            None => match self.surface_extent(src) {
                Some((ptr, w, _)) => (ptr, w),
                None => (src, width),
            },
        };
        let first_x = dx.max(0);
        let last_x = (dx + width).min(dst_w);
        for line in 0..height {
            let py = dy + line;
            if py < 0 || py >= dst_h {
                continue;
            }
            let src_row = src_ptr as i64 + i64::from(line) * i64::from(src_w) * 2;
            for px in first_x..last_x {
                let col = (width - 1) - (px - dx);
                let value = self
                    .memory
                    .read16((src_row + i64::from(col) * 2) as u32)
                    .unwrap_or(0);
                let addr = (dst_ptr as i64
                    + i64::from(py) * i64::from(dst_w) * 2
                    + i64::from(px) * 2) as u32;
                let _ = self.memory.write16(addr, value);
            }
        }
    }

    /// Merge layers in draw order and release merged layers at the top of the stack.
    fn flatten_layers(&mut self, handles: &[usize]) {
        let active = self.active_layer;
        Self::sync_layer_pixels(&self.memory, &mut self.layers[active]);
        for index in handles.iter().copied().filter(|&index| index != active) {
            let source = &mut self.layers[index];
            Self::sync_layer_pixels(&self.memory, source);
            let (src_x, src_y, src_w) = (source.x, source.y, usize::from(source.w));
            let key = u16::try_from(source.transparent_color).ok();
            let pixels = source.buffer.clone();
            let layer = &mut self.layers[active];
            let dx = i32::from(src_x) - i32::from(layer.x);
            let dy = i32::from(src_y) - i32::from(layer.y);
            let mut canvas = CanvasMut {
                width: layer.w,
                height: layer.h,
                buffer: &mut layer.buffer,
            };
            for (row, line) in pixels.chunks(src_w).enumerate() {
                for (col, &color) in line.iter().enumerate() {
                    if Some(color) != key {
                        canvas.put(dx + col as i32, dy + row as i32, color);
                    }
                }
            }
        }
        let layer = &self.layers[active];
        if layer.guest_buf_used && layer.guest_buf != 0 {
            let pixels: Vec<u8> = layer
                .buffer
                .iter()
                .flat_map(|pixel| pixel.to_le_bytes())
                .collect();
            let _ = self.memory.write_bytes(layer.guest_buf, &pixels);
        }
        while self.layers.len() > active + 1 && handles.contains(&(self.layers.len() - 1)) {
            let layer = self.layers.pop().expect("a merged layer is present");
            self.free_layer_canvas(layer);
        }
    }

    fn free_layer_canvas(&mut self, layer: Layer) {
        if self.image_surface_extent(layer.guest_buf).is_none() && self.guest_free(layer.guest_buf)
        {
            let _ = self
                .memory
                .write_bytes(layer.guest_buf, &vec![0; layer.buffer.len() * 2]);
        }
    }

    /// Byte-wise `strcmp` over two guest strings, returning the usual
    /// negative/zero/positive result in two's complement.
    fn compare_narrow(&self, lhs: u32, rhs: u32, limit: usize) -> u32 {
        for index in 0..limit {
            let a = self
                .memory
                .read8(lhs.wrapping_add(index as u32))
                .unwrap_or(0);
            let b = self
                .memory
                .read8(rhs.wrapping_add(index as u32))
                .unwrap_or(0);
            if a != b {
                return (i32::from(a) - i32::from(b)) as u32;
            }
            if a == 0 {
                break;
            }
        }
        0
    }

    /// Unit-wise `wstrcmp` over two guest wide strings.
    fn compare_wide(&self, lhs: u32, rhs: u32, limit: u32) -> u32 {
        for index in 0..limit {
            let at = index.wrapping_mul(2);
            let a = self.memory.read16(lhs.wrapping_add(at)).unwrap_or(0);
            let b = self.memory.read16(rhs.wrapping_add(at)).unwrap_or(0);
            if a != b {
                return (i32::from(a) - i32::from(b)) as u32;
            }
            if a == 0 {
                break;
            }
        }
        0
    }

    /// Copy a NUL-terminated byte string and return the bytes copied, not
    /// counting the terminator.
    fn copy_narrow(&mut self, dst: u32, src: u32, limit: u32) -> u32 {
        let length = self.guest_strlen(src, limit);
        let mut buffer = vec![0u8; length as usize];
        self.memory.read_bytes(src, &mut buffer);
        buffer.push(0);
        self.memory.write_bytes(dst, &buffer).ok();
        length
    }

    /// Length in bytes of a NUL-terminated guest byte string.
    fn guest_strlen(&self, ptr: u32, max: u32) -> u32 {
        (0..max)
            .take_while(|i| {
                matches!(
                    self.memory.read8(ptr.wrapping_add(*i)),
                    Ok(byte) if byte != 0
                )
            })
            .count() as u32
    }

    /// Length in UCS-2 units of a NUL-terminated guest wide string.
    fn guest_wstrlen(&self, ptr: u32, max: u32) -> u32 {
        (0..max)
            .take_while(|i| {
                matches!(
                    self.memory.read16(ptr.wrapping_add(i.wrapping_mul(2))),
                    Ok(unit) if unit != 0
                )
            })
            .count() as u32
    }

    /// Read a NUL-terminated guest byte string, capped at `max` bytes.
    fn read_guest_cstr(&self, ptr: u32, max: usize) -> String {
        String::from_utf8_lossy(&self.read_guest_bytes(ptr, max)).into_owned()
    }

    /// Read a NUL-terminated guest UCS-2 path.
    fn read_guest_ucs2_path(&self, ptr: u32, max_units: usize) -> String {
        let mut units = Vec::new();
        for i in 0..max_units {
            match self.memory.read16(ptr + (i * 2) as u32) {
                Ok(0) | Err(_) => break,
                Ok(w) => units.push(w),
            }
        }
        String::from_utf16_lossy(&units)
    }

    /// Read a guest file path, accepting either encoding.
    ///
    /// `vm_file_*` declares a `VMWSTR` (UCS-2) path and every SDK-era title
    /// passes one, but VRE 1.x titles hand over the narrow string their own C
    /// runtime produced. The two are told apart by content: a UCS-2 path made
    /// of Latin characters carries a zero high byte after every unit, so its
    /// narrow reading stops after one character, while a narrow path stays
    /// printable throughout. When both readings are plausible the file system
    /// decides, and a name that exists nowhere is taken as narrow.
    fn read_guest_path(&self, ptr: u32, max_units: usize) -> String {
        let wide = self.read_guest_ucs2_path(ptr, max_units);
        let narrow = self.read_guest_cstr(ptr, max_units * 2);
        if narrow.is_empty() || wide == narrow {
            return wide;
        }
        if !narrow.bytes().all(|byte| (0x20..0x7F).contains(&byte)) {
            return wide;
        }
        if narrow.len() <= 1 && wide.chars().count() > 1 {
            return wide;
        }
        if self.vfs.exists(&narrow) {
            return narrow;
        }
        if self.vfs.exists(&wide) {
            return wide;
        }
        narrow
    }

    /// Write a UCS-2 LE string (with terminator) and return the byte count.
    fn write_guest_ucs2(&mut self, ptr: u32, text: &str, max_units: usize) -> usize {
        let mut le = Vec::new();
        for (units, unit) in text.encode_utf16().enumerate() {
            if units + 1 >= max_units {
                break;
            }
            le.extend_from_slice(&unit.to_le_bytes());
        }
        le.extend_from_slice(&[0, 0]);
        if self.memory.write_bytes(ptr, &le).is_err() {
            return 0;
        }
        le.len()
    }

    /// Write one `vm_find_*` result and advance `cursor`.
    ///
    /// `ext` selects `vm_fileinfo_ext` (8.3 name, extension, full name,
    /// attributes, size) instead of the plain `vm_fileinfo_t` (full name,
    /// size). Both are declared in vmio.h.
    fn fill_fileinfo(
        &mut self,
        ext: bool,
        info: u32,
        matches: &[(String, u32)],
        cursor: &mut usize,
    ) {
        let Some((path, size)) = matches.get(*cursor).cloned() else {
            return;
        };
        *cursor += 1;
        if info == 0 {
            return;
        }
        // The guest passes paths in the firmware's drive-letter form; keep
        // that shape so names it echoes back resolve to the same file.
        let guest_path = format!("A:\\{}", path.replace('/', "\\"));
        if ext {
            let name = path.rsplit('/').next().unwrap_or(&path);
            let (stem, suffix) = match name.rsplit_once('.') {
                Some((stem, suffix)) => (stem, suffix),
                None => (name, ""),
            };
            let mut head = [0u8; 8];
            for (slot, byte) in head.iter_mut().zip(stem.bytes()) {
                *slot = byte;
            }
            let mut tail = [0u8; 3];
            for (slot, byte) in tail.iter_mut().zip(suffix.bytes()) {
                *slot = byte;
            }
            let _ = self.memory.write_bytes(info, &head);
            let _ = self.memory.write_bytes(info + 8, &tail);
            self.write_guest_ucs2(info + 12, &guest_path, 260);
            let _ = self.memory.write32(info + 532, 0);
            let _ = self.memory.write32(info + 536, size);
        } else {
            self.write_guest_ucs2(info, &guest_path, 260);
            let _ = self.memory.write32(info + 520, size);
        }
    }

    /// Read a NUL-terminated guest byte string as raw bytes.
    fn read_guest_bytes(&self, ptr: u32, max: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for i in 0..max {
            match self.memory.read8(ptr + i as u32) {
                Ok(0) | Err(_) => break,
                Ok(b) => out.push(b),
            }
        }
        out
    }

    /// Handle a guest call into the magic API region.
    ///
    /// Slot 0 is the bootstrap symbol `vm_get_sym_entry`: it takes a
    /// byte-string symbol name in R0 and returns the callable slot address
    /// in R0, resuming at LR. Every other slot halts the machine with the
    /// symbol name until the host implementation lands — that name is the
    /// work queue for the API bridge.
    fn dispatch_api(&mut self, call: ApiCall) -> ApiDispatch {
        let name = self.api.name_of(call.slot).unwrap_or("unknown").to_owned();
        log::info!(
            "API[{}] {} caller={:#x} r0={:#x} r1={:#x} r2={:#x} r3={:#x}",
            self.frames,
            name,
            self.cpu.regs[14],
            call.r0,
            call.r1,
            call.r2,
            call.r3
        );
        let result = self.dispatch_api_impl(call, &name);
        log::info!(
            "RET[{}] {} -> r0={:#x}",
            self.frames,
            name,
            self.cpu.regs[0]
        );
        result
    }

    fn dispatch_api_impl(&mut self, call: ApiCall, name: &str) -> ApiDispatch {
        let name = name.to_owned();

        // Screen-addressed draws need a canvas to land on before the first
        // one arrives; see `DRAWS_TO_SCREEN`.
        if self.layers.is_empty() && DRAWS_TO_SCREEN.contains(&name.as_str()) {
            self.ensure_primary_canvas();
        }

        match name.as_str() {
            // vm_reg_sysevt_callback(VM_SYS_EVT_CB_FUNC cb) -> success.
            // The firmware drives the registered handler with the event
            // ids in vm_msg (CREATE and PAINT on startup).
            "vm_reg_sysevt_callback" => {
                self.sysevt_handler = Some(call.r0);
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_reg_keyboard_callback(VM_KEY_EVT_CB_FUNC cb) -> success.
            // Key events are dispatched through this handler; input
            // synthesis lands with the interactive frontend.
            "vm_reg_keyboard_callback" => {
                self.keyboard_handler = Some(call.r0);
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // strtoi(const char* str) -> parsed integer. C atoi/strtol
            // semantics: skip leading whitespace, optional sign, decimal
            // digits; stops at the first non-digit.
            "strtoi" => {
                let text = self.read_guest_bytes(call.r0, 64);
                let text = String::from_utf8_lossy(&text);
                let trimmed = text.trim_start();
                let (negative, digits) = match trimmed.as_bytes().first() {
                    Some(b'-') => (true, &trimmed[1..]),
                    Some(b'+') => (false, &trimmed[1..]),
                    _ => (false, trimmed),
                };
                let mut value: i64 = 0;
                for b in digits.bytes() {
                    if !b.is_ascii_digit() {
                        break;
                    }
                    value = (value * 10 + i64::from(b - b'0')).min(i64::from(i32::MAX));
                }
                self.cpu.regs[0] = if negative {
                    (-(value)) as u32
                } else {
                    value as u32
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_res_init(...) -> success; resource fetching lands with
            // the vm_res_get implementation (resource blob wiring).
            "vm_res_init" => {
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Heap family: bump allocator over the boot heap region.
            // vm_malloc(VMINT size) / vm_calloc(VMINT size) -> ptr or 0.
            // The request is satisfied in full or rejected: handing back a
            // smaller block than asked for would let the guest write past
            // the end of it.
            "vm_global_malloc" | "vm_malloc" | "vm_calloc" => {
                let size = call.r0;
                let limit = self.api_scratch();
                let ptr = self.guest_alloc(size, limit);
                if name == "vm_calloc" && ptr != 0 {
                    let zeros = vec![0u8; size as usize];
                    let _ = self.memory.write_bytes(ptr, &zeros);
                }
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_free(VMVOID ptr) -> 0. The block goes back on the free list
            // so a title that cycles through full-screen canvases does not
            // exhaust the 1 MiB guest heap.
            "vm_free" | "vm_global_free" => {
                self.guest_free(call.r0);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_realloc(VMVOID ptr, VMINT size): bump semantics copy the
            // old block forward when growing.
            "vm_realloc" => {
                let size = call.r1;
                let old_ptr = call.r0;
                let limit = self.api_scratch();
                let ptr = if self.heap_cursor + size <= limit {
                    let p = self.heap_cursor;
                    self.heap_cursor += (size + 3) & !3;
                    let mut bytes = vec![0u8; size as usize];
                    if old_ptr != 0 {
                        for (offset, slot) in bytes.iter_mut().enumerate() {
                            if let Ok(b) = self.memory.read8(old_ptr + offset as u32) {
                                *slot = b;
                            }
                        }
                    }
                    let _ = self.memory.write_bytes(p, &bytes);
                    p
                } else {
                    0
                };
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_reg_pen_callback(VM_PEN_EVT_CB_FUNC cb) -> success.
            // Touch/pen events land with the interactive frontend.
            "vm_reg_pen_callback" => {
                self.pen_handler = Some(call.r0);
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Encoding conversion: GB2312/GBK bytes in R2 -> UCS-2 LE
            // written to the buffer in R0, capped by the size in R1.
            // Returns the number of converted characters.
            "vm_gb2312_to_ucs2" => {
                let cap = call.r1.min(1024) as usize;
                let src = self.read_guest_bytes(call.r2, cap);
                let (decoded, _, _) = encoding_rs::GB18030.decode(&src);
                let units: Vec<u16> = decoded.encode_utf16().collect();
                let mut le = Vec::with_capacity(units.len() * 2 + 2);
                for u in &units {
                    le.extend_from_slice(&u.to_le_bytes());
                }
                le.extend_from_slice(&[0, 0]);
                if self.memory.write_bytes(call.r0, &le).is_err() {
                    return ApiDispatch::Halt(HaltReason::Fault {
                        addr: call.r0,
                        kind: "gb2312_to_ucs2 output buffer outside RAM".to_owned(),
                    });
                }
                self.cpu.regs[0] = units.len() as u32;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_open(VMWSTR path, VMINT mode) -> handle or -1.
            // A missing read-mode file reports failure so the game takes
            // its create path; write/create modes always succeed.
            // vm_wstrlen / vm_wstrcpy / vm_wstrcmp: the wide-string trio from
            // vmstdlib.h. Copies always NUL-terminate and report the
            // character count, matching the reference runtime.
            "vm_wstrlen" => {
                let text = self.read_guest_ucs2_path(call.r0, 4096);
                self.cpu.regs[0] = text.chars().count() as u32;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_wstrcpy" => {
                let text = self.read_guest_ucs2_path(call.r1, 4096);
                let mut le: Vec<u8> = Vec::with_capacity(text.len() * 2 + 2);
                for unit in text.encode_utf16() {
                    le.extend_from_slice(&unit.to_le_bytes());
                }
                le.extend_from_slice(&[0, 0]);
                let ok = self.memory.write_bytes(call.r0, &le).is_ok();
                self.cpu.regs[0] = if ok {
                    text.chars().count() as u32
                } else {
                    u32::MAX
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_wstrcmp" => {
                let lhs = self.read_guest_ucs2_path(call.r0, 4096);
                let rhs = self.read_guest_ucs2_path(call.r1, 4096);
                let value = match lhs.cmp(&rhs) {
                    std::cmp::Ordering::Less => u32::MAX,
                    std::cmp::Ordering::Equal => 0,
                    std::cmp::Ordering::Greater => 1,
                };
                self.cpu.regs[0] = value;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_chset_convert(from_chset, to_chset, const char *src,
            // char *dst, VMINT dst_size). The charset ids are the runtime's
            // own numbering, recovered from the pairs titles actually ask
            // for; an unknown pair reports a parameter error rather than
            // silently producing text in the wrong encoding.
            "vm_chset_convert" => {
                let from = call.r0;
                let to = call.r1;
                let src = call.r2;
                let dst = call.r3;
                let dst_size = self.stack_word(0).unwrap_or(0);
                log::trace!(
                    "chset_convert {from} -> {to} src={src:#010x} dst={dst:#010x} \
                     size={dst_size} head={:02x?}",
                    self.read_guest_bytes(src, 24)
                );
                let value = match self.decode_chset(from, src, 4096) {
                    Some(text) => self.encode_chset(to, dst, dst_size, &text),
                    None => u32::MAX,
                };
                self.cpu.regs[0] = value;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_open(VMWSTR path, VMINT mode) -> handle or -1.
            // A missing read-mode file reports failure so the game takes
            // its create path; write/create modes always succeed.
            "vm_file_open" => {
                let path = self.read_guest_path(call.r0, 260);
                let mode = call.r1;
                if !self.vfs.exists(&path) && path.to_ascii_lowercase().ends_with(".res") {
                    let archive_name = Self::exec_filename(&self.package) + ".res";
                    if self.vfs.debug_key(&path) == self.vfs.debug_key(&archive_name) {
                        if let Some(data) = self
                            .package
                            .resources
                            .standalone_archive(self.package.resource_bytes())
                        {
                            self.vfs.insert_virtual(&path, data);
                        }
                    }
                }
                let exists = self.vfs.exists(&path);
                log::trace!(
                    "file_open path={:?} mode={} exists={} key={:?}",
                    path,
                    mode,
                    exists,
                    self.vfs.debug_key(&path)
                );
                let handle = if !exists && mode & 1 != 0 {
                    // Read-only open of a missing file fails.
                    u32::MAX
                } else {
                    if !exists {
                        self.vfs.write(&path, Vec::new());
                    }
                    let id = self.next_handle;
                    self.next_handle += 1;
                    self.handles.insert(id, OpenFile { path, pos: 0 });
                    id
                };
                self.cpu.regs[0] = handle;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_close(VMFILE handle) -> success flag.
            "vm_file_close" => {
                self.handles.remove(&call.r0);
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_commit(VMFILE handle) -> 0 on success.
            // VRE reports file errors as negative values, so success is 0.
            // The backing store is written through on every call, which
            // makes the flush a no-op.
            "vm_file_commit" => {
                let ok = self.handles.contains_key(&call.r0);
                self.cpu.regs[0] = if ok { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_read(VMFILE h, void* data, VMUINT length,
            // VMUINT* nread) -> bytes read, also stored through nread.
            "vm_file_read" => {
                log::trace!("file_read h={} buf={:#x} len={}", call.r0, call.r1, call.r2);
                let read = self
                    .handles
                    .get_mut(&call.r0)
                    .and_then(|f| self.vfs.read_range(&f.path, f.pos, call.r2 as usize));
                match read {
                    Some(bytes) => {
                        self.memory.write_bytes(call.r1, &bytes).ok();
                        if call.r3 != 0 {
                            let _ = self.memory.write32(call.r3, bytes.len() as u32);
                        }
                        if let Some(f) = self.handles.get_mut(&call.r0) {
                            f.pos += bytes.len() as u32;
                        }
                        self.cpu.regs[0] = bytes.len() as u32;
                    }
                    None => self.cpu.regs[0] = u32::MAX,
                }
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_write(VMFILE h, void* data, VMUINT length,
            // VMUINT* written) -> bytes written, also stored through
            // written.
            "vm_file_write" => {
                let mut buf = vec![0u8; call.r2 as usize];
                self.memory.read_bytes(call.r1, &mut buf);
                let written = self
                    .handles
                    .get_mut(&call.r0)
                    .map(|f| {
                        self.vfs.write_range(&f.path, f.pos, &buf);
                        f.pos += buf.len() as u32;
                        buf.len() as u32
                    })
                    .unwrap_or(u32::MAX);
                if call.r3 != 0 {
                    let _ = self.memory.write32(call.r3, written);
                }
                self.cpu.regs[0] = written;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_getsize(VMFILE h) -> file size in bytes.
            "vm_file_getsize" => {
                log::debug!(
                    "GETSIZE: handle={} -> {:?}",
                    call.r0,
                    self.handles.get(&call.r0).map(|f| &f.path)
                );
                let size = self
                    .handles
                    .get(&call.r0)
                    .and_then(|f| self.vfs.size_of(&f.path));
                self.cpu.regs[0] = size.unwrap_or(u32::MAX);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_drawtext(VMINT canvas, VMINT y?, VMWSTR text, ...)
            // Observed on TanChiShe: r0=canvas 0, r1=60, r2=UCS-2 text.
            // Canvas 0 is drawn straight onto the screen framebuffer with
            // a white default color until the color parameter is
            // calibrated.
            // vm_graphic_create_layer(VMINT x, VMINT y, VMINT w, VMINT h,
            // VMINT trans_color) -> layer handle (0 = primary screen
            // canvas, 1 = secondary buffer, -1 = full).
            "vm_graphic_create_layer" | "vm_graphic_create_layer_ex" => {
                let (x, y) = (call.r0 as i16, call.r1 as i16);
                let (w, h) = (call.r2 as u16, call.r3 as u16);
                // The `_ex` variant carries the same geometry in the first
                // four arguments and adds the transparent colour further
                // down the stack; the plain call puts it at stack word 0.
                let tc = self.stack_word(0).unwrap_or(u32::MAX);
                let canvas_pixels = if name == "vm_graphic_create_layer_ex" {
                    self.stack_word(2)
                        .and_then(|canvas| self.image_surface_extent(canvas))
                        .filter(|&(_, stride, height)| {
                            stride == i32::from(w) && height >= i32::from(h)
                        })
                        .map(|(ptr, _, _)| ptr)
                } else {
                    None
                };
                let handle = self.add_layer(x, y, w, h, tc, canvas_pixels);
                self.cpu.regs[0] = handle;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_blt_layer_count() -> layers available to the
            // blitter. Titles use it to decide whether a separate back buffer
            // is affordable before creating one.
            "vm_graphic_get_blt_layer_count" => {
                self.cpu.regs[0] = self.layers.len() as u32;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_layer_buffer(VMINT handle) -> guest RGB565
            // canvas pointer, or 0 for an invalid handle.
            "vm_graphic_get_layer_buffer" => {
                let handle = call.r0 as usize;
                let ptr = if let Some(layer) = self.layers.get_mut(handle) {
                    layer.guest_buf_used = true;
                    layer.guest_buf
                } else {
                    0
                };
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_flush_buffer([buf, handle]) -> 0. MRE's direct-draw
            // present. The guest canvas is read back once per frame before
            // compositing (see `flush_guest_canvases`), so this only has to
            // acknowledge: doing the read-back here would cost a full
            // framebuffer copy on every call, and titles call it per
            // primitive.
            "vm_graphic_flush_buffer"
            | "vm_graphic_flush_screen"
            | "vm_graph_flush_buffer"
            | "vm_graph_flush_screen" => {
                // Presenting from inside the paint handler is how the VRE
                // paint-loop titles ask for the next frame.
                if self.paint_active {
                    self.paint_requested = true;
                }
                self.has_presented = true;
                self.flush_guest_canvases(None);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_buffer(VMINT handle) -> guest RGB565 canvas
            // pointer. This is the direct-draw path MRE titles use for
            // whole-frame rendering, and they write through the result
            // without checking it, so an unknown handle resolves to the
            // primary canvas instead of returning NULL.
            "vm_graphic_get_buffer" => {
                let handle = call.r0 as usize;
                let ptr = if self.layers.get(handle).is_some() {
                    let layer = &mut self.layers[handle];
                    layer.guest_buf_used = true;
                    layer.guest_buf
                } else {
                    self.lend_primary_canvas()
                };
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_canvas_buffer(VMINT canvas) -> same buffer as
            // above; the VRE spelling used by resource-driven titles.
            "vm_graphic_get_canvas_buffer" => {
                // A canvas handed out by vm_graphic_load_image is already the
                // buffer the firmware would return; only unknown handles fall
                // back to the primary screen canvas.
                let ptr = if self.image_by_canvas(call.r0).is_some() {
                    call.r0
                } else {
                    self.lend_primary_canvas()
                };
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- VRE 1.x spellings ---------------------------------------
            // The older SDK exposed the same queries with a `graph_` prefix
            // and no handle argument; the answers are identical.
            "vm_graph_get_buffer" => {
                self.cpu.regs[0] = self.lend_primary_canvas();
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graph_clean(buf, color) clears the entire target canvas.
            "vm_graph_clean" => {
                if let Some((ptr, width, height)) = self.surface_extent(call.r0) {
                    let buffer = if ptr == 0 { call.r0 } else { ptr };
                    self.guest_rect(buffer, 0, 0, width, height, call.r1 as u16, true, 0);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graph_get_screen_width" => {
                self.cpu.regs[0] = u32::from(self.screen.width());
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graph_get_screen_height" => {
                self.cpu.regs[0] = u32::from(self.screen.height());
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graph_get_string_width" => {
                let text = self.read_guest_ucs2_path(call.r0, 256);
                let mut width: u32 = 0;
                for ch in text.chars() {
                    if ch.is_control() {
                        continue;
                    }
                    if let Some(glyph) = unifont::get_glyph(ch) {
                        width += glyph.get_width() as u32;
                    }
                }
                self.cpu.regs[0] = width;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // The VRE clip initialiser takes no arguments and simply restores
            // the full-screen clip rectangle.
            "vm_graph_initialize_clip_rect" | "vm_dd_reset_clip_rect" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // The VRE text clip uses signed edges with exclusive right and bottom.
            "vm_graphic_set_text_clip" => {
                self.text_clip = Some(TextClip {
                    left: call.r0 as i32,
                    top: call.r1 as i32,
                    right: call.r2 as i32,
                    bottom: call.r3 as i32,
                });
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graphic_reset_text_clip" => {
                self.text_clip = None;
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graph_drawtext(VMINT x, VMINT y, VMWSTR s, VMINT len,
            // VMINT color): the colour is the fifth argument, so it arrives
            // on the stack.
            "vm_graph_drawtext" => {
                let text = self.read_guest_ucs2_path(call.r2, call.r3.min(1024) as usize);
                let color = self.stack_word(0).unwrap_or(u32::from(self.global_color)) as u16;
                self.ensure_primary_canvas();
                self.draw_text_at(
                    self.active_layer as u32,
                    &text,
                    call.r0 as i16 as i32,
                    call.r1 as i16 as i32,
                    color,
                );
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_drawline(x1, y1, x2, y2, color) draws on the active
            // layer; the colour is the fifth argument.
            "vm_graphic_drawline" => {
                let color = self.stack_word(0).unwrap_or(u32::from(self.global_color)) as u16;
                self.draw_legacy_line(
                    0,
                    call.r0 as i16 as i32,
                    call.r1 as i16 as i32,
                    call.r2 as i16 as i32,
                    call.r3 as i16 as i32,
                    color,
                );
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_character_height() -> glyph cell height. The
            // embedded unifont draws on a 16-pixel grid, which is what
            // get_string_height reports as well.
            "vm_graphic_get_character_height" | "vm_graph_get_character_height" => {
                self.cpu.regs[0] = u32::from(GLYPH_HEIGHT);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_set_clip(VMINT handle, ...): clipping rect; the
            // full-canvas rendering ignores it for now, success shaped.
            "vm_graphic_set_clip" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_dd_initialize_clip_rect(VMINT x, VMINT y, VMINT w, VMINT h):
            // the direct-draw clip rectangle. Every draw path here clamps to
            // the canvas bounds, so accepting the call is enough.
            "vm_dd_initialize_clip_rect" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_dd_set_clip(VMINT x, VMINT y, VMINT w, VMINT h): the clip
            // rectangle of the direct-draw path. Every primitive clamps to
            // its surface, so the request is accepted rather than tracked.
            "vm_dd_set_clip" | "vm_dd_reset_clip" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_dd_active_layer(VMINT handle) -> the handle now receiving
            // the direct-draw primitives.
            "vm_dd_active_layer" => {
                self.ensure_layer(call.r0);
                if !self.layers.is_empty() {
                    self.active_layer = (call.r0 as usize).min(self.layers.len() - 1);
                }
                self.cpu.regs[0] = self.active_layer as u32;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_dd_line(VMBYTE* buf, VMINT x1, VMINT y1, VMINT x2, VMINT y2,
            // VMINT color): two coordinates and the colour arrive on the
            // stack under the AAPCS. A null buffer means the active layer.
            "vm_dd_line" => {
                let (x1, y1) = (call.r1 as i16 as i32, call.r2 as i16 as i32);
                let (x2, y2) = (
                    call.r3 as i16 as i32,
                    self.stack_word(0).unwrap_or(0) as i16 as i32,
                );
                let color = self.stack_word(1).unwrap_or(u32::from(self.global_color)) as u16;
                self.draw_legacy_line(call.r0, x1, y1, x2, y2, color);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_drawrect(VMINT x, VMINT y, VMINT w, VMINT h,
            // VMINT color) -> VM_GDI_SUCCEED: filled rectangle on the active
            // layer, the VRE 1.x replacement for fillrect.
            "vm_graphic_drawrect" => {
                let (x, y) = (call.r0 as i16 as i32, call.r1 as i16 as i32);
                let (w, h) = (call.r2 as i16 as i32, call.r3 as i16 as i32);
                let color = self.stack_word(0).unwrap_or(u32::from(self.global_color)) as u16;
                self.ensure_primary_canvas();
                if let Some(layer) = self.layers.get_mut(self.active_layer) {
                    CanvasMut {
                        buffer: &mut layer.buffer,
                        width: layer.w,
                        height: layer.h,
                    }
                    .fill(x, y, w, h, color);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_fill_ellipse_ex(handle, x, y, w, h, color, ...):
            // a solid ellipse, used for balls, gauges and round buttons.
            "vm_graphic_fill_ellipse_ex" => {
                self.ensure_layer(call.r0);
                let (x, y) = (call.r1 as i16 as i32, call.r2 as i16 as i32);
                let (w, h) = (
                    call.r3 as i16 as i32,
                    self.stack_word(0).unwrap_or(0) as i16 as i32,
                );
                let color = self.stack_word(1).unwrap_or(u32::from(self.global_color)) as u16;
                if let Some(layer) = self.layers.get_mut(self.active_layer) {
                    CanvasMut {
                        buffer: &mut layer.buffer,
                        width: layer.w,
                        height: layer.h,
                    }
                    .ellipse(x, y, w, h, color);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_fillrect(VMINT handle, VMINT x, VMINT y, VMINT w,
            // VMINT h, VMINT color) — 6 args, so h and color arrive on the
            // stack under the AAPCS.
            "vm_graphic_fillrect" => {
                let x = call.r1 as u16;
                let y = call.r2 as u16;
                let w = call.r3 as u16;
                let h = self.stack_word(0).unwrap_or(0) as u16;
                let color = self.stack_word(1).unwrap_or(0) as u16;
                if let Some(layer) = self.layers.get_mut(self.active_layer) {
                    let x2 = x.saturating_add(w).min(layer.w);
                    let y2 = y.saturating_add(h).min(layer.h);
                    for py in y..y2 {
                        for px in x..x2 {
                            layer.buffer
                                [usize::from(py) * usize::from(layer.w) + usize::from(px)] = color;
                        }
                    }
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_string_height(VMWSTR str) -> glyph height (16).
            "vm_graphic_get_string_height" => {
                self.cpu.regs[0] = 16;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_string_width(VMWSTR str) -> pixel width.
            "vm_graphic_get_string_width" => {
                let text = self.read_guest_ucs2_path(call.r0, 256);
                let mut width: u32 = 0;
                for ch in text.chars() {
                    if ch.is_control() {
                        continue;
                    }
                    if let Some(glyph) = unifont::get_glyph(ch) {
                        width += glyph.get_width() as u32;
                    }
                }
                self.cpu.regs[0] = width;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_flush_layer(VMINT* handles, VMINT count) presents the
            // listed layers in order. The nonblocking form uses the same list.
            "vm_graphic_flush_layer" | "vm_graphic_flush_layer_non_block" => {
                // Presenting from inside the paint handler asks for the next
                // frame, exactly like `vm_graphic_flush_buffer`.
                if self.paint_active {
                    self.paint_requested = true;
                }
                let count = call.r1.min(MAX_LAYERS as u32);
                let handles: Vec<usize> = (0..count)
                    .filter_map(|index| {
                        let addr = call.r0.checked_add(index * 4)?;
                        let handle = self.memory.read32(addr).ok()? as usize;
                        (handle < self.layers.len()).then_some(handle)
                    })
                    .collect();
                log::trace!("flush_layer {handles:?}");
                self.cpu.regs[0] = if handles.is_empty() {
                    u32::MAX
                } else {
                    self.has_presented = true;
                    self.flush_guest_canvases(Some(&handles));
                    0
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_create_timer(VMINT period_ms, VM_TIMER_CB_FUNC cb) ->
            // timer handle. The callback fires with the handle each period.
            "vm_create_timer" => {
                self.cpu.regs[0] = self.add_timer(call.r0, call.r1);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_active_layer(VMINT handle) -> new active layer.
            "vm_graphic_active_layer" => {
                self.active_layer = (call.r0 as usize).min(self.layers.len().saturating_sub(1));
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_delete_layer(VMINT handle) -> success.
            "vm_graphic_delete_layer" => {
                let h = call.r0 as usize;
                if h < self.layers.len() && (h > 0 || !self.implicit_primary) {
                    let layer = self.layers.remove(h);
                    self.free_layer_canvas(layer);
                    if h < self.active_layer {
                        self.active_layer -= 1;
                    }
                    self.active_layer = self.active_layer.min(self.layers.len().saturating_sub(1));
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_drawtext(VMINT x, VMINT y, VMWSTR s, VMINT len,
            // VMINT color) draws on the active layer at a *signed* position:
            // titles centre their strings by passing a negative x and scroll
            // them by advancing it. `len` counts wide characters and the
            // colour arrives on the stack.
            "vm_graphic_drawtext" => {
                let x = call.r0 as i16 as i32;
                let y = call.r1 as i16 as i32;
                let units = if call.r3 == 0 {
                    256
                } else {
                    (call.r3 as usize).min(256)
                };
                let text = self.read_guest_ucs2_path(call.r2, units);
                let color = self
                    .stack_word(0)
                    .map(|c| c as u16)
                    .filter(|c| *c != 0)
                    .unwrap_or(0xFFFF);
                log::trace!(
                    "drawtext at ({x}, {y}) color={color:#06x} len={} text={text:?}",
                    call.r3
                );
                // The firmware composes layers to the screen after each
                // PAINT, so draw calls land in the host layer buffer.
                self.draw_text_at(0, &text, x, y, color);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Guest paths are UCS-2; mkdir on the in-memory VFS is a
            // success-shaped no-op (directories materialize on first write).
            "vm_file_mkdir" => {
                let path = self.read_guest_path(call.r0, 260);
                warn!("vm_file_mkdir({:?}) -> ok (in-memory VFS)", path);
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Screen geometry queries: the guest sizes its buffers from
            // these before drawing anything.
            "vm_graphic_get_screen_width" => {
                self.cpu.regs[0] = u32::from(self.screen.width());
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graphic_get_screen_height" => {
                self.cpu.regs[0] = u32::from(self.screen.height());
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // File-system drive identifiers. Both SDK generations report the
            // drive *letter* as a character, and the reference firmware
            // answers 'e' for the removable card and 'c' for the phone's own
            // storage; the letters are what the guest folds into its path
            // templates, so they are not interchangeable with 'A'/'C'.
            // The SDK returns a drive letter. The guest builds the path.
            "vm_get_removeable_driver" | "vm_get_removable_driver" => {
                self.cpu.regs[0] = u32::from(b'e');
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_system_driver" => {
                self.cpu.regs[0] = u32::from(b'c');
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_disk_free_space(void) -> free bytes on the drive.
            "vm_get_disk_free_space" => {
                self.cpu.regs[0] = 0x4000_0000; // 1 GiB reported free
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- canvases, layers, text ---------------------------------
            // vm_graphic_get_frame_number(VMINT_CANVAS) -> frames in the
            // canvas. Decoded images here keep frame 0 only, so a known
            // canvas reports one frame; an unknown handle reports none,
            // which is what the firmware answers for memory it does not own.
            "vm_graphic_get_frame_number" => {
                self.cpu.regs[0] = if self.image_by_canvas(call.r0).is_some() {
                    1
                } else {
                    0
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_clear_layer_bg(VMINT handle) -> 0. The layer is
            // filled with its transparent key so that a cleared layer reads
            // as background when it is composited; negative handles mean the
            // active layer, as in the other layer calls.
            "vm_graphic_clear_layer_bg" => {
                let handle = if (call.r0 as i32) < 0 {
                    self.active_layer
                } else {
                    call.r0 as usize
                };
                let mut cleared = false;
                if let Some(layer) = self.layers.get_mut(handle) {
                    let key = if layer.transparent_color <= u32::from(u16::MAX) {
                        layer.transparent_color as u16
                    } else {
                        0
                    };
                    layer.buffer.fill(key);
                    cleared = true;
                }
                self.cpu.regs[0] = if cleared { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_create_canvas(VMINT width, VMINT height) -> canvas
            // pointer. The block is shaped like a loaded image so the same
            // get_canvas_buffer / get_img_property / blt paths serve both.
            "vm_graphic_create_canvas" => {
                let canvas = self.create_canvas(call.r0 as u16, call.r1 as u16);
                self.cpu.regs[0] = canvas;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_create_canvas_cf(VMINT color_format, VMINT width,
            // VMINT height): the format argument only ever names RGB565 here.
            "vm_graphic_create_canvas_cf" => {
                let canvas = self.create_canvas(call.r1 as u16, call.r2 as u16);
                self.cpu.regs[0] = canvas;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_textout_to_layer(VMINT handle, VMINT x, VMINT y,
            // VMWSTR s, VMINT length) draws with the colour set through
            // vm_graphic_setcolor rather than a per-call argument.
            "vm_graphic_textout_to_layer" | "vm_graphic_textout_to_layer_by_baseline" => {
                let x = call.r1 as i16 as i32;
                let mut y = call.r2 as i16 as i32;
                let length = if name.ends_with("_by_baseline") {
                    let baseline = self.stack_word(1).unwrap_or(0) as i16 as i32;
                    y += baseline - (i32::from(GLYPH_HEIGHT) - 2);
                    self.stack_word(0).unwrap_or(0).min(512) as usize
                } else {
                    512
                };
                let text = self.read_guest_ucs2_path(call.r3, length);
                let color = self.global_color;
                log::trace!(
                    "textout_to_layer layer={} at ({x}, {y}) color={color:#06x} text={text:?}",
                    call.r0
                );
                self.draw_text_at(call.r0, &text, x, y, color);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_flatten_layer(VMINT* handles, VMINT count) merges
            // the listed layers into the active layer.
            "vm_graphic_flatten_layer" => {
                let count = call.r1 as usize;
                let handles = (0..count.min(MAX_LAYERS))
                    .map(|index| {
                        let addr = call.r0.checked_add(index as u32 * 4)?;
                        let handle = self.memory.read32(addr).ok()? as usize;
                        (handle < self.layers.len()).then_some(handle)
                    })
                    .collect::<Option<Vec<_>>>();
                self.cpu.regs[0] = match handles {
                    Some(handles)
                        if count > 0
                            && count == handles.len()
                            && self.active_layer < self.layers.len() =>
                    {
                        self.flatten_layers(&handles);
                        0
                    }
                    _ => u32::MAX,
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- capabilities this platform does not have -----------------
            // Each of these reports the failure a real phone without the
            // feature reports, instead of halting the guest. A halt here
            // would strand titles that merely *probe* for WiFi, storage or a
            // network before falling back to their offline path.
            "vm_is_support_wifi" | "vm_is_wifi_connected" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_https_register_wps_cntxt_and_callback" => {
                self.cpu.regs[0] = if call.r1 != 0 {
                    self.offline_https = Some(OfflineHttps {
                        channel_callback: call.r1,
                        pending_request: None,
                    });
                    0
                } else {
                    u32::MAX
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_https_send_set_channel_req" => {
                self.cpu.regs[0] = match &mut self.offline_https {
                    Some(https) if https.pending_request.is_none() => {
                        https.pending_request = Some(call.r0);
                        0
                    }
                    _ => u32::MAX,
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_tcp_connect"
            | "vm_tcp_connect_nb"
            | "vm_asyn_http_req"
            | "vm_get_default_apn_info"
            | "vm_open_wap_url"
            | "vm_get_host_by_name" => {
                log::debug!("network service unavailable: {name}");
                self.cpu.regs[0] = u32::MAX;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_cancel_all_http_sessions" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_storage_open" | "vm_sm_load" | "vm_daemon_create_service" => {
                log::debug!("unsupported service: {name}");
                self.cpu.regs[0] = u32::MAX;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_create_sensor_instance" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_set_sensor_numeric_option(type, cb, ...): sampling options for
            // the sensor the guest already registered. Recorded and accepted;
            // no samples are produced on this host.
            "vm_set_sensor_numeric_option" => {
                log::debug!("sensor option: type={:#x} arg={:#x}", call.r0, call.r1);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- sensor services ------------------------------------
            // The accelerometer/tilt sensor family. This host has no motion
            // hardware to read, so a listen request is accepted and the
            // callback simply never fires; titles that gate their loop on
            // sensor samples fall back to their key-only path instead of
            // being stranded on an unimplemented call.
            "vm_srv_sensor_start_listen" | "vm_srv_sensor_stop_listen" => {
                log::debug!(
                    "sensor service: {name}(type={:#x}, arg={:#x})",
                    call.r0,
                    call.r1
                );
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_register_sensor_notify(VMINT type, VM_SENSOR_CB cb): the
            // callback is kept so a future sensor source can deliver to it.
            "vm_register_sensor_notify" | "vm_unregister_sensor_notify" => {
                if name == "vm_register_sensor_notify" && call.r1 != 0 {
                    self.sensor_handler = Some(call.r1);
                } else {
                    self.sensor_handler = None;
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // No platform daemon is present to create the requested service.
            "vm_create_service" => {
                self.service_requests = self.service_requests.saturating_add(1);
                log::debug!(
                    "service request {} unavailable ({:#x}/{:#x})",
                    self.service_requests,
                    call.r0,
                    call.r1
                );
                self.cpu.regs[0] = u32::MAX;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_destroy_service" | "vm_pmng_state" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Application-manager query: no other package is installed in
            // this machine's package store, which is what the firmware
            // answers for an unknown name.
            "vm_appmgr_is_installed" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_appmgr_get_installed_list" => {
                self.cpu.regs[0] = if self.memory.write32(call.r2, 0).is_ok() {
                    0
                } else {
                    u32::MAX
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_gmobi_ua() -> the runtime's HTTP user-agent string. The
            // string lives in the platform-owned scratch block, matching the
            // other calls that hand the guest a borrowed pointer.
            "vm_get_gmobi_ua" => {
                let slot = self.next_api_string_slot();
                let ua = b"VRE/1.0 (VxpEmu)\0";
                let _ = self.memory.write_bytes(slot, ua);
                self.cpu.regs[0] = slot;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_http_free_handle(VMINT handle): the request was never
            // started (no network stack), so there is nothing to release.
            "vm_http_free_handle" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_audio_suspend_bg_play"
            | "vm_audio_resume_bg_play"
            | "vm_audio_pause_bg_play"
            | "vm_audio_stop_bg_play"
            | "vm_audio_stop"
            | "vm_audio_set_bg_play_volume"
            | "vm_get_sys_scene"
            | "vm_mul_lang_init"
            | "vm_init_window_system"
            | "vm_graph_initialize"
            | "vm_graph_release_surface" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_selector_run" => {
                if call.r0 == 0 && call.r2 != 0 && self.file_selection.is_none() {
                    let directory = self.read_guest_path(call.r1, 260);
                    let normalized_directory = self.vfs.debug_key(&directory);
                    let normalized = normalized_directory.trim_end_matches('/');
                    let pattern = if normalized.is_empty() {
                        "*".to_owned()
                    } else {
                        format!("{normalized}/*")
                    };
                    let executable = self.vfs.resolve(&Self::exec_filename(&self.package));
                    let files = self
                        .vfs
                        .find(&pattern)
                        .into_iter()
                        .map(|(path, _)| path)
                        .filter(|path| Some(path) != executable)
                        .collect();
                    self.file_selection = Some(FileSelection::Browsing {
                        callback: call.r2,
                        files,
                        index: 0,
                    });
                    self.cpu.regs[0] = 0;
                } else {
                    log::debug!("file selector unavailable for type {:#x}", call.r0);
                    self.cpu.regs[0] = u32::MAX;
                }
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_memcpy(void* dst, const void* src, VMUINT len) -> dst. The
            // firmware exposes it because the guest links against the
            // platform C library rather than carrying its own.
            "vm_memcpy" => {
                let mut buf = vec![0u8; call.r2 as usize];
                self.memory.read_bytes(call.r1, &mut buf);
                self.memory.write_bytes(call.r0, &buf).ok();
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_img_property_ex(void* data, VMINT len,
            // vm_graphic_imgprop* prop) -> 0 when the stream decodes, filling
            // in {width@0, height@4}. Unlike vm_graphic_get_img_property it
            // decodes the caller's bytes instead of describing a canvas.
            "vm_graphic_get_img_property_ex" => {
                let mut bytes = vec![0u8; call.r1.min(MAX_GUEST_IMAGE_BYTES as u32) as usize];
                self.memory.read_bytes(call.r0, &mut bytes);
                let value = match image::load_from_memory(&bytes) {
                    Ok(decoded) => {
                        let (width, height) = (decoded.width(), decoded.height());
                        let ok = self.memory.write32(call.r2, width).is_ok()
                            && self.memory.write32(call.r2 + 4, height).is_ok();
                        if ok {
                            0
                        } else {
                            u32::MAX
                        }
                    }
                    Err(_) => u32::MAX,
                };
                self.cpu.regs[0] = value;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_canvas_set_trans_color(VMINT_CANVAS canvas, VMINT
            // color) -> 0. The key is used when the canvas is blitted as an
            // image; canvases this machine did not hand out report failure.
            "vm_graphic_canvas_set_trans_color" => {
                let color = call.r1 as u16;
                let found = self
                    .images
                    .iter_mut()
                    .find(|entry| entry.canvas == call.r0)
                    .map(|entry| entry.transparent = color)
                    .is_some();
                self.cpu.regs[0] = if found { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_set_layer_clip(VMINT handle, VMINT x, VMINT y,
            // VMINT w, VMINT h): every primitive clamps to its canvas, so the
            // rectangle is accepted rather than tracked.
            "vm_graphic_set_layer_clip" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_rect_ex / vm_graphic_line_ex draw with the colour set
            // through vm_graphic_setcolor, on a layer handle.
            "vm_graphic_rect_ex" => {
                self.ensure_layer(call.r0);
                let color = self.global_color;
                let (x, y) = (call.r1 as i16 as i32, call.r2 as i16 as i32);
                let (w, h) = (
                    call.r3 as i16 as i32,
                    self.stack_word(0).unwrap_or(0) as i16 as i32,
                );
                if let Some(layer) = self.layers.get_mut(call.r0 as usize) {
                    let mut canvas = CanvasMut {
                        buffer: &mut layer.buffer,
                        width: layer.w,
                        height: layer.h,
                    };
                    canvas.rect(x, y, w, h, color);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graphic_line_ex" => {
                self.ensure_layer(call.r0);
                let color = self.global_color;
                let (x0, y0) = (call.r1 as i16 as i32, call.r2 as i16 as i32);
                let (x1, y1) = (
                    call.r3 as i16 as i32,
                    self.stack_word(0).unwrap_or(0) as i16 as i32,
                );
                if let Some(layer) = self.layers.get_mut(call.r0 as usize) {
                    let mut canvas = CanvasMut {
                        buffer: &mut layer.buffer,
                        width: layer.w,
                        height: layer.h,
                    };
                    canvas.line(x0, y0, x1, y1, color);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // The layer variant takes its color from vm_graphic_setcolor.
            "vm_graphic_roundrect"
            | "vm_graphic_roundrect_ex"
            | "vm_graphic_fill_roundrect"
            | "vm_graphic_fill_roundrect_ex" => {
                let (x, y) = (call.r1 as i16 as i32, call.r2 as i16 as i32);
                let (w, h) = (
                    call.r3 as i16 as i32,
                    self.stack_word(0).unwrap_or(0) as i16 as i32,
                );
                let radius = self.stack_word(1).unwrap_or(0) as i16 as i32;
                let color = if name.ends_with("_ex") {
                    self.global_color
                } else {
                    self.stack_word(2).unwrap_or(0) as u16
                };
                let fill = name.starts_with("vm_graphic_fill_");
                self.guest_rect(call.r0, x, y, w, h, color, fill, radius);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_fill_polygon(VMINT handle, vm_graphic_point* points,
            // VMINT count) fills the polygon those points enclose.
            "vm_graphic_fill_polygon" => {
                self.ensure_layer(call.r0);
                let mut points = Vec::new();
                for index in 0..call.r2.min(64) {
                    let x = self.memory.read32(call.r1 + index * 8).unwrap_or(0) as i16 as i32;
                    let y = self.memory.read32(call.r1 + index * 8 + 4).unwrap_or(0) as i16 as i32;
                    points.push((x, y));
                }
                let color = self.global_color;
                if let Some(layer) = self.layers.get_mut(call.r0 as usize) {
                    fill_polygon(&mut layer.buffer, layer.w, layer.h, &points, color);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_gradient_paint_rect(VMINT handle, VMINT x, VMINT y,
            // VMINT w, VMINT h, VMUINT16 from, VMUINT16 to, VMINT vertical):
            // paint a two-stop linear gradient. Offsets are the SDK's: the
            // rectangle comes in the first five arguments and the colours on
            // the stack.
            "vm_graphic_gradient_paint_rect" => {
                self.ensure_layer(call.r0);
                let (x, y) = (call.r1 as i16 as i32, call.r2 as i16 as i32);
                let (w, h) = (
                    call.r3 as i16 as i32,
                    self.stack_word(0).unwrap_or(0) as i16 as i32,
                );
                let from = self.stack_word(1).unwrap_or(0) as u16;
                let to = self.stack_word(2).unwrap_or(0) as u16;
                let vertical = self.stack_word(3).unwrap_or(1) != 0;
                if let Some(layer) = self.layers.get_mut(call.r0 as usize) {
                    let mut canvas = CanvasMut {
                        buffer: &mut layer.buffer,
                        width: layer.w,
                        height: layer.h,
                    };
                    canvas.gradient(x, y, w, h, from, to, vertical);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graph_fillrect(buf, x, y, w, h, border_color, fill_color).
            // vm_graph_rect takes the same arguments through border_color.
            "vm_graph_fillrect" | "vm_graph_rect" => {
                let (x, y) = (call.r1 as i16 as i32, call.r2 as i16 as i32);
                let (w, h) = (
                    call.r3 as i16 as i32,
                    self.stack_word(0).unwrap_or(0) as i16 as i32,
                );
                let border = self.stack_word(1).unwrap_or(0) as u16;
                self.guest_rect(call.r0, x, y, w, h, border, false, 0);
                if name == "vm_graph_fillrect" {
                    let fill = self.stack_word(2).unwrap_or(0) as u16;
                    self.guest_rect(call.r0, x + 1, y + 1, w - 2, h - 2, fill, true, 0);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_dd_fillrect(VMUINT8* buf, VMINT x, VMINT y, VMINT w,
            // VMINT h, VMUINT16 color): the direct-draw fill takes its target
            // as a guest buffer, where null means the screen.
            "vm_dd_fillrect" => {
                let (x, y) = (call.r1 as i16 as i32, call.r2 as i16 as i32);
                let (w, h) = (
                    call.r3 as i16 as i32,
                    self.stack_word(0).unwrap_or(0) as i16 as i32,
                );
                let color = self.stack_word(1).unwrap_or(0) as u16;
                self.guest_rect(call.r0, x, y, w, h, color, true, 0);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_ascii_to_ucs2(VMWSTR dst, VMINT size, VMSTR src) widens a
            // narrow string; `size` is the destination length in bytes, as in
            // the reference implementation.
            "vm_ascii_to_ucs2" => {
                let value = self.narrow_to_ucs2(call.r0, call.r1, call.r2, true);
                self.cpu.regs[0] = value;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // The C library entry points the guest links against. `wstrcpy`
            // is the wide counterpart of strcpy; `srand` only seeds the
            // generator the guest itself implements.
            "wstrcpy" => {
                let text = self.read_guest_ucs2_path(call.r1, 4096);
                self.write_guest_ucs2(call.r0, &text, 4096);
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // C `srand`/`rand`. Returning a constant zero made every
            // `do { v = rand(); } while (v > limit);` retry loop spin until
            // the frame budget ran out, so these carry a real generator: the
            // classic glibc LCG, seeded deterministically so captures stay
            // reproducible.
            "srand" => {
                self.rand_state = call.r0;
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "rand" => {
                self.rand_state = self
                    .rand_state
                    .wrapping_mul(1_103_515_245)
                    .wrapping_add(12_345);
                self.cpu.regs[0] = (self.rand_state >> 16) & 0x7FFF;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- C runtime string and memory primitives ----------------
            //
            // VRE 1.x titles link the firmware's C runtime directly, so these
            // symbols carry their plain C names instead of the `vm_` prefix.
            // Sizes are byte counts and pointers are guest addresses, as in C;
            // the `w*` forms work on UCS-2 units but still report and accept
            // byte counts, which is the convention the wide-string sizes in
            // vmio.h/vmstdlib.h follow.
            "strlen" => {
                self.cpu.regs[0] = self.guest_strlen(call.r0, STRING_SCAN_LIMIT);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "strcmp" => {
                self.cpu.regs[0] =
                    self.compare_narrow(call.r0, call.r1, STRING_SCAN_LIMIT as usize);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "strncmp" => {
                let limit = self.stack_word(0).unwrap_or(0).min(STRING_SCAN_LIMIT);
                self.cpu.regs[0] = self.compare_narrow(call.r0, call.r1, limit as usize);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "strcpy" => {
                self.copy_narrow(call.r0, call.r1, STRING_SCAN_LIMIT);
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // strncpy pads with zeros up to `n` when the source is shorter,
            // so it needs the count rather than stopping at the terminator.
            "strncpy" => {
                let limit = self.stack_word(0).unwrap_or(0).min(STRING_SCAN_LIMIT);
                let mut buffer = vec![0u8; limit as usize];
                let mut copied = 0usize;
                while copied < buffer.len() {
                    match self.memory.read8(call.r1.wrapping_add(copied as u32)) {
                        Ok(0) | Err(_) => break,
                        Ok(byte) => buffer[copied] = byte,
                    }
                    copied += 1;
                }
                self.memory.write_bytes(call.r0, &buffer).ok();
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "strcat" => {
                let at = call
                    .r0
                    .wrapping_add(self.guest_strlen(call.r0, STRING_SCAN_LIMIT));
                self.copy_narrow(at, call.r1, STRING_SCAN_LIMIT);
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "strchr" => {
                let needle = call.r1 as u8;
                let length = self.guest_strlen(call.r0, STRING_SCAN_LIMIT);
                let mut found = 0;
                for index in 0..=length {
                    if self.memory.read8(call.r0.wrapping_add(index)).ok() == Some(needle) {
                        found = call.r0.wrapping_add(index);
                        break;
                    }
                }
                self.cpu.regs[0] = found;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "wstrlen" => {
                self.cpu.regs[0] = self.guest_wstrlen(call.r0, STRING_SCAN_LIMIT) * 2;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "wstrcmp" => {
                self.cpu.regs[0] = self.compare_wide(call.r0, call.r1, STRING_SCAN_LIMIT);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "wstrncmp" => {
                let limit = self.stack_word(0).unwrap_or(0).min(STRING_SCAN_LIMIT) / 2;
                self.cpu.regs[0] = self.compare_wide(call.r0, call.r1, limit);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "wstrcat" => {
                let at = call.r0.wrapping_add(
                    self.guest_wstrlen(call.r0, STRING_SCAN_LIMIT)
                        .wrapping_mul(2),
                );
                let text = self.read_guest_ucs2_path(call.r1, 4096);
                self.write_guest_ucs2(at, &text, 4096);
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "memset" | "wmemset" => {
                let count = self.stack_word(0).unwrap_or(0).min(MEMORY_MOVE_LIMIT);
                let buffer = vec![call.r2 as u8; count as usize];
                self.memory.write_bytes(call.r0, &buffer).ok();
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "memcpy" | "memmove" | "wmemcpy" => {
                let count = self.stack_word(0).unwrap_or(0).min(MEMORY_MOVE_LIMIT);
                let mut buffer = vec![0u8; count as usize];
                self.memory.read_bytes(call.r1, &mut buffer);
                self.memory.write_bytes(call.r0, &buffer).ok();
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "memcmp" => {
                let count = self.stack_word(0).unwrap_or(0).min(MEMORY_MOVE_LIMIT);
                let mut lhs = vec![0u8; count as usize];
                let mut rhs = vec![0u8; count as usize];
                self.memory.read_bytes(call.r0, &mut lhs);
                self.memory.read_bytes(call.r1, &mut rhs);
                let value = lhs
                    .iter()
                    .zip(rhs.iter())
                    .find_map(|(a, b)| (a != b).then(|| i32::from(*a) - i32::from(*b)))
                    .unwrap_or(0);
                self.cpu.regs[0] = value as u32;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- packaged resources -------------------------------------
            // vm_load_resource(char* name, VMINT* size) -> a copy of the
            // named asset in guest memory, or 0 when the package has no such
            // resource. The name is a narrow (ASCII) string in this family;
            // the wide (VMWSTR) form belongs to the file APIs.
            "vm_load_resource" => {
                let name = self.read_guest_cstr(call.r0, 260);
                let data = self.resource_lookup(&name);
                let head: Vec<u8> = data
                    .as_ref()
                    .map(|bytes| bytes[..bytes.len().min(12)].to_vec())
                    .unwrap_or_default();
                let (ptr, size) = match data {
                    Some(bytes) => (
                        self.publish_block(0, &bytes).unwrap_or(0),
                        bytes.len() as u32,
                    ),
                    None => (0, 0),
                };
                if call.r1 != 0 {
                    let _ = self.memory.write32(call.r1, size);
                }
                log::debug!(
                    "vm_load_resource({name:?}) -> {ptr:#010x} ({size} bytes) head={head:02x?}"
                );
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_load_resource_from_file(VMWSTR file, char* name, VMINT* size)
            // behaves like vm_load_resource but may name another package on
            // the file system.
            "vm_load_resource_from_file" => {
                let file = self.read_guest_path(call.r0, 260);
                let name = self.read_guest_cstr(call.r1, 260);
                let data = self.resource_lookup_named_file(&file, &name);
                let (ptr, size) = match data {
                    Some(bytes) => (
                        self.publish_block(0, &bytes).unwrap_or(0),
                        bytes.len() as u32,
                    ),
                    None => (0, 0),
                };
                if call.r2 != 0 {
                    let _ = self.memory.write32(call.r2, size);
                }
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_resource_offset_from_file(VMWSTR file, char* name) ->
            // absolute file offset of the named asset, or 0 when absent.
            "vm_get_resource_offset_from_file" => {
                let file = self.read_guest_path(call.r0, 260);
                let name = self.read_guest_cstr(call.r1, 260);
                let offset = self.resource_lookup_offset(&file, &name);
                log::trace!(
                    "resource offset: file={:?} name={:?} -> {:?}",
                    file,
                    name,
                    offset
                );
                self.cpu.regs[0] = offset.unwrap_or(0);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_resource_offset(name) is the variant without a file
            // argument; which register carries the name differs between
            // builds, so both are tried before reporting the asset missing.
            "vm_get_resource_offset" => {
                let mut offset = 0;
                for ptr in [call.r0, call.r1] {
                    if ptr == 0 {
                        continue;
                    }
                    let name = self.read_guest_cstr(ptr, 260);
                    if let Some(found) = self.resource_lookup_offset("", &name) {
                        offset = found;
                        break;
                    }
                }
                self.cpu.regs[0] = offset;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_resource_get_data(VMUINT8* dst, VMUINT32 offset, VMUINT32
            // size) reads offsets in the resource directory's convention.
            "vm_resource_get_data" => {
                let start = (call.r1 as usize).saturating_add(
                    self.package
                        .resources
                        .offset_bias(self.package.resource_bytes()) as usize,
                );
                let end = start.saturating_add(call.r2 as usize);
                let copy = self
                    .package
                    .resource_bytes()
                    .get(start..end)
                    .map(<[u8]>::to_vec);
                let value = match copy {
                    Some(bytes) if self.memory.write_bytes(call.r0, &bytes).is_ok() => 0,
                    _ => u32::MAX,
                };
                self.cpu.regs[0] = value;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Resource APIs expose the bytes without a private allocation header.
            "vm_get_res_header" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_reg_res_provider(fp) installs the guest's asset lookup by id.
            "vm_reg_res_provider" => {
                self.res_provider = call.r0;
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Power-saving and keyboard-mode setters. These firmware knobs
            // have no observable effect on the emulated feature phone, so
            // accepting the requested mode is the faithful behavior (the
            // reference firmware returns success as well).
            "vm_switch_power_saving_mode" => {
                log::debug!("vm_switch_power_saving_mode({})", call.r0);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_kbd_set_mode" => {
                log::debug!("vm_kbd_set_mode({})", call.r0);
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Color depth query: the platform framebuffer is RGB565, so a
            // pixel occupies two bytes (the value the reference firmware
            // reports here).
            "vm_graphic_get_bits_per_pixel" => {
                self.cpu.regs[0] = 2;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Set the global drawing color from the guest's vm_graphic_color
            // struct; the first word carries the RGB565 value.
            "vm_graphic_setcolor" => {
                let raw = self.memory.read32(call.r0).unwrap_or(0);
                self.global_color = raw as u16;
                log::debug!(
                    "vm_graphic_setcolor({:#x}) -> {:#06x}",
                    call.r0,
                    self.global_color
                );
                self.cpu.regs[0] = 0; // VM_GDI_SUCCEED
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Fill a rectangle in a layer using the global color set by
            // vm_graphic_setcolor (the *_ex variant has no color argument).
            "vm_graphic_fill_rect_ex" => {
                if (call.r0 as usize) < self.layers.len() {
                    self.guest_rect(
                        call.r0,
                        call.r1 as i16 as i32,
                        call.r2 as i16 as i32,
                        call.r3 as i16 as i32,
                        self.stack_word(0).unwrap_or(0) as i16 as i32,
                        self.global_color,
                        true,
                        0,
                    );
                }
                self.cpu.regs[0] = 0; // VM_GDI_SUCCEED
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Layer geometry query: returns (x, y) packed per the firmware
            // convention (x in the low half, y in the high half).
            "vm_graphic_get_layer_position" => {
                let handle = call.r0 as usize;
                let pos = self
                    .layers
                    .get(handle)
                    .map(|l| {
                        (u32::from(u16::try_from(l.x).unwrap_or(0)) & 0xFFFF)
                            | ((u32::from(u16::try_from(l.y).unwrap_or(0)) & 0xFFFF) << 16)
                    })
                    .unwrap_or(0);
                self.cpu.regs[0] = pos;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- Drawing primitives -------------------------------------
            "vm_graphic_get_pixel" => {
                let (x, y) = (call.r1 as i32, call.r2 as i32);
                let pixel = self
                    .surface_extent(call.r0)
                    .filter(|&(_, w, h)| x >= 0 && x < w && y >= 0 && y < h)
                    .and_then(|(ptr, w, _)| self.memory.read16(ptr + (y * w + x) as u32 * 2).ok())
                    .unwrap_or(0);
                self.cpu.regs[0] = u32::from(pixel);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_set_pixel(buffer, x, y, color).
            "vm_graphic_set_pixel" => {
                let (x, y) = (call.r1 as i16 as i32, call.r2 as i16 as i32);
                self.guest_rect(call.r0, x, y, 1, 1, call.r3 as u16, true, 0);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_line(handle, x1, y1, x2, y2, color): the fifth and
            // sixth arguments arrive on the stack.
            "vm_graphic_line" => {
                self.ensure_layer(call.r0);
                let (x1, y1) = (call.r1 as i16 as i32, call.r2 as i16 as i32);
                let x2 = call.r3 as i16 as i32;
                let y2 = self.stack_word(0).unwrap_or(0) as i16 as i32;
                let color = self.stack_word(1).unwrap_or(u32::from(self.global_color)) as u16;
                if let Some(layer) = self.layers.get_mut(call.r0 as usize) {
                    CanvasMut {
                        buffer: &mut layer.buffer,
                        width: layer.w,
                        height: layer.h,
                    }
                    .line(x1, y1, x2, y2, color);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_rect(handle, x, y, w, h, color): outlined rectangle.
            "vm_graphic_rect" => {
                self.ensure_layer(call.r0);
                let x = call.r1 as i16 as i32;
                let y = call.r2 as i16 as i32;
                let w = call.r3 as i16 as i32;
                let h = self.stack_word(0).unwrap_or(0) as i16 as i32;
                let color = self.stack_word(1).unwrap_or(u32::from(self.global_color)) as u16;
                if let Some(layer) = self.layers.get_mut(call.r0 as usize) {
                    let mut canvas = CanvasMut {
                        buffer: &mut layer.buffer,
                        width: layer.w,
                        height: layer.h,
                    };
                    canvas.rect(x, y, w, h, color);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_textout(handle, x, y, VMWSTR text, color). The
            // fourth argument is UCS-2 and arrives in R3, with the colour on
            // the stack.
            // vm_graphic_textout(VMINT canvas, VMINT x, VMINT y, VMWSTR s,
            // VMINT color). The canvas is the pointer the title got from
            // `vm_graphic_get_layer_buffer`, not a layer handle.
            "vm_graphic_textout" => {
                let x = call.r1 as i16 as i32;
                let y = call.r2 as i16 as i32;
                let text = self.read_guest_ucs2_path(call.r3, 512);
                let color = self.stack_word(0).unwrap_or(u32::from(self.global_color)) as u16;
                log::trace!(
                    "textout canvas={:#x} at ({x}, {y}) color={color:#06x} text={text:?}",
                    call.r0
                );
                self.draw_text_at(call.r0, &text, x, y, color);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_reset_clip(handle): restore the full-canvas clip.
            "vm_graphic_reset_clip" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graphic_release_canvas" | "vm_graphic_release_canvas_ex" => {
                self.release_image(call.r0);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- Images -------------------------------------------------
            // vm_graphic_load_image(void* data, VMINT type) -> image handle,
            // or -1 when the stream cannot be decoded. `type` is advisory:
            // the decoders sniff the container, which is what the firmware
            // does as well.
            "vm_graphic_load_image" | "vm_dd_load_image" | "vm_graph_load_image" => {
                let handle = self.load_guest_image_sized(call.r0, call.r1);
                self.cpu.regs[0] = if handle == 0 && name == "vm_graphic_load_image" {
                    u32::MAX
                } else {
                    handle
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // struct frame_prop* vm_graphic_get_img_property(VMINT_CANVAS
            // hcanvas, VMINT frame_index) -> descriptor for that frame, or 0.
            // Callers read `width` at offset 6 straight out of the struct,
            // so the header has to live in guest RAM.
            "vm_graphic_get_img_property" | "vm_dd_get_img_property" => {
                self.cpu.regs[0] = self
                    .image_by_canvas(call.r0)
                    .map(|image| image.prop)
                    .unwrap_or(0);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_dd_get_frame_number(VMINT_CANVAS canvas) -> frame count, the
            // direct-draw spelling of vm_graphic_get_frame_number.
            "vm_dd_get_frame_number" => {
                self.cpu.regs[0] = if self.image_by_canvas(call.r0).is_some() {
                    1
                } else {
                    0
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_dd_img_flood(dst, x, y, image, w, h, frame) tiles an image.
            "vm_dd_img_flood" => {
                let dst = self.surface_extent(call.r0);
                let tile = self.image_surface_extent(call.r3);
                if let (Some((_, dst_w, dst_h)), Some((_, tile_w, tile_h))) = (dst, tile) {
                    let (dx, dy) = (call.r1 as i32, call.r2 as i32);
                    let right = dx
                        .saturating_add(self.stack_word(0).unwrap_or(0) as i32)
                        .min(dst_w);
                    let bottom = dy
                        .saturating_add(self.stack_word(1).unwrap_or(0) as i32)
                        .min(dst_h);
                    let mut y = dy.max(0);
                    while y < bottom {
                        let sy =
                            (i64::from(y) - i64::from(dy)).rem_euclid(i64::from(tile_h)) as i32;
                        let h = (tile_h - sy).min(bottom - y);
                        let mut x = dx.max(0);
                        while x < right {
                            let sx =
                                (i64::from(x) - i64::from(dx)).rem_euclid(i64::from(tile_w)) as i32;
                            let w = (tile_w - sx).min(right - x);
                            self.guest_blt(call.r0, x, y, call.r3, sx, sy, w, h, 0xff);
                            x += w;
                        }
                        y += h;
                    }
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_draw_image_from_memory(VMINT handle, VMINT x,
            // VMINT y, VMBYTE* img, VMINT img_len) -> VM_GDI_SUCCEED.
            // Decodes the guest's encoded bytes and paints them at (x, y)
            // instead of handing back a canvas, which is how the decal and
            // sprite paths of the MRE 3.x titles work. The length arrives as
            // the fifth argument.
            "vm_graphic_draw_image_from_memory" => {
                let len = self.stack_word(0).unwrap_or(0);
                let drew = self.draw_image_bytes(
                    call.r0,
                    call.r1 as i16 as i32,
                    call.r2 as i16 as i32,
                    call.r3,
                    len,
                );
                self.cpu.regs[0] = if drew { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_draw_gif(VMBYTE* data, VMINT len) -> VM_GDI_SUCCEED.
            // The first frame is painted at the top-left of the active layer;
            // the decode path shares the still-image code, and animation is
            // driven by the title re-issuing the call.
            "vm_graphic_draw_gif" => {
                let drew = self.draw_image_bytes(u32::MAX, 0, 0, call.r0, call.r1);
                self.cpu.regs[0] = if drew { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_blt(VMBYTE* dst, VMINT x_dest, VMINT y_dest,
            // VMBYTE* src, VMINT x_src, VMINT y_src, VMINT width,
            // VMINT height, VMINT frame_index).
            //
            // The buffers are guest pixel blocks, not layer handles: titles
            // obtain them from `vm_graphic_get_layer_buffer` or from their own
            // heap, and a null destination means the screen. Five arguments
            // arrive on the stack under the AAPCS.
            "vm_graphic_bitblt"
                if self.res_provider != 0
                    && call.r0 < RAM_BASE
                    && !self.memory.contains(call.r3) =>
            {
                // VRE also uses bitblt(resource_id, x, y) with a provider.
                let (addr, len) = match self.legacy_image_resource(call.r0) {
                    Ok(image) => image,
                    Err(reason) => return ApiDispatch::Halt(reason),
                };
                let drew = len != 0
                    && self.draw_image_bytes(u32::MAX, call.r1 as i32, call.r2 as i32, addr, len);
                self.cpu.regs[0] = if drew { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graphic_blt" | "vm_graphic_bitblt" | "vm_dd_blt" | "vm_graph_blt" => {
                let (w, h) = (
                    self.stack_word(2).unwrap_or(0),
                    self.stack_word(3).unwrap_or(0),
                );
                log::trace!(
                    "blt: dst={:#x} dx={} dy={} src={:#x} s0={} s1={} s2={} s3={} s4={} s5={}",
                    call.r0,
                    call.r1 as i32,
                    call.r2 as i32,
                    call.r3,
                    self.stack_word(0).unwrap_or(0) as i32,
                    self.stack_word(1).unwrap_or(0) as i32,
                    self.stack_word(2).unwrap_or(0) as i32,
                    self.stack_word(3).unwrap_or(0) as i32,
                    self.stack_word(4).unwrap_or(0) as i32,
                    self.stack_word(5).unwrap_or(0) as i32
                );
                self.guest_blt(
                    call.r0,
                    call.r1 as i32,
                    call.r2 as i32,
                    call.r3,
                    self.stack_word(0).unwrap_or(0) as i32,
                    self.stack_word(1).unwrap_or(0) as i32,
                    w as i32,
                    h as i32,
                    0xFF,
                );
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graphic_rotate" | "vm_graphic_mirror" => {
                // The firmware accepts both 0 and 1 for the first frame.
                if call.r0 != 0 && call.r3 != 0 && matches!(self.stack_word(0), Some(0 | 1)) {
                    let mode = self.stack_word(1).unwrap_or(0);
                    let transform = if name == "vm_graphic_rotate" {
                        CanvasTransform::Rotate(mode)
                    } else {
                        CanvasTransform::Mirror(mode)
                    };
                    self.transform_canvas(
                        call.r0,
                        call.r1 as i32,
                        call.r2 as i32,
                        call.r3,
                        transform,
                    );
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Legacy rectangle-based horizontal mirror.
            "vm_graph_mirror" => {
                let (w, h) = (
                    self.stack_word(0).unwrap_or(0) as i32,
                    self.stack_word(1).unwrap_or(0) as i32,
                );
                self.mirror_blt(call.r0, call.r1 as i32, call.r2 as i32, call.r3, w, h);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_blt_ex(... , VMINT alpha) blends the source over the
            // destination with the given 0..255 opacity.
            "vm_graphic_blt_ex" => {
                let (w, h) = (
                    self.stack_word(2).unwrap_or(0),
                    self.stack_word(3).unwrap_or(0),
                );
                let alpha = self.stack_word(5).unwrap_or(0xFF).min(0xFF) as u8;
                self.guest_blt(
                    call.r0,
                    call.r1 as i32,
                    call.r2 as i32,
                    call.r3,
                    self.stack_word(0).unwrap_or(0) as i32,
                    self.stack_word(1).unwrap_or(0) as i32,
                    w as i32,
                    h as i32,
                    alpha,
                );
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_fill_rect(buf, x, y, w, h, line_color, back_color):
            // fill an RGB565 guest canvas. A null buffer targets the active
            // layer; the two colors are combined on the diagonal by the
            // firmware, but a solid fill is sufficient for the common case.
            "vm_graphic_fill_rect" => {
                let buf = call.r0;
                let x = call.r1 as usize;
                let y = call.r2 as usize;
                let w = call.r3 as usize;
                let h = self.stack_word(0).unwrap_or(0) as usize;
                let color = self.stack_word(1).unwrap_or(0) as u16;
                if buf != 0 {
                    let (lw, lh) = self
                        .layers
                        .get(self.active_layer)
                        .map(|l| (usize::from(l.w), usize::from(l.h)))
                        .unwrap_or((240, 320));
                    for yy in y..y.saturating_add(h).min(lh) {
                        for xx in x..x.saturating_add(w).min(lw) {
                            let _ = self
                                .memory
                                .write16(buf + ((yy * lw + xx) as u32) * 2, color);
                        }
                    }
                } else if let Some(layer) = self.layers.get_mut(self.active_layer) {
                    for yy in y..y.saturating_add(h).min(usize::from(layer.h)) {
                        for xx in x..x.saturating_add(w).min(usize::from(layer.w)) {
                            layer.buffer[yy * usize::from(layer.w) + xx] = color;
                        }
                    }
                }
                self.cpu.regs[0] = 0; // VM_GDI_SUCCEED
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_fill_ellipse(buf, x, y, w, h, line_color,
            // back_color): the ellipse counterpart of `fill_rect`, with the
            // same argument layout.
            "vm_graphic_fill_ellipse" => {
                let buf = call.r0;
                let x = call.r1 as i16 as i32;
                let y = call.r2 as i16 as i32;
                let w = call.r3 as i16 as i32;
                let h = self.stack_word(0).unwrap_or(0) as i16 as i32;
                let color = self.stack_word(1).unwrap_or(0) as u16;
                if buf == 0 {
                    if let Some(layer) = self.layers.get_mut(self.active_layer) {
                        CanvasMut {
                            buffer: &mut layer.buffer,
                            width: layer.w,
                            height: layer.h,
                        }
                        .ellipse(x, y, w, h, color);
                    }
                } else {
                    // A guest-owned RGB565 canvas, addressed with the same
                    // stride `vm_graphic_fill_rect` uses.
                    let (lw, lh) = self
                        .layers
                        .get(self.active_layer)
                        .map(|l| (usize::from(l.w), usize::from(l.h)))
                        .unwrap_or((240, 320));
                    let (cx, cy) = (x as f32 + w as f32 / 2.0, y as f32 + h as f32 / 2.0);
                    let (rx, ry) = (w as f32 / 2.0, h as f32 / 2.0);
                    if w > 0 && h > 0 {
                        for py in y.max(0)..(y + h).min(lh as i32) {
                            let dy = (py as f32 + 0.5 - cy) / ry;
                            let span = 1.0 - dy * dy;
                            if span < 0.0 {
                                continue;
                            }
                            let half = rx * span.sqrt();
                            let left = ((cx - half).round() as i32).max(x).max(0);
                            let right = ((cx + half).round() as i32).min(x + w).min(lw as i32);
                            for px in left..right {
                                let offset = ((py as usize) * lw + px as usize) * 2;
                                let _ = self.memory.write16(buf + offset as u32, color);
                            }
                        }
                    }
                }
                self.cpu.regs[0] = 0; // VM_GDI_SUCCEED
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Font size/style setters accept the request; text rendering
            // uses the embedded fixed-size glyph set.
            "vm_font_set_font_size" | "vm_font_set_font_style" => {
                log::debug!("{name}({})", call.r0);
                self.cpu.regs[0] = 0; // VM_GDI_SUCCEED
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Delete a guest timer by id.
            "vm_delete_timer_ex" | "vm_delete_timer" => {
                self.cpu.regs[0] = u32::from(self.remove_timer(call.r0));
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Monotonic platform time in milliseconds, paced by the frame
            // clock (30 fps -> 33 ms per frame).
            "vm_get_time" => {
                self.cpu.regs[0] = self.guest_ticks();
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Standard vsprintf(char *str, const char *format, va_list):
            // format into the guest buffer, NUL-terminate, return the
            // written length.
            "vm_vsprintf" => {
                let fmt = self.read_guest_bytes(call.r1, 1024);
                let mut args = crate::vsprintf::GuestArgs {
                    memory: &self.memory,
                    ptr: call.r2,
                    index: 0,
                };
                let mut strings = crate::vsprintf::GuestStrings {
                    memory: &self.memory,
                };
                let mut out = Vec::new();
                let written = crate::vsprintf::format(&fmt, &mut args, &mut strings, &mut out);
                if self.memory.write_bytes(call.r0, &out).is_err()
                    || self.memory.write8(call.r0 + out.len() as u32, 0).is_err()
                {
                    return ApiDispatch::Halt(HaltReason::Fault {
                        addr: call.r0,
                        kind: "vsprintf output buffer outside RAM".to_owned(),
                    });
                }
                self.cpu.regs[0] = written as u32;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- VRE system queries ------------------------------------
            // vm_get_sys_property(id) -> value. VRE exposes a handful of
            // device facts this way; unknown ids read as zero rather than
            // halting, because the guest only branches on "is it set".
            "vm_get_sys_property" => {
                log::debug!("vm_get_sys_property({:#x})", call.r0);
                let value = match call.r0 {
                    // Drive present / read-only flags: report a usable card.
                    0x41 => 1,
                    _ => 0,
                };
                self.cpu.regs[0] = value;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_exec_filename(VMWSTR filename) -> 0 on success.
            //
            // Resource loaders inspect the suffix and reopen the same path.
            "vm_get_exec_filename" | "vm_get_filename" => {
                let path = Self::exec_filename(&self.package);
                let written = self.write_guest_ucs2(call.r0, &path, 260);
                self.cpu.regs[0] = if written == 0 { u32::MAX } else { 0 };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Pen sampling period: accepted, the emulated touch panel is
            // event driven and ignores the polling cadence.
            "vm_pen_configure_sampling_period" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_set_font(const char *name, VMINT size) -> success.
            "vm_graphic_set_font" => {
                self.font_size = call.r1.clamp(6, 64) as u16;
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_string_width_height_ex(text, *w, *h) -> success.
            "vm_get_string_width_height_ex" | "vm_graphic_measure_string" => {
                let units = self.read_guest_ucs2_path(call.r0, 512);
                let count = if units.is_empty() {
                    self.read_guest_bytes(call.r0, 512).len()
                } else {
                    units.chars().count()
                };
                let width =
                    (count as u32 * u32::from(self.font_size.max(6)) / 2).min(u16::MAX as u32);
                if call.r1 != 0 {
                    let _ = self.memory.write32(call.r1, width);
                }
                if call.r2 != 0 {
                    let _ = self
                        .memory
                        .write32(call.r2, u32::from(self.font_size.max(8)));
                }
                self.cpu.regs[0] = width;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_initialize_screen_buffer() -> success. The screen buffer
            // is allocated by the machine; the guest draws through the
            // graphic API rather than writing the framebuffer directly.
            "vm_initialize_screen_buffer" | "vm_finalize_screen_buffer" => {
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graphic_is_r2l_state" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_language" => {
                self.cpu.regs[0] = 0; // zh-CN
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_language_ssc() -> "zh" as a narrow string. The language
            // code is a platform property, not guest data.
            "vm_get_language_ssc" => {
                let ptr = self.publish_language_code();
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_ucs2_string(VMWSTR src) -> narrow (GBK/ASCII) copy of the
            // string. Callers pass the result straight into narrow-string
            // APIs, so it lives in the API scratch block; the block rotates
            // through a few slots to keep nested calls independent.
            // vm_ucs2_string(VMSTR src) -> VMWSTR. Widens a GB2312/GBK string
            // into a platform-owned UCS-2 buffer; the allocation is what the
            // titles want, so they pass the result straight to the text calls.
            // Encoding the argument instead of decoding it handed them back a
            // narrow buffer that the wide-string readers then decoded as
            // garbage.
            "vm_ucs2_string" => {
                let bytes = self.read_guest_bytes(call.r0, 512);
                let (decoded, _, _) = encoding_rs::GB18030.decode(&bytes);
                let ptr = self.publish_wide_string(&decoded);
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_ucs2_to_gb2312(VMSTR dst, VMINT size, VMWSTR src) and
            // vm_ucs2_to_ascii with the same shape. Both report
            // VM_CHSET_CONVERT_SUCCESS (0) rather than a length; see
            // vmchset.h.
            "vm_ucs2_to_gb2312" => {
                self.cpu.regs[0] = self.ucs2_to_narrow(call.r0, call.r1, call.r2, false);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_ucs2_to_ascii" => {
                self.cpu.regs[0] = self.ucs2_to_narrow(call.r0, call.r1, call.r2, true);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_app_log(VMSTR fmt, ...) -> 0. Formatting happens on the
            // host so the log stays readable; nothing is returned to the
            // guest beyond the success value.
            "vm_app_log" => {
                let fmt = self.read_guest_bytes(call.r0, 512);
                let mut args = crate::vsprintf::RegThenStackArgs {
                    memory: &self.memory,
                    sp: self.cpu.regs[13],
                    regs: [call.r1, call.r2, call.r3],
                    index: 0,
                };
                let mut strings = crate::vsprintf::GuestStrings {
                    memory: &self.memory,
                };
                let mut out = Vec::new();
                crate::vsprintf::format(&fmt, &mut args, &mut strings, &mut out);
                let text = String::from_utf8_lossy(&out);
                log::info!("app log: {}", text.trim_end());
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Device capability probes. The emulated device is a keypad
            // feature phone with one SIM slot and no touchscreen, which is
            // the configuration the corpus targets.
            "vm_sim_card_count" => {
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_has_sim_card" => {
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_set_active_sim_card(card_id) -> 0 on success, -1 for an
            // invalid slot. The emulated device has a single SIM, so only
            // card 0 is accepted.
            "vm_set_active_sim_card" => {
                self.cpu.regs[0] = if call.r0 == 0 { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_sim_card_status(card_id) -> VM_SIM_STATE_WORKING (1)
            // for the populated slot, VACANT (0) otherwise.
            "vm_get_sim_card_status" => {
                self.cpu.regs[0] = u32::from(call.r0 == 0);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_sim_get_active_sim_card" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_sim_max_card_count" => {
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_imei() / vm_get_imsi() -> narrow string owned by the
            // platform. A fixed test identity keeps apps that print or hash
            // it working; the digits are the handset defaults an unprogrammed
            // feature phone reports.
            "vm_get_imei" => {
                let ptr = self.next_api_string_slot();
                let _ = self.memory.write_bytes(ptr, b"123456789012345\0");
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_imsi" => {
                let ptr = self.next_api_string_slot();
                let _ = self.memory.write_bytes(ptr, b"460000000000000\0");
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_operator" => {
                self.cpu.regs[0] = 0; // UNKNOWN_OPERATOR
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_operator_code() -> the home network's MCC/MNC as a
            // platform string. Titles show it on their start-up screen and
            // compare the prefix to pick operator-specific artwork.
            "vm_get_operator_code" => {
                self.cpu.regs[0] = self.publish_wide_string("46000");
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_start_sensor(VMINT sensor) -> success. Nothing in the corpus
            // reads back sensor data, so the subscription is accepted and
            // leaves the sensor unpowered.
            "vm_start_sensor" => {
                log::debug!("acknowledged sensor subscription {}", call.r0);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_sysconf(VMINT* out) fills the platform configuration
            // block. The titles allocate it (0x80 bytes) and only read the
            // fields they understand, so a zeroed block reports "no
            // configuration" and every caller falls back to its defaults.
            "vm_get_sysconf" => {
                if call.r0 != 0 {
                    let zeros = vec![0u8; 0x80];
                    let _ = self.memory.write_bytes(call.r0, &zeros);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_sms_get_sc_address_syn(VMWSTR dst, VMINT size) -> the
            // service-centre number of the emulated network. Titles that bill
            // per message call it on start-up and refuse to continue when it
            // reports failure, so the number is filled in; nothing is ever
            // sent.
            "vm_sms_get_sc_address_syn" => {
                let cap = call.r1 as usize / 2;
                if call.r0 != 0 && cap > 1 {
                    self.write_guest_ucs2(call.r0, "+8613800000000", cap);
                    self.cpu.regs[0] = 0;
                } else {
                    self.cpu.regs[0] = u32::MAX;
                }
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Billing hooks of the premium-SMS path. The handlers only ever
            // queue a charge the host would have to confirm, so registering
            // them reports success and no message is sent; a title that
            // gates its first screen on the registration proceeds.
            "vm_sms_set_interrupt_event_handler_forpay" | "vm_sms_set_event_handler_forpay" => {
                log::debug!("acknowledged premium-SMS handler {}", call.r0);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_query_operator_code" => {
                if call.r1 >= 6 {
                    let _ = self.memory.write_bytes(call.r0, b"46000\0");
                    self.cpu.regs[0] = 0;
                } else {
                    self.cpu.regs[0] = u32::MAX;
                }
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Keypad / touch capability probes. The corpus targets keypad
            // handsets, which is what the emulated device reports.
            "vm_is_support_keyborad" | "vm_is_support_keyboard" => {
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_is_finger_touch_version" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_keypad_type" => {
                self.cpu.regs[0] = 0; // numeric keypad
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_is_support_pen_touch" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_audio_set_volume_type(VMINT type, VMINT volume) -> 0. The
            // gain is stored for the audio backend; nothing to report.
            "vm_audio_set_volume_type" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_audio_mixed_open"
            | "vm_audio_mixed_play"
            | "vm_audio_mixed_stop"
            | "vm_audio_mixed_close" => {
                log::debug!("{name}: mixed audio playback is unavailable");
                self.cpu.regs[0] = u32::MAX;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_find_first(VMWSTR pathname, vm_fileinfo_t* info) -> handle,
            // or -1 when nothing matches. vm_find_next returns 0 for each
            // further entry and -1 at the end. vm_fileinfo_t is
            // { VMWCHAR filename[260]; VMUINT size; }.
            "vm_find_first" | "vm_find_first_ext" => {
                let pattern = self.read_guest_path(call.r0, 260);
                let matches = self.vfs.find(&pattern);
                if matches.is_empty() {
                    self.cpu.regs[0] = u32::MAX;
                } else {
                    let mut cursor = 0usize;
                    self.fill_fileinfo(name == "vm_find_first_ext", call.r1, &matches, &mut cursor);
                    self.find_sessions.push((matches, cursor));
                    self.cpu.regs[0] = self.find_sessions.len() as u32;
                }
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_find_next" | "vm_find_next_ext" => {
                let index = (call.r0 as usize).checked_sub(1);
                let entries = index
                    .and_then(|i| self.find_sessions.get(i))
                    .map(|(matches, _)| matches.clone());
                let mut cursor = index
                    .and_then(|i| self.find_sessions.get(i))
                    .map(|(_, cursor)| *cursor)
                    .unwrap_or(0);
                let found = match entries {
                    Some(entries) if cursor < entries.len() => {
                        self.fill_fileinfo(
                            name == "vm_find_next_ext",
                            call.r1,
                            &entries,
                            &mut cursor,
                        );
                        if let Some((_, slot)) = index.and_then(|i| self.find_sessions.get_mut(i)) {
                            *slot = cursor;
                        }
                        true
                    }
                    _ => false,
                };
                self.cpu.regs[0] = if found { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_find_close" | "vm_find_close_ext" => {
                if let Some(index) = (call.r0 as usize).checked_sub(1) {
                    if index < self.find_sessions.len() {
                        self.find_sessions.remove(index);
                    }
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_get_attributes(VMWSTR path) -> attribute mask.
            // A missing path reports -1 the same way `vm_file_open` does, so
            // the guest's `attr < 0` existence test stays consistent.
            "vm_file_get_attributes" => {
                let path = self.read_guest_path(call.r0, 260);
                self.cpu.regs[0] = if self.vfs.exists(&path) {
                    0x20
                } else {
                    u32::MAX
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_tick_count" => {
                self.cpu.regs[0] = self.guest_ticks();
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_malloc_stat" => {
                let ptr = self.api_scratch();
                let total = ptr.saturating_sub(self.boot_info.heap_base);
                let released: u32 = self.freed_blocks.iter().map(|&(_, size)| size).sum();
                let free = (ptr.saturating_sub(self.heap_cursor) + released).min(total);
                let _ = self.memory.write32(ptr, total);
                let _ = self.memory.write32(ptr + 4, total - free);
                let _ = self.memory.write32(ptr + 8, free);
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_vm_tag"
                if matches!(
                    call.r1 as usize,
                    crate::tags::TAG_VERSION | crate::tags::TAG_SERVICE_CONFIG
                ) =>
            {
                let path = self.read_guest_path(call.r0, 260);
                let result: Result<i32, i32> = (|| {
                    let file = self.vfs.read(&path).map_err(|_| -1)?;
                    let tags = crate::tags::TagBlock::parse(file)
                        .ok()
                        .flatten()
                        .ok_or(-2)?;
                    let data = match tags.get(call.r1 as usize) {
                        Some(data) => data,
                        // The optional service text has no settings when omitted.
                        None if call.r1 as usize == crate::tags::TAG_SERVICE_CONFIG => &[0],
                        None => return Err(-3),
                    };
                    if call.r2 != 0 {
                        let capacity = self.memory.read32(call.r3).map_err(|_| -4)?;
                        if (capacity as usize) < data.len()
                            || self.memory.write_bytes(call.r2, data).is_err()
                        {
                            return Err(-4);
                        }
                    }
                    self.memory
                        .write32(call.r3, data.len() as u32)
                        .map_err(|_| -4)?;
                    Ok(i32::from(call.r2 == 0))
                })();
                self.cpu.regs[0] = result.unwrap_or_else(|error| error) as u32;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_vm_tag" | "vm_get_apn_info" => {
                if name == "vm_get_vm_tag" {
                    log::debug!("vm_get_vm_tag: unsupported tag {:#x}", call.r1);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // String tables are addressed by id rather than by name; the
            // packaged directory carries assets, not the firmware's string
            // resources, so an id lookup reports "unavailable" and the guest
            // keeps its built-in text.
            "vm_res_get_string" | "vm_res_get_string_from_rom" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_reg_msg_proc" => {
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_create_timer_ex(period_ms, cb, param) -> handle; the
            // extra argument rides along in the callback's R1.
            "vm_create_timer_ex" => {
                self.cpu.regs[0] = self.add_timer(call.r0, call.r1);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- File I/O completion -------------------------------
            // vm_file_getfilesize(handle, VMUINT* size) -> 0 on success.
            // Distinct from vm_file_getsize, which returns the size itself.
            "vm_file_getfilesize" => {
                let size = self
                    .handles
                    .get(&call.r0)
                    .and_then(|f| self.vfs.size_of(&f.path));
                let ok = match size {
                    Some(bytes) if call.r1 != 0 => self.memory.write32(call.r1, bytes).is_ok(),
                    Some(_) => true,
                    None => false,
                };
                self.cpu.regs[0] = if ok { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_seek reports status. vm_file_tell returns the position.
            "vm_file_seek" => {
                let size = self
                    .handles
                    .get(&call.r0)
                    .and_then(|f| self.vfs.size_of(&f.path))
                    .unwrap_or(0);
                let current = self.handles.get(&call.r0).map(|f| f.pos).unwrap_or(0);
                // The firmware numbers the origins from one, not from zero:
                // the SDK's own `vm_file_seek` wrapper increments the C
                // `SEEK_SET`/`SEEK_CUR`/`SEEK_END` constant before calling in.
                // Reading them as 0-based made every `seek(1, CUR)` land at
                // "end of file plus one", which stranded the whole SoYou
                // resource reader in an EOF retry loop.
                let target = match call.r2 {
                    0 | 1 => i64::from(call.r1 as i32),                  // BASE_BEGIN
                    2 => i64::from(current) + i64::from(call.r1 as i32), // BASE_CURR
                    3 => i64::from(size) + i64::from(call.r1 as i32),    // BASE_END
                    _ => -1,
                };
                // Standard fseek semantics: any non-negative target is legal,
                // including one past the end of the file. Titles probe for a
                // file's length with `seek(0, END)` and some stream readers
                // deliberately step past the last byte, so rejecting that
                // would strand them in a retry loop.
                if let (Ok(pos), Some(file)) =
                    (u32::try_from(target), self.handles.get_mut(&call.r0))
                {
                    file.pos = pos;
                    self.cpu.regs[0] = 0;
                } else {
                    self.cpu.regs[0] = u32::MAX;
                }
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_file_tell" => {
                self.cpu.regs[0] = self
                    .handles
                    .get(&call.r0)
                    .map(|f| f.pos)
                    .unwrap_or(u32::MAX);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_is_eof(handle) -> non-zero once the cursor reaches the
            // end of the file.
            "vm_file_is_eof" => {
                let eof = match self.handles.get(&call.r0) {
                    Some(file) => self
                        .vfs
                        .size_of(&file.path)
                        .map(|size| file.pos >= size)
                        .unwrap_or(true),
                    None => true,
                };
                self.cpu.regs[0] = u32::from(eof);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_file_delete" => {
                let path = self.read_guest_path(call.r0, 260);
                let existed = self.vfs.exists(&path);
                self.vfs.remove(&path);
                self.cpu.regs[0] = if existed { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_rename(old, new) -> 0 on success.
            "vm_file_rename" => {
                let from = self.read_guest_path(call.r0, 260);
                let to = self.read_guest_path(call.r1, 260);
                let ok = match self.vfs.read(&from) {
                    Ok(data) => {
                        let copied = data.to_vec();
                        self.vfs.write(&to, copied);
                        self.vfs.remove(&from);
                        true
                    }
                    Err(_) => false,
                };
                self.cpu.regs[0] = if ok { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_rmdir(path): the VFS has no directories of its own, so
            // dropping every file under the prefix is the closest real
            // equivalent and keeps a caller's retry loop from spinning.
            "vm_file_rmdir" => {
                let prefix = self.read_guest_path(call.r0, 260);
                for key in self.vfs.find(&format!("{prefix}\\*")) {
                    self.vfs.remove(&key.0);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_get_modify_time(VMWSTR path, vm_time_t* out) -> 0 when
            // the file is present. The VFS keeps no timestamps, so the fields
            // are reported as zero rather than invented; callers use them to
            // decide whether a cached file is stale, and an epoch value only
            // means "reload", never "corrupt".
            "vm_file_get_modify_time" => {
                let path = self.read_guest_path(call.r0, 260);
                let exists = self.vfs.exists(&path);
                if exists && call.r1 != 0 {
                    // vm_time_t: year, mon, day, hour, min, sec.
                    for index in 0..6 {
                        let _ = self.memory.write32(call.r1 + index * 4, 0);
                    }
                }
                self.cpu.regs[0] = if exists { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_set_attributes(path, attr) -> 0 when the file exists.
            "vm_file_set_attributes" => {
                let path = self.read_guest_path(call.r0, 260);
                self.cpu.regs[0] = if self.vfs.exists(&path) { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_get_disk_info(drv, vm_fs_disk_info* out, VM_FS_DI_* which)
            // -> 0; the device reports a fixed 16 MiB card.
            "vm_get_disk_info" => {
                const TOTAL: u32 = 16 * 1024 * 1024;
                let ok = if call.r1 == 0 {
                    true
                } else {
                    let value = match call.r2 {
                        0 => TOTAL / 2, // VM_FS_DI_FREE_SPACE
                        1 => TOTAL,     // VM_FS_DI_TOTAL_SPACE
                        _ => 0,
                    };
                    self.memory.write32(call.r1 + call.r2 * 4, value).is_ok()
                };
                self.cpu.regs[0] = if ok { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- Narrow-string helpers -----------------------------
            // vm_lower_case(str) / vm_upper_case(str): rewrite the string in
            // place and return it. They run over narrow (UTF-8/GBK) text, so
            // only ASCII letters change; other bytes are copied untouched.
            "vm_lower_case" | "vm_upper_case" => {
                let lower = name == "vm_lower_case";
                let mut bytes = self.read_guest_bytes(call.r0, 512);
                for byte in bytes.iter_mut() {
                    *byte = if lower {
                        byte.to_ascii_lowercase()
                    } else {
                        byte.to_ascii_uppercase()
                    };
                }
                let _ = self.memory.write_bytes(call.r0, &bytes);
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- Wide-string helpers -------------------------------
            "wstrncpy" => {
                let mut unit = None;
                let limit = call.r2.min(STRING_SCAN_LIMIT / 2);
                for offset in (0..limit * 2).step_by(2) {
                    if unit != Some(0) {
                        unit = self.memory.read16(call.r1.wrapping_add(offset)).ok();
                    }
                    let Some(value) = unit else { break };
                    if self
                        .memory
                        .write16(call.r0.wrapping_add(offset), value)
                        .is_err()
                    {
                        break;
                    }
                }
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_safe_wstrcpy(dst, capacity, src) returns the copied units.
            "vm_safe_wstrcpy" => {
                let mut copy = || {
                    let capacity = usize::try_from(call.r1 as i32).ok()?;
                    if capacity == 0 || !self.memory.contains(call.r2) {
                        return None;
                    }
                    let mut bytes = Vec::new();
                    for index in 0..capacity - 1 {
                        let unit = self
                            .memory
                            .read16(call.r2.saturating_add(index as u32 * 2))
                            .ok()?;
                        if unit == 0 {
                            break;
                        }
                        bytes.extend_from_slice(&unit.to_le_bytes());
                    }
                    let count = (bytes.len() / 2) as u32;
                    bytes.extend_from_slice(&[0, 0]);
                    self.memory.write_bytes(call.r0, &bytes).ok()?;
                    Some(count)
                };
                self.cpu.regs[0] = copy().unwrap_or(u32::MAX);
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_wstrncpy" => {
                let text = self.read_guest_ucs2_path(call.r1, 4096);
                let units = call.r2.max(1) as usize;
                self.write_guest_ucs2(call.r0, &text, units);
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_wstrcat(dst, src) -> dst.
            "vm_wstrcat" => {
                let mut text = self.read_guest_ucs2_path(call.r0, 4096);
                text.push_str(&self.read_guest_ucs2_path(call.r1, 4096));
                self.write_guest_ucs2(call.r0, &text, 4096);
                self.cpu.regs[0] = call.r0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_wstarts_with" => {
                let text = self.read_guest_ucs2_path(call.r0, 4096);
                let prefix = self.read_guest_ucs2_path(call.r1, 4096);
                self.cpu.regs[0] = u32::from(text.starts_with(&prefix));
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_wends_with(text, suffix) -> 1 when `text` ends with `suffix`.
            "vm_wends_with" => {
                let text = self.read_guest_ucs2_path(call.r0, 4096);
                let suffix = self.read_guest_ucs2_path(call.r1, 4096);
                self.cpu.regs[0] = u32::from(text.ends_with(&suffix));
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_wstrchr(text, VMWCHAR c) -> pointer to the first match, or 0.
            // The guest pointer arithmetic is in UCS-2 units.
            "vm_wstrchr" => {
                let text = self.read_guest_ucs2_path(call.r0, 4096);
                let needle = char::from_u32(call.r1 & 0xFFFF).unwrap_or('\0');
                self.cpu.regs[0] = match text.find(needle) {
                    Some(byte_index) => call.r0 + (byte_index * 2) as u32,
                    None => 0,
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_wstrstr(haystack, needle) -> pointer to the first match, or 0.
            "vm_wstrstr" => {
                let text = self.read_guest_ucs2_path(call.r0, 4096);
                let needle = self.read_guest_ucs2_path(call.r1, 4096);
                self.cpu.regs[0] = match text.find(&needle) {
                    Some(byte_index) => call.r0 + (byte_index * 2) as u32,
                    None => 0,
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_wstrncmp(a, b, n) -> <0, 0, >0. The SDK reports the ordering
            // of the first differing unit, so compare unit by unit rather than
            // through the UTF-8 encoding.
            "vm_wstrncmp" => {
                let count = call.r2.min(4096) as usize;
                let left: Vec<char> = self.read_guest_ucs2_path(call.r0, count).chars().collect();
                let right: Vec<char> = self.read_guest_ucs2_path(call.r1, count).chars().collect();
                let mut result = 0i32;
                for index in 0..count {
                    let a = left.get(index).copied().unwrap_or('\0');
                    let b = right.get(index).copied().unwrap_or('\0');
                    if a != b {
                        result = a as i32 - b as i32;
                        break;
                    }
                    if a == '\0' {
                        break;
                    }
                }
                self.cpu.regs[0] = result as u32;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- Graphics completion -------------------------------
            // vm_graphic_set_layer_opacity(handle, alpha) -> 0.
            // Both spellings set the same per-layer alpha byte: the SDK
            // calls it layer opacity, VRE 1.x calls it alpha blending.
            "vm_graphic_set_layer_opacity" | "vm_graphic_set_alpha_blending_layer" => {
                let handle = call.r0 as usize;
                if let Some(layer) = self.layers.get_mut(handle) {
                    layer.alpha = call.r1.min(0xFF) as u8;
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_lock / vm_graphic_unlock -> 0. There is a single
            // guest thread, so the lock is trivially satisfied rather than
            // unimplemented.
            "vm_graphic_lock" | "vm_graphic_unlock" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_clean() clears the screen canvas.
            "vm_graphic_clean" | "vm_dd_clean" => {
                if let Some(layer) = self.layers.first_mut() {
                    layer.buffer.iter_mut().for_each(|slot| *slot = 0);
                    if layer.guest_buf != 0 {
                        let bytes = usize::from(layer.w) * usize::from(layer.h) * 2;
                        let zeros = vec![0u8; bytes];
                        let _ = self.memory.write_bytes(layer.guest_buf, &zeros);
                    }
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_character_width(VMWCHAR c) -> advance width.
            "vm_graphic_get_character_width" => {
                let ch = char::from_u32(call.r0 & 0xFFFF).unwrap_or(' ');
                self.cpu.regs[0] = u32::from(glyph_advance(ch));
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_measure_character(VMWCHAR c, VMINT* w, VMINT* h).
            "vm_graphic_measure_character" => {
                let ch = char::from_u32(call.r0 & 0xFFFF).unwrap_or(' ');
                if call.r1 != 0 {
                    let _ = self.memory.write32(call.r1, u32::from(glyph_advance(ch)));
                }
                if call.r2 != 0 {
                    let _ = self.memory.write32(call.r2, u32::from(GLYPH_HEIGHT));
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_character_info(VMWCHAR c, vm_graphic_char_info*):
            // fills {dwidth, width, height, ascent, descent} for one glyph.
            // The embedded font is fixed-height, so the vertical metrics are
            // the same for every character and only the advance varies.
            "vm_graphic_get_character_info" => {
                let ch = char::from_u32(call.r0 & 0xFFFF).unwrap_or(' ');
                let advance = u32::from(glyph_advance(ch));
                let height = u32::from(GLYPH_HEIGHT);
                let ok = if call.r1 == 0 {
                    false
                } else {
                    let fields = [advance, advance, height, height - 2, 2];
                    let mut written = true;
                    for (index, value) in fields.into_iter().enumerate() {
                        if self
                            .memory
                            .write32(call.r1 + index as u32 * 4, value)
                            .is_err()
                        {
                            written = false;
                            break;
                        }
                    }
                    written
                };
                self.cpu.regs[0] = if ok { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graphic_get_string_baseline" => {
                self.cpu.regs[0] = u32::from(GLYPH_HEIGHT) - 2;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graphic_is_use_vector_font" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- Message pump / lifecycle ---------------------------
            // vm_pmng_get_current_handle() -> the single pseudo-window.
            "vm_pmng_get_current_handle" => {
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_post_msg(handle, msg, wparam, lparam) queues a system event
            // for the next frame, mirroring the firmware's message pump.
            "vm_post_msg" => {
                self.pending_msgs.push((call.r1, call.r2));
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_exit_app() tears the app down; the guest does not return.
            "vm_exit_app" => {
                self.halt = Some(HaltReason::Quit);
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(IDLE_ADDR);
                return ApiDispatch::Continue;
            }
            // ---- Memory / device facts -----------------------------
            "vm_global_get_max_alloc_size" | "vm_get_mre_total_mem_size" => {
                self.cpu.regs[0] = HEAP_SIZE;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_vibrator_once(ms) -> 0; the frontend owns any haptics.
            "vm_vibrator_once" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Battery gauge. Half full is what a handset sitting on a desk
            // reports, and it keeps charge-aware menus off their low-battery
            // path.
            "vm_get_battery_level" => {
                self.cpu.regs[0] = 50;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_create_window(...) / vm_destroy_window(...): the VRE window
            // manager. This machine presents one full-screen surface, so the
            // request is acknowledged with a non-null handle.
            "vm_create_window" => {
                log::debug!(
                    "window requested: {:#x} {:#x} {:#x} {:#x}",
                    call.r0,
                    call.r1,
                    call.r2,
                    call.r3
                );
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_destroy_window" | "vm_show_window" | "vm_hide_window" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- Audio ---------------------------------------------
            "vm_set_volume" => {
                self.volume = call.r0.min(100);
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_volume" => {
                self.cpu.regs[0] = self.volume;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // MIDI playback is tracked so the stop/get_time calls stay
            // consistent; rendering the stream needs a synthesiser.
            "vm_midi_play_by_bytes" | "vm_midi_play_by_bytes_ex" => {
                self.next_midi_id += 1;
                self.cpu.regs[0] = self.next_midi_id;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_midi_play(VMINT id) starts a tune from the phone's built-in
            // ringtone bank. The request is accepted so callers keep their
            // id bookkeeping, and the silent synthesiser reports a handle.
            "vm_midi_play" => {
                self.next_midi_id += 1;
                self.cpu.regs[0] = self.next_midi_id;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_midi_stop" | "vm_midi_pause" | "vm_midi_resume" | "vm_midi_stop_all" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_midi_get_time" => {
                if call.r1 != 0 {
                    let _ = self.memory.write32(call.r1, 0);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ---- Clock ---------------------------------------------
            "vm_get_curr_utc" => {
                if call.r0 != 0 {
                    let _ = self.memory.write32(call.r0, 0);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Time zone offset in hours, as a float bit pattern.
            "vm_get_sys_time_zone" => {
                self.cpu.regs[0] = 0f32.to_bits();
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_polygon(VMINT handle, vm_graphic_point* points,
            // VMINT count) strokes the outline of the same point list
            // vm_graphic_fill_polygon fills.
            "vm_graphic_polygon" => {
                self.ensure_layer(call.r0);
                let mut points = Vec::new();
                for index in 0..call.r2.min(64) {
                    let x = self.memory.read32(call.r1 + index * 8).unwrap_or(0) as i16 as i32;
                    let y = self.memory.read32(call.r1 + index * 8 + 4).unwrap_or(0) as i16 as i32;
                    points.push((x, y));
                }
                let color = self.global_color;
                if let Some(layer) = self.layers.get_mut(self.active_layer) {
                    let mut canvas = CanvasMut {
                        buffer: &mut layer.buffer,
                        width: layer.w,
                        height: layer.h,
                    };
                    for pair in points.windows(2) {
                        canvas.line(pair[0].0, pair[0].1, pair[1].0, pair[1].1, color);
                    }
                    if let (Some(first), Some(last)) = (points.first(), points.last()) {
                        canvas.line(last.0, last.1, first.0, first.1, color);
                    }
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_setpixel(VMINT x, VMINT y, VMUINT16 color): the
            // VRE 1.x spelling takes no layer handle and paints whichever
            // layer is active.
            "vm_graphic_setpixel" => {
                self.ensure_layer(0);
                let (x, y) = (call.r0 as i16 as i32, call.r1 as i16 as i32);
                let color = call.r2 as u16;
                if let Some(layer) = self.layers.get_mut(self.active_layer) {
                    CanvasMut {
                        buffer: &mut layer.buffer,
                        width: layer.w,
                        height: layer.h,
                    }
                    .put(x, y, color);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Language code for the GMobi runtime, as a NUL-terminated
            // narrow string. Titles copy the result straight into a buffer
            // (`strcpy(buf, vm_get_gmobi_language())`), so an integer id here
            // reads the first byte of address 0 and faults.
            "vm_get_gmobi_language" => {
                let ptr = self.publish_language_code();
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Host-side services that only need acknowledging: an IME redraw
            // request, a language-pack teardown, a cancelled HTTP request and
            // the contact/phonelog database. None of them produce data the
            // title draws from, and halting on them would strand a game on a
            // path it takes unconditionally.
            "vm_editor_redraw_ime_screen"
            | "vm_mul_lang_deinit"
            | "vm_cancel_asyn_http_req"
            | "vm_phb_get_used_contacts_count" => {
                log::debug!("acknowledged host service: {name}");
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            _ => {}
        }
        if call.slot == 0 {
            let name = self.read_guest_cstr(call.r0, 128);
            match self.api.resolve(&name) {
                Some(addr) => {
                    self.cpu.regs[0] = addr;
                    self.cpu.set_pc(self.cpu.regs[14]);
                    return ApiDispatch::Continue;
                }
                None => {
                    warn!("vm_get_sym_entry rejected name {name:?}");
                    return ApiDispatch::Halt(HaltReason::Fault {
                        addr: call.r0,
                        kind: "invalid symbol name".to_owned(),
                    });
                }
            }
        }
        let name = self.api.name_of(call.slot).unwrap_or("unknown").to_owned();
        warn!(
            "halt: vm_ API {name:?} (slot {}) is not implemented yet (r0={:#010x} r1={:#010x})",
            call.slot, call.r0, call.r1
        );
        ApiDispatch::Halt(HaltReason::ApiNotImplemented {
            name,
            slot: call.slot,
            r0: call.r0,
            r1: call.r1,
        })
    }

    /// Install the scripted key schedule for the headless frontend.
    pub fn set_press_schedule(&mut self, schedule: Vec<(u32, VxpKey)>) {
        self.press_schedule = schedule;
    }

    /// Install the scripted tap schedule: `(frame, x, y)` pen down/up pairs.
    ///
    /// A large part of the corpus is touch-only — it registers
    /// `vm_reg_pen_callback` and ignores the keypad — so driving those titles
    /// from a script needs a pen, not a key.
    pub fn set_tap_schedule(&mut self, schedule: Vec<(u32, i32, i32)>) {
        self.tap_schedule = schedule;
    }

    /// Queue one pen down/up pair at a screen position.
    pub fn tap_screen(&mut self, x: i32, y: i32) {
        self.pending_pen.push((pen_evt::DOWN, x, y));
        self.pending_pen.push((pen_evt::UP, x, y));
    }

    /// Move the pen to `(x, y)` with the tip down, queueing only transitions.
    ///
    /// The frontend calls this every host frame while the mouse button is
    /// held, so the repetitive moves of a stationary pointer are filtered
    /// out here instead of filling the event queue.
    pub fn pen_to(&mut self, x: i32, y: i32) {
        let here = (x, y);
        if self.pen_pos == Some(here) {
            return;
        }
        let event = if self.pen_pos.is_some() {
            pen_evt::MOVE
        } else {
            pen_evt::DOWN
        };
        self.pen_pos = Some(here);
        self.pending_pen.push((event, x, y));
    }

    /// Lift the pen, queueing an up event when the tip was down.
    pub fn pen_lift(&mut self) {
        if let Some((x, y)) = self.pen_pos.take() {
            self.pending_pen.push((pen_evt::UP, x, y));
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::ApiCall;

    /// Minimal ELF32 LE ARM image with one PT_LOAD segment.
    fn test_machine() -> VxpMachine {
        let data = [0u8; 4];
        let mut image = vec![0u8; 52 + 32 + data.len()];
        image[0..4].copy_from_slice(&[0x7F, b'E', b'L', b'F']);
        image[4] = 1;
        image[5] = 1;
        image[6] = 1;
        image[16..18].copy_from_slice(&2u16.to_le_bytes());
        image[18..20].copy_from_slice(&40u16.to_le_bytes());
        image[28..32].copy_from_slice(&52u32.to_le_bytes());
        image[42..44].copy_from_slice(&32u16.to_le_bytes());
        image[44..46].copy_from_slice(&1u16.to_le_bytes());
        let ph = 52;
        image[ph..ph + 4].copy_from_slice(&1u32.to_le_bytes());
        image[ph + 4..ph + 8].copy_from_slice(&84u32.to_le_bytes());
        image[ph + 12..ph + 16].copy_from_slice(&0u32.to_le_bytes());
        image[ph + 16..ph + 20].copy_from_slice(&4u32.to_le_bytes());
        image[ph + 20..ph + 24].copy_from_slice(&4u32.to_le_bytes());
        image[ph + 24..ph + 28].copy_from_slice(&6u32.to_le_bytes());
        image[84..88].copy_from_slice(&data);
        let package = crate::format::PackageInfo::new(crate::format::PackageKind::Elf, image);
        VxpMachine::new(package).unwrap()
    }

    /// Resolve a symbol and dispatch a call with the given AAPCS registers.
    fn call(machine: &mut VxpMachine, name: &str, r0: u32, r1: u32, r2: u32, r3: u32) {
        let slot = machine.api.resolve(name).unwrap();
        let call = ApiCall {
            slot: (slot - API_BASE) / 4,
            r0,
            r1,
            r2,
            r3,
        };
        assert!(
            matches!(machine.dispatch_api(call), ApiDispatch::Continue),
            "{name} did not continue"
        );
    }

    #[test]
    fn legacy_text_clip_limits_presented_glyphs_and_can_be_reset() {
        let mut machine = test_machine();
        call(&mut machine, "vm_malloc", 6, 0, 0, 0);
        let text = machine.cpu.regs[0];
        machine.write_guest_ucs2(text, "AA", 3);
        let stack = machine.cpu.regs[13] - 4;
        machine.cpu.regs[13] = stack;
        machine.memory.write32(stack, 0xffff).unwrap();
        call(&mut machine, "vm_graph_get_buffer", 0, 0, 0, 0);

        call(&mut machine, "vm_graphic_set_text_clip", 5, 5, 11, 9);
        let mut snapshot = vec![0; crate::save_state::SERIALIZED_SIZE];
        crate::save_state::encode_machine(&machine, &mut snapshot).unwrap();
        let crc = crate::save_state::content_crc32(&machine);
        let mut machine = crate::save_state::decode_machine(&snapshot, crc).unwrap();
        call(&mut machine, "vm_graph_drawtext", 0, 0, text, 2);
        call(&mut machine, "vm_graph_flush_buffer", 0, 0, 0, 0);
        let clipped = machine.screen().pixels().to_vec();

        call(&mut machine, "vm_graphic_reset_text_clip", 0, 0, 0, 0);
        call(&mut machine, "vm_graph_drawtext", 0, 0, text, 2);
        call(&mut machine, "vm_graph_flush_buffer", 0, 0, 0, 0);
        let width = usize::from(machine.screen().width());
        let full = machine.screen().pixels();
        assert!(clipped.iter().any(|&pixel| pixel != 0));
        assert_ne!(clipped, full);
        for (index, (&clipped, &full)) in clipped.iter().zip(full).enumerate() {
            let x = index % width;
            let y = index / width;
            let inside = (5..11).contains(&x) && (5..9).contains(&y);
            assert_eq!(clipped, if inside { full } else { 0 }, "pixel ({x}, {y})");
        }
    }

    #[test]
    fn legacy_character_height_matches_glyph_height() {
        let mut machine = test_machine();
        call(&mut machine, "vm_graph_get_character_height", 0, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], u32::from(GLYPH_HEIGHT));
    }

    #[test]
    fn legacy_clean_replaces_the_previous_frame_with_the_requested_color() {
        let mut machine = test_machine();
        call(&mut machine, "vm_graph_get_buffer", 0, 0, 0, 0);
        let canvas = machine.cpu.regs[0];
        machine.memory.write16(canvas, 0xffff).unwrap();
        call(&mut machine, "vm_graph_flush_buffer", 0, 0, 0, 0);
        assert_eq!(machine.screen().pixels()[0], 0xffff);

        call(&mut machine, "vm_graph_clean", canvas, 0x3310, 0, 0);
        call(&mut machine, "vm_graph_flush_buffer", 0, 0, 0, 0);
        assert!(machine
            .screen()
            .pixels()
            .iter()
            .all(|&pixel| pixel == 0x3310));
    }

    #[test]
    fn legacy_rectangles_present_borders_and_optional_fill() {
        let mut machine = test_machine();
        call(&mut machine, "vm_graph_get_buffer", 0, 0, 0, 0);
        let canvas = machine.cpu.regs[0];
        let stack = machine.cpu.regs[13] - 12;
        machine.cpu.regs[13] = stack;
        machine.memory.write32(stack, 4).unwrap();
        machine.memory.write32(stack + 4, 0xf800).unwrap();
        machine.memory.write32(stack + 8, 0x07e0).unwrap();

        call(&mut machine, "vm_graph_fillrect", canvas, u32::MAX, 1, 4);
        call(&mut machine, "vm_graph_rect", canvas, 5, 1, 3);
        call(&mut machine, "vm_graph_flush_buffer", 0, 0, 0, 0);
        let screen = machine.screen();
        let width = usize::from(screen.width());
        assert_eq!(
            &screen.pixels()[width..width + 4],
            &[0xf800, 0xf800, 0xf800, 0]
        );
        assert_eq!(
            &screen.pixels()[2 * width..2 * width + 4],
            &[0x07e0, 0x07e0, 0xf800, 0]
        );
        assert_eq!(&screen.pixels()[width + 5..width + 8], &[0xf800; 3]);
        assert_eq!(
            &screen.pixels()[2 * width + 5..2 * width + 8],
            &[0xf800, 0, 0xf800]
        );
    }

    #[test]
    fn exec_filename_identifies_an_openable_package_with_its_suffix() {
        let mut package = test_machine().package;
        package.kind = PackageKind::Elf;
        package.app_name = Some("示例".to_owned());
        let mut machine = VxpMachine::new(package).unwrap();
        let path = machine.heap_cursor;

        call(&mut machine, "vm_get_exec_filename", path, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], 0);
        assert_eq!(machine.read_guest_ucs2_path(path, 260), "c:\\示例.vxp");
        call(&mut machine, "vm_file_open", path, 1, 0, 0);
        assert_ne!(machine.cpu.regs[0], u32::MAX);
        assert_eq!(
            machine.vfs.read("c:\\示例.vxp").unwrap(),
            machine.package.payload
        );
    }

    #[test]
    fn malloc_stat_returns_a_live_record_without_writing_to_arguments() {
        let mut machine = test_machine();
        let before = machine.heap_cursor;
        call(&mut machine, "vm_malloc", 64, 0, 0, 0);
        let allocated = machine.cpu.regs[0];
        assert_eq!(allocated, before);
        machine.memory.write32(allocated, 0xFEED_BEEF).unwrap();
        call(
            &mut machine,
            "vm_get_malloc_stat",
            allocated,
            allocated,
            0,
            0,
        );
        let stats = machine.cpu.regs[0];
        let total = machine.api_scratch() - machine.boot_info.heap_base;
        assert_eq!(machine.memory.read32(stats).unwrap(), total);
        assert_eq!(machine.memory.read32(stats + 4).unwrap(), 64);
        assert_eq!(machine.memory.read32(stats + 8).unwrap(), total - 64);
        assert_eq!(machine.memory.read32(allocated).unwrap(), 0xFEED_BEEF);

        call(&mut machine, "vm_free", allocated, 0, 0, 0);
        call(&mut machine, "vm_get_malloc_stat", 0, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], stats);
        assert_eq!(machine.memory.read32(stats + 4).unwrap(), 0);
        assert_eq!(machine.memory.read32(stats + 8).unwrap(), total);
    }

    #[test]
    fn legacy_bitblt_fetches_an_encoded_bitmap_from_the_resource_provider() {
        let mut machine = test_machine();
        let code = machine.boot_info.entry;
        let pixels = [255, 0, 0, 255, 0, 255, 0, 255];
        let mut bitmap = Vec::new();
        use image::ImageEncoder;
        image::codecs::png::PngEncoder::new(&mut bitmap)
            .write_image(&pixels, 2, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        let addr = machine.publish_block(0, &bitmap).unwrap();
        for (index, word) in [
            0xe59f_2008, // ldr r2, [pc, #8]
            0xe581_2000, // str r2, [r1]
            0xe59f_0004, // ldr r0, [pc, #4]
            0xe12f_ff1e, // bx lr
            bitmap.len() as u32,
            addr,
        ]
        .into_iter()
        .enumerate()
        {
            machine
                .memory
                .write32(code + index as u32 * 4, word)
                .unwrap();
        }
        call(&mut machine, "vm_reg_res_provider", code, 0, 0, 0);
        call(&mut machine, "vm_graphic_bitblt", 110, 3, 2, 0);
        assert_eq!(machine.cpu.regs[0], 0);
        machine.flush_guest_canvases(None);
        assert_eq!(
            machine.screen.pixels()[2 * 240 + 3..2 * 240 + 5],
            [0xf800, 0x07e0]
        );
    }

    #[test]
    fn direct_draw_image_flood_repeats_a_tile_and_clips_the_last_repeat() {
        let mut machine = test_machine();
        call(&mut machine, "vm_graphic_get_buffer", 0, 0, 0, 0);
        let dst = machine.cpu.regs[0];
        let canvas = machine.create_canvas(2, 1);
        let pixels = canvas + VM_CANVAS_DATA_OFFSET;
        machine.memory.write16(pixels, 0xf800).unwrap();
        machine.memory.write16(pixels + 2, 0x001f).unwrap();
        let stack = machine.cpu.regs[13];
        machine.memory.write32(stack, 5).unwrap();
        machine.memory.write32(stack + 4, 1).unwrap();
        call(&mut machine, "vm_dd_img_flood", dst, 1, 0, canvas);
        machine.flush_guest_canvases(None);
        assert_eq!(
            machine.screen.pixels()[..7],
            [0, 0xf800, 0x001f, 0xf800, 0x001f, 0xf800, 0]
        );
    }

    #[test]
    fn signed_canvas_load_reports_failure_for_an_absent_image() {
        let mut machine = test_machine();
        call(&mut machine, "vm_graphic_load_image", 0, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], u32::MAX);
        call(&mut machine, "vm_dd_load_image", 0, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], 0);
    }

    #[test]
    fn unprefixed_wstrncpy_copies_and_pads_a_wide_string() {
        let mut machine = test_machine();
        let src = machine.heap_cursor;
        let dst = src + 8;
        machine.write_guest_ucs2(src, "A", 2);
        machine.memory.write32(dst + 4, u32::MAX).unwrap();
        call(&mut machine, "wstrncpy", dst, src, 3, 0);
        assert_eq!(machine.cpu.regs[0], dst);
        assert_eq!(machine.memory.read32(dst).unwrap(), 65);
        assert_eq!(machine.memory.read32(dst + 4).unwrap(), 0xffff0000);
    }

    #[test]
    fn creating_the_single_fullscreen_window_returns_a_valid_handle() {
        let mut machine = test_machine();
        call(&mut machine, "vm_create_window", 900, 0, 0, 240);
        let handle = machine.cpu.regs[0];
        assert_ne!(handle, 0);
        call(&mut machine, "vm_show_window", handle, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], 0);
    }

    #[test]
    fn unavailable_daemon_service_does_not_return_a_live_handle() {
        let mut machine = test_machine();
        call(&mut machine, "vm_create_service", 0x100e, 0x100f, 0, 0);
        assert_eq!(machine.cpu.regs[0], u32::MAX);
    }

    #[test]
    fn heap_and_boot_block_start_after_the_highest_mapped_address() {
        let mut package = test_machine().package;
        package.payload[24..28].copy_from_slice(&0x8000u32.to_le_bytes());
        package.payload[64..68].copy_from_slice(&0x8000u32.to_le_bytes());
        package.payload[72..76].copy_from_slice(&0x200u32.to_le_bytes());
        let mut machine = VxpMachine::new(package).unwrap();
        let image_end = RAM_BASE + 0x8200;
        assert_eq!(machine.boot_info.data_base, image_end + VRE_BOOT_BLOCK_SIZE);
        assert_eq!(
            machine.memory.read32(image_end).unwrap(),
            machine.boot_info.stack_top
        );
        call(&mut machine, "vm_malloc", 0x10000, 0, 0, 0);
        assert!(machine.cpu.regs[0] >= machine.boot_info.data_base);
    }

    #[test]
    fn file_seek_reports_success_and_tell_reports_the_new_position() {
        let mut machine = test_machine();
        machine.vfs.write("sample.bin", vec![0; 12]);
        let path = machine.heap_cursor;
        machine.write_guest_ucs2(path, "sample.bin", 260);
        call(&mut machine, "vm_file_open", path, 1, 0, 0);
        let handle = machine.cpu.regs[0];
        call(&mut machine, "vm_file_seek", handle, (-2i32) as u32, 3, 0);
        assert_eq!(machine.cpu.regs[0], 0);
        call(&mut machine, "vm_file_tell", handle, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], 10);
    }

    #[test]
    fn drive_queries_return_letters_for_guest_path_construction() {
        let mut machine = test_machine();
        call(&mut machine, "vm_get_system_driver", 0, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], u32::from(b'c'));

        for name in ["vm_get_removable_driver", "vm_get_removeable_driver"] {
            call(&mut machine, name, 0, 0, 0, 0);
            assert_eq!(machine.cpu.regs[0], u32::from(b'e'));
        }
    }

    #[test]
    fn safe_wstrcpy_takes_capacity_before_source_and_returns_units_copied() {
        let mut machine = test_machine();
        let src = machine.heap_cursor;
        let dst = src + 16;
        machine.write_guest_ucs2(src, "测试A", 4);
        machine.memory.write16(dst + 6, 0x7777).unwrap();
        call(&mut machine, "vm_safe_wstrcpy", dst, 3, src, 0);
        assert_eq!(machine.cpu.regs[0], 2);
        assert_eq!(machine.read_guest_ucs2_path(dst, 4), "测试");
        assert_eq!(machine.memory.read16(dst + 6).unwrap(), 0x7777);
        call(&mut machine, "vm_safe_wstrcpy", dst, 0, src, 0);
        assert_eq!(machine.cpu.regs[0], u32::MAX);
        assert_eq!(machine.read_guest_ucs2_path(dst, 4), "测试");
    }

    #[test]
    fn opening_an_executable_resource_sidecar_exposes_rebased_assets() {
        let mut package = test_machine().package;
        let start = package.payload.len() as u32;
        let asset = b"asset.png\0";
        let offset = start + asset.len() as u32 + 9;
        package.payload.extend_from_slice(asset);
        package.payload.extend_from_slice(&offset.to_le_bytes());
        package.payload.extend_from_slice(&3u32.to_le_bytes());
        package.payload.extend_from_slice(b"\0RGB");
        let size = package.payload.len() as u32 - start;
        package.resources = crate::resources::Resources::parse(&package.payload, start, size);
        let mut machine = VxpMachine::new(package).unwrap();
        let filename = machine.heap_cursor;
        machine.write_guest_ucs2(filename, "C:\\app.vxp.res", 32);
        call(&mut machine, "vm_file_open", filename, 1, 0, 0);
        assert_ne!(machine.cpu.regs[0], u32::MAX);

        let archive = machine.vfs.read("app.vxp.res").unwrap();
        let rebased = u32::from_le_bytes(archive[asset.len()..asset.len() + 4].try_into().unwrap());
        assert_eq!(rebased, offset - start);
        assert_eq!(&archive[rebased as usize..], b"RGB");
        assert_eq!(&machine.vfs.read("app.vxp").unwrap()[..4], b"\x7fELF");
    }

    #[test]
    fn raw_resource_reads_follow_the_directory_offset_convention() {
        for relative in [false, true] {
            let mut package = test_machine().package;
            let base = package.payload.len() as u32;
            let name = b"asset.dat\0";
            let relative_offset = name.len() as u32 + 9;
            let file_offset = base + relative_offset;
            let guest_offset = if relative {
                relative_offset
            } else {
                file_offset
            };
            package.payload.extend_from_slice(name);
            package
                .payload
                .extend_from_slice(&guest_offset.to_le_bytes());
            package.payload.extend_from_slice(&5u32.to_le_bytes());
            package.payload.extend_from_slice(b"\0tiles");
            let size = package.payload.len() as u32 - base;
            package.resources = crate::resources::Resources::parse(&package.payload, base, size);
            let mut machine = VxpMachine::new(package).unwrap();
            let name_ptr = machine.heap_cursor;
            let output = name_ptr + 32;
            machine.memory.write_bytes(name_ptr, name).unwrap();
            call(&mut machine, "vm_get_res_header", 0, 0, 0, 0);
            assert_eq!(machine.cpu.regs[0], 0);
            call(&mut machine, "vm_get_resource_offset", name_ptr, 0, 0, 0);
            assert_eq!(machine.cpu.regs[0], file_offset);
            call(
                &mut machine,
                "vm_get_resource_offset_from_file",
                0,
                name_ptr,
                0,
                0,
            );
            assert_eq!(machine.cpu.regs[0], file_offset);
            call(
                &mut machine,
                "vm_resource_get_data",
                output,
                guest_offset + 1,
                4,
                0,
            );
            assert_eq!(machine.cpu.regs[0], 0);
            let mut bytes = [0; 4];
            machine.memory.read_bytes(output, &mut bytes);
            assert_eq!(&bytes, b"iles");
        }
    }

    #[test]
    fn opening_a_missing_file_for_creation_makes_empty_reads_reach_eof() {
        let mut machine = test_machine();
        let path = machine.heap_cursor;
        let output = path + 64;
        let count = output + 4;
        machine.write_guest_ucs2(path, "e:\\scores.dat", 32);
        call(&mut machine, "vm_file_open", path, 1, 1, 0);
        assert_eq!(machine.cpu.regs[0], u32::MAX);
        call(&mut machine, "vm_file_open", path, 4, 1, 0);
        let handle = machine.cpu.regs[0];
        assert_ne!(handle, u32::MAX);
        machine.memory.write32(count, 9).unwrap();
        call(&mut machine, "vm_file_read", handle, output, 1, count);
        assert_eq!(machine.cpu.regs[0], 0);
        assert_eq!(machine.memory.read32(count).unwrap(), 0);
    }

    #[test]
    fn installed_application_list_reports_an_empty_store() {
        let mut machine = test_machine();
        let count = machine.heap_cursor;
        machine.memory.write32(count, 7).unwrap();
        call(&mut machine, "vm_appmgr_get_installed_list", 0, 0, count, 0);
        assert_eq!(machine.cpu.regs[0], 0);
        assert_eq!(machine.memory.read32(count).unwrap(), 0);
        call(&mut machine, "vm_appmgr_get_installed_list", 0, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], u32::MAX);
    }

    #[test]
    fn default_apn_query_reports_that_no_network_is_configured() {
        let mut machine = test_machine();
        call(&mut machine, "vm_get_default_apn_info", 0, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], u32::MAX);
    }

    #[test]
    fn offline_https_channel_reports_failure_through_its_callback() {
        let mut machine = test_machine();
        let callback = machine.cpu.pc() + 0x100;
        let output = machine.heap_cursor;
        machine.cpu.regs[8] = output;
        for (index, word) in [0xe888_0007, 0xe12f_ff1e].into_iter().enumerate() {
            machine
                .memory
                .write32(callback + index as u32 * 4, word)
                .unwrap();
        }
        call(
            &mut machine,
            "vm_https_register_wps_cntxt_and_callback",
            1,
            callback,
            0,
            0,
        );
        assert_eq!(machine.cpu.regs[0], 0);
        call(&mut machine, "vm_https_send_set_channel_req", 42, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], 0);
        assert_eq!(machine.memory.read32(output).unwrap(), 0);
        machine.cpu.set_pc(IDLE_ADDR);
        machine.run_frame();
        assert_eq!(machine.memory.read32(output).unwrap(), 42);
        assert_eq!(machine.memory.read32(output + 4).unwrap(), 0);
        assert_eq!(machine.memory.read32(output + 8).unwrap(), u32::MAX);
    }

    #[test]
    fn file_selector_displays_files_and_delivers_the_selected_wide_path() {
        let mut machine = test_machine();
        machine.vfs.write("sample.nes", vec![0]);
        let callback = machine.cpu.pc() + 0x100;
        let result = machine.heap_cursor;
        machine.cpu.regs[8] = result;
        for (index, word) in [0xe590_2000, 0xe588_2000, 0xe588_1004, 0xe12f_ff1e]
            .into_iter()
            .enumerate()
        {
            machine
                .memory
                .write32(callback + index as u32 * 4, word)
                .unwrap();
        }
        call(&mut machine, "vm_selector_run", 0, 0, callback, 0);
        assert_eq!(machine.cpu.regs[0], 0);
        machine.cpu.set_pc(IDLE_ADDR);
        machine.run_frame();
        assert!(machine.screen.pixels().contains(&0xffff));
        machine.keypad_mut().press(VxpKey::Ok);
        machine.run_frame();
        assert_eq!(machine.memory.read32(result).unwrap(), 0x003a0065);
        assert_eq!(machine.memory.read32(result + 4).unwrap(), 13);
    }

    #[test]
    fn releasing_a_canvas_reclaims_its_pixels_and_frame_properties() {
        let mut machine = test_machine();
        let first = machine.create_canvas(8, 8);
        let first_prop = machine.image_by_canvas(first).unwrap().prop;
        let other = machine.create_canvas(4, 4);
        call(&mut machine, "vm_graphic_release_canvas", first, 0, 0, 0);
        assert!(machine.image_by_canvas(first).is_none());
        assert!(machine.image_by_canvas(other).is_some());
        assert_eq!(machine.create_canvas(8, 8), first);
        assert_eq!(machine.image_by_canvas(first).unwrap().prop, first_prop);
        assert_eq!(machine.images.len(), 2);
    }

    #[test]
    fn deleting_the_only_explicit_layer_releases_its_guest_canvas() {
        let mut machine = test_machine();
        machine.add_layer(0, 0, 8, 8, u32::MAX, None);
        let first_canvas = machine.layers[0].guest_buf;
        machine.memory.write16(first_canvas, 0xffff).unwrap();
        call(&mut machine, "vm_graphic_delete_layer", 0, 0, 0, 0);
        assert!(machine.layers.is_empty());
        assert_eq!(machine.add_layer(0, 0, 8, 8, u32::MAX, None), 0);
        assert_eq!(machine.layers[0].guest_buf, first_canvas);
        assert_eq!(machine.memory.read16(first_canvas).unwrap(), 0);
    }

    #[test]
    fn small_guest_allocations_reserve_the_allocator_minimum() {
        let mut machine = test_machine();
        call(&mut machine, "vm_malloc", 4, 0, 0, 0);
        let object = machine.cpu.regs[0];
        machine.memory.write32(object + 8, 0x12345678).unwrap();
        call(&mut machine, "vm_calloc", 12, 0, 0, 0);
        assert!(machine.cpu.regs[0] >= object + 16);
        assert_eq!(machine.memory.read32(object + 8).unwrap(), 0x12345678);
    }

    #[test]
    fn package_service_tag_returns_the_stored_payload() {
        let mut machine = test_machine();
        let path = machine.heap_cursor;
        let size = path + 64;
        let dst = size + 4;
        let mut file = vec![0; 8];
        for word in [0x27u32, 4, 0x007c3200, 0, 0, 8, 0, 0] {
            file.extend_from_slice(&word.to_le_bytes());
        }
        machine.vfs.write("sample.vxp", file);
        machine.write_guest_ucs2(path, "e:\\sample.vxp", 32);
        call(&mut machine, "vm_get_vm_tag", path, 0x27, 0, size);
        assert_eq!(machine.cpu.regs[0], 1);
        assert_eq!(machine.memory.read32(size).unwrap(), 4);
        call(&mut machine, "vm_get_vm_tag", path, 0x27, dst, size);
        assert_eq!(machine.cpu.regs[0], 0);
        assert_eq!(machine.memory.read32(dst).unwrap(), 0x007c3200);
    }

    #[test]
    fn package_version_tag_can_be_queried_and_read_through_the_vfs() {
        let mut machine = test_machine();
        let path = machine.heap_cursor;
        let size = path + 64;
        let dst = size + 4;
        let mut file = vec![0; 8];
        for word in [5u32, 4, 0x01020304, 0, 0, 8, 0, 0] {
            file.extend_from_slice(&word.to_le_bytes());
        }
        machine.vfs.write("sample.vxp", file);
        machine.write_guest_ucs2(path, "e:\\sample.vxp", 32);
        call(&mut machine, "vm_get_vm_tag", path, 5, 0, size);
        assert_eq!(machine.cpu.regs[0], 1);
        assert_eq!(machine.memory.read32(size).unwrap(), 4);
        call(&mut machine, "vm_get_vm_tag", path, 5, dst, size);
        assert_eq!(machine.cpu.regs[0], 0);
        assert_eq!(machine.memory.read32(dst).unwrap(), 0x01020304);
        call(&mut machine, "vm_get_vm_tag", path, 0x27, 0, size);
        assert_eq!(machine.cpu.regs[0], 1);
        assert_eq!(machine.memory.read32(size).unwrap(), 1);
        call(&mut machine, "vm_get_vm_tag", path, 0x27, dst, size);
        assert_eq!(machine.cpu.regs[0], 0);
        assert_eq!(machine.memory.read8(dst).unwrap(), 0);
    }

    #[test]
    fn system_setters_are_accepted() {
        let mut machine = test_machine();
        call(&mut machine, "vm_switch_power_saving_mode", 1, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], 0);
        call(&mut machine, "vm_kbd_set_mode", 4, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], 1);
        call(&mut machine, "vm_graphic_get_bits_per_pixel", 0, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], 2);
        call(&mut machine, "vm_font_set_font_size", 1, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], 0);
    }

    #[test]
    fn layer_canvas_is_allocated_in_guest_ram() {
        let mut machine = test_machine();
        // create_layer(x, y, w, h, trans_color on stack)
        call(&mut machine, "vm_graphic_create_layer", 0, 0, 240, 320);
        assert_eq!(machine.cpu.regs[0], 0);
        call(&mut machine, "vm_graphic_get_layer_buffer", 0, 0, 0, 0);
        let ptr = machine.cpu.regs[0];
        assert_ne!(ptr, 0, "layer canvas must live in guest RAM");
        assert_eq!(machine.layers[0].guest_buf, ptr);
        assert!(machine.layers[0].guest_buf_used);

        // setcolor reads the RGB565 word from the guest color struct.
        let color_addr = machine.heap_cursor + 4;
        machine.memory.write32(color_addr, 0x0000_F800).unwrap();
        call(&mut machine, "vm_graphic_setcolor", color_addr, 0, 0, 0);
        assert_eq!(machine.global_color, 0xF800);
    }

    #[test]
    fn textout_paints_into_the_canvas_pointer_it_is_given() {
        let mut machine = test_machine();
        call(&mut machine, "vm_graphic_create_layer", 0, 0, 240, 320);
        call(&mut machine, "vm_graphic_get_layer_buffer", 0, 0, 0, 0);
        let canvas = machine.cpu.regs[0];
        assert_ne!(canvas, 0);

        // textout(canvas pointer, x, y, text) with the colour on the stack.
        let text = machine.heap_cursor + 0x4000;
        for (index, unit) in "AB".encode_utf16().enumerate() {
            machine
                .memory
                .write16(text + index as u32 * 2, unit)
                .unwrap();
        }
        machine.memory.write16(text + 4, 0).expect("terminator");
        machine
            .memory
            .write32(machine.cpu.regs[13], 0xFFFF)
            .expect("stack colour");
        call(&mut machine, "vm_graphic_textout", canvas, 4, 8, text);
        assert_eq!(machine.cpu.regs[0], 0);

        // The glyphs must land in guest RAM: the title composites through the
        // buffer it holds, so a host-only copy is invisible.
        let painted = (0..16u32 * 240 * 4)
            .filter_map(|offset| machine.memory.read16(canvas + offset).ok())
            .filter(|word| *word == 0xFFFF)
            .count();
        assert!(painted > 0, "textout painted nothing into the canvas");
    }

    #[test]
    fn ucs2_string_widens_its_argument() {
        let mut machine = test_machine();
        let src = machine.heap_cursor + 0x5000;
        // "AB" in GBK, NUL-terminated.
        machine.memory.write_bytes(src, b"AB\0").unwrap();
        call(&mut machine, "vm_ucs2_string", src, 0, 0, 0);
        let wide = machine.cpu.regs[0];
        assert_ne!(wide, 0);
        assert_eq!(machine.memory.read16(wide).unwrap(), u16::from(b'A'));
        assert_eq!(machine.memory.read16(wide + 2).unwrap(), u16::from(b'B'));
        assert_eq!(machine.memory.read16(wide + 4).unwrap(), 0);
    }

    #[test]
    fn initial_paint_is_delivered_once() {
        let mut machine = test_machine();
        let entry = machine.cpu.pc();
        machine.memory.write32(entry, 0xE12F_FF1E).unwrap(); // bx lr
        let callback = entry + 0x100;
        for (index, instruction) in [
            0xE350_0004, // cmp r0, #CREATE
            0x0288_8001, // addeq r8, r8, #1
            0xE350_0001, // cmp r0, #PAINT
            0x0289_9001, // addeq r9, r9, #1
            0xE12F_FF1E, // bx lr
        ]
        .into_iter()
        .enumerate()
        {
            machine
                .memory
                .write32(callback + index as u32 * 4, instruction)
                .unwrap();
        }
        machine.sysevt_handler = Some(callback);
        machine.cpu.regs[9] = 0;
        for _ in 0..4 {
            machine.run_frame();
        }
        assert_eq!([machine.cpu.regs[8], machine.cpu.regs[9]], [1, 1]);
    }

    #[test]
    fn a_flush_during_initialization_does_not_restart_timer_driven_paint() {
        let mut machine = test_machine();
        let entry = machine.cpu.pc();
        machine.memory.write32(entry, 0xE288_8001).unwrap(); // add r8, r8, #1
        machine.memory.write32(entry + 4, 0xE12F_FF1E).unwrap(); // bx lr
        machine.cpu.set_pc(IDLE_ADDR);
        machine.sysevt_handler = Some(entry);
        machine.create_sent = true;
        machine.initial_paint_sent = true;
        machine.paint_requested = true;
        machine.add_timer(33, entry);

        machine.run_frame();
        assert_eq!(machine.cpu.regs[8], 1, "only the timer callback should run");
    }

    #[test]
    fn paint_continuation_waits_for_the_callback_to_return() {
        let mut machine = test_machine();
        let entry = machine.cpu.pc();
        let callback = entry + 0x100;
        machine.memory.write32(entry, 0xE12F_FF1E).unwrap(); // bx lr
        machine.memory.write32(callback, 0xE288_8001).unwrap(); // add r8, r8, #1
        machine.memory.write32(callback + 4, 0xE12F_FF1E).unwrap(); // bx lr
        machine.sysevt_handler = Some(callback);
        machine.create_sent = true;
        machine.initial_paint_sent = true;
        machine.paint_requested = true;

        machine.run_frame();
        assert_eq!(machine.cpu.regs[8], 0);
        machine.run_frame();
        assert_eq!(machine.cpu.regs[8], 1);
    }

    #[test]
    fn guest_heap_supports_large_asset_decode_buffers() {
        let mut machine = test_machine();
        call(&mut machine, "vm_malloc", 2 * 1024 * 1024, 0, 0, 0);
        let first = machine.cpu.regs[0];
        assert_ne!(first, 0);
        call(&mut machine, "vm_malloc", 3 * 1024 * 1024, 0, 0, 0);
        let second = machine.cpu.regs[0];
        assert!(second >= first + 2 * 1024 * 1024);
        machine
            .memory
            .write8(second + 3 * 1024 * 1024 - 1, 42)
            .unwrap();
    }

    #[test]
    fn scripted_key_survives_a_guest_handler_spanning_frames() {
        let mut machine = test_machine();
        let entry = machine.cpu.pc();
        // Keep the CPU busy for just over one frame, then return to idle.
        machine.cpu.regs[2] = INSTRUCTIONS_PER_FRAME as u32 / 2 + 4;
        for (index, instruction) in [0xE252_2001, 0x1AFF_FFFD, 0xE12F_FF1E]
            .into_iter()
            .enumerate()
        {
            machine
                .memory
                .write32(entry + index as u32 * 4, instruction)
                .unwrap();
        }
        let callback = entry + 0x100;
        machine.memory.write32(callback, 0xE288_8001).unwrap(); // add r8, r8, #1
        machine.memory.write32(callback + 4, 0xE12F_FF1E).unwrap(); // bx lr
        machine.keyboard_handler = Some(callback);
        machine.set_press_schedule(vec![(0, VxpKey::Ok)]);
        machine.run_frame();
        assert_eq!(machine.cpu.regs[8], 0);
        machine.run_frame();
        assert_eq!(
            machine.cpu.regs[8], 2,
            "both press and release reach the guest"
        );
    }

    #[test]
    fn extended_blit_reads_opacity_after_the_frame_index() {
        let mut machine = test_machine();
        let src = machine.create_canvas(1, 1);
        let base = machine.lend_primary_canvas();
        machine
            .memory
            .write16(src + VM_CANVAS_DATA_OFFSET, 0xf800)
            .unwrap();
        let stack = machine.cpu.regs[13];
        for (index, word) in [0, 0, 1, 1, 0, 255].into_iter().enumerate() {
            machine
                .memory
                .write32(stack + index as u32 * 4, word)
                .unwrap();
        }
        call(&mut machine, "vm_graphic_blt_ex", base, 0, 0, src);
        assert_eq!(machine.memory.read16(base).unwrap(), 0xf800);
    }

    #[test]
    fn direct_blit_uses_canvas_pixels_stride_and_transparency() {
        let mut machine = test_machine();
        let src = machine.create_canvas(3, 2);
        let dst = machine.lend_primary_canvas();
        for (index, pixel) in [1, TRANSPARENT_KEY, 3, 4, 5, 6].into_iter().enumerate() {
            machine
                .memory
                .write16(src + VM_CANVAS_DATA_OFFSET + index as u32 * 2, pixel)
                .unwrap();
        }
        machine.memory.write16(dst, 9).unwrap();

        // The source rectangle starts in column 1 of a 3-pixel canvas.
        machine.guest_blt(dst, 0, 0, src, 1, 0, 2, 2, 255);
        machine.flush_guest_canvases(None);
        let pixels = machine.screen().pixels();
        assert_eq!(&pixels[..2], &[9, 3]);
        assert_eq!(&pixels[240..242], &[5, 6]);
    }

    #[test]
    fn flatten_layers_draws_into_the_active_canvas_and_releases_the_overlay() {
        let mut machine = test_machine();
        machine.add_layer(0, 0, 4, 3, u32::MAX, None);
        machine.add_layer(1, 1, 2, 1, u32::from(TRANSPARENT_KEY), None);
        call(&mut machine, "vm_graphic_get_layer_buffer", 0, 0, 0, 0);
        let base = machine.cpu.regs[0];
        call(&mut machine, "vm_graphic_get_layer_buffer", 1, 0, 0, 0);
        let overlay = machine.cpu.regs[0];
        machine.memory.write16(base + 12, 9).unwrap();
        machine.memory.write16(overlay, 0xF800).unwrap();
        machine
            .memory
            .write16(overlay + 2, TRANSPARENT_KEY)
            .unwrap();
        let handles = machine.heap_cursor;
        machine.memory.write32(handles, 0).unwrap();
        machine.memory.write32(handles + 4, 1).unwrap();
        call(&mut machine, "vm_graphic_flatten_layer", handles, 2, 0, 0);
        assert_eq!(machine.cpu.regs[0], 0);
        assert_eq!(machine.memory.read16(base + 10).unwrap(), 0xF800);
        assert_eq!(machine.memory.read16(base + 12).unwrap(), 9);
        assert_eq!(machine.layers.len(), 1);
        assert_eq!(machine.add_layer(1, 1, 2, 1, u32::MAX, None), 1);
        call(&mut machine, "vm_graphic_get_layer_buffer", 1, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], overlay);
        assert_eq!(machine.memory.read16(overlay).unwrap(), 0);
    }

    #[test]
    fn mirrored_canvas_uses_the_requested_axis_and_transparency() {
        let mut machine = test_machine();
        let src = machine.create_canvas(2, 2);
        let dst = machine.lend_primary_canvas();
        for (index, color) in [1, 2, 3, TRANSPARENT_KEY].into_iter().enumerate() {
            machine
                .memory
                .write16(src + VM_CANVAS_DATA_OFFSET + index as u32 * 2, color)
                .unwrap();
        }
        let stack = machine.cpu.regs[13];
        machine.memory.write32(stack, 0).unwrap();
        machine.memory.write32(stack + 4, 1).unwrap();
        call(&mut machine, "vm_graphic_mirror", dst, 0, 0, src);
        assert_eq!(machine.memory.read16(dst).unwrap(), 2);
        assert_eq!(machine.memory.read16(dst + 2).unwrap(), 1);
        assert_eq!(machine.memory.read16(dst + 480).unwrap(), 0);
        assert_eq!(machine.memory.read16(dst + 482).unwrap(), 3);
        machine.memory.write32(stack, 1).unwrap();
        machine.memory.write32(stack + 4, 2).unwrap();
        call(&mut machine, "vm_graphic_mirror", dst, 2, 0, src);
        assert_eq!(machine.memory.read16(dst + 4).unwrap(), 3);
        assert_eq!(machine.memory.read16(dst + 6).unwrap(), 0);
        assert_eq!(machine.memory.read16(dst + 484).unwrap(), 1);
        assert_eq!(machine.memory.read16(dst + 486).unwrap(), 2);
    }

    #[test]
    fn rotating_a_canvas_swaps_dimensions_and_preserves_transparent_pixels() {
        let mut machine = test_machine();
        let src = machine.create_canvas(3, 2) + VM_CANVAS_DATA_OFFSET;
        let dst = machine.lend_primary_canvas();
        for (index, pixel) in [1, TRANSPARENT_KEY, 3, 4, 5, 6].into_iter().enumerate() {
            machine
                .memory
                .write16(src + index as u32 * 2, pixel)
                .unwrap();
        }
        machine.memory.write16(dst + 482, 9).unwrap();
        machine.memory.write32(machine.cpu.regs[13], 0).unwrap();
        machine
            .memory
            .write32(machine.cpu.regs[13] + 4, 90)
            .unwrap();
        call(&mut machine, "vm_graphic_rotate", dst, 0, 0, src);
        machine.flush_guest_canvases(None);
        let pixels = machine.screen().pixels();
        assert_eq!(&pixels[..3], &[4, 1, 0]);
        assert_eq!(&pixels[240..243], &[5, 9, 0]);
        assert_eq!(&pixels[480..483], &[6, 3, 0]);
    }

    #[test]
    fn first_explicit_screen_layer_reuses_the_implicit_canvas() {
        let mut machine = test_machine();
        let canvas = machine.lend_primary_canvas();
        machine.memory.write16(canvas, 0xF800).unwrap();
        call(&mut machine, "vm_graphic_create_layer", 0, 0, 240, 320);
        assert_eq!(machine.cpu.regs[0], 0);
        assert_eq!(machine.layers.len(), 1);
        call(&mut machine, "vm_graphic_get_layer_buffer", 0, 0, 0, 0);
        assert_eq!(machine.cpu.regs[0], canvas);
        assert_eq!(machine.memory.read16(canvas).unwrap(), 0xF800);
    }

    #[test]
    fn fill_rect_ex_uses_the_register_width_and_updates_the_lent_canvas() {
        let mut machine = test_machine();
        machine.add_layer(0, 0, 8, 6, u32::MAX, None);
        let canvas = machine.lend_primary_canvas();
        machine.global_color = 0xF800;
        machine.memory.write32(machine.cpu.regs[13], 2).unwrap();
        call(&mut machine, "vm_graphic_fill_rect_ex", 0, 1, 2, 4);
        assert_eq!(
            machine.memory.read16(canvas + (2 * 8 + 4) * 2).unwrap(),
            0xF800
        );
        assert_eq!(
            machine.memory.read16(canvas + (3 * 8 + 4) * 2).unwrap(),
            0xF800
        );
        assert_eq!(machine.memory.read16(canvas + (4 * 8 + 4) * 2).unwrap(), 0);
    }

    #[test]
    fn roundrect_ex_preserves_the_corner_and_existing_interior() {
        let mut machine = test_machine();
        machine.add_layer(0, 0, 8, 8, u32::MAX, None);
        let canvas = machine.lend_primary_canvas();
        machine.memory.write_bytes(canvas, &[0xFF; 128]).unwrap();
        machine.global_color = 0xF800;
        machine.memory.write32(machine.cpu.regs[13], 8).unwrap();
        machine.memory.write32(machine.cpu.regs[13] + 4, 3).unwrap();
        call(&mut machine, "vm_graphic_roundrect_ex", 0, 0, 0, 8);
        assert_eq!(machine.memory.read16(canvas).unwrap(), 0xFFFF);
        assert_eq!(machine.memory.read16(canvas + 4 * 2).unwrap(), 0xF800);
        assert_eq!(
            machine.memory.read16(canvas + (4 * 8 + 4) * 2).unwrap(),
            0xFFFF
        );
    }

    #[test]
    fn filled_rounded_layer_rectangles_use_the_current_color() {
        let mut machine = test_machine();
        let canvas = machine.lend_primary_canvas();
        let stack = machine.cpu.regs[13];
        machine.global_color = 0x07E0;
        machine.memory.write32(stack, 8).unwrap();
        machine.memory.write32(stack + 4, 3).unwrap();
        call(&mut machine, "vm_graphic_fill_roundrect_ex", 0, 1, 1, 8);
        assert_eq!(machine.memory.read16(canvas + 241 * 2).unwrap(), 0);
        assert_eq!(
            machine.memory.read16(canvas + (5 * 240 + 5) * 2).unwrap(),
            0x07E0
        );
    }

    #[test]
    fn pixel_apis_roundtrip_on_the_addressed_canvas() {
        let mut machine = test_machine();
        machine.add_layer(0, 0, 4, 3, u32::MAX, None);
        let canvas = machine.lend_primary_canvas();
        call(&mut machine, "vm_graphic_set_pixel", canvas, 3, 2, 0xF800);
        call(&mut machine, "vm_graphic_get_pixel", canvas, 3, 2, 0);
        assert_eq!(machine.cpu.regs[0], 0xF800);
        call(&mut machine, "vm_graphic_get_pixel", canvas, 4, 2, 0);
        assert_eq!(machine.cpu.regs[0], 0);
    }

    #[test]
    fn fill_roundrect_draws_on_the_supplied_buffer() {
        let mut machine = test_machine();
        let canvas = machine.lend_primary_canvas();
        let stack = machine.cpu.regs[13];
        machine.memory.write32(stack, 8).unwrap();
        machine.memory.write32(stack + 4, 3).unwrap();
        machine.memory.write32(stack + 8, 0xF800).unwrap();
        call(&mut machine, "vm_graphic_fill_roundrect", canvas, 0, 0, 8);
        assert_eq!(machine.memory.read16(canvas).unwrap(), 0);
        assert_eq!(
            machine.memory.read16(canvas + (4 * 240 + 4) * 2).unwrap(),
            0xF800
        );
    }

    #[test]
    fn layer_created_over_a_canvas_presents_blits_to_that_canvas() {
        let mut machine = test_machine();
        let src = machine.create_canvas(1, 1);
        let dst = machine.create_canvas(3, 3);
        machine
            .memory
            .write16(src + VM_CANVAS_DATA_OFFSET, 0xF800)
            .unwrap();
        let stack = machine.cpu.regs[13];
        machine.memory.write32(stack, u32::MAX).unwrap();
        machine.memory.write32(stack + 8, dst).unwrap();
        call(&mut machine, "vm_graphic_create_layer_ex", 0, 0, 3, 3);
        assert_eq!(machine.cpu.regs[0], 0);

        machine.guest_blt(dst, 1, 1, src, 0, 0, 1, 1, 255);
        assert_eq!(
            machine
                .memory
                .read16(dst + VM_CANVAS_DATA_OFFSET + 8)
                .unwrap(),
            0xF800
        );
        assert_eq!(machine.memory.read16(dst + 8).unwrap(), 0);
        machine.memory.write32(stack, 0).unwrap();
        call(&mut machine, "vm_graphic_flush_layer", stack, 1, 0, 0);
        assert_eq!(machine.screen.pixels()[241], 0xF800);
    }

    #[test]
    fn layer_text_can_position_the_glyphs_by_baseline() {
        let mut machine = test_machine();
        let canvas = machine.lend_primary_canvas();
        let string = machine.api_scratch();
        machine.write_guest_ucs2(string, "AA", 3);
        machine.global_color = 0xFFFF;
        let stack = machine.cpu.regs[13];
        machine.memory.write32(stack, 1).unwrap();
        machine.memory.write32(stack + 4, 4).unwrap();
        call(
            &mut machine,
            "vm_graphic_textout_to_layer_by_baseline",
            0,
            0,
            16,
            string,
        );
        let rendered =
            |x: u32, y: u32| machine.memory.read16(canvas + (y * 240 + x) * 2).ok() == Some(0xFFFF);
        assert!((0..16).any(|y| (0..8).any(|x| rendered(x, y))));
        assert!(!(0..32).any(|y| (8..16).any(|x| rendered(x, y))));
    }

    #[test]
    fn drawtext_takes_a_count_of_wide_characters() {
        let mut machine = test_machine();
        let text = machine.api_scratch();
        machine.write_guest_ucs2(text, "AA", 3);
        machine
            .memory
            .write32(machine.cpu.regs[13], 0xFFFF)
            .unwrap();
        call(&mut machine, "vm_graphic_drawtext", 0, 0, text, 2);
        machine.flush_guest_canvases(None);
        let pixels = machine.screen.pixels();
        assert!(pixels
            .as_chunks::<240>()
            .0
            .iter()
            .take(16)
            .any(|row| row[8..16].contains(&0xFFFF)));
    }

    #[test]
    fn image_draw_survives_sync_of_a_guest_owned_layer() {
        let mut machine = test_machine();
        let layer = machine.lend_primary_canvas();
        let image = image::RgbImage::from_pixel(1, 1, image::Rgb([255, 0, 0]));
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = machine.publish_block(0, png.get_ref()).unwrap();
        machine
            .memory
            .write32(machine.cpu.regs[13], png.get_ref().len() as u32)
            .unwrap();

        call(
            &mut machine,
            "vm_graphic_draw_image_from_memory",
            0,
            2,
            1,
            data,
        );
        let index = usize::from(machine.screen.width()) + 2;
        assert_eq!(
            machine.memory.read16(layer + index as u32 * 2).unwrap(),
            0xF800
        );
        machine.flush_guest_canvases(None);
        assert_eq!(machine.screen.pixels()[index], 0xF800);
    }

    #[test]
    fn nonblocking_flush_presents_the_selected_layer_immediately() {
        let mut machine = test_machine();
        machine.add_layer(0, 0, 1, 1, u32::MAX, None);
        machine.add_layer(0, 0, 1, 1, u32::MAX, None);
        machine.layers[0].buffer[0] = 0xF800;
        machine.layers[1].buffer[0] = 0x07E0;
        let handles = machine.cpu.regs[13];
        machine.memory.write32(handles, 0).unwrap();
        call(
            &mut machine,
            "vm_graphic_flush_layer_non_block",
            handles,
            1,
            0,
            0,
        );
        assert_eq!(machine.screen.pixels()[0], 0xF800);

        machine.layers[0].buffer[0] = 0x001F;
        machine.cpu.set_pc(IDLE_ADDR);
        machine.run_frame();
        assert_eq!(machine.screen.pixels()[0], 0xF800);
    }

    #[test]
    fn ascii_to_ucs2_writes_terminated_units() {
        let mut machine = test_machine();
        let src = machine.heap_cursor + 4;
        let dst = src + 64;
        machine.memory.write_bytes(src, b"AB").unwrap();
        machine.memory.write8(src + 2, 0).unwrap();
        call(&mut machine, "vm_ascii_to_ucs2", dst, 16, src, 0);
        assert_eq!(machine.cpu.regs[0], 0);
        assert_eq!(machine.memory.read16(dst).unwrap(), b'A' as u16);
        assert_eq!(machine.memory.read16(dst + 2).unwrap(), b'B' as u16);
        assert_eq!(machine.memory.read16(dst + 4).unwrap(), 0);
    }

    #[test]
    fn et_dyn_relative_relocations_are_applied_at_boot() {
        let (image, target) = crate::loader::test_et_dyn_image(23, 0);
        let package = crate::format::PackageInfo::new(crate::format::PackageKind::Elf, image);
        let machine = VxpMachine::new(package).unwrap();
        assert_eq!(
            machine.memory.read32(RAM_BASE + target).unwrap(),
            RAM_BASE + 0x1234
        );
    }

    #[test]
    fn unknown_dynamic_imports_are_rejected() {
        let (image, _) = crate::loader::test_et_dyn_image(2, 1);
        let package = crate::format::PackageInfo::new(crate::format::PackageKind::Elf, image);
        assert!(matches!(
            VxpMachine::new(package),
            Err(VxpError::UnsupportedDynamicSymbol(name)) if name == "unresolved"
        ));
    }
}
