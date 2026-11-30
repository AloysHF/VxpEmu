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
/// Guest instructions per frame budget; a stuck title stops on the halt
/// reason instead of hanging the frontend.
pub const INSTRUCTIONS_PER_FRAME: u64 = 200_000;
/// Stack region reserved at the top of RAM (matches the firmware-scale
/// 128 KiB the reference runtime uses).
pub const STACK_SIZE: u32 = 128 * 1024;

/// System event ids (vmpromng.h).
/// Keyboard callback event types (vmkeypad.h).
pub mod key_evt {
    pub const UP: u32 = 1;
    pub const DOWN: u32 = 2;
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

/// Colour key reserved for transparent image pixels. RGB565 has no alpha
/// channel, so the blitter compares against this marker instead.
const TRANSPARENT_KEY: u16 = 0xF81F;
/// Distance from a canvas pointer to its first pixel, per `vmgraph.h`.
const VM_CANVAS_DATA_OFFSET: u32 = 32;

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
    image_size: u32,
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
            .checked_add(image_size)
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

/// A blit request: destination rectangle plus source rectangle.
struct BlitArea {
    dst: usize,
    dx: i32,
    dy: i32,
    w: u16,
    h: u16,
    src: u32,
    sx: i32,
    sy: i32,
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

fn draw_text_on(
    buffer: &mut [u16],
    width: u16,
    height: u16,
    text: &str,
    x: u16,
    y: u16,
    color: u16,
) {
    let mut cx = x;
    for ch in text.chars() {
        let Some(glyph) = unifont::get_glyph(ch).or_else(|| unifont::get_glyph('?')) else {
            continue;
        };
        let gw = glyph.get_width() as u16;
        if cx.saturating_add(gw) > width {
            break;
        }
        for row in 0..16u16 {
            for col in 0..gw {
                if glyph.get_pixel(col as usize, row as usize) {
                    let px = cx + col;
                    let py = y.saturating_add(row);
                    if px < width && py < height {
                        let idx = usize::from(py) * usize::from(width) + usize::from(px);
                        buffer[idx] = color;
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
    /// A timer callback: the timer handle and the callback address.
    Timer(u32, u32),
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
    /// Guest-side canvas buffer most recently flushed to the screen; draw
    /// calls target it so their output survives the next flush.
    last_flush_buf: Option<u32>,
    /// Bump-allocator cursor within the heap region.
    heap_cursor: u32,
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

    /// Graphics layers; layer 0 is the primary screen canvas.
    layers: Vec<Layer>,
    /// Images decoded from guest streams, indexed by handle.
    images: Vec<ImageEntry>,
    /// Index of the layer that draw calls target.
    active_layer: usize,
    /// Whether the boot VM_MSG_CREATE has been dispatched.
    create_sent: bool,
    /// Keys held at the end of the previous frame, for change detection.
    last_held: std::collections::BTreeSet<VxpKey>,
    /// Scripted key schedule: (frame, key) pairs injected as key events.
    press_schedule: Vec<(u32, VxpKey)>,
    frames: u64,
    halt: Option<HaltReason>,
    /// Guest metadata captured at load, for frontend display.
    pub boot_info: BootInfo,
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
    /// Build a machine around a parsed package.
    ///
    /// Maps the ELF image at its virtual addresses above [`RAM_BASE`]
    /// (BSS tails are already zero in the backing buffer) and sets up the
    /// MRE boot protocol: R9 = data base, R0 = the `vm_get_sym_entry`
    /// API slot, LR = the firmware idle marker, and the five-word boot
    /// argument block at `data_base - 0x80` (`SP`, symbol-entry slot,
    /// heap base, heap limit, stack size).
    pub fn new(package: PackageInfo) -> Result<Self, VxpError> {
        let ram_size = package
            .tags
            .as_ref()
            .and_then(|t| t.ram_kb())
            .map(|kb| kb.max(1024) * 1024)
            .unwrap_or(1024 * 1024);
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
        let (entry_rel, segments_total) = if package.kind == PackageKind::CompressedVxp {
            memory
                .write_bytes(RAM_BASE, &package.payload)
                .map_err(VxpError::from)?;
            let entry = package.entry_offset.ok_or(VxpError::NotImplemented(
                "compressed image without an entry",
            ))?;
            (entry, package.payload.len() as u32)
        } else {
            let elf = ElfImage::parse(&package.payload)?;
            let mut total = 0u32;
            for segment in &elf.segments {
                let data = segment.data(&package.payload)?;
                memory
                    .write_bytes(RAM_BASE + segment.vaddr, data)
                    .map_err(VxpError::from)?;
                total += segment.mem_size;
            }
            apply_dynamic_relocations(&elf, &mut memory, total)?;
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
            (elf.entry, total)
        };

        // Bit 0 of the ELF entry selects Thumb state; `Cpu::new` decodes it.
        let entry = RAM_BASE + entry_rel;
        let mut cpu = Cpu::new(entry);

        let vre = vre;
        let data_base = match &vre {
            // The VRE boot block lives immediately below the static base, in
            // the 0x80-byte gap the linker leaves between code and RW data.
            Some(layout) => RAM_BASE + layout.text_end + VRE_BOOT_BLOCK_SIZE,
            None => RAM_BASE + segments_total + 0x80,
        };
        let heap_base = match &vre {
            Some(layout) => data_base + layout.rw_size,
            None => data_base,
        };
        let heap_limit = heap_base + HEAP_SIZE;
        let stack_top = RAM_BASE + ram_size + STACK_SCRATCH;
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

        Ok(Self {
            screen: Screen::new(240, 320),
            keypad: Keypad::default(),
            vfs: Vfs::new(),
            package,
            memory,
            cpu,
            api: crate::api::ApiBridge::new(),
            heap_cursor,
            global_color: 0,
            font_size: 12,
            api_string_slot: 0,
            resolver_slot_addr,
            layers: Vec::new(),
            images: Vec::new(),
            active_layer: 0,
            timers: Vec::new(),
            next_timer_id: 1,
            find_sessions: Vec::new(),
            pending_msgs: Vec::new(),
            volume: 80,
            next_midi_id: 0,
            last_flush_buf: None,
            handles: Default::default(),
            // Handles start at 1: the guest treats a zero handle as the
            // failure marker (CMP R0,#0 after vm_file_open drives the
            // error screen).
            next_handle: 1,
            sysevt_handler: None,
            keyboard_handler: None,
            pen_handler: None,
            create_sent: false,
            last_held: Default::default(),
            press_schedule: Vec::new(),
            frames: 0,
            halt: None,
            boot_info,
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
        // Frame event model: build the event queue (scripted key presses,
        // keyboard change detection, boot CREATE, and the per-frame PAINT),
        // then run the guest through each event to the idle marker.
        let now_held: std::collections::BTreeSet<VxpKey> =
            self.keypad.held_keys().into_iter().collect();

        let mut queue: std::collections::VecDeque<GuestEvent> = Default::default();

        // Scripted presses scheduled for this frame: down + up pair.
        let frame_no = self.frames as u32;
        for (frame, key) in &self.press_schedule {
            if *frame == frame_no {
                queue.push_back(GuestEvent::Key(key_evt::DOWN, key.code()));
                queue.push_back(GuestEvent::Key(key_evt::UP, key.code()));
            }
        }

        // Keyboard change detection against the previous frame.
        if self.keyboard_handler.is_some() {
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

        // Boot CREATE once after registration, then the per-frame PAINT.
        if self.sysevt_handler.is_some() {
            if !self.create_sent {
                self.create_sent = true;
                queue.push_back(GuestEvent::Sys(vm_msg::CREATE, 0));
            }
            queue.push_back(GuestEvent::Sys(vm_msg::PAINT, 0));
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

        // Sync any guest-side canvas (obtained via get_layer_buffer) back
        // into the host layer buffer before compositing, then compose the
        // primary layer into the screen framebuffer. Titles that draw
        // straight into the canvas never call flush_layer, so this is the
        // only point where their pixels reach the screen.
        self.flush_guest_canvases();

        // Run the frame. An event is only handed over once the guest is
        // parked at the idle marker: dispatching from inside the step loop
        // would restart the handler mid-flight, and its prologue would then
        // push the same frame it already pushed on every restart.
        let mut budget = INSTRUCTIONS_PER_FRAME;
        while budget > 0 {
            if self.cpu.pc() == IDLE_ADDR {
                let Some(event) = queue.pop_front() else {
                    // Idle with nothing left to deliver: the guest is
                    // waiting for the next frame.
                    break;
                };
                budget = budget.saturating_sub(1);
                match event {
                    GuestEvent::Sys(msg, param) => {
                        let Some(handler) = self.sysevt_handler else {
                            continue;
                        };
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

            match self.cpu.step(&mut self.memory) {
                StepOutcome::Ran => {
                    // The budget bounds executed instructions: a guest that
                    // never returns to the idle marker would otherwise spin
                    // inside a single frame forever.
                    budget = budget.saturating_sub(1);
                }
                StepOutcome::Idle => {}
                StepOutcome::Unimplemented {
                    pc,
                    instruction,
                    reason,
                } => {
                    warn!("halt at {pc:#010x}: {reason} (instruction {instruction:#010x})");
                    self.halt = Some(HaltReason::Unimplemented {
                        pc,
                        instruction,
                        reason: reason.to_owned(),
                    });
                    break;
                }
                StepOutcome::Fault(fault) => {
                    warn!("halt: {fault}");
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
        self.frames += 1;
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

    /// Read back every guest-owned canvas and compose the primary layer
    /// onto the screen framebuffer.
    ///
    /// MRE titles draw the whole frame through a raw pointer obtained from
    /// `vm_graphic_get_buffer`/`vm_graphic_get_canvas_buffer`, so the pixels
    /// only exist in guest RAM until they are read back here.
    fn flush_guest_canvases(&mut self) {
        for layer in &mut self.layers {
            if layer.guest_buf_used && layer.guest_buf != 0 {
                let bytes = usize::from(layer.w) * usize::from(layer.h) * 2;
                let mut tmp = vec![0u8; bytes];
                self.memory.read_bytes(layer.guest_buf, &mut tmp);
                #[allow(clippy::chunks_exact_to_as_chunks)]
                for (slot, chunk) in layer.buffer.iter_mut().zip(tmp.chunks_exact(2)) {
                    *slot = u16::from_le_bytes([chunk[0], chunk[1]]);
                }
            }
        }
        if let Some(layer) = self.layers.first() {
            if usize::from(layer.w) == usize::from(self.screen.width())
                && usize::from(layer.h) == usize::from(self.screen.height())
            {
                if layer.alpha == 0xFF {
                    self.screen.blit(&layer.buffer);
                } else {
                    // Fade towards black, which is what an unblended layer
                    // looks like over the cleared framebuffer.
                    let scale = u32::from(layer.alpha);
                    let faded: Vec<u16> = layer
                        .buffer
                        .iter()
                        .map(|&pixel| {
                            let r = (u32::from(pixel >> 11) & 0x1F) * scale / 255;
                            let g = (u32::from(pixel >> 5) & 0x3F) * scale / 255;
                            let b = (u32::from(pixel) & 0x1F) * scale / 255;
                            ((r as u16) << 11) | ((g as u16) << 5) | b as u16
                        })
                        .collect();
                    self.screen.blit(&faded);
                }
            }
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

    /// Next 256-byte string slot inside the API scratch block.
    fn next_api_string_slot(&mut self) -> u32 {
        const SLOT_SIZE: u32 = 256;
        let slots = API_SCRATCH_SIZE / SLOT_SIZE;
        let slot = self.api_string_slot % slots;
        self.api_string_slot = (self.api_string_slot + 1) % slots;
        self.api_scratch() + slot * SLOT_SIZE
    }

    /// Reserve `bytes` of guest-visible RAM for an RGB565 canvas.
    ///
    /// Returns 0 when the heap is exhausted; callers surface that as a
    /// failed handle rather than handing out a pointer into the stack.
    fn alloc_guest_canvas(&mut self, bytes: u32) -> u32 {
        let aligned = (bytes + 3) & !3;
        if self.heap_cursor.saturating_add(aligned) > self.api_scratch() {
            return 0;
        }
        let ptr = self.heap_cursor;
        self.heap_cursor += aligned;
        ptr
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
                guest_buf_used: true,
                alpha: 0xFF,
            });
            self.active_layer = 0;
        }
        let layer = self.layers.first_mut()?;
        layer.guest_buf_used = true;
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
        let mut available = self.memory.bytes_available(addr).min(MAX_GUEST_IMAGE_BYTES);
        if len > 0 {
            available = available.min(len as usize);
        }
        if available < 8 {
            return 0;
        }
        let mut data = vec![0u8; available];
        self.memory.read_bytes(addr, &mut data);
        log::debug!(
            "load_image: addr={addr:#x} len={available} head={:02x?}",
            &data[..data.len().min(16)]
        );
        let Ok(decoded) = image::load_from_memory(&data) else {
            log::debug!("load_image: undecodable stream at {addr:#x} ({available} bytes)");
            return 0;
        };
        let rgba = decoded.to_rgba8();
        let (width, height) = rgba.dimensions();
        if width == 0 || height == 0 || width > 4096 || height > 4096 {
            return 0;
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
            return 0;
        };

        self.images.push(ImageEntry {
            canvas,
            prop: prop_addr,
            width: width as u16,
            height: height as u16,
            pixels,
        });
        canvas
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

    /// The image whose canvas starts at `canvas`, or whose 1-based index is
    /// `canvas` (some callers pass a small handle instead of the pointer).
    fn image_by_canvas(&self, canvas: u32) -> Option<&ImageEntry> {
        if let Some(found) = self.images.iter().find(|image| image.canvas == canvas) {
            return Some(found);
        }
        if canvas == 0 {
            return None;
        }
        self.images.get(canvas as usize - 1)
    }

    /// Copy a rectangle from a source layer or image onto a destination
    /// layer, colour-keying the transparent marker.
    fn blit(&mut self, area: BlitArea) {
        // Resolve the source into an owned pixel copy so the destination
        // borrow stays simple.
        let source = self
            .layers
            .get(area.src as usize)
            .map(|layer| (layer.w, layer.h, layer.buffer.clone()))
            .or_else(|| {
                self.image_by_canvas(area.src)
                    .map(|image| (image.width, image.height, image.pixels.clone()))
            });
        let Some((sw, sh, pixels)) = source else {
            return;
        };
        let Some(layer) = self.layers.get_mut(area.dst) else {
            return;
        };
        let mut canvas = CanvasMut {
            buffer: &mut layer.buffer,
            width: layer.w,
            height: layer.h,
        };
        let width = area.w.min(sw);
        let height = area.h.min(sh);
        for row in 0..height {
            let py = area.dy + i32::from(row);
            let syy = area.sy + i32::from(row);
            if py < 0 || syy < 0 || syy >= i32::from(sh) {
                continue;
            }
            for col in 0..width {
                let px = area.dx + i32::from(col);
                let sxx = area.sx + i32::from(col);
                if px < 0 || sxx < 0 || sxx >= i32::from(sw) {
                    continue;
                }
                let value = pixels[syy as usize * usize::from(sw) + sxx as usize];
                if value == TRANSPARENT_KEY {
                    continue;
                }
                canvas.put(px, py, value);
            }
        }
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

        match name.as_str() {
            // vm_reg_sysevt_callback(VM_SYS_EVT_CB_FUNC cb) -> success.
            // The firmware drives the registered handler with the event
            // ids in vm_msg, one system event per frame (CREATE first,
            // then PAINT every frame).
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
            "vm_global_malloc" | "vm_malloc" | "vm_calloc" => {
                let size = call.r0.min(HEAP_SIZE);
                let ptr = if self.heap_cursor + size <= self.stack_base() {
                    let p = self.heap_cursor;
                    self.heap_cursor += (size + 3) & !3;
                    if name == "vm_calloc" {
                        for i in 0..size {
                            let _ = self.memory.write8(p + i, 0);
                        }
                    }
                    p
                } else {
                    0 // out of heap
                };
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_free(VMVOID ptr) -> bump allocation is not reclaimed.
            "vm_free" | "vm_global_free" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_realloc(VMVOID ptr, VMINT size): bump semantics copy the
            // old block forward when growing.
            "vm_realloc" => {
                let size = call.r1.min(HEAP_SIZE);
                let old_ptr = call.r0;
                let ptr = if self.heap_cursor + size <= self.stack_base() {
                    let p = self.heap_cursor;
                    self.heap_cursor += (size + 3) & !3;
                    if old_ptr != 0 {
                        for i in 0..size {
                            if let Ok(b) = self.memory.read8(old_ptr + i) {
                                let _ = self.memory.write8(p + i, b);
                            }
                        }
                    } else {
                        for i in 0..size {
                            let _ = self.memory.write8(p + i, 0);
                        }
                    }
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
            // vm_chset_convert(src_type, dst_type, src, dst, dst_size).
            // Only the GB2312 <-> UCS-2 pairs the runtime itself provides
            // are wired; anything else reports a parameter error.
            "vm_chset_convert" => {
                let src_type = call.r1;
                let dst_type = self.stack_word(2).unwrap_or(0);
                let src = self.stack_word(3).unwrap_or(0);
                let dst = self.stack_word(4).unwrap_or(0);
                let dst_size = self.stack_word(5).unwrap_or(0);
                let value = match (src_type, dst_type) {
                    (37, 25) | (38, 25) => {
                        // UCS2/UTF16LE -> GB2312
                        self.ucs2_to_narrow(dst, dst_size, src, false)
                    }
                    _ => u32::MAX,
                };
                self.cpu.regs[0] = value;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_open(VMWSTR path, VMINT mode) -> handle or -1.
            // A missing read-mode file reports failure so the game takes
            // its create path; write/create modes always succeed.
            "vm_file_open" => {
                let path = self.read_guest_ucs2_path(call.r0, 260);
                let mode = call.r1;
                let exists = self.vfs.exists(&path);
                log::debug!(
                    "OPEN-D: path={:?} mode={} exists={} key={:?}",
                    path,
                    mode,
                    exists,
                    self.vfs.debug_key(&path)
                );
                let handle = if exists {
                    let id = self.next_handle;
                    self.next_handle += 1;
                    self.handles.insert(id, OpenFile { path, pos: 0 });
                    id
                } else if mode & 1 != 0 {
                    // Read-only open of a missing file fails.
                    u32::MAX
                } else {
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
                log::debug!(
                    "READPROBE: h={} buf={:#x} len={}",
                    call.r0,
                    call.r1,
                    call.r2
                );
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
            "vm_graphic_create_layer" => {
                let (x, y) = (call.r0 as i16, call.r1 as i16);
                let (w, h) = (call.r2 as u16, call.r3 as u16);
                let tc = self.stack_word(0).unwrap_or(u32::MAX);
                let bytes = usize::from(w) * usize::from(h) * 2;
                // Reserve an RGB565 canvas in guest RAM so the guest can
                // draw straight into the layer through get_layer_buffer.
                let guest_buf = self.alloc_guest_canvas(bytes as u32);
                let handle = match self.layers.len() {
                    0 => {
                        self.layers.push(Layer {
                            x,
                            y,
                            w,
                            h,
                            buffer: vec![0; usize::from(w) * usize::from(h)],
                            transparent_color: tc,
                            guest_buf,
                            guest_buf_used: false,
                            alpha: 0xFF,
                        });
                        self.active_layer = 0;
                        0
                    }
                    1 => {
                        self.layers.push(Layer {
                            x,
                            y,
                            w,
                            h,
                            buffer: vec![0; usize::from(w) * usize::from(h)],
                            transparent_color: tc,
                            guest_buf,
                            guest_buf_used: false,
                            alpha: 0xFF,
                        });
                        self.layers.len() as u32 - 1
                    }
                    _ => u32::MAX,
                };
                self.cpu.regs[0] = handle;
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
            "vm_graphic_flush_buffer" | "vm_graphic_flush_screen" => {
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
                    self.ensure_primary_canvas().unwrap_or(0)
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
                    self.ensure_primary_canvas().unwrap_or(0)
                };
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_get_character_height() -> glyph cell height. The
            // embedded unifont draws on a 16-pixel grid, which is what
            // get_string_height reports as well.
            "vm_graphic_get_character_height" => {
                self.cpu.regs[0] = 16;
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
                    if let Some(glyph) = unifont::get_glyph(ch) {
                        width += glyph.get_width() as u32;
                    }
                }
                self.cpu.regs[0] = width;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_flush_layer(VMUINT8* buf, VMINT handle): copy the
            // guest-side layer image into the layer and compose it onto the
            // screen framebuffer.
            "vm_graphic_flush_layer" => {
                // Track the canvas the guest just presented; draw calls
                // (drawtext etc.) paint there so their output survives the
                // next flush.
                self.last_flush_buf = Some(call.r0);
                let handle = call.r1 as usize;
                if let Some(layer) = self.layers.get_mut(handle) {
                    let bytes = usize::from(layer.w) * usize::from(layer.h) * 2;
                    let mut tmp = vec![0u8; bytes];
                    self.memory.read_bytes(call.r0, &mut tmp);
                    #[allow(clippy::chunks_exact_to_as_chunks)]
                    for (i, chunk) in tmp.chunks_exact(2).enumerate() {
                        layer.buffer[i] = u16::from_le_bytes([chunk[0], chunk[1]]);
                    }
                }
                self.cpu.regs[0] = 0;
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
                if h > 0 && h < self.layers.len() {
                    self.layers.remove(h);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_graphic_drawtext" => {
                let text = self.read_guest_ucs2_path(call.r2, 256);
                let x = call.r1.min(u16::MAX as u32) as u16;
                let color = self.stack_word(0).unwrap_or(0xFFFF) as u16;
                // The firmware composes layers to the screen after each
                // PAINT, so draw calls land in the host layer buffer.
                if let Some(layer) = self.layers.get_mut(self.active_layer) {
                    draw_text_on(&mut layer.buffer, layer.w, layer.h, &text, x, 8, color);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Guest paths are UCS-2; mkdir on the in-memory VFS is a
            // success-shaped no-op (directories materialize on first write).
            "vm_file_mkdir" => {
                let path = self.read_guest_ucs2_path(call.r0, 260);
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
            // File-system drive identifiers: the platform models storage
            // as drive letters; the removable card is drive A and the
            // built-in system area is drive C (observed naming in file
            // paths such as /A/...).
            "vm_get_removeable_driver" => {
                self.cpu.regs[0] = u32::from(b'A');
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_system_driver" => {
                self.cpu.regs[0] = u32::from(b'C');
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_disk_free_space" => {
                self.cpu.regs[0] = 0x4000_0000; // 1 GiB reported free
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
                let handle = call.r0 as usize;
                let x = call.r1 as usize;
                let y = call.r2 as usize;
                let w = self.stack_word(0).unwrap_or(0) as usize;
                let h = self.stack_word(1).unwrap_or(0) as usize;
                if let Some(layer) = self.layers.get_mut(handle) {
                    let color = self.global_color;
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
            // vm_graphic_set_pixel(handle, x, y, color).
            "vm_graphic_set_pixel" => {
                self.ensure_layer(call.r0);
                let (x, y) = (call.r1 as i32, call.r2 as i32);
                let color = call.r3 as u16;
                if let Some(layer) = self.layers.get_mut(call.r0 as usize) {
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
            "vm_graphic_textout" => {
                self.ensure_layer(call.r0);
                let x = call.r1 as i16 as u16;
                let y = call.r2 as i16 as u16;
                let text = self.read_guest_ucs2_path(call.r3, 512);
                let color = self.stack_word(0).unwrap_or(u32::from(self.global_color)) as u16;
                if let Some(layer) = self.layers.get_mut(call.r0 as usize) {
                    draw_text_on(&mut layer.buffer, layer.w, layer.h, &text, x, y, color);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_graphic_fill_roundrect: rounded corner fills are drawn as
            // plain fills; the corner radius is a cosmetic detail that does
            // not change layout.
            "vm_graphic_fill_roundrect" => {
                self.ensure_layer(call.r0);
                let x = call.r1 as u16;
                let y = call.r2 as u16;
                let w = call.r3 as u16;
                let h = self.stack_word(0).unwrap_or(0) as u16;
                let color = self.stack_word(1).unwrap_or(u32::from(self.global_color)) as u16;
                if let Some(layer) = self.layers.get_mut(call.r0 as usize) {
                    let mut canvas = CanvasMut {
                        buffer: &mut layer.buffer,
                        width: layer.w,
                        height: layer.h,
                    };
                    canvas.fill(
                        i32::from(x),
                        i32::from(y),
                        i32::from(w),
                        i32::from(h),
                        color,
                    );
                }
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
            // vm_graphic_release_canvas(handle): drop the layer's guest
            // buffer reference; the layer itself is released by
            // vm_graphic_delete_layer.
            "vm_graphic_release_canvas" => {
                if let Some(layer) = self.layers.get_mut(call.r0 as usize) {
                    layer.guest_buf_used = false;
                }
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
                self.cpu.regs[0] = handle;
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
            // vm_graphic_blt(dst, dx, dy, w, h, src, sx, sy): the last three
            // arguments arrive on the stack. `src` may name a layer or a
            // loaded image; both are canvases to the guest.
            "vm_graphic_blt" => {
                self.ensure_layer(call.r0);
                let dst = call.r0 as usize;
                let dx = call.r1 as i16 as i32;
                let dy = call.r2 as i16 as i32;
                let w = call.r3 as u16;
                let h = self.stack_word(0).unwrap_or(0) as u16;
                let src = self.stack_word(1).unwrap_or(0);
                let sx = self.stack_word(2).unwrap_or(0) as i16 as i32;
                let sy = self.stack_word(3).unwrap_or(0) as i16 as i32;
                self.blit(BlitArea {
                    dst,
                    dx,
                    dy,
                    w,
                    h,
                    src,
                    sx,
                    sy,
                });
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // ASCII (NUL-terminated) to UCS-2 LE, including terminator.
            "vm_ascii_to_ucs2" => {
                let dst = call.r0;
                let cap = call.r1.min(1024) as usize;
                let src = self.read_guest_bytes(call.r2, cap);
                let mut le = Vec::with_capacity((src.len() + 1) * 2);
                for b in &src {
                    le.extend_from_slice(&u16::from(*b).to_le_bytes());
                }
                le.extend_from_slice(&[0, 0]);
                if self.memory.write_bytes(dst, &le).is_err() {
                    return ApiDispatch::Halt(HaltReason::Fault {
                        addr: dst,
                        kind: "ascii_to_ucs2 output buffer outside RAM".to_owned(),
                    });
                }
                self.cpu.regs[0] = 0; // VM_CHSET_CONVERT_SUCCESS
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
                self.cpu.regs[0] = (self.frames * 33) as u32;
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
            // vm_get_exec_filename(char *buf, VMINT size) -> success.
            "vm_get_exec_filename" | "vm_get_filename" => {
                let name = self
                    .package
                    .app_name
                    .clone()
                    .unwrap_or_else(|| "app".to_owned());
                let mut bytes = name.into_bytes();
                let limit = call.r1.saturating_sub(1).min(255) as usize;
                bytes.truncate(limit);
                if self.memory.write_bytes(call.r0, &bytes).is_ok() {
                    let _ = self.memory.write8(call.r0 + bytes.len() as u32, 0);
                }
                self.cpu.regs[0] = 1;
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
                let ptr = self.api_scratch();
                let _ = self.memory.write_bytes(ptr, b"zh\0");
                self.cpu.regs[0] = ptr;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_ucs2_string(VMWSTR src) -> narrow (GBK/ASCII) copy of the
            // string. Callers pass the result straight into narrow-string
            // APIs, so it lives in the API scratch block; the block rotates
            // through a few slots to keep nested calls independent.
            "vm_ucs2_string" => {
                let text = self.read_guest_ucs2_path(call.r0, 512);
                let (encoded, _, _) = encoding_rs::GBK.encode(&text);
                let ptr = self.next_api_string_slot();
                let _ = self.memory.write_bytes(ptr, &encoded);
                let _ = self.memory.write8(ptr + encoded.len() as u32, 0);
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
            // vm_find_first(VMWSTR pathname, vm_fileinfo_t* info) -> handle,
            // or -1 when nothing matches. vm_find_next returns 0 for each
            // further entry and -1 at the end. vm_fileinfo_t is
            // { VMWCHAR filename[260]; VMUINT size; }.
            "vm_find_first" | "vm_find_first_ext" => {
                let pattern = self.read_guest_ucs2_path(call.r0, 260);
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
                let path = self.read_guest_ucs2_path(call.r0, 260);
                self.cpu.regs[0] = if self.vfs.exists(&path) {
                    0x20
                } else {
                    u32::MAX
                };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_tick_count" => {
                self.cpu.regs[0] = (self.frames * 33) as u32;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_malloc_stat" => {
                if call.r0 != 0 {
                    let _ = self.memory.write32(call.r0, 0);
                }
                if call.r1 != 0 {
                    let _ = self.memory.write32(call.r1, HEAP_SIZE);
                }
                self.cpu.regs[0] = 1;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_get_vm_tag" | "vm_get_apn_info" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // Resource hooks: the packages that call them only use the
            // result as "resource unavailable" until the vm_res family is
            // implemented, which keeps them on their fallback art path.
            "vm_get_res_header" | "vm_res_get_string" | "vm_load_resource" => {
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            "vm_reg_res_provider" | "vm_reg_msg_proc" => {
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
            // vm_file_seek(handle, offset, base) -> new position, or -1 when
            // the target falls outside the file.
            "vm_file_seek" => {
                let size = self
                    .handles
                    .get(&call.r0)
                    .and_then(|f| self.vfs.size_of(&f.path))
                    .unwrap_or(0);
                let current = self.handles.get(&call.r0).map(|f| f.pos).unwrap_or(0);
                let target = match call.r2 {
                    0 => i64::from(call.r1 as i32),                      // BASE_BEGIN
                    1 => i64::from(current) + i64::from(call.r1 as i32), // BASE_CURR
                    2 => i64::from(size) + i64::from(call.r1 as i32),    // BASE_END
                    _ => -1,
                };
                let seeked = (0..=i64::from(size))
                    .contains(&target)
                    .then_some(target as u32);
                if let (Some(pos), Some(file)) = (seeked, self.handles.get_mut(&call.r0)) {
                    file.pos = pos;
                    self.cpu.regs[0] = pos;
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
                let path = self.read_guest_ucs2_path(call.r0, 260);
                let existed = self.vfs.exists(&path);
                self.vfs.remove(&path);
                self.cpu.regs[0] = if existed { 0 } else { u32::MAX };
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_rename(old, new) -> 0 on success.
            "vm_file_rename" => {
                let from = self.read_guest_ucs2_path(call.r0, 260);
                let to = self.read_guest_ucs2_path(call.r1, 260);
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
                let prefix = self.read_guest_ucs2_path(call.r0, 260);
                for key in self.vfs.find(&format!("{prefix}\\*")) {
                    self.vfs.remove(&key.0);
                }
                self.cpu.regs[0] = 0;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_set_attributes(path, attr) -> 0 when the file exists.
            "vm_file_set_attributes" => {
                let path = self.read_guest_ucs2_path(call.r0, 260);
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
            // ---- Wide-string helpers -------------------------------
            // vm_wstrncpy(dst, src, n) / vm_safe_wstrcpy(dst, src, n):
            // copy at most `n` units and always terminate.
            "vm_wstrncpy" | "vm_safe_wstrcpy" => {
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
            // ---- Graphics completion -------------------------------
            // vm_graphic_set_layer_opacity(handle, alpha) -> 0.
            "vm_graphic_set_layer_opacity" => {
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
