//! ARMv5TE user-mode interpreter (ARM and Thumb states).
//!
//! ARM state covers data processing (all opcodes, immediate and
//! register-controlled shifters, S-flag updates), single-register
//! loads/stores, block transfers, multiply, and the branch family.
//! Thumb state covers the 16-bit encoding groups emitted by the real
//! ET_DYN packages: shifts, ALU, immediates, loads/stores, stack ops,
//! conditional and long branches, and BX/BLX interworking. Every
//! unimplemented encoding surfaces as [`StepOutcome::Unimplemented`]
//! instead of guessing, per the house rule against silently ignoring
//! unknown instructions.

use crate::memory::{MemFault, Memory, API_BASE, API_END, IDLE_ADDR};

/// Result of one instruction step.
#[derive(Debug)]
pub enum StepOutcome {
    /// Instruction executed; the CPU holds the next state.
    Ran,
    /// PC reached the firmware idle marker; the guest handed control back.
    Idle,
    /// PC entered a magic API slot; the bridge decides what happens.
    Api(ApiCall),
    /// The encoding is not implemented yet; execution stops here.
    Unimplemented {
        pc: u32,
        instruction: u32,
        reason: &'static str,
    },
    /// A guest access faulted.
    Fault(MemFault),
}

/// Entry into the (not yet implemented) host API bridge.
#[derive(Debug, Clone, Copy)]
pub struct ApiCall {
    /// Slot index within the API region (`(pc - API_BASE) / 4`).
    pub slot: u32,
    pub r0: u32,
    pub r1: u32,
    pub r2: u32,
    pub r3: u32,
}

/// CPSR flag bit positions.
mod cpsr {
    pub const N: u32 = 1 << 31;
    pub const Z: u32 = 1 << 30;
    pub const C: u32 = 1 << 29;
    pub const V: u32 = 1 << 28;
    /// Sticky saturation flag set by the halfword multiply-accumulate forms.
    pub const Q: u32 = 1 << 27;
    pub const T: u32 = 1 << 5;
    pub const NZCV: u32 = N | Z | C | V;
}

/// ARM user-mode CPU state.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Cpu {
    pub regs: [u32; 16],
    pub cpsr: u32,
    /// First halfword of a `BL`/`BLX` sequence while in Thumb state.
    pub thumb_bl_prefix: Option<u16>,
    /// Instructions retired since reset, for budgets and traces.
    pub instructions: u64,
}

impl Cpu {
    /// Reset with the entry address; bit 0 selects Thumb state.
    pub fn new(entry: u32) -> Self {
        let mut cpu = Self {
            regs: [0; 16],
            cpsr: 0,
            thumb_bl_prefix: None,
            instructions: 0,
        };
        cpu.set_pc(entry);
        cpu
    }

    pub fn pc(&self) -> u32 {
        self.regs[15]
    }

    pub fn set_pc(&mut self, value: u32) {
        let was_thumb = self.is_thumb();
        // Bit 0 selects the instruction set. In ARM state the bottom *two*
        // bits of the program counter do not exist, so a target with bit 1
        // set still runs the word-aligned instruction there — which is what
        // the hardware does with a return address that carries a Thumb-style
        // offset by mistake.
        if value & 1 != 0 {
            self.regs[15] = value & !1;
            self.cpsr |= cpsr::T;
        } else {
            self.regs[15] = value & !3;
            self.cpsr &= !cpsr::T;
            if was_thumb {
                self.thumb_bl_prefix = None;
            }
        }
    }

    /// Whether the CPU is in Thumb state.
    pub fn is_thumb(&self) -> bool {
        self.cpsr & cpsr::T != 0
    }

    /// Register read with the ARM pipeline offset: R15 reads as the
    /// current instruction address + 8.
    fn reg_pc_aware(&self, index: u8) -> u32 {
        if index == 15 {
            self.regs[15] + 8
        } else {
            self.regs[index as usize]
        }
    }

    /// Execute one instruction.
    pub fn step(&mut self, mem: &mut Memory) -> StepOutcome {
        if self.pc() == IDLE_ADDR {
            return StepOutcome::Idle;
        }
        if (API_BASE..API_END).contains(&self.pc()) {
            return StepOutcome::Api(ApiCall {
                slot: (self.pc() - API_BASE) / 4,
                r0: self.regs[0],
                r1: self.regs[1],
                r2: self.regs[2],
                r3: self.regs[3],
            });
        }
        if self.is_thumb() {
            return self.step_thumb(mem);
        }

        let instruction = match mem.read32(self.pc()) {
            Ok(v) => v,
            Err(fault) => return StepOutcome::Fault(fault),
        };
        // Per-instruction trace. This sits on the `trace` level so that
        // `RUST_LOG=info` keeps the API call log readable; reach for
        // `RUST_LOG=trace` when an instruction-level dump is needed.
        log::trace!(
            "pc={:#010x} instr={:#010x} r0={:#010x} r1={:#010x} r2={:#010x} r3={:#010x} \
             r4={:#010x} r5={:#010x} r6={:#010x} r7={:#010x} r9={:#010x} sp={:#010x}",
            self.pc(),
            instruction,
            self.regs[0],
            self.regs[1],
            self.regs[2],
            self.regs[3],
            self.regs[4],
            self.regs[5],
            self.regs[6],
            self.regs[7],
            self.regs[9],
            self.regs[13]
        );
        // Cond 0xF is the unconditional (BLX immediate) class, not a
        // predicate; it must reach the decoder.
        let condition = (instruction >> 28) as u8;
        if condition != 0xF && !self.condition_holds(condition) {
            self.regs[15] += 4;
            self.instructions += 1;
            return StepOutcome::Ran;
        }

        match self.execute(instruction, mem) {
            Ok(next_pc) => {
                // Some instructions set PC themselves (branch family, LDM
                // with PC, ALU writes to PC); `next_pc` is always the final
                // PC value, bit 0 selects ARM/Thumb, so a plain advance
                // falls out as instr+4.
                self.set_pc(next_pc);
                self.instructions += 1;
                StepOutcome::Ran
            }
            Err(StepError::Unimplemented(reason)) => StepOutcome::Unimplemented {
                pc: self.pc(),
                instruction,
                reason,
            },
            Err(StepError::Fault(fault)) => StepOutcome::Fault(fault),
        }
    }

    fn condition_holds(&self, cond: u8) -> bool {
        let n = self.cpsr & cpsr::N != 0;
        let z = self.cpsr & cpsr::Z != 0;
        let c = self.cpsr & cpsr::C != 0;
        let v = self.cpsr & cpsr::V != 0;
        match cond {
            0x0 => z,
            0x1 => !z,
            0x2 => c,
            0x3 => !c,
            0x4 => n,
            0x5 => !n,
            0x6 => v,
            0x7 => !v,
            0x8 => c && !z,
            0x9 => !c || z,
            0xA => n == v,
            0xB => n != v,
            0xC => !z && n == v,
            0xD => z || n != v,
            0xE => true,
            _ => false, // 0xF (NV class) never executes
        }
    }
}

enum StepError {
    /// Encoding recognized as valid ARMv5TE but not implemented.
    Unimplemented(&'static str),
    /// Guest memory access faulted.
    Fault(MemFault),
}

impl From<MemFault> for StepError {
    fn from(fault: MemFault) -> Self {
        StepError::Fault(fault)
    }
}

/// Barrel shifter input decoded from the data-processing/instruction
/// operand field.
struct Shifter {
    reg: u8,
    /// 0 LSL, 1 LSR, 2 ASR, 3 ROR/RRX.
    kind: u8,
    amount: u8,
    by_register: bool,
}

impl Shifter {
    fn decode(bits: u32, by_register: bool) -> Self {
        Self {
            reg: (bits & 0xF) as u8,
            kind: ((bits >> 5) & 0x3) as u8,
            amount: if by_register {
                ((bits >> 8) & 0xF) as u8
            } else {
                ((bits >> 7) & 0x1F) as u8
            },
            by_register,
        }
    }

    /// Apply against the register file, returning (value, carry out).
    fn apply(&self, cpu: &Cpu) -> (u32, bool) {
        let carry_in = cpu.cpsr & cpsr::C != 0;
        let value = cpu.reg_pc_aware(self.reg);
        let amount = if self.by_register {
            cpu.regs[self.amount as usize] & 0xFF
        } else {
            u32::from(self.amount)
        };
        if self.by_register && amount == 0 {
            return (value, carry_in);
        }
        match self.kind {
            0 => match amount {
                0 => (value, carry_in),
                1..=31 => (value << amount, value & (1 << (32 - amount)) != 0),
                32 => (0, value & 1 != 0),
                _ => (0, false),
            },
            1 => match amount {
                1..=31 => (value >> amount, value & (1 << (amount - 1)) != 0),
                0 | 32 => (0, value & cpsr::N != 0),
                _ => (0, false),
            },
            2 => {
                if (1..=31).contains(&amount) {
                    (
                        ((value as i32) >> amount) as u32,
                        value & (1 << (amount - 1)) != 0,
                    )
                } else {
                    (((value as i32) >> 31) as u32, value & cpsr::N != 0)
                }
            }
            _ => {
                if amount == 0 {
                    // RRX encoding (amount field 0).
                    ((value >> 1) | u32::from(carry_in) << 31, value & 1 != 0)
                } else {
                    let result = value.rotate_right(amount);
                    (result, result & cpsr::N != 0)
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DpOpcode {
    And,
    Eor,
    Sub,
    Rsb,
    Add,
    Adc,
    Sbc,
    Rsc,
    Tst,
    Teq,
    Cmp,
    Cmn,
    Orr,
    Mov,
    Bic,
    Mvn,
}

fn dp_opcode(bits: u32) -> DpOpcode {
    match (bits >> 21) & 0xF {
        0 => DpOpcode::And,
        1 => DpOpcode::Eor,
        2 => DpOpcode::Sub,
        3 => DpOpcode::Rsb,
        4 => DpOpcode::Add,
        5 => DpOpcode::Adc,
        6 => DpOpcode::Sbc,
        7 => DpOpcode::Rsc,
        8 => DpOpcode::Tst,
        9 => DpOpcode::Teq,
        10 => DpOpcode::Cmp,
        11 => DpOpcode::Cmn,
        12 => DpOpcode::Orr,
        13 => DpOpcode::Mov,
        14 => DpOpcode::Bic,
        _ => DpOpcode::Mvn,
    }
}

/// Outcome of an ALU operation: value plus the new C and V flags.
struct AluResult {
    value: u32,
    carry: bool,
    overflow: bool,
    writes_dest: bool,
}

impl Cpu {
    fn execute(&mut self, bits: u32, mem: &mut Memory) -> Result<u32, StepError> {
        // The 5-bit bits[27:25] field folds into the 3-bit primary class
        // plus the immediate flag; masking to 3 bits keeps the dispatch
        // table aligned with the ARM reference decoding.
        match (bits >> 25) & 7 {
            0b000 => self.data_process_or_misc(bits, mem),
            0b001 => self.data_process(bits),
            0b010 | 0b011 => self.load_store(bits, mem),
            0b100 => self.load_store_multiple(bits, mem),
            0b101 => self.branch(bits),
            0b110 => Err(StepError::Unimplemented("coprocessor load/store")),
            _ => self.system_family(bits),
        }
    }

    /// Quadrant 000: data processing plus the special encodings that share
    /// the space (BX, multiply, MRS/MSR, SWP, halfword transfers).
    fn data_process_or_misc(&mut self, bits: u32, mem: &mut Memory) -> Result<u32, StepError> {
        // BX / BLX register: cond 0001 0010 1111 1111 1111 x001 rn
        // (BLX is the v5TE form the compilers emit for API calls).
        // Only the low nibble is the register, so mask just that: bit 5
        // is what separates BX (tail call, LR preserved) from BLX (link).
        let masked = bits & 0x0FFF_FFF0;
        if masked == 0x012F_FF10 || masked == 0x012F_FF30 {
            let target = self.regs[(bits & 0xF) as usize];
            // BX must leave LR alone. The VRE import trampolines depend on
            // this: they `pop {r4, lr}` to restore the caller's return
            // address and then `bx` into the resolved API slot, so writing
            // LR here would send the API return into the literal pool that
            // follows the trampoline.
            if masked == 0x012F_FF30 {
                self.regs[14] = self.regs[15] + 4;
            }
            // Bit 0 selects Thumb state; `set_pc` handles the transition.
            return Ok(target);
        }
        if bits & 0x0FFF_0FF0 == 0x016F_0F10 {
            let rd = ((bits >> 12) & 0xF) as usize;
            let rm = (bits & 0xF) as usize;
            if rd == 15 || rm == 15 {
                return Err(StepError::Unimplemented("invalid CLZ register"));
            }
            self.regs[rd] = self.regs[rm].leading_zeros();
            return Ok(self.pc() + 4);
        }
        // Multiply family, marked by an exact `1001` tail in bits[7:4] and
        // bits[27:23] either all zero (MUL/MLA) or `00001` (the long forms,
        // which is bit 23). Testing bits[27:22] for zero instead — as this
        // once did — throws away every UMULL/SMULL/SMLAL, and those then
        // read as halfword transfers and fault on a nonsense address.
        // Bit 7 discriminates against the register-shifted data-processing
        // forms, which always leave it clear.
        if bits & 0xF0 == 0x90 && bits >> 23 & 0x1F <= 1 {
            return self.multiply(bits);
        }
        // Halfword multiply family: bits[27:23] = 0b00010 with bit 20 clear
        // and the `1yx0` marker at bits[7:4]. These share quadrant 000 with
        // data processing — `TST` and friends sit at bits[22:20] = 1xx — so
        // bit 20 has to be part of the test, while bits[22:21] pick the form.
        // Without this branch SMULbb decodes as whatever the data-processing
        // field says (CMN), silently leaving the destination register at its
        // previous value.
        if bits & 0x0F90_0090 == 0x0100_0080 {
            return self.halfword_multiply(bits);
        }
        // SWP / SWPB: cond 0001 0000 B 00 Rn Rd 0000 1001 Rm. Checked before
        // the halfword path because both share the bit-7/bit-4 marker, and
        // only SWP has the 0000 1001 tail.
        if bits & 0x0FB0_0FF0 == 0x0100_0090 {
            return self.swap(bits, mem);
        }
        // Halfword / signed transfer: bit7 and bit4 set in quadrant 000.
        // Bit 24 is the P bit here, not a SWP marker, so anything that gets
        // this far is a halfword/signed/doubleword transfer.
        if bits & 0x90 == 0x90 {
            return self.halfword_transfer(bits, mem);
        }
        // MRS: cond 00 0100 1 00 1111 rd 000000000000 — verified against
        // 0xE10F0000 (MRS R0, CPSR).
        if bits & 0x0F9F_FFFF == 0x010F_0000 {
            return Err(StepError::Unimplemented("MRS status read"));
        }
        if bits & 0x0DB0_F000 == 0x0120_F000 {
            return Err(StepError::Unimplemented("MSR status write"));
        }
        self.data_process(bits)
    }

    fn data_process(&mut self, bits: u32) -> Result<u32, StepError> {
        let opcode = dp_opcode(bits);
        let s_flag = bits >> 20 & 1 != 0;
        let rd = (bits >> 12) & 0xF;
        let rn = (bits >> 16) & 0xF;
        let immediate = bits >> 25 & 1 != 0;

        let (operand, carry_shifter) = if immediate {
            let imm = bits & 0xFF;
            let rot = ((bits >> 8) & 0xF) * 2;
            if rot == 0 {
                (imm, self.cpsr & cpsr::C != 0)
            } else {
                (imm.rotate_right(rot), imm & (1 << (rot - 1)) != 0)
            }
        } else {
            let by_register = bits >> 4 & 1 != 0;
            let shifter = Shifter::decode(bits, by_register);
            shifter.apply(self)
        };

        let a = self.reg_pc_aware(rn as u8);
        let carry_in = self.cpsr & cpsr::C != 0;

        let alu = match opcode {
            DpOpcode::And => AluResult {
                value: a & operand,
                carry: carry_shifter,
                overflow: self.cpsr & cpsr::V != 0,
                writes_dest: true,
            },
            DpOpcode::Eor => AluResult {
                value: a ^ operand,
                carry: carry_shifter,
                overflow: self.cpsr & cpsr::V != 0,
                writes_dest: true,
            },
            DpOpcode::Sub | DpOpcode::Cmp => {
                let sum = u64::from(a).wrapping_sub(u64::from(operand));
                AluResult {
                    value: sum as u32,
                    carry: sum >> 32 == 0,
                    overflow: ((a ^ operand) & (a ^ sum as u32)) >> 31 != 0,
                    writes_dest: opcode == DpOpcode::Sub,
                }
            }
            DpOpcode::Rsb => {
                let sum = u64::from(operand).wrapping_sub(u64::from(a));
                AluResult {
                    value: sum as u32,
                    carry: sum >> 32 == 0,
                    overflow: ((operand ^ a) & (operand ^ sum as u32)) >> 31 != 0,
                    writes_dest: true,
                }
            }
            DpOpcode::Add | DpOpcode::Cmn => {
                let sum = u64::from(a) + u64::from(operand);
                AluResult {
                    value: sum as u32,
                    carry: sum >> 32 != 0,
                    overflow: ((a ^ sum as u32) & (operand ^ sum as u32)) >> 31 != 0,
                    writes_dest: opcode == DpOpcode::Add,
                }
            }
            DpOpcode::Adc => {
                let sum = u64::from(a) + u64::from(operand) + u64::from(carry_in);
                AluResult {
                    value: sum as u32,
                    carry: sum >> 32 != 0,
                    overflow: ((a ^ sum as u32) & (operand ^ sum as u32)) >> 31 != 0,
                    writes_dest: true,
                }
            }
            DpOpcode::Sbc | DpOpcode::Rsc => {
                let (minuend, subtrahend) = if opcode == DpOpcode::Sbc {
                    (a, operand)
                } else {
                    (operand, a)
                };
                let sum = u64::from(minuend)
                    .wrapping_sub(u64::from(subtrahend))
                    .wrapping_sub(u64::from(!carry_in));
                AluResult {
                    value: sum as u32,
                    carry: sum >> 32 == 0,
                    overflow: ((minuend ^ subtrahend) & (minuend ^ sum as u32)) >> 31 != 0,
                    writes_dest: true,
                }
            }
            DpOpcode::Tst => AluResult {
                value: a & operand,
                carry: carry_shifter,
                overflow: self.cpsr & cpsr::V != 0,
                writes_dest: false,
            },
            DpOpcode::Teq => AluResult {
                value: a ^ operand,
                carry: carry_shifter,
                overflow: self.cpsr & cpsr::V != 0,
                writes_dest: false,
            },
            DpOpcode::Orr => AluResult {
                value: a | operand,
                carry: carry_shifter,
                overflow: self.cpsr & cpsr::V != 0,
                writes_dest: true,
            },
            DpOpcode::Mov => AluResult {
                value: operand,
                carry: carry_shifter,
                overflow: self.cpsr & cpsr::V != 0,
                writes_dest: true,
            },
            DpOpcode::Bic => AluResult {
                value: a & !operand,
                carry: carry_shifter,
                overflow: self.cpsr & cpsr::V != 0,
                writes_dest: true,
            },
            DpOpcode::Mvn => AluResult {
                value: !operand,
                carry: carry_shifter,
                overflow: self.cpsr & cpsr::V != 0,
                writes_dest: true,
            },
        };

        if s_flag {
            self.cpsr = (self.cpsr & !cpsr::NZCV)
                | (alu.value & cpsr::N)
                | u32::from(alu.value == 0) << 30
                | u32::from(alu.carry) << 29
                | u32::from(alu.overflow) << 28;
        }

        if alu.writes_dest {
            if rd == 15 {
                return Ok(alu.value);
            }
            self.regs[rd as usize] = alu.value;
        }
        Ok(self.regs[15] + 4)
    }

    fn load_store(&mut self, bits: u32, mem: &mut Memory) -> Result<u32, StepError> {
        let rd = (bits >> 12) & 0xF;
        let rn = (bits >> 16) & 0xF;
        let load = bits >> 20 & 1 != 0;
        let byte = bits >> 22 & 1 != 0;
        let writeback = bits >> 21 & 1 != 0;
        let pre_index = bits >> 24 & 1 != 0;
        let up = bits >> 23 & 1 != 0;

        if rd == 15 && !load {
            return Err(StepError::Unimplemented("store from PC"));
        }
        // Unlike data processing, single-register transfer treats bit25=0
        // as the immediate offset and bit25=1 as a (shifted) register;
        // the literal form (Rn=PC) is simply the immediate case.
        let offset = if bits >> 25 & 1 == 0 {
            bits & 0xFFF
        } else {
            let by_register = bits >> 4 & 1 != 0;
            Shifter::decode(bits, by_register).apply(self).0
        };
        let offset = if up { offset } else { offset.wrapping_neg() };

        let base = self.reg_pc_aware(rn as u8);
        let address = if pre_index {
            base.wrapping_add(offset)
        } else {
            base
        };
        let final_base = if pre_index && writeback {
            address
        } else if !pre_index {
            address.wrapping_add(offset)
        } else {
            base
        };

        if load {
            let value = if byte {
                u32::from(mem.read8(address)?)
            } else {
                mem.read32(address)?
            };
            if !pre_index || writeback {
                if rn == rd && rd != 15 {
                    // LDR with base writeback into the loaded register:
                    // the loaded value wins on real hardware quirk-wise;
                    // report the conflict rather than guessing.
                    return Err(StepError::Unimplemented("LDR writeback to loaded register"));
                }
                self.regs[rn as usize] = final_base;
            }
            if rd == 15 {
                return Ok(value);
            }
            self.regs[rd as usize] = value;
        } else {
            let value = self.regs[rd as usize];
            let store = if byte {
                mem.write8(address, value as u8)
            } else {
                mem.write32(address, value)
            };
            store?;
            if !pre_index || writeback {
                self.regs[rn as usize] = final_base;
            }
        }
        Ok(self.regs[15] + 4)
    }

    /// Multiply family (MUL/MLA/SMULL/UMULL/SMLAL/UMLAL), identified by an
    /// exact 1001 tail with bits[27:23] of `00000` or `00001`.
    fn multiply(&mut self, bits: u32) -> Result<u32, StepError> {
        let accumulate = bits >> 21 & 1 != 0;
        let s_flag = bits >> 20 & 1 != 0;
        let long = bits >> 23 & 1 != 0;
        let unsigned = bits >> 22 & 1 != 0;
        let rm = self.regs[(bits & 0xF) as usize];
        let rs = self.regs[((bits >> 8) & 0xF) as usize];

        if long {
            let rdhi = (bits >> 16) & 0xF;
            let rdlo = (bits >> 12) & 0xF;
            if rdhi == 15 || rdlo == 15 || rdhi == rdlo {
                return Err(StepError::Unimplemented(
                    "long multiply with PC/repeated register",
                ));
            }
            let product = if unsigned {
                u64::from(rm) * u64::from(rs)
            } else {
                ((rm as i32 as i64) * (rs as i32 as i64)) as u64
            };
            let result = if accumulate {
                let acc = (u64::from(self.regs[rdhi as usize]) << 32)
                    | u64::from(self.regs[rdlo as usize]);
                product.wrapping_add(acc)
            } else {
                product
            };
            self.regs[rdlo as usize] = result as u32;
            self.regs[rdhi as usize] = (result >> 32) as u32;
            // The S bit is UNPREDICTABLE on the long forms; leave flags.
            if s_flag {
                let value = (result >> 32) as u32;
                self.cpsr = (self.cpsr & !(cpsr::N | cpsr::Z))
                    | (value & cpsr::N)
                    | u32::from(value == 0) << 30;
            }
            return Ok(self.regs[15] + 4);
        }

        let rn = self.regs[((bits >> 12) & 0xF) as usize];
        let rd = (bits >> 16) & 0xF;
        if rd == 15 {
            return Err(StepError::Unimplemented("multiply with PC destination"));
        }
        let result = rm.wrapping_mul(rs);
        let result = if accumulate {
            result.wrapping_add(rn)
        } else {
            result
        };
        self.regs[rd as usize] = result;
        if s_flag {
            // MUL/MLA S=1: C and V are UNPREDICTABLE; update N and Z.
            self.cpsr = (self.cpsr & !(cpsr::N | cpsr::Z))
                | (result & cpsr::N)
                | u32::from(result == 0) << 30;
        }
        Ok(self.regs[15] + 4)
    }

    /// Halfword multiply family introduced by ARMv5TE.
    ///
    /// `bits[27:23] == 0b00010` with bit 20 clear selects the space,
    /// `bits[7:4]` is `1 y x 0` (`x` picks the top half of `Rm`, `y` the top
    /// half of `Rs`), and `bits[22:21]` selects the form:
    ///
    /// | bits[22:21] | form                                   |
    /// |-------------|----------------------------------------|
    /// | `00`        | `SMLAxy`  — `Rd = Rm*Rs + Ra`          |
    /// | `01`        | `SMLAWy` / `SMULWy` — word by half     |
    /// | `10`        | `SMLALxy` — 64-bit accumulate          |
    /// | `11`        | `SMULxy`  — `Rd = Rm*Rs`               |
    fn halfword_multiply(&mut self, bits: u32) -> Result<u32, StepError> {
        let rd = (bits >> 16) & 0xF;
        let ra = (bits >> 12) & 0xF;
        let rs_field = (bits >> 8) & 0xF;
        let rm_field = bits & 0xF;
        // Only the destination is checked: writing PC from a multiply is
        // UNPREDICTABLE, while a 15 in a source field would just read the
        // program counter, which the ARM ARM also leaves UNPREDICTABLE but
        // which no toolchain emits.
        if rd == 15 {
            return Err(StepError::Unimplemented("halfword multiply with PC"));
        }
        let rs = self.regs[rs_field as usize];
        let rm = self.regs[rm_field as usize];
        let top_rs = bits >> 6 & 1 != 0;
        let top_rm = bits >> 5 & 1 != 0;
        // The halfword operands are signed, so a top-half read has to be
        // interpreted as `i16` before widening back to 32 bits.
        let half = |value: u32, top: bool| -> i32 {
            if top {
                i32::from((value >> 16) as i16)
            } else {
                i32::from(value as i16)
            }
        };
        let product = half(rm, top_rm).wrapping_mul(half(rs, top_rs));

        match (bits >> 21) & 3 {
            0 => {
                let accumulator = self.regs[ra as usize] as i32;
                let (result, overflow) = product.overflowing_add(accumulator);
                self.regs[rd as usize] = result as u32;
                if overflow {
                    self.cpsr |= cpsr::Q;
                }
            }
            1 => {
                // Word-by-half: the full 32-bit `Rm` against one signed
                // halfword of `Rs`, keeping the high half of the product.
                let wide = (rm as i32).wrapping_mul(half(rs, top_rs)) >> 16;
                let result = if bits >> 5 & 1 != 0 {
                    wide
                } else {
                    wide.wrapping_add(self.regs[ra as usize] as i32)
                };
                self.regs[rd as usize] = result as u32;
            }
            2 => {
                // SMLALxy accumulates into a pair given as RdHi:RdLo.
                let accumulator =
                    (u64::from(self.regs[rd as usize]) << 32) | u64::from(self.regs[ra as usize]);
                let result = accumulator.wrapping_add(product as i64 as u64);
                self.regs[ra as usize] = result as u32;
                self.regs[rd as usize] = (result >> 32) as u32;
            }
            _ => self.regs[rd as usize] = product as u32,
        }
        Ok(self.regs[15] + 4)
    }

    /// SWP / SWPB: read the word (or byte) at `Rn`, store `Rm` there, and
    /// return the previous value in `Rd`.
    ///
    /// The instruction exists for interlocked access; with a single guest
    /// thread the swap is naturally atomic.
    fn swap(&mut self, bits: u32, mem: &mut Memory) -> Result<u32, StepError> {
        let rd = (bits >> 12) & 0xF;
        let rn = (bits >> 16) & 0xF;
        let rm = bits & 0xF;
        let byte = bits & 0x0040_0000 != 0;
        let addr = self.reg_pc_aware(rn as u8);
        let value = self.reg_pc_aware(rm as u8);
        let previous = if byte {
            let old = mem.read8(addr)?;
            mem.write8(addr, value as u8)?;
            u32::from(old)
        } else {
            let old = mem.read32(addr)?;
            mem.write32(addr, value)?;
            old
        };
        if rd != 15 {
            self.regs[rd as usize] = previous;
        }
        Ok(self.regs[15] + 4)
    }

    /// Extra load/store transfers (bit7 and bit4 set in quadrant 000).
    ///
    /// Bit 22 is the *immediate/register* selector here, not a flag: the
    /// operation is named by the S/H pair on bits 6 and 5.
    ///
    /// - S=0, H=1: LDRH / STRH
    /// - S=1, H=1: LDRSH (L=0 is the v5TE STRD)
    /// - S=1, H=0: LDRSB (L=0 is the v5TE LDRD)
    ///
    /// The immediate form packs an 8-bit offset as imm4H:imm4L on bits
    /// 11..8 and 3..0; the register form takes a bare `Rm` on bits 3..0
    /// with bits 11..8 as SBZ. P/U/W addressing matches the word decode.
    fn halfword_transfer(&mut self, bits: u32, mem: &mut Memory) -> Result<u32, StepError> {
        let rd = (bits >> 12) & 0xF;
        let rn = (bits >> 16) & 0xF;
        let load = bits >> 20 & 1 != 0;
        let writeback = bits >> 21 & 1 != 0;
        // Bit 22 selects the immediate form; bits 6 and 5 are the S/H pair
        // that names the operation.
        let immediate = bits >> 22 & 1 != 0;
        let up = bits >> 23 & 1 != 0;
        let pre_index = bits >> 24 & 1 != 0;
        let sign = bits >> 6 & 1 != 0;
        let half = bits >> 5 & 1 != 0;

        if !sign && !half {
            return Err(StepError::Unimplemented("extra load/store encoding"));
        }
        let transfer_pair = sign && !load;
        if transfer_pair && (!rd.is_multiple_of(2) || rd >= 14) {
            return Err(StepError::Unimplemented("invalid LDRD/STRD register pair"));
        }

        let offset = if immediate {
            (((bits >> 8) & 0xF) << 4) | (bits & 0xF)
        } else {
            self.reg_pc_aware((bits & 0xF) as u8)
        };
        let offset = if up { offset } else { offset.wrapping_neg() };

        let base = self.reg_pc_aware(rn as u8);
        let address = if pre_index {
            base.wrapping_add(offset)
        } else {
            base
        };
        let final_base = if pre_index && writeback {
            address
        } else if !pre_index {
            address.wrapping_add(offset)
        } else {
            base
        };

        if transfer_pair {
            let next = address.wrapping_add(4);
            if half {
                mem.write32(address, self.regs[rd as usize])?;
                mem.write32(next, self.regs[rd as usize + 1])?;
            } else {
                let low = mem.read32(address)?;
                let high = mem.read32(next)?;
                self.regs[rd as usize] = low;
                self.regs[rd as usize + 1] = high;
            }
        } else if load {
            let value = if !sign {
                // LDRH
                u32::from(mem.read16(address)?)
            } else if half {
                // LDRSH: sign-extend the loaded halfword.
                let raw = mem.read16(address)?;
                ((raw as i16) as i32) as u32
            } else {
                // LDRSB: sign-extend the loaded byte.
                let raw = mem.read8(address)?;
                ((raw as i8) as i32) as u32
            };
            if !pre_index || writeback {
                self.regs[rn as usize] = final_base;
            }
            if rd == 15 {
                return Ok(value);
            }
            self.regs[rd as usize] = value;
        } else {
            mem.write16(address, self.regs[rd as usize] as u16)?;
        }
        if !pre_index || writeback {
            self.regs[rn as usize] = final_base;
        }
        Ok(self.regs[15] + 4)
    }

    fn load_store_multiple(&mut self, bits: u32, mem: &mut Memory) -> Result<u32, StepError> {
        let rn = (bits >> 16) & 0xF;
        let load = bits >> 20 & 1 != 0;
        let writeback = bits >> 21 & 1 != 0;
        let s_bit = bits >> 22 & 1 != 0;
        let up = bits >> 23 & 1 != 0;
        let pre_index = bits >> 24 & 1 != 0;

        if s_bit && (!load || bits & 0x8000 == 0 || bits & 0x7FFF != 0) {
            return Err(StepError::Unimplemented("LDM/STM with S bit semantics"));
        }

        let list_bits = bits & 0xFFFF;
        let order: Vec<u8> = (0..16)
            .filter(|r| list_bits >> r & 1 != 0)
            .map(|r| r as u8)
            .collect();
        if order.is_empty() {
            return Err(StepError::Unimplemented("empty register list"));
        }

        let base = self.regs[rn as usize];
        let total = 4 * order.len() as u32;
        let first = match (pre_index, up) {
            (true, true) => base + 4,
            (false, true) => base,
            (true, false) => base - total,
            (false, false) => base - total,
        };

        let loads_pc = load && list_bits >> 15 & 1 != 0 && !s_bit;

        if load {
            let mut value_at_pc = None;
            for (i, r) in order.iter().enumerate() {
                let value = mem.read32(first + 4 * i as u32)?;
                if *r == 15 {
                    value_at_pc = Some(value);
                } else if rn == u32::from(*r) && writeback {
                    return Err(StepError::Unimplemented("LDM writeback into listed base"));
                } else {
                    self.regs[*r as usize] = value;
                }
            }
            if writeback {
                self.regs[rn as usize] = if up { base + total } else { base - total };
            }
            if let Some(value) = value_at_pc {
                if writeback && rn == 15 {
                    return Err(StepError::Unimplemented("LDM PC with writeback"));
                }
                return Ok(value);
            }
            if loads_pc {
                return Err(StepError::Unimplemented("LDM PC list without S semantics"));
            }
        } else {
            let mut fault = None;
            for (i, r) in order.iter().enumerate() {
                let value = self.reg_pc_aware(*r);
                if let Err(f) = mem.write32(first + 4 * i as u32, value) {
                    fault = Some(f);
                    break;
                }
            }
            if let Some(f) = fault {
                return Err(StepError::Fault(f));
            }
            if writeback {
                self.regs[rn as usize] = if up { base + total } else { base - total };
            }
        }
        Ok(self.regs[15] + 4)
    }

    fn branch(&mut self, bits: u32) -> Result<u32, StepError> {
        // Cond 0xF in the 101 space is BLX immediate, not a conditional
        // branch: it always executes and switches to Thumb.
        if bits >> 28 == 0xF {
            return self.system_family(bits);
        }
        let link = bits >> 24 & 1 != 0;
        let offset = (bits & 0x00FF_FFFF) << 2;
        let signed = ((offset << 8) as i32) >> 8;
        if link {
            self.regs[14] = self.regs[15] + 4;
        }
        Ok(self.regs[15].wrapping_add(8).wrapping_add(signed as u32))
    }

    /// Quadrant 110/111: SWI, BLX immediate, and the coprocessor space.
    fn system_family(&mut self, bits: u32) -> Result<u32, StepError> {
        // SWI / svc is `cond 1111 imm24` with a real condition field;
        // cond=1111 belongs to the unconditional extension space instead
        // (BLX immediate, PLD/PLI), which shares bits 27..24 = 1111.
        if bits >> 28 != 0xF && bits & 0x0F00_0000 == 0x0F00_0000 {
            return Err(StepError::Unimplemented("SWI / svc call"));
        }
        // BLX immediate: cond must be 0xF (1111), bits 27..25 = 101.
        if bits >> 28 == 0xF && bits & 0x0E00_0000 == 0x0A00_0000 {
            // `1111 101H imm24`: the H bit is bit 24 and lands at bit 1 of the
            // offset, so the target stays halfword aligned. Reading H from
            // bit 23 and folding it into bit 24 instead leaves the branch two
            // bytes short of every Thumb entry point, and the guest then
            // executes the tail of the preceding function.
            let offset = ((bits & 0x00FF_FFFF) << 2) | (((bits >> 24) & 1) << 1);
            let signed = ((offset << 6) as i32) >> 6;
            self.regs[14] = self.regs[15] + 4;
            let target = self.regs[15].wrapping_add(8).wrapping_add(signed as u32);
            return Ok(target | 1);
        }
        Err(StepError::Unimplemented("coprocessor instruction"))
    }
}

impl Cpu {
    /// Execute one 16-bit Thumb instruction and return the final PC.
    fn step_thumb(&mut self, mem: &mut Memory) -> StepOutcome {
        let bits = match mem.read16(self.pc()) {
            Ok(value) => value,
            Err(fault) => return StepOutcome::Fault(fault),
        };
        log::trace!(
            "pc={:#010x} thumb={:#06x} r0={:#010x} r1={:#010x} r2={:#010x} r3={:#010x} \
             r4={:#010x} r5={:#010x} r6={:#010x} r7={:#010x} r9={:#010x} sp={:#010x}",
            self.pc(),
            bits,
            self.regs[0],
            self.regs[1],
            self.regs[2],
            self.regs[3],
            self.regs[4],
            self.regs[5],
            self.regs[6],
            self.regs[7],
            self.regs[9],
            self.regs[13]
        );
        match self.execute_thumb(bits, mem) {
            Ok(next_pc) => {
                self.set_pc(next_pc);
                self.instructions += 1;
                StepOutcome::Ran
            }
            Err(StepError::Unimplemented(reason)) => StepOutcome::Unimplemented {
                pc: self.pc(),
                instruction: u32::from(bits),
                reason,
            },
            Err(StepError::Fault(fault)) => StepOutcome::Fault(fault),
        }
    }

    fn thumb_shift(&self, value: u32, kind: u8, amount: u32) -> (u32, bool) {
        let carry_in = self.cpsr & cpsr::C != 0;
        match kind {
            0 => {
                if amount == 0 {
                    (value, carry_in)
                } else if amount < 32 {
                    (value << amount, value & (1 << (32 - amount)) != 0)
                } else {
                    (0, false)
                }
            }
            1 => {
                if amount == 0 {
                    (value, carry_in)
                } else if amount < 32 {
                    (value >> amount, value & (1 << (amount - 1)) != 0)
                } else if amount == 32 {
                    (0, value & 0x8000_0000 != 0)
                } else {
                    (0, false)
                }
            }
            2 => {
                let sign = value & 0x8000_0000 != 0;
                if amount == 0 {
                    (value, carry_in)
                } else if amount < 32 {
                    (
                        ((value as i32) >> amount) as u32,
                        value & (1 << (amount - 1)) != 0,
                    )
                } else {
                    (if sign { u32::MAX } else { 0 }, sign)
                }
            }
            _ => {
                let amount = amount & 31;
                if amount == 0 {
                    (value, carry_in)
                } else {
                    (value.rotate_right(amount), value & (1 << (amount - 1)) != 0)
                }
            }
        }
    }

    fn set_nz(&mut self, value: u32) {
        self.cpsr = (self.cpsr & !(cpsr::N | cpsr::Z))
            | (value & cpsr::N)
            | if value == 0 { cpsr::Z } else { 0 };
    }

    fn set_add_flags(&mut self, a: u32, b: u32, result: u32, carry: bool) {
        let overflow = (!(a ^ b) & (a ^ result) & cpsr::N) != 0;
        self.cpsr = (self.cpsr & !cpsr::NZCV)
            | (result & cpsr::N)
            | if result == 0 { cpsr::Z } else { 0 }
            | if carry { cpsr::C } else { 0 }
            | if overflow { cpsr::V } else { 0 };
    }

    fn set_sub_flags(&mut self, a: u32, b: u32, result: u32) {
        let carry = a >= b;
        let overflow = ((a ^ b) & (a ^ result) & cpsr::N) != 0;
        self.cpsr = (self.cpsr & !cpsr::NZCV)
            | (result & cpsr::N)
            | if result == 0 { cpsr::Z } else { 0 }
            | if carry { cpsr::C } else { 0 }
            | if overflow { cpsr::V } else { 0 };
    }

    fn sign_extend(value: u32, bits: u32) -> u32 {
        let shift = 32 - bits;
        ((value << shift) as i32 >> shift) as u32
    }

    fn execute_thumb(&mut self, bits: u16, mem: &mut Memory) -> Result<u32, StepError> {
        let pc = self.pc();
        let advance = pc.wrapping_add(2);

        // Shift (immediate): LSL / LSR / ASR.
        if bits & 0xE000 == 0x0000 && bits & 0x1800 != 0x1800 {
            let kind = ((bits >> 11) & 3) as u8;
            if kind == 3 {
                return Err(StepError::Unimplemented("Thumb reserved shift"));
            }
            let encoded = ((bits >> 6) & 0x1F) as u32;
            let amount = if kind == 0 {
                encoded
            } else if encoded == 0 {
                32
            } else {
                encoded
            };
            let rm = self.regs[((bits >> 3) & 7) as usize];
            let rd = (bits & 7) as usize;
            let (result, carry) = self.thumb_shift(rm, kind, amount);
            self.regs[rd] = result;
            self.cpsr = (self.cpsr & !cpsr::C) | if carry { cpsr::C } else { 0 };
            self.set_nz(result);
            return Ok(advance | 1);
        }

        // Add/subtract: register or 3-bit immediate.
        if bits & 0xF800 == 0x1800 {
            let subtract = bits & 0x0200 != 0;
            let immediate = bits & 0x0400 != 0;
            let operand_field = ((bits >> 6) & 7) as usize;
            let operand = if immediate {
                operand_field as u32
            } else {
                self.regs[operand_field]
            };
            let rn = ((bits >> 3) & 7) as usize;
            let rd = (bits & 7) as usize;
            let a = self.regs[rn];
            if subtract {
                let result = a.wrapping_sub(operand);
                self.set_sub_flags(a, operand, result);
                self.regs[rd] = result;
            } else {
                let result = a.wrapping_add(operand);
                let carry = (a as u64 + operand as u64) > u64::from(u32::MAX);
                self.set_add_flags(a, operand, result, carry);
                self.regs[rd] = result;
            }
            return Ok(advance | 1);
        }

        // MOV / CMP / ADD / SUB with an 8-bit immediate.
        if bits & 0xE000 == 0x2000 {
            let op = (bits >> 11) & 3;
            let rd = ((bits >> 8) & 7) as usize;
            let imm = u32::from(bits & 0xFF);
            match op {
                0 => {
                    self.regs[rd] = imm;
                    self.set_nz(imm);
                }
                1 => {
                    let a = self.regs[rd];
                    self.set_sub_flags(a, imm, a.wrapping_sub(imm));
                }
                2 => {
                    let a = self.regs[rd];
                    let result = a.wrapping_add(imm);
                    let carry = (a as u64 + imm as u64) > u64::from(u32::MAX);
                    self.set_add_flags(a, imm, result, carry);
                    self.regs[rd] = result;
                }
                _ => {
                    let a = self.regs[rd];
                    self.set_sub_flags(a, imm, a.wrapping_sub(imm));
                    self.regs[rd] = a.wrapping_sub(imm);
                }
            }
            return Ok(advance | 1);
        }

        // Special data / branch exchange: high-register ALU and BX/BLX.
        if bits & 0xFC00 == 0x4400 {
            let op = (bits >> 8) & 3;
            let high_dest = (bits >> 7) & 1 != 0;
            let low_dest = (bits & 7) as usize;
            match op {
                0 | 1 => {
                    let rd = low_dest | if high_dest { 8 } else { 0 };
                    let rm = ((bits >> 3) & 0xF) as usize;
                    // Reading R15 yields the instruction address + 4, both as
                    // an operand and as the base of `ADD PC, Rm`. Jump tables
                    // are indexed relative to that, so using the raw PC lands
                    // two bytes into the first case.
                    let a = if rd == 15 {
                        pc.wrapping_add(4)
                    } else {
                        self.regs[rd]
                    };
                    let b = if rm == 15 {
                        // Thumb high-register ADD/CMP reads PC as
                        // instruction address + 4 (no word alignment).
                        pc.wrapping_add(4)
                    } else {
                        self.regs[rm]
                    };
                    let result = if op == 0 {
                        a.wrapping_add(b)
                    } else {
                        a.wrapping_sub(b)
                    };
                    if op == 0 {
                        self.regs[rd] = result;
                        if rd == 15 {
                            // `ADD PC, Rm` is a branch, which is how Thumb
                            // compilers emit a PC-relative jump table entry;
                            // writing R15 and falling through would run the
                            // data table as instructions instead.
                            return Ok(result | 1);
                        }
                    } else {
                        self.set_sub_flags(a, b, result);
                    }
                }
                2 => {
                    let rd = low_dest | if high_dest { 8 } else { 0 };
                    let rm = ((bits >> 3) & 0xF) as usize;
                    self.regs[rd] = self.regs[rm];
                    if rd == 15 {
                        return Ok(self.regs[15] | 1);
                    }
                }
                _ => {
                    let rm = ((bits >> 3) & 0xF) as usize;
                    let target = self.regs[rm];
                    if high_dest {
                        // `BLX Rm` links to the next halfword and then takes
                        // the state from bit 0 of the target, exactly like
                        // `BX` does. Forcing the target even — as this once
                        // did — enters every Thumb function in ARM state, so
                        // the first halfword pair decodes as a coprocessor
                        // instruction and the title dies there.
                        self.regs[14] = pc.wrapping_add(2) | 1;
                    }
                    return Ok(target);
                }
            }
            return Ok(advance | 1);
        }

        // ALU operations (low registers).
        if bits & 0xFC00 == 0x4000 {
            let op = (bits >> 6) & 0xF;
            let rs = ((bits >> 3) & 7) as usize;
            let rd = (bits & 7) as usize;
            let a = self.regs[rd];
            let b = self.regs[rs];
            let result: u32;
            let mut flags: Option<(bool, bool)> = None;
            let mut write = true;
            match op {
                0 => result = a & b,
                1 => result = a ^ b,
                2 | 3 | 4 | 7 => {
                    let kind = match op {
                        2 => 0,
                        3 => 1,
                        4 => 2,
                        _ => 3,
                    };
                    let (shifted, carry) = self.thumb_shift(a, kind, b & 0xFF);
                    result = shifted;
                    flags = Some((carry, self.cpsr & cpsr::V != 0));
                }
                5 => {
                    let carry_in = u32::from(self.cpsr & cpsr::C != 0);
                    result = a.wrapping_add(b).wrapping_add(carry_in);
                    let carry = (a as u64 + b as u64 + carry_in as u64) > u64::from(u32::MAX);
                    flags = Some((carry, false));
                    self.set_add_flags(a, b.wrapping_add(carry_in), result, carry);
                    write = false;
                }
                6 => {
                    let carry_in = u32::from(self.cpsr & cpsr::C != 0);
                    let rhs = b.wrapping_add(1 - carry_in);
                    result = a.wrapping_sub(rhs);
                    let carry = a >= rhs;
                    flags = Some((carry, false));
                    self.set_sub_flags(a, rhs, result);
                    write = false;
                }
                8 => {
                    result = a & b;
                    self.set_nz(result);
                    write = false;
                }
                9 => {
                    result = 0u32.wrapping_sub(b);
                    self.set_sub_flags(0, b, result);
                }
                10 => {
                    result = a.wrapping_sub(b);
                    self.set_sub_flags(a, b, result);
                    write = false;
                }
                11 => {
                    result = a.wrapping_add(b);
                    let carry = (a as u64 + b as u64) > u64::from(u32::MAX);
                    self.set_add_flags(a, b, result, carry);
                    write = false;
                }
                12 => result = a | b,
                13 => result = a.wrapping_mul(b),
                14 => result = a & !b,
                _ => result = !b,
            }
            if write {
                self.regs[rd] = result;
            }
            if let Some((carry, overflow)) = flags {
                self.cpsr = (self.cpsr & !cpsr::C) | if carry { cpsr::C } else { 0 };
                if !overflow {
                    self.cpsr &= !cpsr::V;
                }
            }
            if matches!(op, 0 | 1 | 3 | 12 | 13 | 14 | 15) || op == 2 || op == 4 || op == 7 {
                self.set_nz(result);
            }
            return Ok(advance | 1);
        }

        // LDR literal.
        if bits & 0xF800 == 0x4800 {
            let rd = ((bits >> 8) & 7) as usize;
            let addr = ((pc + 4) & !3).wrapping_add(u32::from(bits & 0xFF) * 4);
            let value = mem.read32(addr)?;
            self.regs[rd] = value;
            return Ok(advance | 1);
        }

        // Load/store with a register offset.
        if bits & 0xF000 == 0x5000 {
            let op = ((bits >> 9) & 7) as u8;
            let rm = self.regs[((bits >> 6) & 7) as usize];
            let rn = self.regs[((bits >> 3) & 7) as usize];
            let rd = (bits & 7) as usize;
            let addr = rn.wrapping_add(rm);
            match op {
                0 => mem.write32(addr, self.regs[rd])?,
                1 => mem.write16(addr, self.regs[rd] as u16)?,
                2 => mem.write8(addr, self.regs[rd] as u8)?,
                3 => self.regs[rd] = (mem.read8(addr)? as i8) as u32,
                4 => {
                    let value = mem.read32(addr)?;
                    if rd == 15 {
                        return Ok(value | 1);
                    }
                    self.regs[rd] = value;
                }
                5 => self.regs[rd] = u32::from(mem.read16(addr)?),
                6 => self.regs[rd] = u32::from(mem.read8(addr)?),
                7 => self.regs[rd] = (mem.read16(addr)? as i16) as u32,
                _ => unreachable!(),
            }
            return Ok(advance | 1);
        }

        // Load/store word or byte with a 5-bit immediate offset.
        if bits & 0xF000 == 0x6000 || bits & 0xF000 == 0x7000 {
            let load = bits & 0x0800 != 0;
            let byte = bits & 0x1000 != 0;
            let offset = u32::from((bits >> 6) & 0x1F) * if byte { 1 } else { 4 };
            let rn = self.regs[((bits >> 3) & 7) as usize];
            let rd = (bits & 7) as usize;
            let addr = rn.wrapping_add(offset);
            if load {
                let value = if byte {
                    u32::from(mem.read8(addr)?)
                } else {
                    mem.read32(addr)?
                };
                if rd == 15 {
                    return Ok(value | 1);
                }
                self.regs[rd] = value;
            } else if byte {
                mem.write8(addr, self.regs[rd] as u8)?;
            } else {
                mem.write32(addr, self.regs[rd])?;
            }
            return Ok(advance | 1);
        }

        // Load/store halfword with a 5-bit immediate offset.
        if bits & 0xF000 == 0x8000 {
            let load = bits & 0x0800 != 0;
            let offset = u32::from((bits >> 6) & 0x1F) * 2;
            let rn = self.regs[((bits >> 3) & 7) as usize];
            let rd = (bits & 7) as usize;
            let addr = rn.wrapping_add(offset);
            if load {
                self.regs[rd] = u32::from(mem.read16(addr)?);
            } else {
                mem.write16(addr, self.regs[rd] as u16)?;
            }
            return Ok(advance | 1);
        }

        // SP-relative load/store.
        if bits & 0xF000 == 0x9000 {
            let load = bits & 0x0800 != 0;
            let rd = ((bits >> 8) & 7) as usize;
            let addr = self.regs[13].wrapping_add(u32::from(bits & 0xFF) * 4);
            if load {
                self.regs[rd] = mem.read32(addr)?;
            } else {
                mem.write32(addr, self.regs[rd])?;
            }
            return Ok(advance | 1);
        }

        // ADR / ADD Rd, SP, #imm.
        if bits & 0xF000 == 0xA000 {
            let rd = ((bits >> 8) & 7) as usize;
            let offset = u32::from(bits & 0xFF) * 4;
            let value = if bits & 0x0800 != 0 {
                self.regs[13].wrapping_add(offset)
            } else {
                ((pc + 4) & !3).wrapping_add(offset)
            };
            self.regs[rd] = value;
            return Ok(advance | 1);
        }

        // PUSH / POP.
        if bits & 0xFE00 == 0xB400 {
            let count = (bits & 0xFF).count_ones() + u32::from(bits & 0x0100 != 0);
            let start = self.regs[13].wrapping_sub(4 * count);
            let mut addr = start;
            for (index, value) in self.regs.iter().enumerate().take(8) {
                if bits & (1 << index) != 0 {
                    mem.write32(addr, *value)?;
                    addr = addr.wrapping_add(4);
                }
            }
            if bits & 0x0100 != 0 {
                mem.write32(addr, self.regs[14])?;
            }
            self.regs[13] = start;
            return Ok(advance | 1);
        }
        if bits & 0xFE00 == 0xBC00 {
            let mut addr = self.regs[13];
            for (index, reg) in self.regs.iter_mut().enumerate().take(8) {
                if bits & (1 << index) != 0 {
                    *reg = mem.read32(addr)?;
                    addr = addr.wrapping_add(4);
                }
            }
            let popped_pc = if bits & 0x0100 != 0 {
                // Thumb `POP {PC}` interworks on bit 0 exactly like a
                // `BX`: an ARM routine that reached Thumb code through
                // `BLX` pushed an even return address and must come back
                // in ARM state. Forcing bit 0 here strands the guest in
                // Thumb and it decodes the ARM caller as halfwords.
                let value = mem.read32(addr)?;
                addr = addr.wrapping_add(4);
                Some(value)
            } else {
                None
            };
            self.regs[13] = addr;
            if let Some(value) = popped_pc {
                return Ok(value);
            }
            return Ok(advance | 1);
        }

        // ADD/SUB SP, #imm.
        // ADD/SUB SP, #imm7*4. Bit 7 selects SUB; bits 15..8 are fixed at
        // 0xB0, so testing any higher bit here would never select SUB and
        // the stack pointer would move the wrong way.
        if bits & 0xFF00 == 0xB000 {
            let offset = u32::from(bits & 0x7F) * 4;
            if bits & 0x0080 != 0 {
                self.regs[13] = self.regs[13].wrapping_sub(offset);
            } else {
                self.regs[13] = self.regs[13].wrapping_add(offset);
            }
            return Ok(advance | 1);
        }

        // CBZ / CBNZ.
        if bits & 0xF500 == 0xB100 {
            let cbnz = bits & 0x0800 != 0;
            let rn = (bits & 7) as usize;
            let imm = (u32::from((bits >> 9) & 1) << 6) | (u32::from((bits >> 4) & 0x1F) << 1);
            if (self.regs[rn] != 0) == cbnz {
                return Ok(pc.wrapping_add(4).wrapping_add(imm) | 1);
            }
            return Ok(advance | 1);
        }

        // STM / LDM. A load of the base register suppresses writeback.
        if bits & 0xF000 == 0xC000 {
            let load = bits & 0x0800 != 0;
            let rn = ((bits >> 8) & 7) as usize;
            let list = bits & 0xFF;
            let mut addr = self.regs[rn];
            for (index, reg) in self.regs.iter_mut().enumerate().take(8) {
                if list & (1 << index) == 0 {
                    continue;
                }
                if load {
                    *reg = mem.read32(addr)?;
                } else {
                    mem.write32(addr, *reg)?;
                }
                addr = addr.wrapping_add(4);
            }
            if !load || list & (1 << rn) == 0 {
                self.regs[rn] = addr;
            }
            return Ok(advance | 1);
        }

        // Conditional branch and SWI.
        if bits & 0xF000 == 0xD000 {
            let cond = ((bits >> 8) & 0xF) as u8;
            if cond == 0xF {
                return Err(StepError::Unimplemented("Thumb SWI"));
            }
            if cond == 0xE {
                return Err(StepError::Unimplemented("Thumb undefined instruction"));
            }
            let offset = Self::sign_extend(u32::from(bits & 0xFF), 8) << 1;
            if self.condition_holds(cond) {
                return Ok(pc.wrapping_add(4).wrapping_add(offset) | 1);
            }
            return Ok(advance | 1);
        }

        // Long-branch suffix (BL keeps Thumb, BLX switches to ARM).
        if bits & 0xF800 == 0xF800 || bits & 0xF800 == 0xE800 {
            let Some(prefix) = self.thumb_bl_prefix.take() else {
                return Err(StepError::Unimplemented("unpaired Thumb BL suffix"));
            };
            let sign = u32::from((prefix >> 10) & 1);
            let imm10 = u32::from(prefix & 0x03FF);
            let is_bl = bits & 0xF800 == 0xF800;
            let low = if is_bl {
                u32::from(bits & 0x07FF) << 1
            } else {
                u32::from((bits & 0x07FE) >> 1) << 2
            };
            // I1 = NOT(J1 XOR S), I2 = NOT(J2 XOR S): deriving them from the
            // sign bit alone only holds within +/-4 MiB, so decode J1/J2.
            let j1 = u32::from((bits >> 13) & 1);
            let j2 = u32::from((bits >> 11) & 1);
            let i1 = u32::from(j1 ^ sign == 0);
            let i2 = u32::from(j2 ^ sign == 0);
            let mut offset = (sign << 24) | (i1 << 23) | (i2 << 22) | (imm10 << 12) | low;
            if offset & (1 << 24) != 0 {
                offset = offset.wrapping_sub(1 << 25);
            }
            let base = pc.wrapping_add(2);
            self.regs[14] = base | 1;
            if is_bl {
                return Ok(base.wrapping_add(offset) | 1);
            }
            // BLX(1) hands control to ARM code: the target is
            // Align(PC,4) plus the offset, so a suffix that sits at
            // `pc % 4 == 2` must round down before adding. Skipping the
            // alignment lands the guest two bytes into the target and the
            // ARM decoder then reads Thumb data as instructions.
            return Ok((base & !3).wrapping_add(offset));
        }
        // Unconditional branch (T2 encoding).
        if bits & 0xF800 == 0xE000 {
            let offset = Self::sign_extend(u32::from(bits & 0x07FF), 11) << 1;
            return Ok(pc.wrapping_add(4).wrapping_add(offset) | 1);
        }
        // Long-branch prefix.
        if bits & 0xF800 == 0xF000 {
            self.thumb_bl_prefix = Some(bits);
            return Ok(advance | 1);
        }

        Err(StepError::Unimplemented("unsupported Thumb encoding"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::RAM_BASE;

    const CODE: u32 = crate::memory::RAM_BASE + 0x1000;

    fn run(instr: u32, setup: impl FnOnce(&mut Cpu, &mut Memory)) -> (Cpu, Memory, StepOutcome) {
        let mut cpu = Cpu::new(CODE);
        let mut mem = Memory::new(0x10000);
        mem.write32(CODE, instr).unwrap();
        setup(&mut cpu, &mut mem);
        let outcome = cpu.step(&mut mem);
        (cpu, mem, outcome)
    }

    /// Data processing with an immediate operand: rot is the rotation in
    /// units of 2, imm8 the rotated value.
    fn dp_imm(opcode: u32, s: bool, rn: u32, rd: u32, rot: u32, imm8: u32) -> u32 {
        0xE000_0000
            | (1 << 25)
            | (opcode << 21)
            | (u32::from(s) << 20)
            | (rn << 16)
            | (rd << 12)
            | (rot << 8)
            | imm8
    }

    /// Data processing with a register operand, optional immediate shift.
    fn dp_reg(opcode: u32, s: bool, rn: u32, rd: u32, rm: u32, stype: u32, amount: u32) -> u32 {
        0xE000_0000
            | (opcode << 21)
            | (u32::from(s) << 20)
            | (rn << 16)
            | (rd << 12)
            | (amount << 7)
            | (stype << 5)
            | rm
    }

    /// Single register load/store, immediate offset.
    #[allow(clippy::too_many_arguments)]
    fn xfer(
        load: bool,
        byte: bool,
        writeback: bool,
        up: bool,
        pre: bool,
        rn: u32,
        rd: u32,
        off: u32,
    ) -> u32 {
        0xE000_0000
            | (1 << 26)
            | ((1 << 24) * u32::from(pre))
            | ((1 << 23) * u32::from(up))
            | ((1 << 21) * u32::from(writeback))
            | ((1 << 22) * u32::from(byte))
            | ((1 << 20) * u32::from(load))
            | (rn << 16)
            | (rd << 12)
            | off
    }

    /// LDM/STM: pre=false means increment-after; up=true means increment.
    fn block(load: bool, writeback: bool, up: bool, pre: bool, rn: u32, list: u32) -> u32 {
        0xE000_0000
            | (4 << 25)
            | ((1 << 24) * u32::from(pre))
            | ((1 << 23) * u32::from(up))
            | ((1 << 21) * u32::from(writeback))
            | ((1 << 20) * u32::from(load))
            | (rn << 16)
            | list
    }

    fn branch(link: bool, word_offset: i32) -> u32 {
        let off = (word_offset as u32) & 0x00FF_FFFF;
        0xE000_0000 | (5 << 25) | ((1 << 24) * u32::from(link)) | off
    }

    #[test]
    fn arm_clz_counts_leading_zeroes_including_an_all_zero_word() {
        for (input, count) in [(0, 32), (240, 24), (0x8000_0000, 0)] {
            // CLZ R1, R0, as used to normalize software floating-point values.
            let (cpu, _, outcome) = run(0xE16F_1F10, |cpu, _| {
                cpu.regs[0] = input;
                cpu.regs[1] = 0xDEAD_BEEF;
                cpu.cpsr |= cpsr::N | cpsr::C;
            });
            assert!(matches!(outcome, StepOutcome::Ran));
            assert_eq!(cpu.regs[1], count);
            assert_eq!(cpu.cpsr & cpsr::NZCV, cpsr::N | cpsr::C);
        }
    }

    #[test]
    fn arm_register_shifts_distinguish_zero_thirty_two_and_larger_amounts() {
        for (kind, shift, expected, carry) in [
            (1, 0, 0x8000_0001, false),
            (2, 0, 0x8000_0001, false),
            (0, 32, 0, true),
            (1, 32, 0, true),
            (1, 33, 0, false),
            (3, 32, 0x8000_0001, true),
        ] {
            // MOVS R0, R1, <shift kind> R2.
            let (cpu, _, outcome) = run(0xE1B0_0211 | (kind << 5), |cpu, _| {
                cpu.regs[1] = 0x8000_0001;
                cpu.regs[2] = shift;
            });
            assert!(matches!(outcome, StepOutcome::Ran));
            assert_eq!(cpu.regs[0], expected, "shift kind {kind}, amount {shift}");
            assert_eq!(cpu.cpsr & cpsr::C != 0, carry);
        }
    }

    #[test]
    fn arm_asr_immediate_zero_is_a_sign_filling_shift_by_thirty_two() {
        // MOVS R0, R1, ASR #32.
        let (cpu, _, outcome) = run(0xE1B0_0041, |cpu, _| {
            cpu.regs[1] = 0x8000_0000;
        });
        assert!(matches!(outcome, StepOutcome::Ran));
        assert_eq!(cpu.regs[0], u32::MAX);
        assert!(cpu.cpsr & cpsr::C != 0);
    }

    #[test]
    fn mov_immediate_sets_register_and_advances() {
        // MOV R0, #0x42
        let (cpu, _mem, outcome) = run(dp_imm(13, false, 0, 0, 0, 0x42), |_, _| {});
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.regs[0], 0x42);
        assert_eq!(cpu.pc(), CODE + 4);
    }

    #[test]
    fn adds_with_carry_flag_update() {
        // ADDS R0, R1, R2 with R1 = u32::MAX, R2 = 2 -> 1 with carry.
        let (cpu, _mem, outcome) = run(dp_reg(4, true, 1, 0, 2, 0, 0), |cpu, _| {
            cpu.regs[1] = u32::MAX;
            cpu.regs[2] = 2;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.regs[0], 1);
        assert!(cpu.cpsr & cpsr::C != 0);
        assert!(cpu.cpsr & cpsr::Z == 0);
    }

    #[test]
    fn subs_sets_zero_and_borrow_semantics() {
        // SUBS R0, R1, R1 -> 0, Z=1, C=1 (no borrow).
        let (cpu, _mem, _) = run(dp_reg(2, true, 1, 0, 1, 0, 0), |cpu, _| {
            cpu.regs[1] = 123;
        });
        assert_eq!(cpu.regs[0], 0);
        assert!(cpu.cpsr & cpsr::Z != 0);
        assert!(cpu.cpsr & cpsr::C != 0);
    }

    #[test]
    fn cmp_updates_flags_without_writing() {
        // CMP R1, #5 with R1 = 3 -> negative result, borrow.
        let (cpu, _mem, _) = run(dp_imm(10, true, 1, 0, 0, 5), |cpu, _| {
            cpu.regs[1] = 3;
        });
        assert_eq!(cpu.regs[1], 3);
        assert!(cpu.cpsr & cpsr::N != 0);
        assert!(cpu.cpsr & cpsr::C == 0);
    }

    #[test]
    fn conditional_skip_advances_without_executing() {
        // EQ-prefixed MOV R0, #1 with Z clear -> skipped.
        let (cpu, _mem, outcome) = run(0x03A0_0001, |_, _| {});
        assert!(matches!(outcome, StepOutcome::Ran));
        assert_eq!(cpu.regs[0], 0);
        assert_eq!(cpu.pc(), CODE + 4);
    }

    #[test]
    fn branch_jumps_relative() {
        let (cpu, _mem, outcome) = run(branch(false, 0x40), |_, _| {});
        assert!(matches!(outcome, StepOutcome::Ran));
        assert_eq!(cpu.pc(), CODE + 8 + 0x100);
    }

    #[test]
    fn bl_links_return_address() {
        let (cpu, _mem, _) = run(branch(true, 0), |_, _| {});
        assert_eq!(cpu.regs[14], CODE + 4);
        assert_eq!(cpu.pc(), CODE + 8);
    }

    #[test]
    fn ldr_immediate_loads_word() {
        // LDR R0, [R1, #8] with memory holding 0x1234.
        let (cpu, _mem, outcome) =
            run(xfer(true, false, false, true, true, 1, 0, 8), |cpu, mem| {
                cpu.regs[1] = crate::memory::RAM_BASE + 0x100;
                mem.write32(crate::memory::RAM_BASE + 0x108, 0x1234)
                    .unwrap();
            });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.regs[0], 0x1234);
        assert_eq!(cpu.regs[1], crate::memory::RAM_BASE + 0x100);
    }

    #[test]
    fn str_preindex_writeback_updates_base() {
        // STR R0, [R1, #4]! with the writeback bit.
        let (cpu, mem, outcome) = run(xfer(false, false, true, true, true, 1, 0, 4), |cpu, _| {
            cpu.regs[0] = 77;
            cpu.regs[1] = crate::memory::RAM_BASE + 0x40;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.regs[1], crate::memory::RAM_BASE + 0x44);
        assert_eq!(mem.read32(crate::memory::RAM_BASE + 0x44).unwrap(), 77);
    }

    #[test]
    fn ldm_loads_list() {
        // LDMIA R1, {R2,R3}
        let (cpu, _mem, outcome) = run(block(true, false, true, false, 1, 0xC), |cpu, mem| {
            cpu.regs[1] = crate::memory::RAM_BASE + 0x200;
            mem.write32(crate::memory::RAM_BASE + 0x200, 11).unwrap();
            mem.write32(crate::memory::RAM_BASE + 0x204, 22).unwrap();
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.regs[2], 11);
        assert_eq!(cpu.regs[3], 22);
    }

    #[test]
    fn unimplemented_encodings_report_instead_of_guessing() {
        // MRS R0, CPSR.
        let (_, _, outcome) = run(0xE10F_0000, |_, _| {});
        assert!(matches!(outcome, StepOutcome::Unimplemented { .. }));
        // SWI 0.
        let (_, _, outcome) = run(0xEF00_0000, |_, _| {});
        assert!(matches!(outcome, StepOutcome::Unimplemented { .. }));
    }

    #[test]
    fn bx_to_arm_target_branches() {
        // BX R1 with an even (ARM) target.
        let (cpu, _mem, outcome) = run(0xE12F_FF11, |cpu, _| {
            cpu.regs[1] = crate::memory::RAM_BASE + 0x9000;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.pc(), crate::memory::RAM_BASE + 0x9000);
        assert!(!cpu.is_thumb());
    }

    #[test]
    fn bx_to_thumb_switches_state() {
        let (cpu, _, outcome) = run(0xE12F_FF11, |cpu, _| {
            cpu.regs[1] = crate::memory::RAM_BASE + 0x9001;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.pc(), crate::memory::RAM_BASE + 0x9000);
        assert!(cpu.is_thumb());
    }

    #[test]
    fn blx_immediate_lands_on_the_halfword_entry() {
        // `1111 101H imm24` at CODE. With H set, the target is the offset
        // plus 2, so the guest enters two bytes past the halfword-aligned
        // base. Dropping H lands in the middle of the previous Thumb
        // instruction, and the caller then runs its tail instead of the
        // function it asked for.
        let imm24 = 0x0000_0010u32; // +0x40 bytes from PC+8
        let h = 1u32 << 24;
        let instr = 0xFA00_0000 | h | imm24;
        let (cpu, _mem, outcome) = run(instr, |_, _| {});
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert!(cpu.is_thumb());
        assert_eq!(cpu.pc(), CODE + 8 + 0x40 + 2);
        // The return address is the instruction after the call, with a
        // halfword-aligned (ARM) encoding.
        assert_eq!(cpu.regs[14], CODE + 4);
    }

    #[test]
    fn idle_address_stops_execution() {
        let mut cpu = Cpu::new(crate::memory::IDLE_ADDR);
        let mut mem = Memory::new(0x100);
        assert!(matches!(cpu.step(&mut mem), StepOutcome::Idle));
    }

    #[test]
    fn api_slot_reports_call() {
        let mut cpu = Cpu::new(crate::memory::API_BASE + 8);
        cpu.regs[0] = 0xA5A5;
        let mut mem = Memory::new(0x100);
        match cpu.step(&mut mem) {
            StepOutcome::Api(call) => {
                assert_eq!(call.slot, 2);
                assert_eq!(call.r0, 0xA5A5);
            }
            other => panic!("expected Api, got {other:?}"),
        }
    }

    fn run_thumb(
        instr: u16,
        setup: impl FnOnce(&mut Cpu, &mut Memory),
    ) -> (Cpu, Memory, StepOutcome) {
        let mut cpu = Cpu::new(CODE | 1);
        let mut mem = Memory::new(0x10000);
        mem.write16(CODE, instr).unwrap();
        setup(&mut cpu, &mut mem);
        let outcome = cpu.step(&mut mem);
        (cpu, mem, outcome)
    }

    #[test]
    fn thumb_neg_ignores_the_previous_destination() {
        let (cpu, _, outcome) = run_thumb(0x424B, |cpu, _| {
            cpu.regs[1] = 1;
            cpu.regs[3] = 0x1035F8;
        });
        assert!(matches!(outcome, StepOutcome::Ran));
        assert_eq!(cpu.regs[3], u32::MAX);
        assert_eq!(cpu.cpsr & cpsr::NZCV, cpsr::N);
    }

    #[test]
    fn thumb_ldm_preserves_the_loaded_base_when_it_is_in_the_list() {
        let base = CODE + 0x100;
        let (cpu, _, outcome) = run_thumb(0xc903, |cpu, memory| {
            cpu.regs[1] = base;
            memory.write32(base, 0x65).unwrap();
            memory.write32(base + 4, CODE + 0x200).unwrap();
        });
        assert!(matches!(outcome, StepOutcome::Ran));
        assert_eq!(cpu.regs[0], 0x65);
        assert_eq!(cpu.regs[1], CODE + 0x200);
    }

    #[test]
    fn thumb_high_register_add_preserves_condition_flags() {
        let (cpu, _, outcome) = run_thumb(0x447C, |cpu, _| {
            cpu.regs[4] = 0x80;
            cpu.cpsr |= cpsr::Z | cpsr::C | cpsr::V;
        });
        assert!(matches!(outcome, StepOutcome::Ran));
        assert_eq!(cpu.regs[4], CODE + 0x84);
        assert_eq!(cpu.cpsr & cpsr::NZCV, cpsr::Z | cpsr::C | cpsr::V);
    }

    #[test]
    fn thumb_push_stores_registers_and_updates_sp() {
        // PUSH {r4, lr}
        let (cpu, mem, outcome) = run_thumb(0xB510, |cpu, _| {
            cpu.regs[13] = CODE + 0x100;
            cpu.regs[4] = 0x1234;
            cpu.regs[14] = 0x5679;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.regs[13], CODE + 0xF8);
        assert_eq!(mem.read32(CODE + 0xF8).unwrap(), 0x1234);
        assert_eq!(mem.read32(CODE + 0xFC).unwrap(), 0x5679);
        assert!(cpu.is_thumb());
    }

    #[test]
    fn thumb_bl_sets_lr_and_keeps_thumb_state() {
        let mut cpu = Cpu::new(CODE | 1);
        let mut mem = Memory::new(0x10000);
        mem.write16(CODE, 0xF000).unwrap();
        mem.write16(CODE + 2, 0xF81C).unwrap();
        assert!(matches!(cpu.step(&mut mem), StepOutcome::Ran));
        assert!(matches!(cpu.step(&mut mem), StepOutcome::Ran));
        assert_eq!(cpu.pc(), CODE + 0x3C);
        assert_eq!(cpu.regs[14], CODE + 5);
        assert!(cpu.is_thumb());
    }

    #[test]
    fn thumb_bx_to_even_address_enters_arm_state() {
        // BX R0
        let (cpu, _, outcome) = run_thumb(0x4700, |cpu, _| {
            cpu.regs[0] = CODE + 0x200;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.pc(), CODE + 0x200);
        assert!(!cpu.is_thumb());
    }

    #[test]
    fn thumb_blx_register_keeps_thumb_for_an_odd_target() {
        // BLX R1 with an odd target: the caller stays in Thumb state.
        let (cpu, _, outcome) = run_thumb(0x4788, |cpu, _| {
            cpu.regs[1] = CODE + 0x201;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.pc(), CODE + 0x200);
        assert!(cpu.is_thumb(), "BLX to an odd target must stay in Thumb");
        // The link is the next halfword, tagged as Thumb.
        assert_eq!(cpu.regs[14], CODE + 3);
    }

    #[test]
    fn thumb_blx_register_enters_arm_for_an_even_target() {
        // The mirror case: an even target is real ARM code.
        let (cpu, _, outcome) = run_thumb(0x4788, |cpu, _| {
            cpu.regs[1] = CODE + 0x200;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.pc(), CODE + 0x200);
        assert!(!cpu.is_thumb());
    }

    /// Build a halfword multiply: `form` is bits[22:21], `y`/`x` select the
    /// top halves of `Rs` and `Rm`.
    fn halfword_mul(form: u32, y: bool, x: bool, rd: u32, ra: u32, rs: u32, rm: u32) -> u32 {
        0xE000_0000
            | (1 << 24)
            | (form << 21)
            | (rd << 16)
            | (ra << 12)
            | (rs << 8)
            | (1 << 7)
            | (u32::from(y) << 6)
            | (u32::from(x) << 5)
            | rm
    }

    #[test]
    fn smulbb_multiplies_the_low_halves() {
        // The VRE toolchain emits this everywhere; before it decoded, the
        // instruction fell through to data processing and left Rd untouched.
        let (cpu, _, outcome) = run(halfword_mul(3, false, false, 6, 0, 0, 5), |cpu, _| {
            // Only the bottom halves count, so the top of R5 must be ignored.
            cpu.regs[5] = 0x0003_0004;
            cpu.regs[0] = 0x0002_0007;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.regs[6], 28, "smulbb takes the bottom half of both");
    }

    #[test]
    fn smulxy_selects_the_requested_halves_and_keeps_the_sign() {
        // smultt: both top halves, and a negative halfword must sign-extend.
        let (cpu, _, _) = run(halfword_mul(3, true, true, 2, 0, 1, 3), |cpu, _| {
            cpu.regs[3] = 0xFFFF_0000;
            cpu.regs[1] = 0x0002_0000;
        });
        assert_eq!(cpu.regs[2], -2i32 as u32, "smultt r2, r3, r1");

        let (cpu, _, _) = run(halfword_mul(3, false, true, 2, 0, 1, 3), |cpu, _| {
            // `x` picks the top half of Rm (r3), `y` the bottom of Rs (r1).
            cpu.regs[3] = 0x0005_0003;
            cpu.regs[1] = 0x0000_0004;
        });
        assert_eq!(cpu.regs[2], 20, "smulbt reads the top half of Rm only");
    }

    #[test]
    fn smlabb_accumulates_into_ra() {
        let (cpu, _, _) = run(halfword_mul(0, false, false, 1, 2, 3, 4), |cpu, _| {
            cpu.regs[4] = 0x0000_0005;
            cpu.regs[3] = 0x0000_0006;
            cpu.regs[2] = 100;
        });
        assert_eq!(cpu.regs[1], 130, "30 + the accumulator in Ra");
    }

    #[test]
    fn smlalxy_accumulates_into_the_register_pair() {
        // RdHi = r1, RdLo = r0, both halves of 0x7fff times 0x7fff.
        let (cpu, _, _) = run(halfword_mul(2, false, false, 1, 0, 3, 4), |cpu, _| {
            cpu.regs[4] = 0x0000_7FFF;
            cpu.regs[3] = 0x0000_7FFF;
            cpu.regs[0] = 1;
            cpu.regs[1] = 0;
        });
        let expected = 0x7FFFi64 * 0x7FFFi64 + 1;
        assert_eq!(cpu.regs[0], expected as u32);
        assert_eq!(cpu.regs[1], (expected >> 32) as u32);
    }

    #[test]
    fn smlawy_keeps_the_high_half_of_the_wide_product() {
        let (cpu, _, _) = run(halfword_mul(1, false, false, 1, 2, 3, 4), |cpu, _| {
            cpu.regs[4] = 0x0002_0000;
            cpu.regs[3] = 0x0000_0003;
            cpu.regs[2] = 7;
        });
        // (0x20000 * 3) >> 16 == 6, plus the accumulator.
        assert_eq!(cpu.regs[1], 13, "smlawb r1, r4, r3, r2");
    }

    #[test]
    fn ldrd_uses_the_full_immediate_offset() {
        // ldrd r8, r9, [sp, #0x28]
        let (cpu, _, outcome) = run(0xE1CD_82D8, |cpu, mem| {
            cpu.regs[13] = RAM_BASE + 0x100;
            mem.write32(RAM_BASE + 0x128, 0x1234_5678).unwrap();
            mem.write32(RAM_BASE + 0x12C, 0x9ABC_DEF0).unwrap();
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!([cpu.regs[8], cpu.regs[9]], [0x1234_5678, 0x9ABC_DEF0]);
        assert_eq!(cpu.regs[13], RAM_BASE + 0x100);
    }

    #[test]
    fn strd_stores_both_words_with_register_post_index() {
        // strd r2, r3, [r4], -r5
        let base = RAM_BASE + 0x100;
        let (cpu, mem, outcome) = run(0xE004_20F5, |cpu, _| {
            cpu.regs[2] = 0x1234_5678;
            cpu.regs[3] = 0x9ABC_DEF0;
            cpu.regs[4] = base;
            cpu.regs[5] = 16;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(mem.read32(base).unwrap(), 0x1234_5678);
        assert_eq!(mem.read32(base + 4).unwrap(), 0x9ABC_DEF0);
        assert_eq!(cpu.regs[4], base - 16);
    }

    #[test]
    fn tst_is_not_decoded_as_a_halfword_multiply() {
        // 0xE1100FA3 is `tst r0, r3, lsr #31`; it shares bits[27:23] with the
        // multiply space and only bit 20 (the S bit) separates them.
        let (cpu, _, outcome) = run(0xE110_0FA3, |cpu, _| {
            cpu.regs[0] = 0x8000_0000;
            cpu.regs[3] = 0x8000_0000;
        });
        assert!(matches!(outcome, StepOutcome::Ran), "got {outcome:?}");
        assert_eq!(cpu.regs[3], 0x8000_0000, "TST must not write its operand");
        assert_ne!(cpu.cpsr & cpsr::Z, 0, "TST sets Z when the AND is zero");
    }
}

#[cfg(test)]
mod scratch_tests {
    use super::*;
    use crate::memory::Memory;

    #[test]
    fn push_pair_decrements_sp_by_eight() {
        let base = crate::memory::RAM_BASE;
        let mut cpu = Cpu::new(base + 0x1000);
        let mut mem = Memory::new(0x10000);
        cpu.regs[13] = base + 0x2000;
        cpu.regs[4] = 0xAA;
        cpu.regs[14] = 0xBB;
        mem.write32(base + 0x1000, 0xE92D_4010).unwrap(); // push {r4, lr}
        let _ = cpu.step(&mut mem);
        assert_eq!(cpu.regs[13], base + 0x1FF8, "sp after push {{r4,lr}}");
        assert_eq!(mem.read32(base + 0x1FF8).unwrap(), 0xAA);
        assert_eq!(mem.read32(base + 0x1FFC).unwrap(), 0xBB);

        // Now the matching pop must restore both registers.
        mem.write32(base + 0x1004, 0xE8BD_4010).unwrap(); // pop {r4, lr}
        cpu.regs[15] = base + 0x1004;
        let _ = cpu.step(&mut mem);
        assert_eq!(cpu.regs[13], base + 0x2000, "sp after pop");
        assert_eq!(cpu.regs[4], 0xAA, "r4 after pop");
        assert_eq!(cpu.regs[14], 0xBB, "lr after pop");
    }
}
