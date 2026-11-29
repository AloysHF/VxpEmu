//! Machine scaffold: package + address space + CPU + screen + keypad,
//! advanced one frame at a time.

use log::warn;

use crate::cpu::{ApiCall, Cpu, StepOutcome};
use crate::display::Screen;
use crate::error::VxpError;
use crate::format::{PackageInfo, PackageKind};
use crate::input::{Keypad, VxpKey};
use crate::loader::ElfImage;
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
/// Heap reserved between the data segment and the stack.
pub const HEAP_SIZE: u32 = 256 * 1024;

/// Outcome of dispatching a guest call into the API bridge.
enum ApiDispatch {
    /// The bridge served the call; execution resumes at LR.
    Continue,
    /// The call needs host work; the machine halts with the reason.
    Halt(HaltReason),
}

/// Why execution stopped; surfaced through the frontends.
#[derive(Debug, Clone)]
pub enum HaltReason {
    /// An encoding the interpreter does not implement yet.
    Unimplemented {
        pc: u32,
        instruction: u32,
        reason: &'static str,
    },
    /// A guest access outside the RAM image.
    Fault { addr: u32, kind: &'static str },
    /// The guest called a host API slot the bridge cannot serve yet.
    ApiNotImplemented {
        name: String,
        slot: u32,
        r0: u32,
        r1: u32,
    },
}

/// One loaded VRE/MRE application machine.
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
    frames: u64,
    halt: Option<HaltReason>,
    /// Guest metadata captured at load, for frontend display.
    pub boot_info: BootInfo,
}

/// An open guest file: path plus the shared read/write cursor.
#[derive(Debug, Clone)]
pub struct OpenFile {
    pub path: String,
    pub pos: u32,
}

/// Load-time facts the frontends can show.
#[derive(Debug, Clone)]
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
        let mut memory = Memory::new(ram_size as usize);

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
            (elf.entry, total)
        };

        let entry = RAM_BASE + entry_rel;
        if entry_rel & 1 != 0 {
            return Err(VxpError::NotImplemented("Thumb entry point"));
        }
        let mut cpu = Cpu::new(entry);

        let data_base = RAM_BASE + segments_total + 0x80;
        let heap_base = data_base;
        let heap_limit = heap_base + HEAP_SIZE;
        let stack_top = RAM_BASE + ram_size;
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

        Ok(Self {
            screen: Screen::new(240, 320),
            keypad: Keypad::default(),
            vfs: Vfs::new(),
            package,
            memory,
            cpu,
            api: crate::api::ApiBridge::new(),
            handles: Default::default(),
            next_handle: 1,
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
        let _ = self.keypad.drain_pressed();
        for _ in 0..INSTRUCTIONS_PER_FRAME {
            match self.cpu.step(&mut self.memory) {
                StepOutcome::Ran => {}
                StepOutcome::Idle => {
                    self.frames += 1;
                    return;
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
                        reason,
                    });
                    break;
                }
                StepOutcome::Fault(fault) => {
                    warn!("halt: {fault}");
                    self.halt = Some(HaltReason::Fault {
                        addr: fault.addr,
                        kind: fault.kind,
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
        match name.as_str() {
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
                        kind: "gb2312_to_ucs2 output buffer outside RAM",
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
                warn!("vm_file_open({:?}, mode={}) -> handle", path, mode);
                let exists = self.vfs.exists(&path);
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
            // vm_file_read(VMFILE h, void* buf, VMINT size) -> bytes read.
            "vm_file_read" => {
                let read = self
                    .handles
                    .get_mut(&call.r0)
                    .and_then(|f| self.vfs.read_range(&f.path, f.pos, call.r2 as usize));
                match read {
                    Some(bytes) => {
                        self.memory.write_bytes(call.r1, &bytes).ok();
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
            // vm_file_write(VMFILE h, void* buf, VMINT size) -> bytes written.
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
                self.cpu.regs[0] = written;
                self.cpu.set_pc(self.cpu.regs[14]);
                return ApiDispatch::Continue;
            }
            // vm_file_getsize(VMFILE h) -> file size in bytes.
            "vm_file_getsize" => {
                let size = self
                    .handles
                    .get(&call.r0)
                    .and_then(|f| self.vfs.size_of(&f.path));
                self.cpu.regs[0] = size.unwrap_or(u32::MAX);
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
            _ => {}
        }
        match name.as_str() {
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
                        kind: "vsprintf output buffer outside RAM",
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
                        kind: "invalid symbol name",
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

    /// Convenience for tests: press, advance `frames_total` frames, release.
    pub fn tap(&mut self, key: VxpKey, frames_total: u32) {
        self.keypad.press(key);
        for _ in 0..frames_total {
            self.run_frame();
        }
        self.keypad.release(key);
    }
}
