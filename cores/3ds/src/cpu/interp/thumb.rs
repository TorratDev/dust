//! Thumb-1 + ARMv6 Thumb instruction interpreter.

use crate::cpu::state::{cond_passed, Arm11State, MemoryBus, CPSR_C, CPSR_V};

#[inline]
fn add_with_flags(a: u32, b: u32) -> (u32, bool, bool) {
    let sum = (a as u64) + (b as u64);
    let res = sum as u32;
    let carry = (sum >> 32) != 0;
    let overflow = (((a ^ res) & (b ^ res)) >> 31) != 0;
    (res, carry, overflow)
}

#[inline]
fn sub_with_flags(a: u32, b: u32) -> (u32, bool, bool) {
    let diff = (a as u64).wrapping_sub(b as u64);
    let res = diff as u32;
    let carry = a >= b;
    let overflow = (((a ^ b) & (a ^ res)) >> 31) != 0;
    (res, carry, overflow)
}

/// Executes a single 16-bit Thumb instruction at `cpu.r[15]`.
pub fn step_thumb(cpu: &mut Arm11State, bus: &mut dyn MemoryBus) -> u32 {
    let pc = cpu.r[15];
    let instr = bus.fetch16(pc);
    cpu.r[15] = pc.wrapping_add(2);

    let top3 = (instr >> 13) & 7;
    match top3 {
        // 000: Shift by immediate / Add-Sub register & imm3
        0b000 => {
            let op = (instr >> 11) & 3;
            let rd = (instr & 7) as usize;
            let rs = ((instr >> 3) & 7) as usize;
            if op == 3 {
                // Add / subtract register or 3-bit immediate
                let opc = (instr >> 9) & 3;
                let rn_imm = ((instr >> 6) & 7) as u32;
                let lhs = cpu.r[rs];
                let rhs = if (opc & 2) != 0 { rn_imm } else { cpu.r[rn_imm as usize] };
                let (res, c, v) = if (opc & 1) == 0 {
                    add_with_flags(lhs, rhs)
                } else {
                    sub_with_flags(lhs, rhs)
                };
                cpu.r[rd] = res;
                cpu.set_nz(res);
                cpu.set_flag(CPSR_C, c);
                cpu.set_flag(CPSR_V, v);
            } else {
                let imm5 = ((instr >> 6) & 0x1F) as u32;
                let val = cpu.r[rs];
                let (res, c) = match op {
                    0 => {
                        if imm5 == 0 {
                            (val, cpu.flag(CPSR_C))
                        } else {
                            (val << imm5, ((val >> (32 - imm5)) & 1) != 0)
                        }
                    }
                    1 => {
                        let sh = if imm5 == 0 { 32 } else { imm5 };
                        if sh == 32 {
                            (0, (val >> 31) != 0)
                        } else {
                            (val >> sh, ((val >> (sh - 1)) & 1) != 0)
                        }
                    }
                    _ => {
                        let sh = if imm5 == 0 { 32 } else { imm5 };
                        if sh == 32 {
                            let s = ((val as i32) >> 31) as u32;
                            (s, (val >> 31) != 0)
                        } else {
                            (((val as i32) >> sh) as u32, ((val >> (sh - 1)) & 1) != 0)
                        }
                    }
                };
                cpu.r[rd] = res;
                cpu.set_nz(res);
                cpu.set_flag(CPSR_C, c);
            }
        }
        // 001: MOV / CMP / ADD / SUB immediate8
        0b001 => {
            let op = (instr >> 11) & 3;
            let rd = ((instr >> 8) & 7) as usize;
            let imm8 = (instr & 0xFF) as u32;
            match op {
                0 => {
                    cpu.r[rd] = imm8;
                    cpu.set_nz(imm8);
                }
                1 => {
                    let (res, c, v) = sub_with_flags(cpu.r[rd], imm8);
                    cpu.set_nz(res);
                    cpu.set_flag(CPSR_C, c);
                    cpu.set_flag(CPSR_V, v);
                }
                2 => {
                    let (res, c, v) = add_with_flags(cpu.r[rd], imm8);
                    cpu.r[rd] = res;
                    cpu.set_nz(res);
                    cpu.set_flag(CPSR_C, c);
                    cpu.set_flag(CPSR_V, v);
                }
                _ => {
                    let (res, c, v) = sub_with_flags(cpu.r[rd], imm8);
                    cpu.r[rd] = res;
                    cpu.set_nz(res);
                    cpu.set_flag(CPSR_C, c);
                    cpu.set_flag(CPSR_V, v);
                }
            }
        }
        // 010: ALU / Hi-reg / PC-rel LDR / Reg-offset Load/Store
        0b010 => {
            if (instr & 0xFC00) == 0x4000 {
                // ALU operations
                let op = (instr >> 6) & 0xF;
                let rs = ((instr >> 3) & 7) as usize;
                let rd = (instr & 7) as usize;
                let a = cpu.r[rd];
                let b = cpu.r[rs];
                match op {
                    0x0 => {
                        let r = a & b;
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                    }
                    0x1 => {
                        let r = a ^ b;
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                    }
                    0x2 => {
                        let sh = b & 0xFF;
                        let (r, c) = if sh == 0 {
                            (a, cpu.flag(CPSR_C))
                        } else if sh < 32 {
                            (a << sh, ((a >> (32 - sh)) & 1) != 0)
                        } else if sh == 32 {
                            (0, (a & 1) != 0)
                        } else {
                            (0, false)
                        };
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                        cpu.set_flag(CPSR_C, c);
                    }
                    0x3 => {
                        let sh = b & 0xFF;
                        let (r, c) = if sh == 0 {
                            (a, cpu.flag(CPSR_C))
                        } else if sh < 32 {
                            (a >> sh, ((a >> (sh - 1)) & 1) != 0)
                        } else if sh == 32 {
                            (0, (a >> 31) != 0)
                        } else {
                            (0, false)
                        };
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                        cpu.set_flag(CPSR_C, c);
                    }
                    0x4 => {
                        let sh = b & 0xFF;
                        let (r, c) = if sh == 0 {
                            (a, cpu.flag(CPSR_C))
                        } else if sh < 32 {
                            (((a as i32) >> sh) as u32, ((a >> (sh - 1)) & 1) != 0)
                        } else {
                            (((a as i32) >> 31) as u32, (a >> 31) != 0)
                        };
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                        cpu.set_flag(CPSR_C, c);
                    }
                    0x5 => {
                        let c_in = u64::from(cpu.flag(CPSR_C));
                        let sum = (a as u64) + (b as u64) + c_in;
                        let r = sum as u32;
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                        cpu.set_flag(CPSR_C, (sum >> 32) != 0);
                        cpu.set_flag(CPSR_V, (((a ^ r) & (b ^ r)) >> 31) != 0);
                    }
                    0x6 => {
                        let borrow = u64::from(!cpu.flag(CPSR_C));
                        let diff = (a as u64).wrapping_sub(b as u64).wrapping_sub(borrow);
                        let r = diff as u32;
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                        cpu.set_flag(CPSR_C, (a as u64) >= (b as u64) + borrow);
                        cpu.set_flag(CPSR_V, (((a ^ b) & (a ^ r)) >> 31) != 0);
                    }
                    0x7 => {
                        let sh = b & 0xFF;
                        let r = a.rotate_right(sh & 31);
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                        if sh != 0 {
                            cpu.set_flag(CPSR_C, (r >> 31) != 0);
                        }
                    }
                    0x8 => cpu.set_nz(a & b), // TST
                    0x9 => {
                        let (r, c, v) = sub_with_flags(0, b);
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                        cpu.set_flag(CPSR_C, c);
                        cpu.set_flag(CPSR_V, v);
                    }
                    0xA => {
                        let (r, c, v) = sub_with_flags(a, b);
                        cpu.set_nz(r);
                        cpu.set_flag(CPSR_C, c);
                        cpu.set_flag(CPSR_V, v);
                    }
                    0xB => {
                        let (r, c, v) = add_with_flags(a, b);
                        cpu.set_nz(r);
                        cpu.set_flag(CPSR_C, c);
                        cpu.set_flag(CPSR_V, v);
                    }
                    0xC => {
                        let r = a | b;
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                    }
                    0xD => {
                        let r = a.wrapping_mul(b);
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                    }
                    0xE => {
                        let r = a & !b;
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                    }
                    _ => {
                        let r = !b;
                        cpu.r[rd] = r;
                        cpu.set_nz(r);
                    }
                }
            } else if (instr & 0xFC00) == 0x4400 {
                // Hi-register operations / BX / BLX
                let op = (instr >> 8) & 3;
                let h1 = ((instr >> 7) & 1) << 3;
                let h2 = ((instr >> 6) & 1) << 3;
                let rs = (((instr >> 3) & 7) | h2) as usize;
                let rd = ((instr & 7) | h1) as usize;
                let rhs = if rs == 15 { pc.wrapping_add(4) } else { cpu.r[rs] };
                match op {
                    0 => {
                        let lhs = if rd == 15 { pc.wrapping_add(4) } else { cpu.r[rd] };
                        let val = lhs.wrapping_add(rhs);
                        if rd == 15 {
                            cpu.r[15] = val & !1;
                        } else {
                            cpu.r[rd] = val;
                        }
                    }
                    1 => {
                        let lhs = if rd == 15 { pc.wrapping_add(4) } else { cpu.r[rd] };
                        let (r, c, v) = sub_with_flags(lhs, rhs);
                        cpu.set_nz(r);
                        cpu.set_flag(CPSR_C, c);
                        cpu.set_flag(CPSR_V, v);
                    }
                    2 => {
                        if rd == 15 {
                            cpu.r[15] = rhs & !1;
                        } else {
                            cpu.r[rd] = rhs;
                        }
                    }
                    _ => {
                        if h1 != 0 {
                            // BLX Rm
                            cpu.r[14] = pc.wrapping_add(2) | 1;
                        }
                        cpu.write_pc_interwork(rhs);
                    }
                }
            } else if (instr & 0xF800) == 0x4800 {
                // PC-relative LDR Rd, [PC, #imm8*4]
                let rd = ((instr >> 8) & 7) as usize;
                let imm = (instr & 0xFF) as u32 * 4;
                let base = (pc.wrapping_add(4)) & !3;
                cpu.r[rd] = bus.read32(base.wrapping_add(imm));
            } else {
                // Load/store with register offset
                let op = (instr >> 9) & 7;
                let rm = ((instr >> 6) & 7) as usize;
                let rn = ((instr >> 3) & 7) as usize;
                let rd = (instr & 7) as usize;
                let addr = cpu.r[rn].wrapping_add(cpu.r[rm]);
                match op {
                    0 => bus.write32(addr, cpu.r[rd]),
                    1 => bus.write16(addr, cpu.r[rd] as u16),
                    2 => bus.write8(addr, cpu.r[rd] as u8),
                    3 => cpu.r[rd] = bus.read8(addr) as i8 as i32 as u32,
                    4 => cpu.r[rd] = bus.read32(addr),
                    5 => cpu.r[rd] = bus.read16(addr) as u32,
                    6 => cpu.r[rd] = bus.read8(addr) as u32,
                    _ => cpu.r[rd] = bus.read16(addr) as i16 as i32 as u32,
                }
            }
        }
        // 011: Load/store word/byte with immediate offset
        0b011 => {
            let b = ((instr >> 12) & 1) != 0;
            let l = ((instr >> 11) & 1) != 0;
            let imm5 = ((instr >> 6) & 0x1F) as u32;
            let rn = ((instr >> 3) & 7) as usize;
            let rd = (instr & 7) as usize;
            let addr = cpu.r[rn].wrapping_add(if b { imm5 } else { imm5 << 2 });
            match (b, l) {
                (false, false) => bus.write32(addr, cpu.r[rd]),
                (false, true) => cpu.r[rd] = bus.read32(addr),
                (true, false) => bus.write8(addr, cpu.r[rd] as u8),
                (true, true) => cpu.r[rd] = bus.read8(addr) as u32,
            }
        }
        // 100: Load/store halfword imm5 or SP-relative load/store
        0b100 => {
            if (instr & 0xF000) == 0x8000 {
                let l = ((instr >> 11) & 1) != 0;
                let imm5 = ((instr >> 6) & 0x1F) as u32;
                let rn = ((instr >> 3) & 7) as usize;
                let rd = (instr & 7) as usize;
                let addr = cpu.r[rn].wrapping_add(imm5 << 1);
                if l {
                    cpu.r[rd] = bus.read16(addr) as u32;
                } else {
                    bus.write16(addr, cpu.r[rd] as u16);
                }
            } else {
                let l = ((instr >> 11) & 1) != 0;
                let rd = ((instr >> 8) & 7) as usize;
                let imm8 = (instr & 0xFF) as u32 * 4;
                let addr = cpu.r[13].wrapping_add(imm8);
                if l {
                    cpu.r[rd] = bus.read32(addr);
                } else {
                    bus.write32(addr, cpu.r[rd]);
                }
            }
        }
        // 101: ADD PC/SP, misc (ADD/SUB SP, SXTH/UXTH/REV, PUSH/POP, BKPT)
        0b101 => {
            if (instr & 0xF000) == 0xA000 {
                let sp = ((instr >> 11) & 1) != 0;
                let rd = ((instr >> 8) & 7) as usize;
                let imm8 = (instr & 0xFF) as u32 * 4;
                let base = if sp { cpu.r[13] } else { pc.wrapping_add(4) & !3 };
                cpu.r[rd] = base.wrapping_add(imm8);
            } else if (instr & 0xFF00) == 0xB000 {
                let sub = ((instr >> 7) & 1) != 0;
                let imm = (instr & 0x7F) as u32 * 4;
                cpu.r[13] = if sub {
                    cpu.r[13].wrapping_sub(imm)
                } else {
                    cpu.r[13].wrapping_add(imm)
                };
            } else if (instr & 0xFF00) == 0xB200 {
                // ARMv6 SXTH / SXTB / UXTH / UXTB
                let op = (instr >> 6) & 3;
                let rm = ((instr >> 3) & 7) as usize;
                let rd = (instr & 7) as usize;
                let v = cpu.r[rm];
                cpu.r[rd] = match op {
                    0 => v as u16 as i16 as i32 as u32,
                    1 => v as u8 as i8 as i32 as u32,
                    2 => v as u16 as u32,
                    _ => v as u8 as u32,
                };
            } else if (instr & 0xFF00) == 0xBA00 {
                // ARMv6 REV / REV16 / REVSH
                let op = (instr >> 6) & 3;
                let rm = ((instr >> 3) & 7) as usize;
                let rd = (instr & 7) as usize;
                let v = cpu.r[rm];
                cpu.r[rd] = match op {
                    0 => v.swap_bytes(),
                    1 => ((v & 0x00FF_00FF) << 8) | ((v & 0xFF00_FF00) >> 8),
                    _ => (v as u16).swap_bytes() as i16 as i32 as u32,
                };
            } else if (instr & 0xF600) == 0xB400 {
                // PUSH / POP
                let is_pop = ((instr >> 11) & 1) != 0;
                let r_bit = ((instr >> 8) & 1) != 0;
                let reg_list = instr & 0xFF;
                if is_pop {
                    let mut addr = cpu.r[13];
                    for i in 0..8 {
                        if (reg_list & (1 << i)) != 0 {
                            cpu.r[i] = bus.read32(addr);
                            addr = addr.wrapping_add(4);
                        }
                    }
                    if r_bit {
                        let target = bus.read32(addr);
                        addr = addr.wrapping_add(4);
                        cpu.write_pc_interwork(target);
                    }
                    cpu.r[13] = addr;
                } else {
                    let count = reg_list.count_ones() + u32::from(r_bit);
                    let mut addr = cpu.r[13].wrapping_sub(count * 4);
                    cpu.r[13] = addr;
                    for i in 0..8 {
                        if (reg_list & (1 << i)) != 0 {
                            bus.write32(addr, cpu.r[i]);
                            addr = addr.wrapping_add(4);
                        }
                    }
                    if r_bit {
                        bus.write32(addr, cpu.r[14]);
                    }
                }
            }
        }
        // 110: LDMIA / STMIA / Conditional branch / SVC
        0b110 => {
            if (instr & 0xF000) == 0xC000 {
                let l = ((instr >> 11) & 1) != 0;
                let rn = ((instr >> 8) & 7) as usize;
                let reg_list = instr & 0xFF;
                let mut addr = cpu.r[rn];
                for i in 0..8 {
                    if (reg_list & (1 << i)) != 0 {
                        if l {
                            cpu.r[i] = bus.read32(addr);
                        } else {
                            bus.write32(addr, cpu.r[i]);
                        }
                        addr = addr.wrapping_add(4);
                    }
                }
                if !l || (reg_list & (1 << rn)) == 0 {
                    cpu.r[rn] = addr;
                }
            } else if (instr & 0xFF00) == 0xDF00 {
                cpu.pending_svc = (instr & 0xFF) as u32;
                cpu.has_pending_svc = 1;
            } else {
                let cond = ((instr >> 8) & 0xF) as u32;
                if cond_passed(cpu.cpsr, cond) {
                    let off = ((instr & 0xFF) as i8 as i32) * 2;
                    cpu.r[15] = pc.wrapping_add(4).wrapping_add(off as u32);
                }
            }
        }
        // 111: Unconditional branch / BL / BLX
        _ => {
            let op = (instr >> 11) & 3;
            match op {
                0 => {
                    let imm11 = ((instr as i32) << 21) >> 20;
                    cpu.r[15] = pc.wrapping_add(4).wrapping_add(imm11 as u32);
                }
                2 => {
                    let off = (((instr & 0x7FF) as i32) << 21) >> 9;
                    cpu.r[14] = pc.wrapping_add(4).wrapping_add(off as u32);
                }
                3 => {
                    let target = cpu.r[14].wrapping_add(((instr & 0x7FF) as u32) << 1);
                    cpu.r[14] = pc.wrapping_add(2) | 1;
                    cpu.r[15] = target;
                }
                1 => {
                    // BLX suffix
                    let target = (cpu.r[14].wrapping_add(((instr & 0x7FF) as u32) << 1)) & !3;
                    cpu.r[14] = pc.wrapping_add(2) | 1;
                    cpu.set_thumb(false);
                    cpu.r[15] = target;
                }
                _ => {}
            }
        }
    }

    cpu.cycles += 1;
    1
}
