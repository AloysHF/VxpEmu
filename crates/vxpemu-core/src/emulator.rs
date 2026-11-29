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
    /// The guest called a host API slot (bridge not wired for it yet).
    Api(ApiCall),
}

/// One loaded VRE/MRE application machine.
pub struct VxpMachine {
    screen: Screen,
    keypad: Keypad,
    vfs: Vfs,
    package: PackageInfo,
    memory: Memory,
    cpu: Cpu,
    frames: u64,
    halt: Option<HaltReason>,
    /// Guest metadata captured at load, for frontend display.
    pub boot_info: BootInfo,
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
                StepOutcome::Api(call) => {
                    warn!(
                        "halt: guest called API slot {} (r0={:#010x} r1={:#010x})",
                        call.slot, call.r0, call.r1
                    );
                    self.halt = Some(HaltReason::Api(call));
                    break;
                }
            }
        }
        self.frames += 1;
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
