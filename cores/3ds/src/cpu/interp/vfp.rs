//! VFPv2 floating-point instruction execution (CP10 single-precision & CP11 double-precision).

use crate::cpu::state::{Arm11State, MemoryBus, CPSR_C, CPSR_N, CPSR_V, CPSR_Z};

#[inline]
fn decode_s_reg(base_4: u32, bit_0: u32) -> usize {
    (((base_4 & 0xF) << 1) | (bit_0 & 1)) as usize
}

#[inline]
fn decode_d_reg(base_4: u32) -> usize {
    (base_4 & 0xF) as usize
}

/// Executes a VFPv2 coprocessor instruction (CP10 or CP11) in ARM state.
/// Returns `true` if handled as VFP.
pub fn exec_vfp(cpu: &mut Arm11State, bus: &mut dyn MemoryBus, instr: u32) -> bool {
    let cp = (instr >> 8) & 0xF;
    if cp != 10 && cp != 11 {
        return false;
    }
    let is_double = cp == 11;

    // 1. Coprocessor register transfers: MRC / MCR (bit 27..24 == 0xE, bit 4 == 1)
    if ((instr >> 24) & 0xF) == 0xE && ((instr >> 4) & 1) != 0 {
        let l_bit = ((instr >> 20) & 1) != 0;
        let op = (instr >> 21) & 7;
        let rn = ((instr >> 16) & 0xF) as usize;
        let rd = ((instr >> 12) & 0xF) as usize;
        let n_bit = (instr >> 7) & 1;

        match (is_double, op, l_bit) {
            // VMOV Rd, Sn / VMOV Sn, Rd (op == 0, CP10)
            (false, 0, true) => {
                let sn = decode_s_reg(rn as u32, n_bit);
                cpu.r[rd] = cpu.vfp_s[sn];
            }
            (false, 0, false) => {
                let sn = decode_s_reg(rn as u32, n_bit);
                cpu.vfp_s[sn] = cpu.r[rd];
            }
            // VMRS Rd, FPSCR (op == 7, l_bit == 1, rn == 1)
            (false, 7, true) if rn == 1 => {
                if rd == 15 {
                    // Copy NZCV from FPSCR[31:28] into CPSR[31:28]
                    cpu.cpsr = (cpu.cpsr & 0x0FFF_FFFF) | (cpu.fpscr & 0xF000_0000);
                } else {
                    cpu.r[rd] = cpu.fpscr;
                }
            }
            // VMRS Rd, FPEXC (op == 7, l_bit == 1, rn == 8)
            (false, 7, true) if rn == 8 => {
                cpu.r[rd] = cpu.fpexc;
            }
            // VMSR FPSCR, Rd (op == 7, l_bit == 0, rn == 1)
            (false, 7, false) if rn == 1 => {
                cpu.fpscr = cpu.r[rd];
            }
            // VMSR FPEXC, Rd (op == 7, l_bit == 0, rn == 8)
            (false, 7, false) if rn == 8 => {
                cpu.fpexc = cpu.r[rd];
            }
            // VMOV Dd[0]/Dd[1], Rd (CP11, op == 0 or 1)
            (true, 0, true) => {
                let d = decode_d_reg(rn as u32);
                cpu.r[rd] = cpu.vfp_s[d * 2];
            }
            (true, 0, false) => {
                let d = decode_d_reg(rn as u32);
                cpu.vfp_s[d * 2] = cpu.r[rd];
            }
            (true, 1, true) => {
                let d = decode_d_reg(rn as u32);
                cpu.r[rd] = cpu.vfp_s[d * 2 + 1];
            }
            (true, 1, false) => {
                let d = decode_d_reg(rn as u32);
                cpu.vfp_s[d * 2 + 1] = cpu.r[rd];
            }
            _ => {}
        }
        return true;
    }

    // 2. 64-bit transfer: VMOV Dm, Rt, Rt2 / VMOV Rt, Rt2, Dm (bits 27..21 == 0b1100010)
    if ((instr >> 21) & 0x7F) == 0b1100010 {
        let to_arm = ((instr >> 20) & 1) != 0;
        let rt2 = ((instr >> 16) & 0xF) as usize;
        let rt = ((instr >> 12) & 0xF) as usize;
        let m_bit = (instr >> 5) & 1;
        let vm = instr & 0xF;
        if is_double {
            let dm = decode_d_reg(vm);
            if to_arm {
                cpu.r[rt] = cpu.vfp_s[dm * 2];
                cpu.r[rt2] = cpu.vfp_s[dm * 2 + 1];
            } else {
                cpu.vfp_s[dm * 2] = cpu.r[rt];
                cpu.vfp_s[dm * 2 + 1] = cpu.r[rt2];
            }
        } else {
            let sm = decode_s_reg(vm, m_bit);
            if to_arm {
                cpu.r[rt] = cpu.vfp_s[sm];
                cpu.r[rt2] = cpu.vfp_s[(sm + 1) & 31];
            } else {
                cpu.vfp_s[sm] = cpu.r[rt];
                cpu.vfp_s[(sm + 1) & 31] = cpu.r[rt2];
            }
        }
        return true;
    }

    // 3. Load/Store: VLDR / VSTR / VLDM / VSTM / VPUSH / VPOP (bits 27..25 == 0b110)
    if ((instr >> 25) & 7) == 0b110 {
        let p = ((instr >> 24) & 1) != 0;
        let u = ((instr >> 23) & 1) != 0;
        let d_bit = (instr >> 22) & 1;
        let w = ((instr >> 21) & 1) != 0;
        let l = ((instr >> 20) & 1) != 0;
        let rn = ((instr >> 16) & 0xF) as usize;
        let vd_field = (instr >> 12) & 0xF;
        let imm8 = instr & 0xFF;

        let base = cpu.read_reg_pc_offset(rn);

        if p && !w {
            // VLDR / VSTR
            let off = imm8 << 2;
            let addr = if u { base.wrapping_add(off) } else { base.wrapping_sub(off) };
            if is_double {
                let dd = decode_d_reg(vd_field);
                if l {
                    cpu.vfp_s[dd * 2] = bus.read32(addr);
                    cpu.vfp_s[dd * 2 + 1] = bus.read32(addr.wrapping_add(4));
                } else {
                    bus.write32(addr, cpu.vfp_s[dd * 2]);
                    bus.write32(addr.wrapping_add(4), cpu.vfp_s[dd * 2 + 1]);
                }
            } else {
                let sd = decode_s_reg(vd_field, d_bit);
                if l {
                    cpu.vfp_s[sd] = bus.read32(addr);
                } else {
                    bus.write32(addr, cpu.vfp_s[sd]);
                }
            }
        } else {
            // VLDM / VSTM / VPUSH / VPOP
            let word_count = imm8;
            let start_addr = if u {
                base
            } else {
                base.wrapping_sub(word_count << 2)
            };
            let mut addr = start_addr;
            if is_double {
                let start_d = decode_d_reg(vd_field);
                let regs = (word_count / 2) as usize;
                for i in 0..regs {
                    let idx = (start_d + i) & 15;
                    if l {
                        cpu.vfp_s[idx * 2] = bus.read32(addr);
                        cpu.vfp_s[idx * 2 + 1] = bus.read32(addr.wrapping_add(4));
                    } else {
                        bus.write32(addr, cpu.vfp_s[idx * 2]);
                        bus.write32(addr.wrapping_add(4), cpu.vfp_s[idx * 2 + 1]);
                    }
                    addr = addr.wrapping_add(8);
                }
            } else {
                let start_s = decode_s_reg(vd_field, d_bit);
                for i in 0..word_count as usize {
                    let idx = (start_s + i) & 31;
                    if l {
                        cpu.vfp_s[idx] = bus.read32(addr);
                    } else {
                        bus.write32(addr, cpu.vfp_s[idx]);
                    }
                    addr = addr.wrapping_add(4);
                }
            }
            if w {
                cpu.r[rn] = if u {
                    base.wrapping_add(word_count << 2)
                } else {
                    base.wrapping_sub(word_count << 2)
                };
            }
        }
        return true;
    }

    // 4. VFP Data Processing (bits 27..24 == 0xE, bit 4 == 0)
    if ((instr >> 24) & 0xF) == 0xE && ((instr >> 4) & 1) == 0 {
        let d_bit = (instr >> 22) & 1;
        let opc1 = ((instr >> 20) & 0x3) | (((instr >> 23) & 1) << 2);
        let vn = (instr >> 16) & 0xF;
        let vd = (instr >> 12) & 0xF;
        let opc2_hi = (instr >> 6) & 0x3; // bits [7:6]: N (bit 7) and bit 6
        let n_bit = (instr >> 7) & 1;
        let m_bit = (instr >> 5) & 1;
        let vm = instr & 0xF;

        if (opc1 & 0b111) == 0b101 && (opc2_hi & 1) == 1 {
            // Extension instructions (vn selects operation)
            exec_vfp_ext(cpu, is_double, vn, vd, d_bit, vm, m_bit, n_bit);
            return true;
        }

        let op = (opc1 & 3) | ((opc2_hi & 1) << 2);
        if is_double {
            let dd = decode_d_reg(vd);
            let dn = decode_d_reg(vn);
            let dm = decode_d_reg(vm);
            let a = cpu.vfp_read_f64(dn);
            let b = cpu.vfp_read_f64(dm);
            let cur = cpu.vfp_read_f64(dd);
            let res = match (opc1, (instr >> 6) & 1) {
                (0b000, 0) => cur + a * b,    // VMLA
                (0b000, 1) => cur - a * b,    // VMLS
                (0b001, 0) => -(cur - a * b), // VNMLS
                (0b001, 1) => -(cur + a * b), // VNMLA
                (0b010, 0) => a * b,          // VMUL
                (0b010, 1) => -(a * b),       // VNMUL
                (0b011, 0) => a + b,          // VADD
                (0b011, 1) => a - b,          // VSUB
                (0b100, 0) => a / b,          // VDIV
                _ => return true,
            };
            let _ = op;
            cpu.vfp_write_f64(dd, res);
        } else {
            let sd = decode_s_reg(vd, d_bit);
            let sn = decode_s_reg(vn, n_bit);
            let sm = decode_s_reg(vm, m_bit);
            let a = cpu.vfp_read_f32(sn);
            let b = cpu.vfp_read_f32(sm);
            let cur = cpu.vfp_read_f32(sd);
            let res = match (opc1, (instr >> 6) & 1) {
                (0b000, 0) => cur + a * b,
                (0b000, 1) => cur - a * b,
                (0b001, 0) => -(cur - a * b),
                (0b001, 1) => -(cur + a * b),
                (0b010, 0) => a * b,
                (0b010, 1) => -(a * b),
                (0b011, 0) => a + b,
                (0b011, 1) => a - b,
                (0b100, 0) => a / b,
                _ => return true,
            };
            cpu.vfp_write_f32(sd, res);
        }
        return true;
    }

    false
}

#[allow(clippy::too_many_arguments)]
fn exec_vfp_ext(
    cpu: &mut Arm11State,
    is_double: bool,
    vn: u32,
    vd: u32,
    d_bit: u32,
    vm: u32,
    m_bit: u32,
    n_bit: u32,
) {
    let sd = decode_s_reg(vd, d_bit);
    let sm = decode_s_reg(vm, m_bit);
    let dd = decode_d_reg(vd);
    let dm = decode_d_reg(vm);
    let _ = n_bit;

    match vn {
        // VMOV (register)
        0 if (n_bit == 0) => {
            if is_double {
                cpu.vfp_write_f64(dd, cpu.vfp_read_f64(dm));
            } else {
                cpu.vfp_s[sd] = cpu.vfp_s[sm];
            }
        }
        // VABS
        0 => {
            if is_double {
                cpu.vfp_write_f64(dd, cpu.vfp_read_f64(dm).abs());
            } else {
                cpu.vfp_write_f32(sd, cpu.vfp_read_f32(sm).abs());
            }
        }
        // VNEG
        1 if n_bit == 0 => {
            if is_double {
                cpu.vfp_write_f64(dd, -cpu.vfp_read_f64(dm));
            } else {
                cpu.vfp_write_f32(sd, -cpu.vfp_read_f32(sm));
            }
        }
        // VSQRT
        1 => {
            if is_double {
                cpu.vfp_write_f64(dd, cpu.vfp_read_f64(dm).sqrt());
            } else {
                cpu.vfp_write_f32(sd, cpu.vfp_read_f32(sm).sqrt());
            }
        }
        // VCMP / VCMPE (against Vm or 0.0)
        4 | 5 => {
            let cmp_zero = vn == 5;
            let flags = if is_double {
                let a = cpu.vfp_read_f64(dd);
                let b = if cmp_zero { 0.0 } else { cpu.vfp_read_f64(dm) };
                vfp_compare(a.partial_cmp(&b))
            } else {
                let a = cpu.vfp_read_f32(sd);
                let b = if cmp_zero { 0.0 } else { cpu.vfp_read_f32(sm) };
                vfp_compare(a.partial_cmp(&b))
            };
            cpu.fpscr = (cpu.fpscr & 0x0FFF_FFFF) | flags;
        }
        // VCVT between f32 and f64
        7 => {
            if is_double {
                // f32 -> f64 (Dm is actually Sm)
                let v = cpu.vfp_read_f32(sm);
                cpu.vfp_write_f64(dd, v as f64);
            } else {
                // f64 -> f32 (Sm is actually Dm)
                let v = cpu.vfp_read_f64(dm);
                cpu.vfp_write_f32(sd, v as f32);
            }
        }
        // VCVT int -> float (signed/unsigned)
        8 => {
            let signed = n_bit != 0;
            let raw = cpu.vfp_s[sm];
            if is_double {
                let v = if signed { (raw as i32) as f64 } else { raw as f64 };
                cpu.vfp_write_f64(dd, v);
            } else {
                let v = if signed { (raw as i32) as f32 } else { raw as f32 };
                cpu.vfp_write_f32(sd, v);
            }
        }
        // VCVT float -> u32
        12 => {
            let v = if is_double {
                cpu.vfp_read_f64(dm) as u32
            } else {
                cpu.vfp_read_f32(sm) as u32
            };
            cpu.vfp_s[sd] = v;
        }
        // VCVT float -> s32
        13 => {
            let v = if is_double {
                cpu.vfp_read_f64(dm) as i32
            } else {
                cpu.vfp_read_f32(sm) as i32
            };
            cpu.vfp_s[sd] = v as u32;
        }
        _ => {}
    }
}

#[inline]
fn vfp_compare(ord: Option<std::cmp::Ordering>) -> u32 {
    match ord {
        Some(std::cmp::Ordering::Equal) => CPSR_Z | CPSR_C,
        Some(std::cmp::Ordering::Less) => CPSR_N,
        Some(std::cmp::Ordering::Greater) => CPSR_C,
        None => CPSR_C | CPSR_V, // Unordered (NaN)
    }
}
