//! Machine scaffold: package + address space + CPU + screen + keypad,
//! advanced one frame at a time.

use std::collections::BTreeMap;

use log::warn;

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
/// Heap reserved between the data segment and the stack.
pub const HEAP_SIZE: u32 = 256 * 1024;

/// Extra RAM above the reported stack top. The tag value is the
/// application's minimum requirement, not the whole physical RAM; real
/// firmware leaves scratch space above the initial SP for positive
/// stack-relative addresses emitted by the compiler.
const STACK_SCRATCH: u32 = 0x1000;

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

/// Render a glyph line onto a layer buffer.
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
    /// A guest access outside the RAM image.
    Fault { addr: u32, kind: String },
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
    /// Guest timers: period in ms, callback address, elapsed ms.
    timers: Vec<(u32, u32, u32)>,
    /// Guest-side canvas buffer most recently flushed to the screen; draw
    /// calls target it so their output survives the next flush.
    last_flush_buf: Option<u32>,
    /// Bump-allocator cursor within the heap region.
    heap_cursor: u32,
    /// Global RGB565 drawing color set by `vm_graphic_setcolor` and used by
    /// the `*_ex` drawing calls that take no explicit color argument.
    global_color: u16,

    /// Graphics layers; layer 0 is the primary screen canvas.
    layers: Vec<Layer>,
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
            (elf.entry, total)
        };

        // Bit 0 of the ELF entry selects Thumb state; `Cpu::new` decodes it.
        let entry = RAM_BASE + entry_rel;
        let mut cpu = Cpu::new(entry);

        let data_base = RAM_BASE + segments_total + 0x80;
        let heap_base = data_base;
        let heap_limit = heap_base + HEAP_SIZE;
        let stack_top = RAM_BASE + ram_size + STACK_SCRATCH;
        cpu.regs[9] = data_base;
        cpu.regs[0] = API_BASE; // vm_get_sym_entry slot
        cpu.regs[1] = 0;
        cpu.regs[2] = 0;
        cpu.regs[13] = stack_top;
        cpu.regs[14] = IDLE_ADDR;

        // Boot argument block five words below the data segment:
        // [SP, vm_get_sym_entry, heap_base, heap_limit, stack_size].
        let args_base = data_base - 0x80;
        for (i, value) in [stack_top, API_BASE, heap_base, heap_limit, STACK_SIZE]
            .into_iter()
            .enumerate()
        {
            memory.write32(args_base + 4 * i as u32, value)?;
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
            layers: Vec::new(),
            active_layer: 0,
            timers: Vec::new(),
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
            timer.2 += 33;
            if timer.2 >= timer.0 {
                timer.2 = 0;
                timer_events.push(timer.1);
            }
        }
        for cb in timer_events {
            queue.push_back(GuestEvent::Sys(vm_msg::PAINT, cb)); // timer callback uses Sys channel
        }

        // Sync any guest-side canvas (obtained via get_layer_buffer) back
        // into the host layer buffer before compositing. Titles that draw
        // straight into the canvas never call flush_layer, so this is the
        // only point where their pixels reach the screen.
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

        // Compose the primary layer into the screen framebuffer so the
        // frontend sees whatever the guest drew this frame.
        if let Some(layer) = self.layers.first() {
            if usize::from(layer.w) == usize::from(self.screen.width())
                && usize::from(layer.h) == usize::from(self.screen.height())
            {
                self.screen.blit(&layer.buffer);
            }
        }

        // Run the frame: each queued event is dispatched and the guest
        // executes its handler until the idle marker; with no pending
        // events the guest simply continues.
        let mut budget = INSTRUCTIONS_PER_FRAME;
        while budget > 0 {
            if let Some(event) = queue.pop_front() {
                match event {
                    GuestEvent::Sys(msg, param) => {
                        if let Some(handler) = self.sysevt_handler {
                            self.cpu.regs[0] = msg;
                            self.cpu.regs[1] = param;
                            self.cpu.set_pc(handler);
                            self.cpu.regs[14] = IDLE_ADDR;
                        } else {
                            continue;
                        }
                    }
                    GuestEvent::Key(evt, code) => {
                        if let Some(handler) = self.keyboard_handler {
                            self.cpu.regs[0] = evt;
                            self.cpu.regs[1] = code as u32;
                            self.cpu.set_pc(handler);
                            self.cpu.regs[14] = IDLE_ADDR;
                        } else {
                            continue;
                        }
                    }
                }
            }

            match self.cpu.step(&mut self.memory) {
                StepOutcome::Ran => {}
                StepOutcome::Idle => {
                    budget = budget.saturating_sub(1);
                    continue;
                }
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
            // vm_wstrlen(VMWSTR wstr) -> character count.
            "vm_wstrlen" => {
                self.cpu.regs[0] = self.read_guest_ucs2_path(call.r0, 4096).chars().count() as u32;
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
                let guest_buf = if self.heap_cursor + bytes as u32 <= self.stack_base() {
                    let p = self.heap_cursor;
                    self.heap_cursor += (bytes as u32 + 3) & !3;
                    p
                } else {
                    0
                };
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
            // vm_graphic_set_clip(VMINT handle, ...): clipping rect; the
            // full-canvas rendering ignores it for now, success shaped.
            "vm_graphic_set_clip" => {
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
            // timer handle. The callback fires with no args each period.
            "vm_create_timer" => {
                let id = self.timers.len() as u32 + 1;
                self.timers.push((call.r0, call.r1, 0));
                self.cpu.regs[0] = id;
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
            "vm_delete_timer_ex" => {
                let id = call.r0;
                let removed = if id > 0 && id as usize <= self.timers.len() {
                    self.timers.remove(id as usize - 1);
                    true
                } else {
                    false
                };
                self.cpu.regs[0] = u32::from(removed);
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
