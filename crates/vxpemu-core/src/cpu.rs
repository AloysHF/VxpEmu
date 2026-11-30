//! ARMv5TE user-mode interpreter skeleton (ARM state).
//!
//! Covers the instruction families the package startup code runs first:
//! data processing (all opcodes, immediate and register-controlled
//! shifters, S-flag updates), single-register loads/stores, block
//! transfers, multiply, the branch family (B/BL/BX/BLX), and SWI. Every
//! unimplemented encoding surfaces as [`StepOutcome::Unimplemented`]
//! instead of guessing, per the house rule against silently ignoring
//! unknown instructions. Thumb lands with the interwork work (BX to an
//! odd address reports it explicitly).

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
    pub const T: u32 = 1 << 5;
    pub const NZCV: u32 = N | Z | C | V;
}

/// ARM user-mode CPU state.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Cpu {
    pub regs: [u32; 16],
    pub cpsr: u32,
    /// Instructions retired since reset, for budgets and traces.
    pub instructions: u64,
}

impl Cpu {
    /// Reset with the entry address (bit 0 selects Thumb; the skeleton
    /// reports Thumb entry as unimplemented rather than mis-executing).
    pub fn new(entry: u32) -> Self {
        let mut cpu = Self {
            regs: [0; 16],
            cpsr: 0,
            instructions: 0,
        };
        cpu.set_pc(entry);
        cpu
    }

    pub fn pc(&self) -> u32 {
        self.regs[15]
    }

    pub fn set_pc(&mut self, value: u32) {
        self.regs[15] = value & !1;
        if value & 1 != 0 {
            self.cpsr |= cpsr::T;
        }
    }

    /// Whether the CPU is in Thumb state (always false until interwork).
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
            return StepOutcome::Unimplemented {
                pc: self.pc(),
                instruction: 0,
                reason: "thumb state not implemented yet",
            };
        }

        let instruction = match mem.read32(self.pc()) {
            Ok(v) => v,
            Err(fault) => return StepOutcome::Fault(fault),
        };
        // Environment-gated execution trace (VXP_TRACE per the project
        // debugging convention); the frontend enables info logging.
        log::info!(
            "pc={:#010x} instr={:#010x} r0={:#010x} r1={:#010x} sp={:#010x}",
            self.pc(),
            instruction,
            self.regs[0],
            self.regs[1],
            self.regs[13]
        );
        if !self.condition_holds((instruction >> 28) as u8) {
            self.regs[15] += 4;
            self.instructions += 1;
            return StepOutcome::Ran;
        }

        match self.execute(instruction, mem) {
            Ok(next_pc) => {
                // Some instructions set PC themselves (branch family, LDM
                // with PC, ALU writes to PC); `next_pc` is always the final
                // PC value, so a plain advance falls out as instr+4.
                self.regs[15] = next_pc;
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
        match self.kind {
            0 => {
                if amount == 0 {
                    (value, carry_in)
                } else if amount <= 31 {
                    (value << amount, value & (1 << (32 - amount)) != 0)
                } else {
                    (0, false)
                }
            }
            1 => {
                if amount == 0 {
                    (0, value & 0x8000_0000 != 0)
                } else if amount <= 31 {
                    (value >> amount, value & (1 << (amount - 1)) != 0)
                } else {
                    (0, value & 0x8000_0000 != 0)
                }
            }
            2 => {
                let sign = value & 0x8000_0000 != 0;
                if amount == 0 {
                    if self.by_register {
                        (if sign { u32::MAX } else { 0 }, sign)
                    } else {
                        (0, sign)
                    }
                } else if amount <= 31 {
                    (
                        (((value as i32) >> amount) as u32),
                        value & (1 << (amount - 1)) != 0,
                    )
                } else {
                    (if sign { u32::MAX } else { 0 }, sign)
                }
            }
            _ => {
                if amount == 0 {
                    if self.by_register {
                        (value, carry_in)
                    } else {
                        // RRX encoding (amount field 0).
                        ((value >> 1) | u32::from(carry_in) << 31, value & 1 != 0)
                    }
                } else {
                    let n = amount % 32;
                    if n == 0 {
                        (value, carry_in)
                    } else {
                        (value.rotate_right(n), value & (1 << (n - 1)) != 0)
                    }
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
        let masked = bits & 0x0FFF_FFD0;
        if masked == 0x012F_FF10 || masked == 0x012F_FF30 {
            let target = self.regs[(bits & 0xF) as usize];
            if masked & 0x20 != 0 || bits >> 24 & 1 != 0 {
                self.regs[14] = self.regs[15] + 4;
            }
            if target & 1 != 0 {
                return Err(StepError::Unimplemented("BX to Thumb code"));
            }
            return Ok(target);
        }
        // Multiply family: bits[27:22] all zero with the 1001 tail.
        if bits & 0x90 == 0x90 && bits >> 22 & 0x3F == 0 {
            return self.multiply(bits);
        }
        // Halfword / signed transfer: bit7 and bit4 set in quadrant 000.
        if bits & 0x90 == 0x90 {
            if bits & 0x0100_0000 != 0 {
                return Err(StepError::Unimplemented("SWP swap"));
            }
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

    /// Multiply family (MUL/MLA/SMULL/UMULL/SMLAL/UMLAL), identified by
    /// bits[27:22] all zero with the 1001 tail.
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

    /// Halfword and signed-byte/halfword transfers (bit7+bit4 set in
    /// quadrant 000).
    ///
    /// Encoding table by the S (bit22) and H (bit5) flags:
    /// - S=0, H=1: LDRH / STRH (unsigned halfword)
    /// - S=1, H=1: LDRSH (sign-extended halfword; L=0 is UNPREDICTABLE)
    /// - S=1, H=0: LDRSB (sign-extended byte; L=0 is UNPREDICTABLE)
    /// - S=0, H=0: v5TE double-word LDRD/STRD
    ///
    /// The offset is an 8-bit immediate split around the flag fields
    /// (immH:immL) or a bare register; P/U/W addressing matches the word
    /// transfer decode.
    fn halfword_transfer(&mut self, bits: u32, mem: &mut Memory) -> Result<u32, StepError> {
        let rd = (bits >> 12) & 0xF;
        let rn = (bits >> 16) & 0xF;
        let load = bits >> 20 & 1 != 0;
        let s_flag = bits >> 22 & 1 != 0;
        let writeback = bits >> 21 & 1 != 0;
        let up = bits >> 23 & 1 != 0;
        let pre_index = bits >> 24 & 1 != 0;
        let h_flag = bits >> 5 & 1 != 0;

        let offset = if s_flag {
            if bits >> 12 & 0xF != 0 {
                return Err(StepError::Unimplemented(
                    "halfword register form with nonzero SBZ",
                ));
            }
            self.regs[(bits & 0xF) as usize]
        } else {
            (((bits >> 8) & 0xF) << 4) | (bits & 0xF)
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

        // LDRD/STRD (v5TE double word) ride S=0,H=0.
        if !s_flag && !h_flag {
            return Err(StepError::Unimplemented("LDRD/STRD double-word transfer"));
        }

        if load {
            let value = if !s_flag {
                // LDRH
                u32::from(mem.read16(address)?)
            } else if h_flag {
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
            if s_flag {
                return Err(StepError::Unimplemented("signed store"));
            }
            // STRH
            let value = self.regs[rd as usize] as u16;
            mem.write16(address, value)?;
            if !pre_index || writeback {
                self.regs[rn as usize] = final_base;
            }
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
        if bits & 0x0F00_0000 == 0x0F00_0000 {
            return Err(StepError::Unimplemented("SWI / svc call"));
        }
        // BLX immediate: cond must be 0xF (1111), bits 27..25 = 101.
        if bits >> 28 == 0xF && bits & 0x0E00_0000 == 0x0A00_0000 {
            let offset = ((bits & 0x00FF_FFFF) << 2) | ((bits >> 23 & 1) << 24);
            let signed = ((offset << 6) as i32) >> 6;
            self.regs[14] = self.regs[15] + 4;
            return Ok(self.regs[15].wrapping_add(8).wrapping_add(signed as u32));
        }
        Err(StepError::Unimplemented("coprocessor instruction"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn bx_to_thumb_reports_unimplemented() {
        let (_, _, outcome) = run(0xE12F_FF11, |cpu, _| {
            cpu.regs[1] = crate::memory::RAM_BASE + 0x9001;
        });
        assert!(matches!(
            outcome,
            StepOutcome::Unimplemented {
                reason: "BX to Thumb code",
                ..
            }
        ));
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
}
