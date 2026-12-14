//! ARMv6K 32-bit ARM instruction interpreter.

use crate::cpu::interp::vfp::exec_vfp;
use crate::cpu::state::{
    cond_passed, Arm11State, MemoryBus, CPSR_C, CPSR_Q, CPSR_V,
};

#[inline]
fn barrel_shift(val: u32, shift_type: u32, amount: u32, reg_shift: bool, carry_in: bool) -> (u32, bool) {
    if !reg_shift && amount == 0 {
        match shift_type {
            0 => (val, carry_in),                            // LSL #0
            1 => (0, (val >> 31) != 0),                      // LSR #32
            2 => (((val as i32) >> 31) as u32, (val >> 31) != 0), // ASR #32
            _ => {
                // RRX
                let c = (val & 1) != 0;
                ((u32::from(carry_in) << 31) | (val >> 1), c)
            }
        }
    } else if amount == 0 {
        (val, carry_in)
    } else {
        match shift_type {
            0 => {
                if amount < 32 {
                    (val << amount, ((val >> (32 - amount)) & 1) != 0)
                } else if amount == 32 {
                    (0, (val & 1) != 0)
                } else {
                    (0, false)
                }
            }
            1 => {
                if amount < 32 {
                    (val >> amount, ((val >> (amount - 1)) & 1) != 0)
                } else if amount == 32 {
                    (0, (val >> 31) != 0)
                } else {
                    (0, false)
                }
            }
            2 => {
                if amount < 32 {
                    (((val as i32) >> amount) as u32, ((val >> (amount - 1)) & 1) != 0)
                } else {
                    (((val as i32) >> 31) as u32, (val >> 31) != 0)
                }
            }
            _ => {
                let rot = amount & 31;
                let res = val.rotate_right(rot);
                (res, (res >> 31) != 0)
            }
        }
    }
}

#[inline]
fn decode_dp_operand2(cpu: &Arm11State, instr: u32) -> (u32, bool) {
    let carry_in = cpu.flag(CPSR_C);
    if ((instr >> 25) & 1) != 0 {
        let imm8 = instr & 0xFF;
        let rot = ((instr >> 8) & 0xF) * 2;
        if rot == 0 {
            (imm8, carry_in)
        } else {
            let res = imm8.rotate_right(rot);
            (res, (res >> 31) != 0)
        }
    } else {
        let rm = (instr & 0xF) as usize;
        let shift_type = (instr >> 5) & 3;
        let reg_shift = ((instr >> 4) & 1) != 0;
        let val = if reg_shift && rm == 15 {
            cpu.r[15].wrapping_add(12)
        } else {
            cpu.read_reg_pc_offset(rm)
        };
        let amount = if reg_shift {
            cpu.r[((instr >> 8) & 0xF) as usize] & 0xFF
        } else {
            (instr >> 7) & 0x1F
        };
        barrel_shift(val, shift_type, amount, reg_shift, carry_in)
    }
}

#[inline]
fn sat_i32(val: i64) -> (i32, bool) {
    if val > i32::MAX as i64 {
        (i32::MAX, true)
    } else if val < i32::MIN as i64 {
        (i32::MIN, true)
    } else {
        (val as i32, false)
    }
}

/// Executes a single 32-bit ARMv6K instruction at `cpu.r[15]`.
pub fn step_arm(cpu: &mut Arm11State, bus: &mut dyn MemoryBus) -> u32 {
    let pc = cpu.r[15];
    let instr = bus.fetch32(pc);
    cpu.r[15] = pc.wrapping_add(4);

    let cond = (instr >> 28) & 0xF;
    if cond == 0xF {
        // Unconditional ARMv5/v6 instructions (BLX imm, CLREX, PLD, etc.)
        if ((instr >> 25) & 7) == 0b101 {
            // BLX <label>
            let h = (instr >> 24) & 1;
            let imm24 = ((instr as i32) << 8) >> 6;
            let target = pc.wrapping_add(8).wrapping_add((imm24 as u32) | (h << 1));
            cpu.r[14] = pc.wrapping_add(4);
            cpu.set_thumb(true);
            cpu.r[15] = target & !1;
        } else if instr == 0xF57F_F01F {
            // CLREX
            cpu.exclusive_valid = 0;
        }
        cpu.cycles += 1;
        return 1;
    }

    if !cond_passed(cpu.cpsr, cond) {
        cpu.cycles += 1;
        return 1;
    }

    let op_class = (instr >> 25) & 7;
    match op_class {
        // Data processing / Multiply / Misc / Halfword / Exclusive
        0b000 | 0b001 => {
            if op_class == 0b000 && (instr & 0x0FF0_00F0) == 0x0120_0010 {
                // BX Rm
                let rm = (instr & 0xF) as usize;
                let target = cpu.read_reg_pc_offset(rm);
                cpu.write_pc_interwork(target);
            } else if op_class == 0b000 && (instr & 0x0FF0_00F0) == 0x0120_0030 {
                // BLX Rm
                let rm = (instr & 0xF) as usize;
                let target = cpu.read_reg_pc_offset(rm);
                cpu.r[14] = pc.wrapping_add(4);
                cpu.write_pc_interwork(target);
            } else if op_class == 0b000 && (instr & 0x0FFF_0FF0) == 0x016F_0F10 {
                // CLZ Rd, Rm
                let rd = ((instr >> 12) & 0xF) as usize;
                let rm = (instr & 0xF) as usize;
                cpu.r[rd] = cpu.r[rm].leading_zeros();
            } else if op_class == 0b000 && (instr & 0x0FF0_00F0) == 0x0120_0070 {
                // BKPT
                cpu.halted = 1;
            } else if op_class == 0b000 && (instr & 0x0F00_00F0) == 0x0100_0050 && ((instr >> 23) & 3) == 2 {
                // QADD / QSUB / QDADD / QDSUB
                let op = (instr >> 21) & 3;
                let rn = ((instr >> 16) & 0xF) as usize;
                let rd = ((instr >> 12) & 0xF) as usize;
                let rm = (instr & 0xF) as usize;
                let a = cpu.r[rm] as i64;
                let b = cpu.r[rn] as i64;
                let (b2, sat1) = if op >= 2 { sat_i32(b * 2) } else { (b as i32, false) };
                let sum = if (op & 1) == 0 { a + b2 as i64 } else { a - b2 as i64 };
                let (res, sat2) = sat_i32(sum);
                cpu.r[rd] = res as u32;
                if sat1 || sat2 {
                    cpu.set_flag(CPSR_Q, true);
                }
            } else if op_class == 0b000 && (instr & 0x0F90_0090) == 0x0100_0080 {
                // SMLAxy / SMULxy / SMLAWy / SMULWy
                let op = (instr >> 21) & 3;
                let rd = ((instr >> 16) & 0xF) as usize;
                let ra = ((instr >> 12) & 0xF) as usize;
                let rs = ((instr >> 8) & 0xF) as usize;
                let rm = (instr & 0xF) as usize;
                let x_hi = ((instr >> 5) & 1) != 0;
                let y_hi = ((instr >> 6) & 1) != 0;
                let n = if x_hi { (cpu.r[rm] >> 16) as i16 } else { cpu.r[rm] as i16 } as i32;
                let m = if y_hi { (cpu.r[rs] >> 16) as i16 } else { cpu.r[rs] as i16 } as i32;
                match op {
                    0 => {
                        // SMLAxy
                        let prod = n * m;
                        let (res, ov) = prod.overflowing_add(cpu.r[ra] as i32);
                        cpu.r[rd] = res as u32;
                        if ov {
                            cpu.set_flag(CPSR_Q, true);
                        }
                    }
                    3 => {
                        // SMULxy
                        cpu.r[rd] = (n * m) as u32;
                    }
                    1 => {
                        let prod = ((cpu.r[rm] as i32 as i64) * (m as i64)) >> 16;
                        if !x_hi {
                            let (res, ov) = (prod as i32).overflowing_add(cpu.r[ra] as i32);
                            cpu.r[rd] = res as u32;
                            if ov {
                                cpu.set_flag(CPSR_Q, true);
                            }
                        } else {
                            cpu.r[rd] = prod as u32;
                        }
                    }
                    _ => {}
                }
            } else if op_class == 0b000 && (instr & 0x0FB0_0FF0) == 0x0100_0090 {
                // SWP / SWPB
                let b = ((instr >> 22) & 1) != 0;
                let rn = ((instr >> 16) & 0xF) as usize;
                let rd = ((instr >> 12) & 0xF) as usize;
                let rm = (instr & 0xF) as usize;
                let addr = cpu.r[rn];
                if b {
                    let old = bus.read8(addr) as u32;
                    bus.write8(addr, cpu.r[rm] as u8);
                    cpu.r[rd] = old;
                } else {
                    let old = bus.read32(addr);
                    bus.write32(addr, cpu.r[rm]);
                    cpu.r[rd] = old;
                }
            } else if op_class == 0b000 && (instr & 0x0F80_0FF0) == 0x0180_0F90 {
                // ARMv6 Synchronization primitives: LDREX / STREX / LDREXD / STREXD / LDREXB / STREXB / LDREXH / STREXH
                let op = (instr >> 21) & 3;
                let load = ((instr >> 20) & 1) != 0;
                let rn = ((instr >> 16) & 0xF) as usize;
                let rd = ((instr >> 12) & 0xF) as usize;
                let rm = (instr & 0xF) as usize;
                let addr = cpu.r[rn];
                match (op, load) {
                    (0, true) => {
                        // LDREX
                        cpu.r[rd] = bus.read32(addr);
                        cpu.exclusive_valid = 1;
                        cpu.exclusive_addr = addr;
                    }
                    (0, false) => {
                        // STREX
                        if cpu.exclusive_valid != 0 && cpu.exclusive_addr == addr {
                            bus.write32(addr, cpu.r[rm]);
                            cpu.r[rd] = 0;
                        } else {
                            cpu.r[rd] = 1;
                        }
                        cpu.exclusive_valid = 0;
                    }
                    (1, true) => {
                        // LDREXD
                        cpu.r[rd] = bus.read32(addr);
                        cpu.r[(rd + 1) & 15] = bus.read32(addr.wrapping_add(4));
                        cpu.exclusive_valid = 1;
                        cpu.exclusive_addr = addr;
                    }
                    (1, false) => {
                        // STREXD
                        if cpu.exclusive_valid != 0 && cpu.exclusive_addr == addr {
                            bus.write32(addr, cpu.r[rm]);
                            bus.write32(addr.wrapping_add(4), cpu.r[(rm + 1) & 15]);
                            cpu.r[rd] = 0;
                        } else {
                            cpu.r[rd] = 1;
                        }
                        cpu.exclusive_valid = 0;
                    }
                    (2, true) => {
                        // LDREXB
                        cpu.r[rd] = bus.read8(addr) as u32;
                        cpu.exclusive_valid = 1;
                        cpu.exclusive_addr = addr;
                    }
                    (2, false) => {
                        // STREXB
                        if cpu.exclusive_valid != 0 && cpu.exclusive_addr == addr {
                            bus.write8(addr, cpu.r[rm] as u8);
                            cpu.r[rd] = 0;
                        } else {
                            cpu.r[rd] = 1;
                        }
                        cpu.exclusive_valid = 0;
                    }
                    (3, true) => {
                        // LDREXH
                        cpu.r[rd] = bus.read16(addr) as u32;
                        cpu.exclusive_valid = 1;
                        cpu.exclusive_addr = addr;
                    }
                    (3, false) => {
                        // STREXH
                        if cpu.exclusive_valid != 0 && cpu.exclusive_addr == addr {
                            bus.write16(addr, cpu.r[rm] as u16);
                            cpu.r[rd] = 0;
                        } else {
                            cpu.r[rd] = 1;
                        }
                        cpu.exclusive_valid = 0;
                    }
                    _ => {}
                }
            } else if op_class == 0b000 && (instr & 0x0FC0_00F0) == 0x0000_0090 {
                // MUL / MLA
                let acc = ((instr >> 21) & 1) != 0;
                let s = ((instr >> 20) & 1) != 0;
                let rd = ((instr >> 16) & 0xF) as usize;
                let rn = ((instr >> 12) & 0xF) as usize;
                let rs = ((instr >> 8) & 0xF) as usize;
                let rm = (instr & 0xF) as usize;
                let mut res = cpu.r[rm].wrapping_mul(cpu.r[rs]);
                if acc {
                    res = res.wrapping_add(cpu.r[rn]);
                }
                cpu.r[rd] = res;
                if s {
                    cpu.set_nz(res);
                }
            } else if op_class == 0b000 && (instr & 0x0F80_00F0) == 0x0080_0090 {
                // UMULL / UMLAL / SMULL / SMLAL
                let signed = ((instr >> 22) & 1) != 0;
                let acc = ((instr >> 21) & 1) != 0;
                let s = ((instr >> 20) & 1) != 0;
                let rd_hi = ((instr >> 16) & 0xF) as usize;
                let rd_lo = ((instr >> 12) & 0xF) as usize;
                let rs = ((instr >> 8) & 0xF) as usize;
                let rm = (instr & 0xF) as usize;
                let mut prod: u64 = if signed {
                    ((cpu.r[rm] as i32 as i64) * (cpu.r[rs] as i32 as i64)) as u64
                } else {
                    (cpu.r[rm] as u64) * (cpu.r[rs] as u64)
                };
                if acc {
                    let prev = ((cpu.r[rd_hi] as u64) << 32) | (cpu.r[rd_lo] as u64);
                    prod = prod.wrapping_add(prev);
                }
                cpu.r[rd_lo] = prod as u32;
                cpu.r[rd_hi] = (prod >> 32) as u32;
                if s {
                    cpu.set_flag(crate::cpu::state::CPSR_N, (cpu.r[rd_hi] >> 31) != 0);
                    cpu.set_flag(crate::cpu::state::CPSR_Z, prod == 0);
                }
            } else if op_class == 0b000 && (instr & 0x0E00_0090) == 0x0000_0090 && ((instr >> 5) & 3) != 0 {
                // Extra load/store: LDRH / STRH / LDRSB / LDRSH / LDRD / STRD
                let p = ((instr >> 24) & 1) != 0;
                let u = ((instr >> 23) & 1) != 0;
                let i_bit = ((instr >> 22) & 1) != 0;
                let w = ((instr >> 21) & 1) != 0;
                let l = ((instr >> 20) & 1) != 0;
                let rn = ((instr >> 16) & 0xF) as usize;
                let rd = ((instr >> 12) & 0xF) as usize;
                let sh = (instr >> 5) & 3;
                let off = if i_bit {
                    ((instr >> 4) & 0xF0) | (instr & 0xF)
                } else {
                    cpu.r[(instr & 0xF) as usize]
                };
                let base = cpu.read_reg_pc_offset(rn);
                let indexed = if u { base.wrapping_add(off) } else { base.wrapping_sub(off) };
                let addr = if p { indexed } else { base };
                match (l, sh) {
                    (false, 1) => bus.write16(addr, cpu.r[rd] as u16),
                    (true, 1) => cpu.r[rd] = bus.read16(addr) as u32,
                    (true, 2) => cpu.r[rd] = bus.read8(addr) as i8 as i32 as u32,
                    (true, 3) => cpu.r[rd] = bus.read16(addr) as i16 as i32 as u32,
                    (false, 2) => {
                        // LDRD
                        cpu.r[rd] = bus.read32(addr);
                        cpu.r[(rd + 1) & 15] = bus.read32(addr.wrapping_add(4));
                    }
                    (false, 3) => {
                        // STRD
                        bus.write32(addr, cpu.r[rd]);
                        bus.write32(addr.wrapping_add(4), cpu.r[(rd + 1) & 15]);
                    }
                    _ => {}
                }
                if !p || w {
                    cpu.r[rn] = indexed;
                }
            } else if (instr & 0x0FB0_0FFF) == 0x0100_0000 {
                // MRS Rd, CPSR
                let rd = ((instr >> 12) & 0xF) as usize;
                cpu.r[rd] = cpu.cpsr;
            } else if (instr & 0x0DB0_F000) == 0x0120_F000 {
                // MSR CPSR_fields, Rm / imm
                let mask_bits = (instr >> 16) & 0xF;
                let val = if ((instr >> 25) & 1) != 0 {
                    let imm = instr & 0xFF;
                    let rot = ((instr >> 8) & 0xF) * 2;
                    imm.rotate_right(rot)
                } else {
                    cpu.r[(instr & 0xF) as usize]
                };
                let mut write_mask = 0u32;
                if (mask_bits & 8) != 0 {
                    write_mask |= 0xFF00_0000;
                }
                if (mask_bits & 4) != 0 {
                    write_mask |= 0x00FF_0000;
                }
                if (mask_bits & 2) != 0 {
                    write_mask |= 0x0000_FF00;
                }
                cpu.cpsr = (cpu.cpsr & !write_mask) | (val & write_mask);
            } else {
                // Standard Data Processing
                let op = (instr >> 21) & 0xF;
                let s = ((instr >> 20) & 1) != 0;
                let rn = ((instr >> 16) & 0xF) as usize;
                let rd = ((instr >> 12) & 0xF) as usize;
                let a = cpu.read_reg_pc_offset(rn);
                let (b, shift_c) = decode_dp_operand2(cpu, instr);

                let write_res = |cpu: &mut Arm11State, val: u32| {
                    if rd == 15 {
                        cpu.r[15] = val & !3;
                    } else {
                        cpu.r[rd] = val;
                    }
                };

                match op {
                    0x0 | 0x8 => {
                        let res = a & b;
                        if op == 0x0 {
                            write_res(cpu, res);
                        }
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, shift_c);
                        }
                    }
                    0x1 | 0x9 => {
                        let res = a ^ b;
                        if op == 0x1 {
                            write_res(cpu, res);
                        }
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, shift_c);
                        }
                    }
                    0x2 | 0xA => {
                        let diff = (a as u64).wrapping_sub(b as u64);
                        let res = diff as u32;
                        if op == 0x2 {
                            write_res(cpu, res);
                        }
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, a >= b);
                            cpu.set_flag(CPSR_V, (((a ^ b) & (a ^ res)) >> 31) != 0);
                        }
                    }
                    0x3 => {
                        let diff = (b as u64).wrapping_sub(a as u64);
                        let res = diff as u32;
                        write_res(cpu, res);
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, b >= a);
                            cpu.set_flag(CPSR_V, (((b ^ a) & (b ^ res)) >> 31) != 0);
                        }
                    }
                    0x4 | 0xB => {
                        let sum = (a as u64) + (b as u64);
                        let res = sum as u32;
                        if op == 0x4 {
                            write_res(cpu, res);
                        }
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, (sum >> 32) != 0);
                            cpu.set_flag(CPSR_V, (((a ^ res) & (b ^ res)) >> 31) != 0);
                        }
                    }
                    0x5 => {
                        let c_in = u64::from(cpu.flag(CPSR_C));
                        let sum = (a as u64) + (b as u64) + c_in;
                        let res = sum as u32;
                        write_res(cpu, res);
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, (sum >> 32) != 0);
                            cpu.set_flag(CPSR_V, (((a ^ res) & (b ^ res)) >> 31) != 0);
                        }
                    }
                    0x6 => {
                        let borrow = u64::from(!cpu.flag(CPSR_C));
                        let diff = (a as u64).wrapping_sub(b as u64).wrapping_sub(borrow);
                        let res = diff as u32;
                        write_res(cpu, res);
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, (a as u64) >= (b as u64) + borrow);
                            cpu.set_flag(CPSR_V, (((a ^ b) & (a ^ res)) >> 31) != 0);
                        }
                    }
                    0x7 => {
                        let borrow = u64::from(!cpu.flag(CPSR_C));
                        let diff = (b as u64).wrapping_sub(a as u64).wrapping_sub(borrow);
                        let res = diff as u32;
                        write_res(cpu, res);
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, (b as u64) >= (a as u64) + borrow);
                            cpu.set_flag(CPSR_V, (((b ^ a) & (b ^ res)) >> 31) != 0);
                        }
                    }
                    0xC => {
                        let res = a | b;
                        write_res(cpu, res);
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, shift_c);
                        }
                    }
                    0xD => {
                        write_res(cpu, b);
                        if s {
                            cpu.set_nz(b);
                            cpu.set_flag(CPSR_C, shift_c);
                        }
                    }
                    0xE => {
                        let res = a & !b;
                        write_res(cpu, res);
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, shift_c);
                        }
                    }
                    0xF => {
                        let res = !b;
                        write_res(cpu, res);
                        if s {
                            cpu.set_nz(res);
                            cpu.set_flag(CPSR_C, shift_c);
                        }
                    }
                    _ => {}
                }
            }
        }
        // Single Data Transfer (LDR / STR / LDRB / STRB) + ARMv6 Media Instructions
        0b010 | 0b011 => {
            if op_class == 0b011 && ((instr >> 4) & 1) != 0 {
                // ARMv6 Media / Packing / Reversal / Extend instructions
                exec_armv6_media(cpu, instr);
            } else {
                let reg_off = op_class == 0b011;
                let p = ((instr >> 24) & 1) != 0;
                let u = ((instr >> 23) & 1) != 0;
                let b = ((instr >> 22) & 1) != 0;
                let w = ((instr >> 21) & 1) != 0;
                let l = ((instr >> 20) & 1) != 0;
                let rn = ((instr >> 16) & 0xF) as usize;
                let rd = ((instr >> 12) & 0xF) as usize;
                let off = if reg_off {
                    let rm = (instr & 0xF) as usize;
                    let st = (instr >> 5) & 3;
                    let sa = (instr >> 7) & 0x1F;
                    barrel_shift(cpu.r[rm], st, sa, false, cpu.flag(CPSR_C)).0
                } else {
                    instr & 0xFFF
                };
                let base = cpu.read_reg_pc_offset(rn);
                let indexed = if u { base.wrapping_add(off) } else { base.wrapping_sub(off) };
                let addr = if p { indexed } else { base };
                match (l, b) {
                    (true, false) => {
                        let val = bus.read32(addr);
                        if rd == 15 {
                            cpu.write_pc_interwork(val);
                        } else {
                            cpu.r[rd] = val;
                        }
                    }
                    (true, true) => cpu.r[rd] = bus.read8(addr) as u32,
                    (false, false) => bus.write32(addr, cpu.read_reg_pc_offset(rd)),
                    (false, true) => bus.write8(addr, cpu.r[rd] as u8),
                }
                if (!p || w) && rn != rd {
                    cpu.r[rn] = indexed;
                }
            }
        }
        // Block Data Transfer (LDM / STM)
        0b100 => {
            let p = ((instr >> 24) & 1) != 0;
            let u = ((instr >> 23) & 1) != 0;
            let w = ((instr >> 21) & 1) != 0;
            let l = ((instr >> 20) & 1) != 0;
            let rn = ((instr >> 16) & 0xF) as usize;
            let reg_list = instr & 0xFFFF;
            let count = reg_list.count_ones();
            let base = cpu.r[rn];
            let mut addr = match (p, u) {
                (false, true) => base,
                (true, true) => base.wrapping_add(4),
                (false, false) => base.wrapping_sub(count * 4).wrapping_add(4),
                (true, false) => base.wrapping_sub(count * 4),
            };
            for i in 0..16 {
                if (reg_list & (1 << i)) != 0 {
                    if l {
                        let val = bus.read32(addr);
                        if i == 15 {
                            cpu.write_pc_interwork(val);
                        } else {
                            cpu.r[i] = val;
                        }
                    } else {
                        let val = if i == 15 { pc.wrapping_add(8) } else { cpu.r[i] };
                        bus.write32(addr, val);
                    }
                    addr = addr.wrapping_add(4);
                }
            }
            if w && (!l || (reg_list & (1 << rn)) == 0) {
                cpu.r[rn] = if u {
                    base.wrapping_add(count * 4)
                } else {
                    base.wrapping_sub(count * 4)
                };
            }
        }
        // Branch / Branch with Link (B / BL)
        0b101 => {
            let link = ((instr >> 24) & 1) != 0;
            let imm24 = ((instr as i32) << 8) >> 6;
            if link {
                cpu.r[14] = pc.wrapping_add(4);
            }
            cpu.r[15] = pc.wrapping_add(8).wrapping_add(imm24 as u32);
        }
        // Coprocessor Load/Store (VLDR / VSTR / VLDM / VSTM)
        0b110 => {
            let _ = exec_vfp(cpu, bus, instr);
        }
        // Coprocessor DP / Register Transfer (CP10/CP11 VFP, CP15) / SVC
        _ => {
            if ((instr >> 24) & 0xF) == 0xF {
                // SVC #imm24
                cpu.pending_svc = instr & 0xFF;
                cpu.has_pending_svc = 1;
            } else if !exec_vfp(cpu, bus, instr) {
                // CP15 MRC / MCR
                let cp = (instr >> 8) & 0xF;
                if cp == 15 && ((instr >> 4) & 1) != 0 {
                    let l = ((instr >> 20) & 1) != 0;
                    let crn = (instr >> 16) & 0xF;
                    let rd = ((instr >> 12) & 0xF) as usize;
                    let crm = instr & 0xF;
                    let op2 = (instr >> 5) & 7;
                    match (l, crn, crm, op2) {
                        // MRC p15, 0, Rd, c13, c0, 3 -> TPIDRURO (TLS base)
                        (true, 13, 0, 3) => cpu.r[rd] = cpu.tls_base,
                        // MRC/MCR p15, 0, Rd, c13, c0, 2 -> TPIDRURW
                        (true, 13, 0, 2) => cpu.r[rd] = cpu.tpidrurw,
                        (false, 13, 0, 2) => cpu.tpidrurw = cpu.r[rd],
                        _ => {}
                    }
                }
            }
        }
    }

    cpu.cycles += 1;
    1
}

fn exec_armv6_media(cpu: &mut Arm11State, instr: u32) {
    let op1 = (instr >> 20) & 0x1F;
    let rn = ((instr >> 16) & 0xF) as usize;
    let rd = ((instr >> 12) & 0xF) as usize;
    let op2 = (instr >> 5) & 7;
    let rm = (instr & 0xF) as usize;

    let rot = ((instr >> 10) & 3) * 8;
    let rm_rot = cpu.r[rm].rotate_right(rot);

    // Byte/halfword extend & extend-add: SXTB/SXTH/UXTB/UXTH/SXTAB/SXTAH/UXTAB/UXTAH
    if (op1 & 0b11000) == 0b01000 && op2 == 0b011 {
        let unsigned = (op1 & 4) != 0;
        let half = (op1 & 3) == 3;
        let ext = match (unsigned, half) {
            (false, false) => rm_rot as u8 as i8 as i32 as u32,
            (false, true) => rm_rot as u16 as i16 as i32 as u32,
            (true, false) => rm_rot as u8 as u32,
            (true, true) => rm_rot as u16 as u32,
        };
        cpu.r[rd] = if rn == 15 { ext } else { cpu.r[rn].wrapping_add(ext) };
        return;
    }

    // REV / REV16 / REVSH
    if op1 == 0b01011 && op2 == 0b001 {
        cpu.r[rd] = cpu.r[rm].swap_bytes();
        return;
    }
    if op1 == 0b01011 && op2 == 0b101 {
        let v = cpu.r[rm];
        cpu.r[rd] = ((v & 0x00FF_00FF) << 8) | ((v & 0xFF00_FF00) >> 8);
        return;
    }
    if op1 == 0b01111 && op2 == 0b101 {
        cpu.r[rd] = (cpu.r[rm] as u16).swap_bytes() as i16 as i32 as u32;
        return;
    }

    // PKHBT / PKHTB
    if op1 == 0b01000 && (op2 & 1) == 0 {
        let tb = (op2 & 2) != 0;
        let imm5 = (instr >> 7) & 0x1F;
        if tb {
            let sh = if imm5 == 0 { 32 } else { imm5 };
            let rhs = if sh >= 32 {
                ((cpu.r[rm] as i32) >> 31) as u32
            } else {
                ((cpu.r[rm] as i32) >> sh) as u32
            };
            cpu.r[rd] = (cpu.r[rn] & 0xFFFF_0000) | (rhs & 0xFFFF);
        } else {
            let lhs = cpu.r[rm] << imm5;
            cpu.r[rd] = (lhs & 0xFFFF_0000) | (cpu.r[rn] & 0xFFFF);
        }
        return;
    }

    // SEL
    if op1 == 0b01000 && op2 == 0b101 {
        let mut out = 0u32;
        for byte in 0..4 {
            let ge = (cpu.cpsr >> (16 + byte)) & 1;
            let shift = byte * 8;
            let src = if ge != 0 { cpu.r[rn] } else { cpu.r[rm] };
            out |= src & (0xFF << shift);
        }
        cpu.r[rd] = out;
        return;
    }

    // SSAT / USAT
    if (op1 & 0b11010) == 0b01010 && (op2 & 1) == 0 {
        let unsigned = (op1 & 4) != 0;
        let sat_imm = (instr >> 16) & 0x1F;
        let sh = (instr >> 7) & 0x1F;
        let asr = (instr & (1 << 6)) != 0;
        let val = if asr {
            let s = if sh == 0 { 31 } else { sh };
            (cpu.r[rm] as i32) >> s
        } else {
            (cpu.r[rm] as i32) << sh
        };
        if unsigned {
            let max_v = (1i64 << sat_imm) - 1;
            let clamped = (val as i64).clamp(0, max_v);
            if clamped != val as i64 {
                cpu.set_flag(CPSR_Q, true);
            }
            cpu.r[rd] = clamped as u32;
        } else {
            let bits = sat_imm + 1;
            let min_v = -(1i64 << (bits - 1));
            let max_v = (1i64 << (bits - 1)) - 1;
            let clamped = (val as i64).clamp(min_v, max_v);
            if clamped != val as i64 {
                cpu.set_flag(CPSR_Q, true);
            }
            cpu.r[rd] = clamped as u32;
        }
        return;
    }

    // USAD8 / USADA8
    if op1 == 0b11000 && op2 == 0b000 {
        let rs = ((instr >> 8) & 0xF) as usize;
        let mut sum = 0u32;
        for b in 0..4 {
            let x = ((cpu.r[rm] >> (b * 8)) & 0xFF) as i32;
            let y = ((cpu.r[rs] >> (b * 8)) & 0xFF) as i32;
            sum += (x - y).unsigned_abs();
        }
        cpu.r[rd] = if rn == 15 { sum } else { sum.wrapping_add(cpu.r[rn]) };
    }
}
