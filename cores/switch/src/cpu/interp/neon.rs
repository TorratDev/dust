//! AArch64 scalar FP and NEON SIMD vector instruction execution.

use crate::cpu::state::{Arm64State, MemoryBus64, StepOutcome};

#[inline]
fn get_lane_f32(v: u128, lane: usize) -> f32 {
    f32::from_bits(((v >> (lane * 32)) & 0xFFFF_FFFF) as u32)
}

#[inline]
fn set_lane_f32(v: u128, lane: usize, val: f32) -> u128 {
    let mask = !(0xFFFF_FFFFu128 << (lane * 32));
    (v & mask) | ((val.to_bits() as u128) << (lane * 32))
}

#[inline]
fn get_lane_u32(v: u128, lane: usize) -> u32 {
    ((v >> (lane * 32)) & 0xFFFF_FFFF) as u32
}

#[inline]
fn set_lane_u32(v: u128, lane: usize, val: u32) -> u128 {
    let mask = !(0xFFFF_FFFFu128 << (lane * 32));
    (v & mask) | ((val as u128) << (lane * 32))
}

/// Attempts to execute a NEON / scalar FP instruction. Returns `None` if not a recognized FP/SIMD opcode.
pub fn try_exec_neon<M: MemoryBus64>(
    cpu: &mut Arm64State,
    mem: &mut M,
    insn: u32,
) -> Option<StepOutcome> {
    let op0 = (insn >> 25) & 0xF;
    if (op0 & 0b0101) != 0b0101 && (insn & 0x1E00_0000) != 0x1E00_0000 {
        // Also check SIMD load/store (bits 29:25 == 00110/01110/etc handled in load/store)
        if (insn & 0x3B00_0000) != 0x3D00_0000 && (insn & 0x3B00_0000) != 0x3900_0000 {
            return None;
        }
    }

    let rd = insn & 0x1F;
    let rn = (insn >> 5) & 0x1F;
    let rm = (insn >> 16) & 0x1F;

    // Scalar FMOV (general <-> single/double): 0x1E26_0000 / 0x1E27_0000 / 0x9E66_0000 / 0x9E67_0000
    if (insn & 0x7F3F_FC00) == 0x1E26_0000 {
        // FMOV Wd/Xd, Sn/Dn
        let is_64 = (insn >> 31) != 0;
        if is_64 {
            cpu.set_x(rd, cpu.v[rn as usize] as u64);
        } else {
            cpu.set_x(rd, (cpu.v[rn as usize] as u32) as u64);
        }
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }
    if (insn & 0x7F3F_FC00) == 0x1E27_0000 {
        // FMOV Sd/Dd, Wn/Xn
        let is_64 = (insn >> 31) != 0;
        let val = cpu.get_x(rn);
        cpu.v[rd as usize] = if is_64 {
            val as u128
        } else {
            (val as u32) as u128
        };
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }

    // Scalar FADD / FSUB / FMUL / FDIV (single precision: type=00, bit 22=0)
    if (insn & 0xFFE0_FC00) == 0x1E20_2800 {
        // FADD Sd, Sn, Sm
        let a = get_lane_f32(cpu.v[rn as usize], 0);
        let b = get_lane_f32(cpu.v[rm as usize], 0);
        cpu.v[rd as usize] = (a + b).to_bits() as u128;
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }
    if (insn & 0xFFE0_FC00) == 0x1E20_3800 {
        // FSUB Sd, Sn, Sm
        let a = get_lane_f32(cpu.v[rn as usize], 0);
        let b = get_lane_f32(cpu.v[rm as usize], 0);
        cpu.v[rd as usize] = (a - b).to_bits() as u128;
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }
    if (insn & 0xFFE0_FC00) == 0x1E20_0800 {
        // FMUL Sd, Sn, Sm
        let a = get_lane_f32(cpu.v[rn as usize], 0);
        let b = get_lane_f32(cpu.v[rm as usize], 0);
        cpu.v[rd as usize] = (a * b).to_bits() as u128;
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }

    // NEON Vector 4S / 2S operations (Q = bit 30, U = bit 29)
    let q = (insn >> 30) & 1;
    let lanes = if q == 1 { 4 } else { 2 };

    // Vector ADD Vd.4S, Vn.4S, Vm.4S: 0x0EA0_8400 (mask 0xBFE0_FC00)
    if (insn & 0xBFE0_FC00) == 0x0EA0_8400 {
        let mut res = 0u128;
        for i in 0..lanes {
            let sum = get_lane_u32(cpu.v[rn as usize], i)
                .wrapping_add(get_lane_u32(cpu.v[rm as usize], i));
            res = set_lane_u32(res, i, sum);
        }
        cpu.v[rd as usize] = res;
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }

    // Vector FADD Vd.4S, Vn.4S, Vm.4S: 0x0E20_D400 (mask 0xBFE0_FC00)
    if (insn & 0xBFE0_FC00) == 0x0E20_D400 {
        let mut res = 0u128;
        for i in 0..lanes {
            let a = get_lane_f32(cpu.v[rn as usize], i);
            let b = get_lane_f32(cpu.v[rm as usize], i);
            res = set_lane_f32(res, i, a + b);
        }
        cpu.v[rd as usize] = res;
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }

    // Vector FMUL Vd.4S, Vn.4S, Vm.4S: 0x2E20_DC00 (mask 0xBFE0_FC00)
    if (insn & 0xBFE0_FC00) == 0x2E20_DC00 {
        let mut res = 0u128;
        for i in 0..lanes {
            let a = get_lane_f32(cpu.v[rn as usize], i);
            let b = get_lane_f32(cpu.v[rm as usize], i);
            res = set_lane_f32(res, i, a * b);
        }
        cpu.v[rd as usize] = res;
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }

    // Vector DUP Vd.4S, Wn (0x0E04_0C00, mask 0xBFFF_FC00)
    if (insn & 0xBFFF_FC00) == 0x0E04_0C00 {
        let val = cpu.get_x(rn) as u32;
        let mut res = 0u128;
        for i in 0..lanes {
            res = set_lane_u32(res, i, val);
        }
        cpu.v[rd as usize] = res;
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }

    // Vector ORR Vd.16B, Vn.16B, Vm.16B (MOV Vd, Vn when Rn == Rm): 0x0EA0_1C00 (mask 0xBFE0_FC00)
    if (insn & 0xBFE0_FC00) == 0x0EA0_1C00 {
        let mut val = cpu.v[rn as usize] | cpu.v[rm as usize];
        if q == 0 {
            val &= u64::MAX as u128;
        }
        cpu.v[rd as usize] = val;
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }

    // Vector EOR Vd.16B, Vn.16B, Vm.16B: 0x2E20_1C00 (mask 0xBFE0_FC00)
    if (insn & 0xBFE0_FC00) == 0x2E20_1C00 {
        let mut val = cpu.v[rn as usize] ^ cpu.v[rm as usize];
        if q == 0 {
            val &= u64::MAX as u128;
        }
        cpu.v[rd as usize] = val;
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }

    // SIMD LDR/STR Qt (unsigned offset): 0x3DC0_0000 (LDR) / 0x3D80_0000 (STR)
    if (insn & 0xFFC0_0000) == 0x3DC0_0000 {
        let imm12 = ((insn >> 10) & 0xFFF) as u64;
        let addr = cpu.get_x_or_sp(rn).wrapping_add(imm12 << 4);
        cpu.v[rd as usize] = mem.read128(addr);
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }
    if (insn & 0xFFC0_0000) == 0x3D80_0000 {
        let imm12 = ((insn >> 10) & 0xFFF) as u64;
        let addr = cpu.get_x_or_sp(rn).wrapping_add(imm12 << 4);
        mem.write128(addr, cpu.v[rd as usize]);
        cpu.pc = cpu.pc.wrapping_add(4);
        return Some(StepOutcome::Continue);
    }

    None
}
