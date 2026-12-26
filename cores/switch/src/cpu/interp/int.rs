//! AArch64 integer, branch, load/store, exclusive atomic, and system instruction interpreter.

use crate::cpu::interp::neon::try_exec_neon;
use crate::cpu::state::{Arm64State, MemoryBus64, StepOutcome};

#[inline]
fn sign_extend(val: u64, bits: u32) -> u64 {
    let shift = 64 - bits;
    ((val << shift) as i64 >> shift) as u64
}

#[inline]
fn mask_for_sf(sf: u32) -> u64 {
    if sf != 0 {
        u64::MAX
    } else {
        u32::MAX as u64
    }
}

#[inline]
fn add_with_flags(a: u64, b: u64, carry_in: bool, sf: u32) -> (u64, bool, bool, bool, bool) {
    if sf != 0 {
        let c_in = carry_in as u128;
        let wide = (a as u128) + (b as u128) + c_in;
        let res = wide as u64;
        let n = (res >> 63) != 0;
        let z = res == 0;
        let c = (wide >> 64) != 0;
        let v = (((a ^ res) & (b ^ res)) >> 63) != 0;
        (res, n, z, c, v)
    } else {
        let a32 = a as u32;
        let b32 = b as u32;
        let c_in = carry_in as u64;
        let wide = (a32 as u64) + (b32 as u64) + c_in;
        let res = wide as u32;
        let n = (res >> 31) != 0;
        let z = res == 0;
        let c = (wide >> 32) != 0;
        let v = (((a32 ^ res) & (b32 ^ res)) >> 31) != 0;
        (res as u64, n, z, c, v)
    }
}

#[inline]
fn shift_val(val: u64, shift_type: u32, amount: u32, sf: u32) -> u64 {
    let width = if sf != 0 { 64 } else { 32 };
    let v = val & mask_for_sf(sf);
    let amt = amount & (width - 1);
    if amt == 0 {
        return v;
    }
    let res = match shift_type & 3 {
        0 => v << amt,                                              // LSL
        1 => v >> amt,                                              // LSR
        2 => ((sign_extend(v, width) as i64) >> amt) as u64,        // ASR
        3 => ((v << (width - amt)) | (v >> amt)) & mask_for_sf(sf), // ROR
        _ => v,
    };
    res & mask_for_sf(sf)
}

fn decode_bitmask(n: u32, imms: u32, immr: u32, sf: u32) -> u64 {
    let len = if n != 0 {
        6
    } else {
        let not_imms = (!imms) & 0x3F;
        if not_imms == 0 {
            return 0;
        }
        31 - not_imms.leading_zeros()
    };
    if len < 1 {
        return 0;
    }
    let esize = 1u32 << len;
    let levels = esize - 1;
    let s = imms & levels;
    let r = immr & levels;
    let welem = if s + 1 >= 64 {
        u64::MAX
    } else {
        (1u64 << (s + 1)) - 1
    };
    let ror_welem = if r == 0 {
        welem
    } else if esize >= 64 {
        welem.rotate_right(r)
    } else {
        let mask = (1u64 << esize) - 1;
        ((welem >> r) | (welem << (esize - r))) & mask
    };
    let mut out = 0u64;
    let mut pos = 0u32;
    let total = if sf != 0 { 64 } else { 32 };
    while pos < total {
        out |= ror_welem << pos;
        pos += esize;
    }
    out & mask_for_sf(sf)
}

pub fn step_instruction<M: MemoryBus64>(cpu: &mut Arm64State, mem: &mut M) -> StepOutcome {
    if cpu.halted {
        return StepOutcome::Halted;
    }

    let insn = mem.fetch32(cpu.pc);
    cpu.cycles = cpu.cycles.wrapping_add(1);

    // 1. System / Exception / Hints / Barriers
    if insn == 0xD503_201F || (insn & 0xFFFF_FC1F) == 0xD503_201F {
        // NOP / HINT
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }
    if (insn & 0xFFFF_F00F) == 0xD503_300F {
        // CLREX / DSB / DMB / ISB
        if ((insn >> 4) & 0xF) == 0x5 {
            cpu.exclusive_addr = None;
        }
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }
    if (insn & 0xFFE0_001F) == 0xD400_0001 {
        // SVC #imm16
        let imm = ((insn >> 5) & 0xFFFF) as u16;
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Svc(imm);
    }
    if (insn & 0xFFE0_001F) == 0xD420_0000 || (insn & 0xFFE0_001F) == 0xD440_0000 {
        // BRK / HLT
        cpu.halted = true;
        return StepOutcome::Halted;
    }
    if (insn & 0xFFF0_0000) == 0xD530_0000 {
        // MRS Xt, sysreg
        let rt = insn & 0x1F;
        let sysreg = (insn >> 5) & 0x7FFF;
        let val = match sysreg {
            0x5E82 => cpu.tpidr_el0,    // TPIDR_EL0
            0x5E83 => cpu.tpidrro_el0,  // TPIDRRO_EL0
            0x5F01 => cpu.cycles,       // CNTVCT_EL0
            0x5F00 => 19_200_000,       // CNTFRQ_EL0 (19.2 MHz)
            _ => 0,
        };
        cpu.set_x(rt, val);
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }
    if (insn & 0xFFF0_0000) == 0xD510_0000 {
        // MSR sysreg, Xt
        let rt = insn & 0x1F;
        let sysreg = (insn >> 5) & 0x7FFF;
        if sysreg == 0x5E82 {
            cpu.tpidr_el0 = cpu.get_x(rt);
        }
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // 2. Unconditional / Conditional Branches & Register Branches
    if (insn & 0x7C00_0000) == 0x1400_0000 {
        // B / BL imm26
        let is_link = (insn >> 31) != 0;
        let imm26 = sign_extend((insn & 0x03FF_FFFF) as u64, 26) << 2;
        if is_link {
            cpu.set_x(30, cpu.pc.wrapping_add(4));
        }
        cpu.pc = cpu.pc.wrapping_add(imm26);
        return StepOutcome::Continue;
    }
    if (insn & 0xFF00_0010) == 0x5400_0000 {
        // B.cond imm19
        let cond = insn & 0xF;
        let imm19 = sign_extend(((insn >> 5) & 0x7FFFF) as u64, 19) << 2;
        if cpu.eval_cond(cond) {
            cpu.pc = cpu.pc.wrapping_add(imm19);
        } else {
            cpu.pc = cpu.pc.wrapping_add(4);
        }
        return StepOutcome::Continue;
    }
    if (insn & 0x7E00_0000) == 0x3400_0000 {
        // CBZ / CBNZ
        let sf = (insn >> 31) & 1;
        let is_nz = ((insn >> 24) & 1) != 0;
        let rt = insn & 0x1F;
        let imm19 = sign_extend(((insn >> 5) & 0x7FFFF) as u64, 19) << 2;
        let val = cpu.get_x(rt) & mask_for_sf(sf);
        let taken = if is_nz { val != 0 } else { val == 0 };
        cpu.pc = cpu.pc.wrapping_add(if taken { imm19 } else { 4 });
        return StepOutcome::Continue;
    }
    if (insn & 0x7E00_0000) == 0x3600_0000 {
        // TBZ / TBNZ
        let bit = ((insn >> 31) << 5) | ((insn >> 19) & 0x1F);
        let is_nz = ((insn >> 24) & 1) != 0;
        let rt = insn & 0x1F;
        let imm14 = sign_extend(((insn >> 5) & 0x3FFF) as u64, 14) << 2;
        let bit_set = ((cpu.get_x(rt) >> bit) & 1) != 0;
        cpu.pc = cpu.pc.wrapping_add(if bit_set == is_nz { imm14 } else { 4 });
        return StepOutcome::Continue;
    }
    if (insn & 0xFE1F_FC1F) == 0xD61F_0000 {
        // BR / BLR / RET
        let op = (insn >> 21) & 3;
        let rn = (insn >> 5) & 0x1F;
        let target = cpu.get_x(rn);
        if op == 1 {
            cpu.set_x(30, cpu.pc.wrapping_add(4));
        }
        cpu.pc = target;
        return StepOutcome::Continue;
    }

    // 3. PC-relative ADR / ADRP
    if (insn & 0x1F00_0000) == 0x1000_0000 {
        let is_adrp = (insn >> 31) != 0;
        let rd = insn & 0x1F;
        let immlo = ((insn >> 29) & 0x3) as u64;
        let immhi = ((insn >> 5) & 0x7FFFF) as u64;
        let imm = sign_extend((immhi << 2) | immlo, 21);
        let res = if is_adrp {
            (cpu.pc & !0xFFF).wrapping_add(imm << 12)
        } else {
            cpu.pc.wrapping_add(imm)
        };
        cpu.set_x(rd, res);
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // 4. Move wide immediate (MOVN / MOVZ / MOVK)
    if (insn & 0x1F80_0000) == 0x1280_0000 {
        let sf = (insn >> 31) & 1;
        let opc = (insn >> 29) & 3;
        let hw = ((insn >> 21) & 3) * 16;
        let imm16 = ((insn >> 5) & 0xFFFF) as u64;
        let rd = insn & 0x1F;
        let res = match opc {
            0 => (!(imm16 << hw)) & mask_for_sf(sf), // MOVN
            2 => (imm16 << hw) & mask_for_sf(sf),    // MOVZ
            3 => {
                let prev = cpu.get_x(rd);
                let mask = !(0xFFFFu64 << hw);
                ((prev & mask) | (imm16 << hw)) & mask_for_sf(sf)
            }
            _ => 0,
        };
        cpu.set_x(rd, res);
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // 5. Add/Subtract immediate (100010...)
    if (insn & 0x1F00_0000) == 0x1100_0000 {
        let sf = (insn >> 31) & 1;
        let is_sub = ((insn >> 30) & 1) != 0;
        let set_flags = ((insn >> 29) & 1) != 0;
        let sh = (insn >> 22) & 1;
        let imm12 = ((insn >> 10) & 0xFFF) as u64;
        let imm = if sh != 0 { imm12 << 12 } else { imm12 };
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let a = cpu.get_x_or_sp(rn) & mask_for_sf(sf);
        let b = if is_sub { !imm } else { imm };
        let (res, n, z, c, v) = add_with_flags(a, b, is_sub, sf);
        if set_flags {
            cpu.set_nzcv(n, z, c, v);
            cpu.set_x(rd, res);
        } else {
            cpu.set_x_or_sp(rd, res);
        }
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // 6. Logical immediate (100100...)
    if (insn & 0x1F80_0000) == 0x1200_0000 {
        let sf = (insn >> 31) & 1;
        let opc = (insn >> 29) & 3;
        let n = (insn >> 22) & 1;
        let immr = (insn >> 16) & 0x3F;
        let imms = (insn >> 10) & 0x3F;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let imm = decode_bitmask(n, imms, immr, sf);
        let src = cpu.get_x(rn) & mask_for_sf(sf);
        let res = match opc {
            0 => src & imm, // AND
            1 => src | imm, // ORR
            2 => src ^ imm, // EOR
            3 => {
                let r = src & imm;
                let neg = if sf != 0 { (r >> 63) != 0 } else { (r >> 31) != 0 };
                cpu.set_nzcv(neg, r == 0, false, false);
                r // ANDS
            }
            _ => 0,
        };
        if opc == 3 {
            cpu.set_x(rd, res);
        } else {
            cpu.set_x_or_sp(rd, res);
        }
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // 7. Bitfield (SBFM / BFM / UBFM)
    if (insn & 0x1F80_0000) == 0x1300_0000 {
        let sf = (insn >> 31) & 1;
        let opc = (insn >> 29) & 3;
        let immr = (insn >> 16) & 0x3F;
        let imms = (insn >> 10) & 0x3F;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let width = if sf != 0 { 64 } else { 32 };
        let src = cpu.get_x(rn) & mask_for_sf(sf);
        let res = match opc {
            0 => {
                // SBFM
                if imms >= immr {
                    let len = (imms - immr) + 1;
                    sign_extend((src >> immr) & ((1u64.checked_shl(len).unwrap_or(0)).wrapping_sub(1)), len)
                        & mask_for_sf(sf)
                } else {
                    let len = imms + 1;
                    let mask = 1u64.checked_shl(len).unwrap_or(0).wrapping_sub(1);
                    sign_extend(src & mask, len).wrapping_shl(width - immr) & mask_for_sf(sf)
                }
            }
            2 => {
                // UBFM
                if imms >= immr {
                    let len = (imms - immr) + 1;
                    let mask = if len >= 64 { u64::MAX } else { (1u64 << len) - 1 };
                    (src >> immr) & mask
                } else {
                    let len = imms + 1;
                    let mask = if len >= 64 { u64::MAX } else { (1u64 << len) - 1 };
                    ((src & mask) << (width - immr)) & mask_for_sf(sf)
                }
            }
            1 => {
                // BFM
                let dst = cpu.get_x(rd) & mask_for_sf(sf);
                if imms >= immr {
                    let len = (imms - immr) + 1;
                    let mask = if len >= 64 { u64::MAX } else { (1u64 << len) - 1 };
                    (dst & !mask) | ((src >> immr) & mask)
                } else {
                    let len = imms + 1;
                    let mask = if len >= 64 { u64::MAX } else { (1u64 << len) - 1 };
                    let sh = width - immr;
                    (dst & !(mask << sh)) | ((src & mask) << sh)
                }
            }
            _ => 0,
        };
        cpu.set_x(rd, res & mask_for_sf(sf));
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // 8. Data Processing (Register): Add/Sub shifted/extended, Logical shifted, CSEL, Multiply, Div
    if (insn & 0x1F20_0000) == 0x0B00_0000 {
        // Add/Sub shifted register
        let sf = (insn >> 31) & 1;
        let is_sub = ((insn >> 30) & 1) != 0;
        let set_flags = ((insn >> 29) & 1) != 0;
        let shift = (insn >> 22) & 3;
        let rm = (insn >> 16) & 0x1F;
        let imm6 = (insn >> 10) & 0x3F;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let a = cpu.get_x(rn) & mask_for_sf(sf);
        let op2 = shift_val(cpu.get_x(rm), shift, imm6, sf);
        let b = if is_sub { !op2 } else { op2 };
        let (res, n, z, c, v) = add_with_flags(a, b, is_sub, sf);
        if set_flags {
            cpu.set_nzcv(n, z, c, v);
        }
        cpu.set_x(rd, res);
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }
    if (insn & 0x1F00_0000) == 0x0A00_0000 {
        // Logical shifted register
        let sf = (insn >> 31) & 1;
        let opc = (insn >> 29) & 3;
        let shift = (insn >> 22) & 3;
        let invert = ((insn >> 21) & 1) != 0;
        let rm = (insn >> 16) & 0x1F;
        let imm6 = (insn >> 10) & 0x3F;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let a = cpu.get_x(rn) & mask_for_sf(sf);
        let mut b = shift_val(cpu.get_x(rm), shift, imm6, sf);
        if invert {
            b = (!b) & mask_for_sf(sf);
        }
        let res = match opc {
            0 => a & b,
            1 => a | b,
            2 => a ^ b,
            3 => {
                let r = a & b;
                let neg = if sf != 0 { (r >> 63) != 0 } else { (r >> 31) != 0 };
                cpu.set_nzcv(neg, r == 0, false, false);
                r
            }
            _ => 0,
        };
        cpu.set_x(rd, res);
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }
    if (insn & 0x1FE0_0800) == 0x1A80_0000 {
        // CSEL / CSINC / CSINV / CSNEG
        let sf = (insn >> 31) & 1;
        let op = (insn >> 30) & 1;
        let o2 = (insn >> 10) & 1;
        let cond = (insn >> 12) & 0xF;
        let rm = (insn >> 16) & 0x1F;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let res = if cpu.eval_cond(cond) {
            cpu.get_x(rn)
        } else {
            let v = cpu.get_x(rm);
            match (op, o2) {
                (0, 0) => v,
                (0, 1) => v.wrapping_add(1),
                (1, 0) => !v,
                (1, 1) => (!v).wrapping_add(1),
                _ => v,
            }
        } & mask_for_sf(sf);
        cpu.set_x(rd, res);
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }
    if (insn & 0x7FE0_0000) == 0x1B00_0000 {
        // MADD / MSUB (including MUL when Ra == 31)
        let sf = (insn >> 31) & 1;
        let sub = ((insn >> 15) & 1) != 0;
        let rm = (insn >> 16) & 0x1F;
        let ra = (insn >> 10) & 0x1F;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let prod = cpu.get_x(rn).wrapping_mul(cpu.get_x(rm));
        let a = cpu.get_x(ra);
        let res = if sub {
            a.wrapping_sub(prod)
        } else {
            a.wrapping_add(prod)
        } & mask_for_sf(sf);
        cpu.set_x(rd, res);
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }
    if (insn & 0x7FE0_FC00) == 0x1AC0_0800 {
        // UDIV / SDIV
        let sf = (insn >> 31) & 1;
        let signed = ((insn >> 10) & 1) != 0;
        let rm = (insn >> 16) & 0x1F;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let a = cpu.get_x(rn) & mask_for_sf(sf);
        let b = cpu.get_x(rm) & mask_for_sf(sf);
        let res = if b == 0 {
            0
        } else if signed {
            if sf != 0 {
                (a as i64).wrapping_div(b as i64) as u64
            } else {
                ((a as i32).wrapping_div(b as i32) as u32) as u64
            }
        } else {
            a / b
        };
        cpu.set_x(rd, res & mask_for_sf(sf));
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }
    if (insn & 0x7FE0_FC00) == 0x1AC0_2000 {
        // LSLV / LSRV / ASRV / RORV
        let sf = (insn >> 31) & 1;
        let op2 = (insn >> 10) & 3;
        let rm = (insn >> 16) & 0x1F;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let amt = cpu.get_x(rm) as u32;
        let res = shift_val(cpu.get_x(rn), op2, amt, sf);
        cpu.set_x(rd, res);
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // 9. Try NEON / Scalar FP
    if let Some(out) = try_exec_neon(cpu, mem, insn) {
        return out;
    }

    // 10. Load/Store Pair (STP / LDP): bits 29:25 == 10100/10101
    if (insn & 0x3A00_0000) == 0x2800_0000 {
        let opc = (insn >> 30) & 3;
        let l = ((insn >> 22) & 1) != 0;
        let idx_mode = (insn >> 23) & 3; // 1=post, 2=signed offset, 3=pre
        let imm7 = sign_extend(((insn >> 15) & 0x7F) as u64, 7);
        let rt2 = (insn >> 10) & 0x1F;
        let rn = (insn >> 5) & 0x1F;
        let rt = insn & 0x1F;
        let is_simd = ((insn >> 26) & 1) != 0;
        let scale = if is_simd {
            match opc {
                0 => 2,
                1 => 3,
                2 => 4,
                _ => 4,
            }
        } else if (opc & 2) != 0 {
            3
        } else {
            2
        };
        let offset = imm7 << scale;
        let base = cpu.get_x_or_sp(rn);
        let addr = if idx_mode == 1 {
            base
        } else {
            base.wrapping_add(offset)
        };
        let step = 1u64 << scale;

        if is_simd {
            if l {
                if scale == 4 {
                    cpu.v[rt as usize] = mem.read128(addr);
                    cpu.v[rt2 as usize] = mem.read128(addr.wrapping_add(16));
                } else {
                    cpu.v[rt as usize] = mem.read64(addr) as u128;
                    cpu.v[rt2 as usize] = mem.read64(addr.wrapping_add(8)) as u128;
                }
            } else if scale == 4 {
                mem.write128(addr, cpu.v[rt as usize]);
                mem.write128(addr.wrapping_add(16), cpu.v[rt2 as usize]);
            } else {
                mem.write64(addr, cpu.v[rt as usize] as u64);
                mem.write64(addr.wrapping_add(8), cpu.v[rt2 as usize] as u64);
            }
        } else if l {
            if step == 8 {
                cpu.set_x(rt, mem.read64(addr));
                cpu.set_x(rt2, mem.read64(addr.wrapping_add(8)));
            } else {
                cpu.set_x(rt, mem.read32(addr) as u64);
                cpu.set_x(rt2, mem.read32(addr.wrapping_add(4)) as u64);
            }
        } else if step == 8 {
            mem.write64(addr, cpu.get_x(rt));
            mem.write64(addr.wrapping_add(8), cpu.get_x(rt2));
        } else {
            mem.write32(addr, cpu.get_x(rt) as u32);
            mem.write32(addr.wrapping_add(4), cpu.get_x(rt2) as u32);
        }

        if idx_mode == 1 || idx_mode == 3 {
            cpu.set_x_or_sp(rn, base.wrapping_add(offset));
        }
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // 11. Exclusive Load/Store (LDXR / STXR / LDAXR / STLXR)
    if (insn & 0x3F00_0000) == 0x0800_0000 {
        let size = (insn >> 30) & 3;
        let is_load = ((insn >> 22) & 1) != 0;
        let rs = (insn >> 16) & 0x1F;
        let rn = (insn >> 5) & 0x1F;
        let rt = insn & 0x1F;
        let addr = cpu.get_x_or_sp(rn);
        if is_load {
            let val = match size {
                0 => mem.read8(addr) as u64,
                1 => mem.read16(addr) as u64,
                2 => mem.read32(addr) as u64,
                _ => mem.read64(addr),
            };
            cpu.set_x(rt, val);
            cpu.exclusive_addr = Some(addr);
        } else if cpu.exclusive_addr == Some(addr) {
            let val = cpu.get_x(rt);
            match size {
                0 => mem.write8(addr, val as u8),
                1 => mem.write16(addr, val as u16),
                2 => mem.write32(addr, val as u32),
                _ => mem.write64(addr, val),
            }
            cpu.exclusive_addr = None;
            cpu.set_x(rs, 0); // Success
        } else {
            cpu.set_x(rs, 1); // Fail
        }
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // 12. Load/Store Register (unsigned immediate, pre/post-index, register offset)
    if (insn & 0x3F00_0000) == 0x3900_0000 {
        // Unsigned immediate offset (V == 0, GPR only)
        let size = (insn >> 30) & 3;
        let opc = (insn >> 22) & 3;
        let imm12 = ((insn >> 10) & 0xFFF) as u64;
        let rn = (insn >> 5) & 0x1F;
        let rt = insn & 0x1F;
        let addr = cpu.get_x_or_sp(rn).wrapping_add(imm12 << size);
        exec_ldst(cpu, mem, size, opc, rt, addr);
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }
    if (insn & 0x3B20_0000) == 0x3800_0000 {
        let size = (insn >> 30) & 3;
        let opc = (insn >> 22) & 3;
        let rn = (insn >> 5) & 0x1F;
        let rt = insn & 0x1F;
        let low2 = insn & 0xC00;
        let base = cpu.get_x_or_sp(rn);
        if (insn & 0x0020_0800) == 0x0020_0800 {
            // Register offset
            let rm = (insn >> 16) & 0x1F;
            let s = ((insn >> 12) & 1) != 0;
            let opt = (insn >> 13) & 7;
            let mut off = cpu.get_x(rm);
            if opt == 2 {
                off = off as u32 as u64;
            } else if opt == 6 {
                off = sign_extend(off as u32 as u64, 32);
            }
            if s {
                off <<= size;
            }
            exec_ldst(cpu, mem, size, opc, rt, base.wrapping_add(off));
        } else {
            let imm9 = sign_extend(((insn >> 12) & 0x1FF) as u64, 9);
            let addr = match low2 >> 10 {
                1 => {
                    // Post-index
                    cpu.set_x_or_sp(rn, base.wrapping_add(imm9));
                    base
                }
                3 => {
                    // Pre-index
                    let a = base.wrapping_add(imm9);
                    cpu.set_x_or_sp(rn, a);
                    a
                }
                _ => base.wrapping_add(imm9), // Unscaled LDUR/STUR
            };
            exec_ldst(cpu, mem, size, opc, rt, addr);
        }
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // 13. PC-relative literal load (LDR Wt/Xt, label)
    if (insn & 0x3B00_0000) == 0x1800_0000 {
        let opc = (insn >> 30) & 3;
        let imm19 = sign_extend(((insn >> 5) & 0x7FFFF) as u64, 19) << 2;
        let rt = insn & 0x1F;
        let addr = cpu.pc.wrapping_add(imm19);
        match opc {
            0 => cpu.set_x(rt, mem.read32(addr) as u64),
            1 => cpu.set_x(rt, mem.read64(addr)),
            2 => cpu.set_x(rt, sign_extend(mem.read32(addr) as u64, 32)),
            _ => {}
        }
        cpu.pc = cpu.pc.wrapping_add(4);
        return StepOutcome::Continue;
    }

    // Fallback: treat unknown instruction as NOP so bring-up doesn't crash on unimplemented hints
    cpu.pc = cpu.pc.wrapping_add(4);
    StepOutcome::Continue
}

fn exec_ldst<M: MemoryBus64>(
    cpu: &mut Arm64State,
    mem: &mut M,
    size: u32,
    opc: u32,
    rt: u32,
    addr: u64,
) {
    match (size, opc) {
        (0, 0) => mem.write8(addr, cpu.get_x(rt) as u8),
        (0, 1) => cpu.set_x(rt, mem.read8(addr) as u64),
        (0, 2) => cpu.set_x(rt, sign_extend(mem.read8(addr) as u64, 8)),
        (0, 3) => cpu.set_x(rt, sign_extend(mem.read8(addr) as u64, 8) as u32 as u64),
        (1, 0) => mem.write16(addr, cpu.get_x(rt) as u16),
        (1, 1) => cpu.set_x(rt, mem.read16(addr) as u64),
        (1, 2) => cpu.set_x(rt, sign_extend(mem.read16(addr) as u64, 16)),
        (1, 3) => cpu.set_x(rt, sign_extend(mem.read16(addr) as u64, 16) as u32 as u64),
        (2, 0) => mem.write32(addr, cpu.get_x(rt) as u32),
        (2, 1) => cpu.set_x(rt, mem.read32(addr) as u64),
        (2, 2) => cpu.set_x(rt, sign_extend(mem.read32(addr) as u64, 32)),
        (3, 0) => mem.write64(addr, cpu.get_x(rt)),
        (3, 1) => cpu.set_x(rt, mem.read64(addr)),
        _ => {}
    }
}
