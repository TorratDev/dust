use super::Jit;
use crate::{
    cpu::{
        arm7::bus as arm7_bus,
        arm9::{bus as arm9_bus, cp15::Cp15},
        bus::CpuAccess,
        hle_bios,
        psr::{Mode, Psr},
    },
    diag::DiagId,
    dldi,
    emu::Emu,
};
use cranelift_jit::JITBuilder;

pub fn register_symbols(builder: &mut JITBuilder) {
    macro_rules! reg_sym {
        ($name:ident) => {
            builder.symbol(stringify!($name), $name as *const u8);
        };
    }

    reg_sym!(arm9_read_8);
    reg_sym!(arm9_read_16);
    reg_sym!(arm9_read_32);
    reg_sym!(arm9_read_32_rot);
    reg_sym!(arm9_write_8);
    reg_sym!(arm9_write_16);
    reg_sym!(arm9_write_32);
    reg_sym!(arm9_ldm_stm);
    reg_sym!(arm9_thumb_ldmia_stmia);
    reg_sym!(arm9_thumb_push_pop);
    reg_sym!(arm9_ldrd_strd);
    reg_sym!(arm9_swp);
    reg_sym!(arm9_mrs);
    reg_sym!(arm9_msr);
    reg_sym!(arm9_swi);
    reg_sym!(arm9_mrc);
    reg_sym!(arm9_mcr);
    reg_sym!(arm9_dsp_mul);
    reg_sym!(arm9_qaddsub);
    reg_sym!(arm9_undef);
    reg_sym!(arm9_spsr_to_cpsr);

    reg_sym!(arm7_read_8);
    reg_sym!(arm7_read_16);
    reg_sym!(arm7_read_32);
    reg_sym!(arm7_read_32_rot);
    reg_sym!(arm7_write_8);
    reg_sym!(arm7_write_16);
    reg_sym!(arm7_write_32);
    reg_sym!(arm7_ldm_stm);
    reg_sym!(arm7_thumb_ldmia_stmia);
    reg_sym!(arm7_thumb_push_pop);
    reg_sym!(arm7_swp);
    reg_sym!(arm7_mrs);
    reg_sym!(arm7_msr);
    reg_sym!(arm7_swi);
    reg_sym!(arm7_mrc);
    reg_sym!(arm7_mcr);
    reg_sym!(arm7_undef);
    reg_sym!(arm7_spsr_to_cpsr);
}

#[inline]
pub fn set_cpsr_arm9(emu: &mut Emu<Jit>, value: Psr) {
    let prev = emu.arm9.engine_data.regs.cpsr;
    emu.arm9.engine_data.regs.cpsr = value;
    emu.arm9
        .irqs
        .set_enabled_in_cpsr(!value.irqs_disabled(), &mut emu.arm9.schedule);
    emu.arm9
        .engine_data
        .regs
        .update_mode::<false>(prev.mode(), value.mode());
}

#[inline]
pub fn set_cpsr_arm7(emu: &mut Emu<Jit>, value: Psr) {
    let prev = emu.arm7.engine_data.regs.cpsr;
    emu.arm7.engine_data.regs.cpsr = value;
    emu.arm7
        .irqs
        .set_enabled_in_cpsr(!value.irqs_disabled(), &mut emu.arm7.schedule);
    emu.arm7
        .engine_data
        .regs
        .update_mode::<false>(prev.mode(), value.mode());
}

#[inline]
fn restore_spsr_arm9(emu: &mut Emu<Jit>) {
    if emu.arm9.engine_data.regs.has_spsr() {
        let spsr = emu.arm9.engine_data.regs.spsr;
        set_cpsr_arm9(emu, spsr);
    } else {
        let pc = emu.arm9.engine_data.regs.cur[15];
        emu.diag.record(DiagId::CpuUnpredictable, 9, 0, pc, 0);
        #[cfg(feature = "log")]
        slog::warn!(
            emu.arm9.logger,
            "Unpredictable SPSR restore in non-exception mode @ {pc:#010X}; preserving CPSR"
        );
    }
}

#[inline]
fn restore_spsr_arm7(emu: &mut Emu<Jit>) {
    if emu.arm7.engine_data.regs.has_spsr() {
        let spsr = emu.arm7.engine_data.regs.spsr;
        set_cpsr_arm7(emu, spsr);
    } else {
        let pc = emu.arm7.engine_data.regs.cur[15];
        emu.diag.record(DiagId::CpuUnpredictable, 7, 0, pc, 0);
        #[cfg(feature = "log")]
        slog::warn!(
            emu.arm7.logger,
            "Unpredictable SPSR restore in non-exception mode @ {pc:#010X}; preserving CPSR"
        );
    }
}

// --- Memory helpers ---

pub extern "C" fn arm9_read_8(emu: *mut Emu<Jit>, addr: u32) -> u32 {
    let emu = unsafe { &mut *emu };
    arm9_bus::read_8::<CpuAccess, _>(emu, addr) as u32
}

pub extern "C" fn arm9_read_16(emu: *mut Emu<Jit>, addr: u32) -> u32 {
    let emu = unsafe { &mut *emu };
    arm9_bus::read_16::<CpuAccess, _>(emu, addr) as u32
}

pub extern "C" fn arm9_read_32(emu: *mut Emu<Jit>, addr: u32) -> u32 {
    let emu = unsafe { &mut *emu };
    arm9_bus::read_32::<CpuAccess, _, false>(emu, addr)
}

pub extern "C" fn arm9_read_32_rot(emu: *mut Emu<Jit>, addr: u32) -> u32 {
    let emu = unsafe { &mut *emu };
    arm9_bus::read_32::<CpuAccess, _, false>(emu, addr).rotate_right((addr & 3) << 3)
}

pub extern "C" fn arm9_write_8(emu: *mut Emu<Jit>, addr: u32, val: u32) {
    let emu = unsafe { &mut *emu };
    arm9_bus::write_8::<CpuAccess, _>(emu, addr, val as u8);
}

pub extern "C" fn arm9_write_16(emu: *mut Emu<Jit>, addr: u32, val: u32) {
    let emu = unsafe { &mut *emu };
    arm9_bus::write_16::<CpuAccess, _>(emu, addr, val as u16);
}

pub extern "C" fn arm9_write_32(emu: *mut Emu<Jit>, addr: u32, val: u32) {
    let emu = unsafe { &mut *emu };
    arm9_bus::write_32::<CpuAccess, _>(emu, addr, val);
}

pub extern "C" fn arm7_read_8(emu: *mut Emu<Jit>, addr: u32) -> u32 {
    let emu = unsafe { &mut *emu };
    arm7_bus::read_8::<CpuAccess, _>(emu, addr) as u32
}

pub extern "C" fn arm7_read_16(emu: *mut Emu<Jit>, addr: u32) -> u32 {
    let emu = unsafe { &mut *emu };
    arm7_bus::read_16::<CpuAccess, _>(emu, addr) as u32
}

pub extern "C" fn arm7_read_32(emu: *mut Emu<Jit>, addr: u32) -> u32 {
    let emu = unsafe { &mut *emu };
    arm7_bus::read_32::<CpuAccess, _>(emu, addr)
}

pub extern "C" fn arm7_read_32_rot(emu: *mut Emu<Jit>, addr: u32) -> u32 {
    let emu = unsafe { &mut *emu };
    arm7_bus::read_32::<CpuAccess, _>(emu, addr).rotate_right((addr & 3) << 3)
}

pub extern "C" fn arm7_write_8(emu: *mut Emu<Jit>, addr: u32, val: u32) {
    let emu = unsafe { &mut *emu };
    arm7_bus::write_8::<CpuAccess, _>(emu, addr, val as u8);
}

pub extern "C" fn arm7_write_16(emu: *mut Emu<Jit>, addr: u32, val: u32) {
    let emu = unsafe { &mut *emu };
    arm7_bus::write_16::<CpuAccess, _>(emu, addr, val as u16);
}

pub extern "C" fn arm7_write_32(emu: *mut Emu<Jit>, addr: u32, val: u32) {
    let emu = unsafe { &mut *emu };
    arm7_bus::write_32::<CpuAccess, _>(emu, addr, val);
}

// --- LDM / STM ---

// Note: arm9_bus::read_32 takes 3 generics <A, E, const CODE: bool>, while arm7_bus::read_32 takes 2 <A, E>.
// Let's write them cleanly without macro arity mismatch!
pub extern "C" fn arm9_ldm_stm(emu: *mut Emu<Jit>, instr: u32, cur_pc: u32) {
    let emu = unsafe { &mut *emu };
    let preincrement = instr & (1 << 24) != 0;
    let upwards = instr & (1 << 23) != 0;
    let s_bit = instr & (1 << 22) != 0;
    let writeback = instr & (1 << 21) != 0;
    let is_load = instr & (1 << 20) != 0;
    let base_reg = (instr >> 16 & 0xF) as usize;
    let mut reg_list = (instr & 0xFFFF) as u16;

    emu.arm9.engine_data.regs.cur[15] = cur_pc.wrapping_add(8);
    let base = emu.arm9.engine_data.regs.cur[base_reg];
    let reg_count = reg_list.count_ones();
    let mut cur_addr = if reg_count == 0 {
        if upwards {
            if preincrement { base.wrapping_add(4) } else { base }
        } else {
            if preincrement { base.wrapping_sub(4) } else { base }
        }
    } else if upwards {
        if preincrement { base.wrapping_add(4) } else { base }
    } else {
        let total = reg_count * 4;
        if preincrement { base.wrapping_sub(total) } else { base.wrapping_sub(total - 4) }
    };
    let end_base = if reg_count == 0 {
        if upwards { base.wrapping_add(0x40) } else { base.wrapping_sub(0x40) }
    } else if upwards {
        base.wrapping_add(reg_count * 4)
    } else {
        base.wrapping_sub(reg_count * 4)
    };

    let user_bank = s_bit && (!is_load || reg_list & (1 << 15) == 0);
    let prev_mode = emu.arm9.engine_data.regs.cpsr.mode();
    if user_bank {
        emu.arm9.engine_data.regs.update_mode::<true>(prev_mode, Mode::USER);
    }

    while reg_list != 0 {
        let reg = reg_list.trailing_zeros() as usize;
        reg_list &= !(1 << reg);
        if is_load {
            let val = arm9_bus::read_32::<CpuAccess, _, false>(emu, cur_addr);
            if reg == 15 {
                if !emu.arm9.engine_data.t_bit_load_disabled {
                    let thumb = val & 1 != 0;
                    emu.arm9.engine_data.regs.cpsr.set_thumb_state(thumb);
                    emu.arm9.engine_data.regs.cur[15] = val & !(3 >> thumb as u8);
                } else {
                    emu.arm9.engine_data.regs.cur[15] = val & !3;
                }
            } else {
                emu.arm9.engine_data.regs.cur[reg] = val;
            }
        } else {
            let val = if reg == 15 {
                cur_pc.wrapping_add(12)
            } else {
                emu.arm9.engine_data.regs.cur[reg]
            };
            arm9_bus::write_32::<CpuAccess, _>(emu, cur_addr, val);
        }
        cur_addr = cur_addr.wrapping_add(4);
    }

    if user_bank {
        emu.arm9.engine_data.regs.update_mode::<true>(Mode::USER, prev_mode);
    }

    if writeback && base_reg != 15 {
        let orig_list = (instr & 0xFFFF) as u16;
        let base_in_list = orig_list & (1 << base_reg) != 0;
        let should_wb = if is_load {
            !base_in_list || orig_list == (1 << base_reg) || (orig_list & !((1 << (base_reg + 1)) - 1)) != 0
        } else {
            true
        };
        if should_wb {
            emu.arm9.engine_data.regs.cur[base_reg] = end_base;
        }
    }

    if is_load && (instr & (1 << 15)) != 0 {
        if s_bit {
            restore_spsr_arm9(emu);
            let thumb = emu.arm9.engine_data.regs.cpsr.thumb_state();
            emu.arm9.engine_data.regs.cur[15] &= !(3 >> thumb as u8);
        }
    } else {
        emu.arm9.engine_data.regs.cur[15] = cur_pc.wrapping_add(4);
    }
}

pub extern "C" fn arm7_ldm_stm(emu: *mut Emu<Jit>, instr: u32, cur_pc: u32) {
    let emu = unsafe { &mut *emu };
    let preincrement = instr & (1 << 24) != 0;
    let upwards = instr & (1 << 23) != 0;
    let s_bit = instr & (1 << 22) != 0;
    let writeback = instr & (1 << 21) != 0;
    let is_load = instr & (1 << 20) != 0;
    let base_reg = (instr >> 16 & 0xF) as usize;
    let mut reg_list = (instr & 0xFFFF) as u16;

    emu.arm7.engine_data.regs.cur[15] = cur_pc.wrapping_add(8);
    let base = emu.arm7.engine_data.regs.cur[base_reg];
    let reg_count = reg_list.count_ones();
    let mut cur_addr = if reg_count == 0 {
        if upwards {
            if preincrement { base.wrapping_add(4) } else { base }
        } else {
            if preincrement { base.wrapping_sub(0x40) } else { base.wrapping_sub(0x3C) }
        }
    } else if upwards {
        if preincrement { base.wrapping_add(4) } else { base }
    } else {
        let total = reg_count * 4;
        if preincrement { base.wrapping_sub(total) } else { base.wrapping_sub(total - 4) }
    };
    let end_base = if reg_count == 0 {
        if upwards { base.wrapping_add(0x40) } else { base.wrapping_sub(0x40) }
    } else if upwards {
        base.wrapping_add(reg_count * 4)
    } else {
        base.wrapping_sub(reg_count * 4)
    };

    let user_bank = s_bit && (!is_load || reg_list & (1 << 15) == 0);
    let prev_mode = emu.arm7.engine_data.regs.cpsr.mode();
    if user_bank {
        emu.arm7.engine_data.regs.update_mode::<true>(prev_mode, Mode::USER);
    }

    if reg_count == 0 {
        if is_load {
            let val = arm7_bus::read_32::<CpuAccess, _>(emu, cur_addr);
            emu.arm7.engine_data.regs.cur[15] = val & !3;
        } else {
            arm7_bus::write_32::<CpuAccess, _>(emu, cur_addr, cur_pc.wrapping_add(12));
        }
    } else {
        while reg_list != 0 {
            let reg = reg_list.trailing_zeros() as usize;
            reg_list &= !(1 << reg);
            if is_load {
                let val = arm7_bus::read_32::<CpuAccess, _>(emu, cur_addr);
                if reg == 15 {
                    emu.arm7.engine_data.regs.cur[15] = val & !3;
                } else {
                    emu.arm7.engine_data.regs.cur[reg] = val;
                }
            } else {
                let val = if reg == 15 {
                    cur_pc.wrapping_add(12)
                } else {
                    emu.arm7.engine_data.regs.cur[reg]
                };
                arm7_bus::write_32::<CpuAccess, _>(emu, cur_addr, val);
            }
            cur_addr = cur_addr.wrapping_add(4);
        }
    }

    if user_bank {
        emu.arm7.engine_data.regs.update_mode::<true>(Mode::USER, prev_mode);
    }

    if writeback && base_reg != 15 {
        let orig_list = (instr & 0xFFFF) as u16;
        let base_in_list = orig_list & (1 << base_reg) != 0;
        if !is_load || !base_in_list {
            emu.arm7.engine_data.regs.cur[base_reg] = end_base;
        }
    }

    if is_load && (instr & (1 << 15) != 0 || reg_count == 0) {
        if s_bit && reg_count != 0 {
            restore_spsr_arm7(emu);
            let thumb = emu.arm7.engine_data.regs.cpsr.thumb_state();
            emu.arm7.engine_data.regs.cur[15] &= !(3 >> thumb as u8);
        }
    } else {
        emu.arm7.engine_data.regs.cur[15] = cur_pc.wrapping_add(4);
    }
}

pub extern "C" fn arm9_thumb_ldmia_stmia(emu: *mut Emu<Jit>, instr: u32, cur_pc: u32) {
    let emu = unsafe { &mut *emu };
    let is_load = instr & (1 << 11) != 0;
    let base_reg = (instr >> 8 & 7) as usize;
    let mut reg_list = (instr & 0xFF) as u8;
    let mut addr = emu.arm9.engine_data.regs.cur[base_reg];
    let count = reg_list.count_ones();
    let end_base = if count == 0 { addr.wrapping_add(0x40) } else { addr.wrapping_add(count * 4) };
    let base_in_list = reg_list & (1 << base_reg) != 0;

    while reg_list != 0 {
        let reg = reg_list.trailing_zeros() as usize;
        reg_list &= !(1 << reg);
        if is_load {
            emu.arm9.engine_data.regs.cur[reg] = arm9_bus::read_32::<CpuAccess, _, false>(emu, addr);
        } else {
            arm9_bus::write_32::<CpuAccess, _>(emu, addr, emu.arm9.engine_data.regs.cur[reg]);
        }
        addr = addr.wrapping_add(4);
    }
    if !is_load || !base_in_list {
        emu.arm9.engine_data.regs.cur[base_reg] = end_base;
    }
    emu.arm9.engine_data.regs.cur[15] = cur_pc.wrapping_add(2);
}

pub extern "C" fn arm7_thumb_ldmia_stmia(emu: *mut Emu<Jit>, instr: u32, cur_pc: u32) {
    let emu = unsafe { &mut *emu };
    let is_load = instr & (1 << 11) != 0;
    let base_reg = (instr >> 8 & 7) as usize;
    let mut reg_list = (instr & 0xFF) as u8;
    let mut addr = emu.arm7.engine_data.regs.cur[base_reg];
    let count = reg_list.count_ones();
    let end_base = if count == 0 { addr.wrapping_add(0x40) } else { addr.wrapping_add(count * 4) };
    let base_in_list = reg_list & (1 << base_reg) != 0;

    if count == 0 {
        if is_load {
            emu.arm7.engine_data.regs.cur[15] = arm7_bus::read_32::<CpuAccess, _>(emu, addr) & !1;
            emu.arm7.engine_data.regs.cur[base_reg] = end_base;
            return;
        } else {
            arm7_bus::write_32::<CpuAccess, _>(emu, addr, cur_pc.wrapping_add(6));
        }
    } else {
        while reg_list != 0 {
            let reg = reg_list.trailing_zeros() as usize;
            reg_list &= !(1 << reg);
            if is_load {
                emu.arm7.engine_data.regs.cur[reg] = arm7_bus::read_32::<CpuAccess, _>(emu, addr);
            } else {
                arm7_bus::write_32::<CpuAccess, _>(emu, addr, emu.arm7.engine_data.regs.cur[reg]);
            }
            addr = addr.wrapping_add(4);
        }
    }
    if !is_load || !base_in_list {
        emu.arm7.engine_data.regs.cur[base_reg] = end_base;
    }
    emu.arm7.engine_data.regs.cur[15] = cur_pc.wrapping_add(2);
}

pub extern "C" fn arm9_thumb_push_pop(emu: *mut Emu<Jit>, instr: u32, cur_pc: u32) {
    let emu = unsafe { &mut *emu };
    let is_pop = instr & (1 << 11) != 0;
    let r_bit = instr & (1 << 8) != 0;
    let mut reg_list = (instr & 0xFF) as u8;
    let count = reg_list.count_ones() + r_bit as u32;
    let mut sp = emu.arm9.engine_data.regs.cur[13];

    if is_pop {
        while reg_list != 0 {
            let reg = reg_list.trailing_zeros() as usize;
            reg_list &= !(1 << reg);
            emu.arm9.engine_data.regs.cur[reg] = arm9_bus::read_32::<CpuAccess, _, false>(emu, sp);
            sp = sp.wrapping_add(4);
        }
        if r_bit {
            let val = arm9_bus::read_32::<CpuAccess, _, false>(emu, sp);
            sp = sp.wrapping_add(4);
            if !emu.arm9.engine_data.t_bit_load_disabled {
                let thumb = val & 1 != 0;
                emu.arm9.engine_data.regs.cpsr.set_thumb_state(thumb);
                emu.arm9.engine_data.regs.cur[15] = val & !(3 >> thumb as u8);
            } else {
                emu.arm9.engine_data.regs.cur[15] = val & !1;
            }
        } else {
            emu.arm9.engine_data.regs.cur[15] = cur_pc.wrapping_add(2);
        }
        emu.arm9.engine_data.regs.cur[13] = sp;
    } else {
        sp = sp.wrapping_sub(count * 4);
        emu.arm9.engine_data.regs.cur[13] = sp;
        let mut addr = sp;
        while reg_list != 0 {
            let reg = reg_list.trailing_zeros() as usize;
            reg_list &= !(1 << reg);
            arm9_bus::write_32::<CpuAccess, _>(emu, addr, emu.arm9.engine_data.regs.cur[reg]);
            addr = addr.wrapping_add(4);
        }
        if r_bit {
            arm9_bus::write_32::<CpuAccess, _>(emu, addr, emu.arm9.engine_data.regs.cur[14]);
        }
        emu.arm9.engine_data.regs.cur[15] = cur_pc.wrapping_add(2);
    }
}

pub extern "C" fn arm7_thumb_push_pop(emu: *mut Emu<Jit>, instr: u32, cur_pc: u32) {
    let emu = unsafe { &mut *emu };
    let is_pop = instr & (1 << 11) != 0;
    let r_bit = instr & (1 << 8) != 0;
    let mut reg_list = (instr & 0xFF) as u8;
    let count = reg_list.count_ones() + r_bit as u32;
    let mut sp = emu.arm7.engine_data.regs.cur[13];

    if is_pop {
        while reg_list != 0 {
            let reg = reg_list.trailing_zeros() as usize;
            reg_list &= !(1 << reg);
            emu.arm7.engine_data.regs.cur[reg] = arm7_bus::read_32::<CpuAccess, _>(emu, sp);
            sp = sp.wrapping_add(4);
        }
        if r_bit {
            let val = arm7_bus::read_32::<CpuAccess, _>(emu, sp);
            sp = sp.wrapping_add(4);
            emu.arm7.engine_data.regs.cur[15] = val & !1;
        } else {
            emu.arm7.engine_data.regs.cur[15] = cur_pc.wrapping_add(2);
        }
        emu.arm7.engine_data.regs.cur[13] = sp;
    } else {
        sp = sp.wrapping_sub(count * 4);
        emu.arm7.engine_data.regs.cur[13] = sp;
        let mut addr = sp;
        while reg_list != 0 {
            let reg = reg_list.trailing_zeros() as usize;
            reg_list &= !(1 << reg);
            arm7_bus::write_32::<CpuAccess, _>(emu, addr, emu.arm7.engine_data.regs.cur[reg]);
            addr = addr.wrapping_add(4);
        }
        if r_bit {
            arm7_bus::write_32::<CpuAccess, _>(emu, addr, emu.arm7.engine_data.regs.cur[14]);
        }
        emu.arm7.engine_data.regs.cur[15] = cur_pc.wrapping_add(2);
    }
}

// --- LDRD / STRD (ARM9) ---

pub extern "C" fn arm9_ldrd_strd(emu: *mut Emu<Jit>, instr: u32, cur_pc: u32) {
    let emu = unsafe { &mut *emu };
    let preincrement = instr & (1 << 24) != 0;
    let upwards = instr & (1 << 23) != 0;
    let is_imm = instr & (1 << 22) != 0;
    let writeback = instr & (1 << 21) != 0;
    let is_strd = instr & (1 << 5) != 0;
    let base_reg = (instr >> 16 & 0xF) as usize;
    let rd = (instr >> 12 & 0xE) as usize;

    emu.arm9.engine_data.regs.cur[15] = cur_pc.wrapping_add(8);
    let abs_off = if is_imm {
        ((instr >> 4 & 0xF0) | (instr & 0xF)) as i32
    } else {
        emu.arm9.engine_data.regs.cur[(instr & 0xF) as usize] as i32
    };
    let offset = if upwards { abs_off } else { abs_off.wrapping_neg() } as u32;
    let base = emu.arm9.engine_data.regs.cur[base_reg];
    let addr = if preincrement { base.wrapping_add(offset) } else { base };

    if is_strd {
        let lo = emu.arm9.engine_data.regs.cur[rd];
        let hi = if rd + 1 == 15 {
            cur_pc.wrapping_add(12)
        } else {
            emu.arm9.engine_data.regs.cur[rd + 1]
        };
        arm9_bus::write_32::<CpuAccess, _>(emu, addr, lo);
        arm9_bus::write_32::<CpuAccess, _>(emu, addr.wrapping_add(4), hi);
    } else {
        let lo = arm9_bus::read_32::<CpuAccess, _, false>(emu, addr);
        let hi = arm9_bus::read_32::<CpuAccess, _, false>(emu, addr.wrapping_add(4));
        emu.arm9.engine_data.regs.cur[rd] = lo;
        emu.arm9.engine_data.regs.cur[rd + 1] = hi;
    }

    if (!preincrement || writeback) && base_reg != 15 {
        emu.arm9.engine_data.regs.cur[base_reg] = base.wrapping_add(offset);
    }
    emu.arm9.engine_data.regs.cur[15] = cur_pc.wrapping_add(4);
}

// --- SWP / SWPB ---

pub extern "C" fn arm9_swp(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    let is_byte = instr & (1 << 22) != 0;
    let rn = (instr >> 16 & 0xF) as usize;
    let rd = (instr >> 12 & 0xF) as usize;
    let rm = (instr & 0xF) as usize;
    let addr = emu.arm9.engine_data.regs.cur[rn];
    let src = emu.arm9.engine_data.regs.cur[rm];
    if is_byte {
        let old = arm9_bus::read_8::<CpuAccess, _>(emu, addr) as u32;
        arm9_bus::write_8::<CpuAccess, _>(emu, addr, src as u8);
        emu.arm9.engine_data.regs.cur[rd] = old;
    } else {
        let old = arm9_bus::read_32::<CpuAccess, _, false>(emu, addr).rotate_right((addr & 3) << 3);
        arm9_bus::write_32::<CpuAccess, _>(emu, addr, src);
        emu.arm9.engine_data.regs.cur[rd] = old;
    }
}

pub extern "C" fn arm7_swp(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    let is_byte = instr & (1 << 22) != 0;
    let rn = (instr >> 16 & 0xF) as usize;
    let rd = (instr >> 12 & 0xF) as usize;
    let rm = (instr & 0xF) as usize;
    let addr = emu.arm7.engine_data.regs.cur[rn];
    let src = emu.arm7.engine_data.regs.cur[rm];
    if is_byte {
        let old = arm7_bus::read_8::<CpuAccess, _>(emu, addr) as u32;
        arm7_bus::write_8::<CpuAccess, _>(emu, addr, src as u8);
        emu.arm7.engine_data.regs.cur[rd] = old;
    } else {
        let old = arm7_bus::read_32::<CpuAccess, _>(emu, addr).rotate_right((addr & 3) << 3);
        arm7_bus::write_32::<CpuAccess, _>(emu, addr, src);
        emu.arm7.engine_data.regs.cur[rd] = old;
    }
}

// --- MRS / MSR ---

pub extern "C" fn arm9_mrs(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    let spsr = instr & (1 << 22) != 0;
    let rd = (instr >> 12 & 0xF) as usize;
    let val = if spsr && emu.arm9.engine_data.regs.has_spsr() {
        emu.arm9.engine_data.regs.spsr.raw()
    } else {
        emu.arm9.engine_data.regs.cpsr.raw()
    };
    if rd != 15 {
        emu.arm9.engine_data.regs.cur[rd] = val;
    }
}

pub extern "C" fn arm7_mrs(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    let spsr = instr & (1 << 22) != 0;
    let rd = (instr >> 12 & 0xF) as usize;
    let val = if spsr && emu.arm7.engine_data.regs.has_spsr() {
        emu.arm7.engine_data.regs.spsr.raw()
    } else {
        emu.arm7.engine_data.regs.cpsr.raw()
    };
    if rd != 15 {
        emu.arm7.engine_data.regs.cur[rd] = val;
    }
}

pub extern "C" fn arm9_msr(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    let is_imm = instr & (1 << 25) != 0;
    let spsr = instr & (1 << 22) != 0;
    let mut value = if is_imm {
        (instr & 0xFF).rotate_right(instr >> 7 & 0x1E)
    } else {
        emu.arm9.engine_data.regs.cur[(instr & 0xF) as usize]
    };
    let mut mask = 0u32;
    if instr & (1 << 19) != 0 {
        mask |= 0xF800_0000;
    }
    if emu.arm9.engine_data.regs.is_in_priv_mode() && instr & (1 << 16) != 0 {
        mask |= 0x0000_00EF;
    }
    if spsr {
        if emu.arm9.engine_data.regs.has_spsr() {
            emu.arm9.engine_data.regs.spsr = Psr::from_raw(
                (emu.arm9.engine_data.regs.spsr.raw() & !mask) | (value & mask),
            );
        }
    } else {
        if mask & value & 0x20 != 0 {
            let pc = emu.arm9.engine_data.regs.cur[15];
            emu.diag.record(DiagId::CpuUnpredictable, 9, 1, pc, value);
            #[cfg(feature = "log")]
            slog::warn!(
                emu.arm9.logger,
                "MSR CPSR T bit change is unpredictable; ignoring T bit"
            );
            value &= !0x20;
        }
        let new_cpsr = Psr::from_raw((emu.arm9.engine_data.regs.cpsr.raw() & !mask) | (value & mask));
        set_cpsr_arm9(emu, new_cpsr);
    }
}

pub extern "C" fn arm7_msr(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    let is_imm = instr & (1 << 25) != 0;
    let spsr = instr & (1 << 22) != 0;
    let mut value = if is_imm {
        (instr & 0xFF).rotate_right(instr >> 7 & 0x1E)
    } else {
        emu.arm7.engine_data.regs.cur[(instr & 0xF) as usize]
    };
    let mut mask = 0u32;
    if instr & (1 << 19) != 0 {
        mask |= 0xF000_0000;
    }
    if emu.arm7.engine_data.regs.is_in_priv_mode() && instr & (1 << 16) != 0 {
        mask |= 0x0000_00EF;
    }
    if spsr {
        if emu.arm7.engine_data.regs.has_spsr() {
            emu.arm7.engine_data.regs.spsr = Psr::from_raw(
                (emu.arm7.engine_data.regs.spsr.raw() & !mask) | (value & mask),
            );
        }
    } else {
        if mask & value & 0x20 != 0 {
            let pc = emu.arm7.engine_data.regs.cur[15];
            emu.diag.record(DiagId::CpuUnpredictable, 7, 1, pc, value);
            #[cfg(feature = "log")]
            slog::warn!(
                emu.arm7.logger,
                "MSR CPSR T bit change is unpredictable; ignoring T bit"
            );
            value &= !0x20;
        }
        let new_cpsr = Psr::from_raw((emu.arm7.engine_data.regs.cpsr.raw() & !mask) | (value & mask));
        set_cpsr_arm7(emu, new_cpsr);
    }
}

// --- SWI & HLE BIOS ---

pub fn enter_hle_swi_arm9(emu: &mut Emu<Jit>, number: u8, return_addr: u32) {
    let spsr = emu.arm9.engine_data.regs.cpsr;
    let prev_mode = spsr.mode();
    emu.arm9
        .engine_data
        .regs
        .update_mode::<false>(prev_mode, Mode::SUPERVISOR);
    emu.arm9.engine_data.regs.cur[14] = return_addr;
    emu.arm9.engine_data.regs.spsr = spsr;

    emu.arm9.engine_data.regs.cur[13] = emu.arm9.engine_data.regs.cur[13].wrapping_sub(0x10);
    let base_addr = emu.arm9.engine_data.regs.cur[13];
    for (i, value) in [
        spsr.raw(),
        emu.arm9.engine_data.regs.cur[11],
        emu.arm9.engine_data.regs.cur[12],
        emu.arm9.engine_data.regs.cur[14],
    ]
    .into_iter()
    .enumerate()
    {
        arm9_bus::write_32::<CpuAccess, _>(emu, base_addr.wrapping_add((i << 2) as u32), value);
    }

    let new_cpsr = Psr::from_raw((spsr.raw() & 0x80) | 0x1F);
    emu.arm9.engine_data.regs.cur[11] = new_cpsr.raw();
    set_cpsr_arm9(emu, new_cpsr);

    let base_addr = emu.arm9.engine_data.regs.cur[13].wrapping_sub(8);
    emu.arm9.engine_data.regs.cur[13] = base_addr;
    for (i, reg) in [2_usize, 14].into_iter().enumerate() {
        let v = emu.arm9.engine_data.regs.cur[reg];
        arm9_bus::write_32::<CpuAccess, _>(emu, base_addr.wrapping_add((i << 2) as u32), v);
    }

    let r0_3 = emu.arm9.engine_data.regs.r0_3();
    hle_bios::arm9::handle_swi(emu, number, r0_3);
}

pub fn return_from_hle_swi_arm9(emu: &mut Emu<Jit>) {
    let base_addr = emu.arm9.engine_data.regs.cur[13];
    emu.arm9.engine_data.regs.cur[13] = base_addr.wrapping_add(8);
    for (i, reg) in [2_usize, 14].into_iter().enumerate() {
        emu.arm9.engine_data.regs.cur[reg] =
            arm9_bus::read_32::<CpuAccess, _, false>(emu, base_addr.wrapping_add((i << 2) as u32));
    }

    let prev_cpsr = emu.arm9.engine_data.regs.cpsr;
    emu.arm9.engine_data.regs.cpsr = prev_cpsr.with_mode(Mode::SUPERVISOR);
    emu.arm9
        .engine_data
        .regs
        .update_mode::<false>(prev_cpsr.mode(), Mode::SUPERVISOR);

    let base_addr = emu.arm9.engine_data.regs.cur[13];
    emu.arm9.engine_data.regs.cur[13] = base_addr.wrapping_add(0x10);
    emu.arm9.engine_data.regs.spsr =
        Psr::from_raw_masked::<true>(arm9_bus::read_32::<CpuAccess, _, false>(emu, base_addr));
    for (i, reg) in [11_usize, 12, 14].into_iter().enumerate() {
        emu.arm9.engine_data.regs.cur[reg] = arm9_bus::read_32::<CpuAccess, _, false>(
            emu,
            base_addr.wrapping_add(((i + 1) << 2) as u32),
        );
    }

    let lr = emu.arm9.engine_data.regs.cur[14];
    restore_spsr_arm9(emu);
    let thumb = emu.arm9.engine_data.regs.cpsr.thumb_state();
    emu.arm9.engine_data.regs.cur[15] = lr & !(3 >> thumb as u8);
}

pub fn enter_hle_swi_arm7(emu: &mut Emu<Jit>, number: u8, return_addr: u32) {
    let spsr = emu.arm7.engine_data.regs.cpsr;
    let prev_mode = spsr.mode();
    emu.arm7
        .engine_data
        .regs
        .update_mode::<false>(prev_mode, Mode::SUPERVISOR);
    emu.arm7.engine_data.regs.cur[14] = return_addr;
    emu.arm7.engine_data.regs.spsr = spsr;

    emu.arm7.engine_data.regs.cur[13] = emu.arm7.engine_data.regs.cur[13].wrapping_sub(0x10);
    let base_addr = emu.arm7.engine_data.regs.cur[13];
    for (i, value) in [
        spsr.raw(),
        emu.arm7.engine_data.regs.cur[11],
        emu.arm7.engine_data.regs.cur[12],
        emu.arm7.engine_data.regs.cur[14],
    ]
    .into_iter()
    .enumerate()
    {
        arm7_bus::write_32::<CpuAccess, _>(emu, base_addr.wrapping_add((i << 2) as u32), value);
    }

    let new_cpsr = Psr::from_raw((spsr.raw() & 0x80) | 0x1F);
    emu.arm7.engine_data.regs.cur[11] = new_cpsr.raw();
    set_cpsr_arm7(emu, new_cpsr);

    let base_addr = emu.arm7.engine_data.regs.cur[13].wrapping_sub(8);
    emu.arm7.engine_data.regs.cur[13] = base_addr;
    for (i, reg) in [2_usize, 14].into_iter().enumerate() {
        let v = emu.arm7.engine_data.regs.cur[reg];
        arm7_bus::write_32::<CpuAccess, _>(emu, base_addr.wrapping_add((i << 2) as u32), v);
    }

    let r0_3 = emu.arm7.engine_data.regs.r0_3();
    hle_bios::arm7::handle_swi(emu, number, r0_3);
}

pub fn return_from_hle_swi_arm7(emu: &mut Emu<Jit>) {
    let base_addr = emu.arm7.engine_data.regs.cur[13];
    emu.arm7.engine_data.regs.cur[13] = base_addr.wrapping_add(8);
    for (i, reg) in [2_usize, 14].into_iter().enumerate() {
        emu.arm7.engine_data.regs.cur[reg] =
            arm7_bus::read_32::<CpuAccess, _>(emu, base_addr.wrapping_add((i << 2) as u32));
    }

    let prev_cpsr = emu.arm7.engine_data.regs.cpsr;
    emu.arm7.engine_data.regs.cpsr = prev_cpsr.with_mode(Mode::SUPERVISOR);
    emu.arm7
        .engine_data
        .regs
        .update_mode::<false>(prev_cpsr.mode(), Mode::SUPERVISOR);

    let base_addr = emu.arm7.engine_data.regs.cur[13];
    emu.arm7.engine_data.regs.cur[13] = base_addr.wrapping_add(0x10);
    emu.arm7.engine_data.regs.spsr =
        Psr::from_raw_masked::<true>(arm7_bus::read_32::<CpuAccess, _>(emu, base_addr));
    for (i, reg) in [11_usize, 12, 14].into_iter().enumerate() {
        emu.arm7.engine_data.regs.cur[reg] =
            arm7_bus::read_32::<CpuAccess, _>(emu, base_addr.wrapping_add(((i + 1) << 2) as u32));
    }

    let lr = emu.arm7.engine_data.regs.cur[14];
    restore_spsr_arm7(emu);
    let thumb = emu.arm7.engine_data.regs.cpsr.thumb_state();
    emu.arm7.engine_data.regs.cur[15] = lr & !(3 >> thumb as u8);
}

pub fn enter_hle_irq_arm9(emu: &mut Emu<Jit>, from_user_code: bool, return_addr: u32) {
    if from_user_code {
        let prev_cpsr = emu.arm9.engine_data.regs.cpsr;
        emu.arm9.engine_data.regs.cpsr = prev_cpsr.with_mode(Mode::IRQ).with_irqs_disabled(true);
        emu.arm9.irqs.set_enabled_in_cpsr(false, ());
        emu.arm9
            .engine_data
            .regs
            .update_mode::<false>(prev_cpsr.mode(), Mode::IRQ);
        emu.arm9.engine_data.regs.spsr = prev_cpsr;
    }

    let base_addr = emu.arm9.engine_data.regs.cur[13].wrapping_sub(0x18);
    emu.arm9.engine_data.regs.cur[13] = base_addr;
    for (i, reg) in [0_usize, 1, 2, 3, 12].into_iter().enumerate() {
        let v = emu.arm9.engine_data.regs.cur[reg];
        arm9_bus::write_32::<CpuAccess, _>(emu, base_addr.wrapping_add((i << 2) as u32), v);
    }
    arm9_bus::write_32::<CpuAccess, _>(emu, base_addr.wrapping_add(0x14), return_addr);
    emu.arm9.engine_data.regs.cur[0] = hle_bios::arm9::handle_irq(emu);
}

fn return_from_hle_irq_arm9(emu: &mut Emu<Jit>) {
    let base_addr = emu.arm9.engine_data.regs.cur[13];
    emu.arm9.engine_data.regs.cur[13] = base_addr.wrapping_add(0x18);
    for (i, reg) in [0_usize, 1, 2, 3, 12, 14].into_iter().enumerate() {
        emu.arm9.engine_data.regs.cur[reg] =
            arm9_bus::read_32::<CpuAccess, _, false>(emu, base_addr.wrapping_add((i << 2) as u32));
    }
    let lr = emu.arm9.engine_data.regs.cur[14].wrapping_sub(4);
    restore_spsr_arm9(emu);
    let thumb = emu.arm9.engine_data.regs.cpsr.thumb_state();
    emu.arm9.engine_data.regs.cur[15] = lr & !(3 >> thumb as u8);
}

pub fn enter_hle_irq_arm7(emu: &mut Emu<Jit>, from_user_code: bool, return_addr: u32) {
    if from_user_code {
        let prev_cpsr = emu.arm7.engine_data.regs.cpsr;
        emu.arm7.engine_data.regs.cpsr = prev_cpsr.with_mode(Mode::IRQ).with_irqs_disabled(true);
        emu.arm7.irqs.set_enabled_in_cpsr(false, ());
        emu.arm7
            .engine_data
            .regs
            .update_mode::<false>(prev_cpsr.mode(), Mode::IRQ);
        emu.arm7.engine_data.regs.spsr = prev_cpsr;
    }

    let base_addr = emu.arm7.engine_data.regs.cur[13].wrapping_sub(0x18);
    emu.arm7.engine_data.regs.cur[13] = base_addr;
    for (i, reg) in [0_usize, 1, 2, 3, 12].into_iter().enumerate() {
        let v = emu.arm7.engine_data.regs.cur[reg];
        arm7_bus::write_32::<CpuAccess, _>(emu, base_addr.wrapping_add((i << 2) as u32), v);
    }
    arm7_bus::write_32::<CpuAccess, _>(emu, base_addr.wrapping_add(0x14), return_addr);
    emu.arm7.engine_data.regs.cur[0] = hle_bios::arm7::handle_irq(emu);
}

fn return_from_hle_irq_arm7(emu: &mut Emu<Jit>) {
    let base_addr = emu.arm7.engine_data.regs.cur[13];
    emu.arm7.engine_data.regs.cur[13] = base_addr.wrapping_add(0x18);
    for (i, reg) in [0_usize, 1, 2, 3, 12, 14].into_iter().enumerate() {
        emu.arm7.engine_data.regs.cur[reg] =
            arm7_bus::read_32::<CpuAccess, _>(emu, base_addr.wrapping_add((i << 2) as u32));
    }
    let lr = emu.arm7.engine_data.regs.cur[14].wrapping_sub(4);
    restore_spsr_arm7(emu);
    let thumb = emu.arm7.engine_data.regs.cpsr.thumb_state();
    emu.arm7.engine_data.regs.cur[15] = lr & !(3 >> thumb as u8);
}

pub extern "C" fn arm9_swi(emu: *mut Emu<Jit>, number: u32, cur_pc: u32, is_thumb: u32) {
    let emu = unsafe { &mut *emu };
    let return_addr = cur_pc.wrapping_add(if is_thumb != 0 { 2 } else { 4 });
    if emu.arm9.hle_bios_enabled() && emu.arm9.cp15.control().high_exc_vectors() {
        enter_hle_swi_arm9(emu, number as u8, return_addr);
        return;
    }
    let prev_cpsr = emu.arm9.engine_data.regs.cpsr;
    let new_cpsr = prev_cpsr
        .with_mode(Mode::SUPERVISOR)
        .with_thumb_state(false)
        .with_irqs_disabled(true);
    set_cpsr_arm9(emu, new_cpsr);
    emu.arm9.engine_data.regs.spsr = prev_cpsr;
    emu.arm9.engine_data.regs.cur[14] = return_addr;
    emu.arm9.engine_data.regs.cur[15] = emu.arm9.engine_data.exc_vectors_start | 0x08;
}

pub extern "C" fn arm7_swi(emu: *mut Emu<Jit>, number: u32, cur_pc: u32, is_thumb: u32) {
    let emu = unsafe { &mut *emu };
    let return_addr = cur_pc.wrapping_add(if is_thumb != 0 { 2 } else { 4 });
    if emu.arm7.hle_bios_enabled() {
        enter_hle_swi_arm7(emu, number as u8, return_addr);
        return;
    }
    let prev_cpsr = emu.arm7.engine_data.regs.cpsr;
    let new_cpsr = prev_cpsr
        .with_mode(Mode::SUPERVISOR)
        .with_thumb_state(false)
        .with_irqs_disabled(true);
    set_cpsr_arm7(emu, new_cpsr);
    emu.arm7.engine_data.regs.spsr = prev_cpsr;
    emu.arm7.engine_data.regs.cur[14] = return_addr;
    emu.arm7.engine_data.regs.cur[15] = 0x08;
}

// --- CP15 / CP14 ---

pub extern "C" fn arm9_mrc(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    if emu.arm9.engine_data.regs.is_in_priv_mode() && (instr >> 8 & 0xF) == 15 {
        let result = Cp15::read_reg(
            emu,
            (instr >> 21 & 7) as u8,
            (instr >> 16 & 0xF) as u8,
            (instr & 0xF) as u8,
            (instr >> 5 & 7) as u8,
        );
        let dst = (instr >> 12 & 0xF) as usize;
        if dst == 15 {
            let raw_cpsr = emu.arm9.engine_data.regs.cpsr.raw();
            emu.arm9.engine_data.regs.cpsr =
                Psr::from_raw((raw_cpsr & 0x0FFF_FFFF) | (result & 0xF000_0000));
        } else {
            emu.arm9.engine_data.regs.cur[dst] = result;
        }
    } else {
        let cur_pc = emu.arm9.engine_data.regs.cur[15];
        arm9_undef(emu, instr, cur_pc, 0);
    }
}

pub extern "C" fn arm9_mcr(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    if emu.arm9.engine_data.regs.is_in_priv_mode() && (instr >> 8 & 0xF) == 15 {
        let src = emu.arm9.engine_data.regs.cur[(instr >> 12 & 0xF) as usize];
        Cp15::write_reg(
            emu,
            (instr >> 21 & 7) as u8,
            (instr >> 16 & 0xF) as u8,
            (instr & 0xF) as u8,
            (instr >> 5 & 7) as u8,
            src,
        );
    } else {
        let cur_pc = emu.arm9.engine_data.regs.cur[15];
        arm9_undef(emu, instr, cur_pc, 0);
    }
}

pub extern "C" fn arm7_mrc(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    if (instr >> 8 & 0xF) == 14 {
        let cur_pc = emu.arm7.engine_data.regs.cur[15];
        let result = arm7_bus::read_32::<CpuAccess, _>(emu, cur_pc.wrapping_add(8));
        let dst = (instr >> 12 & 0xF) as usize;
        if dst == 15 {
            let raw_cpsr = emu.arm7.engine_data.regs.cpsr.raw();
            emu.arm7.engine_data.regs.cpsr =
                Psr::from_raw((raw_cpsr & 0x0FFF_FFFF) | (result & 0xF000_0000));
        } else {
            emu.arm7.engine_data.regs.cur[dst] = result;
        }
    } else {
        let cur_pc = emu.arm7.engine_data.regs.cur[15];
        arm7_undef(emu, instr, cur_pc, 0);
    }
}

pub extern "C" fn arm7_mcr(emu: *mut Emu<Jit>, instr: u32) {
    if (instr >> 8 & 0xF) != 14 {
        let cur_pc = unsafe { (&*emu).arm7.engine_data.0.regs.cur[15] };
        arm7_undef(emu, instr, cur_pc, 0);
    }
}

// --- DSP Multiply & Saturating Arithmetic (ARM9) ---

pub extern "C" fn arm9_dsp_mul(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    let opcode = instr >> 21 & 3;
    let x_top = instr & (1 << 5) != 0;
    let y_top = instr & (1 << 6) != 0;
    let rd = (instr >> 16 & 0xF) as usize;
    let rn = (instr >> 12 & 0xF) as usize;
    let rs = (instr >> 8 & 0xF) as usize;
    let rm = (instr & 0xF) as usize;

    let op1 = emu.arm9.engine_data.regs.cur[rm];
    let op2 = emu.arm9.engine_data.regs.cur[rs];
    let half1 = if x_top { (op1 >> 16) as i16 } else { op1 as i16 } as i32;
    let half2 = if y_top { (op2 >> 16) as i16 } else { op2 as i16 } as i32;

    match opcode {
        0 => {
            // SMLAxy
            let prod = half1.wrapping_mul(half2);
            let acc = emu.arm9.engine_data.regs.cur[rn] as i32;
            let (res, overflow) = prod.overflowing_add(acc);
            emu.arm9.engine_data.regs.cur[rd] = res as u32;
            if overflow {
                emu.arm9.engine_data.regs.cpsr.set_sticky_overflow(true);
            }
        }
        1 => {
            // SMLAWy / SMULWy
            let prod = ((op1 as i32 as i64) * (half2 as i64)) >> 16;
            if instr & (1 << 5) != 0 {
                emu.arm9.engine_data.regs.cur[rd] = prod as u32;
            } else {
                let acc = emu.arm9.engine_data.regs.cur[rn] as i32;
                let (res, overflow) = (prod as i32).overflowing_add(acc);
                emu.arm9.engine_data.regs.cur[rd] = res as u32;
                if overflow {
                    emu.arm9.engine_data.regs.cpsr.set_sticky_overflow(true);
                }
            }
        }
        2 => {
            // SMLALxy
            let prod = (half1 as i64) * (half2 as i64);
            let acc = ((emu.arm9.engine_data.regs.cur[rd] as u64) << 32)
                | (emu.arm9.engine_data.regs.cur[rn] as u64);
            let res = (acc as i64).wrapping_add(prod) as u64;
            emu.arm9.engine_data.regs.cur[rn] = res as u32;
            emu.arm9.engine_data.regs.cur[rd] = (res >> 32) as u32;
        }
        _ => {
            // SMULxy
            emu.arm9.engine_data.regs.cur[rd] = half1.wrapping_mul(half2) as u32;
        }
    }
}

pub extern "C" fn arm9_qaddsub(emu: *mut Emu<Jit>, instr: u32) {
    let emu = unsafe { &mut *emu };
    let sub = instr & (1 << 21) != 0;
    let doubled = instr & (1 << 22) != 0;
    let rn = (instr >> 16 & 0xF) as usize;
    let rd = (instr >> 12 & 0xF) as usize;
    let rm = (instr & 0xF) as usize;

    let lhs = emu.arm9.engine_data.regs.cur[rm] as i32;
    let mut rhs = emu.arm9.engine_data.regs.cur[rn] as i32;
    let mut sat = false;
    if doubled {
        let (d, ov) = rhs.overflowing_mul(2);
        if ov {
            sat = true;
            rhs = if rhs < 0 { i32::MIN } else { i32::MAX };
        } else {
            rhs = d;
        }
    }
    let (res, ov) = if sub {
        lhs.overflowing_sub(rhs)
    } else {
        lhs.overflowing_add(rhs)
    };
    let final_res = if ov {
        sat = true;
        if sub {
            if lhs < 0 { i32::MIN } else { i32::MAX }
        } else {
            if lhs < 0 { i32::MIN } else { i32::MAX }
        }
    } else {
        res
    };
    emu.arm9.engine_data.regs.cur[rd] = final_res as u32;
    if sat {
        emu.arm9.engine_data.regs.cpsr.set_sticky_overflow(true);
    }
}

// --- Undefined / HLE BIOS / DLDI ---

pub extern "C" fn arm9_undef(emu: *mut Emu<Jit>, instr: u32, cur_pc: u32, is_thumb: u32) {
    let emu = unsafe { &mut *emu };
    let thumb = is_thumb != 0;
    if !thumb
        && (instr & hle_bios::arm9::BIOS_CALL_INSTR_MASK) == hle_bios::arm9::BIOS_CALL_INSTR
        && emu.arm9.hle_bios_enabled()
    {
        match (instr & 0xF) as u8 {
            0 => {
                hle_bios::arm9::resume_intr_wait(emu);
                return;
            }
            1 => {
                let lr = emu.arm9.engine_data.regs.cur[14];
                enter_hle_irq_arm9(emu, false, lr);
                return;
            }
            2 => {
                return_from_hle_irq_arm9(emu);
                return;
            }
            3 => {
                hle_bios::arm9::handle_undefined_instr(emu);
                return;
            }
            4 => {
                let return_addr = emu.arm9.engine_data.regs.cur[14];
                let number = arm9_bus::read_8::<CpuAccess, _>(emu, return_addr.wrapping_sub(2));
                enter_hle_swi_arm9(emu, number, return_addr);
                return;
            }
            _ => {}
        }
    } else if !thumb && (instr & dldi::CALL_INSTR_MASK) == dldi::CALL_INSTR && emu.dldi.is_some() {
        let function = (instr & 0xF) as u8;
        if function < dldi::CALL_INSTR_FUNCTIONS {
            let args = [
                emu.arm9.engine_data.regs.cur[0],
                emu.arm9.engine_data.regs.cur[1],
                emu.arm9.engine_data.regs.cur[2],
            ];
            emu.arm9.engine_data.regs.cur[0] =
                dldi::handle_call_instr_function::<Jit, true>(emu, function, args) as u32;
            let lr = emu.arm9.engine_data.regs.cur[14];
            let t = lr & 1 != 0;
            emu.arm9.engine_data.regs.cpsr.set_thumb_state(t);
            emu.arm9.engine_data.regs.cur[15] = lr & !(3 >> t as u8);
            return;
        }
    }

    emu.diag
        .record(DiagId::CpuUndefInstr, 9, instr, cur_pc, instr);
    #[cfg(feature = "log")]
    slog::warn!(
        emu.arm9.logger,
        "Undefined instruction {instr:#010X} @ {cur_pc:#010X} ({} state, JIT)",
        if thumb { "Thumb" } else { "ARM" },
    );
    let prev_cpsr = emu.arm9.engine_data.regs.cpsr;
    let new_cpsr = prev_cpsr
        .with_mode(Mode::UNDEFINED)
        .with_thumb_state(false)
        .with_irqs_disabled(true);
    set_cpsr_arm9(emu, new_cpsr);
    emu.arm9.engine_data.regs.spsr = prev_cpsr;
    emu.arm9.engine_data.regs.cur[14] = cur_pc.wrapping_add(if thumb { 2 } else { 4 });
    emu.arm9.engine_data.regs.cur[15] = emu.arm9.engine_data.exc_vectors_start | 0x04;
}

pub extern "C" fn arm7_undef(emu: *mut Emu<Jit>, instr: u32, cur_pc: u32, is_thumb: u32) {
    let emu = unsafe { &mut *emu };
    let thumb = is_thumb != 0;
    if !thumb
        && (instr & hle_bios::arm7::BIOS_CALL_INSTR_MASK) == hle_bios::arm7::BIOS_CALL_INSTR
        && emu.arm7.hle_bios_enabled()
    {
        match (instr & 0xF) as u8 {
            0 => {
                hle_bios::arm7::resume_intr_wait(emu);
                return;
            }
            1 => {
                let lr = emu.arm7.engine_data.regs.cur[14];
                enter_hle_irq_arm7(emu, false, lr);
                return;
            }
            2 => {
                return_from_hle_irq_arm7(emu);
                return;
            }
            3 => {
                hle_bios::arm7::handle_undefined_instr(emu);
                return;
            }
            4 => {
                let return_addr = emu.arm7.engine_data.regs.cur[14];
                let number = arm7_bus::read_8::<CpuAccess, _>(emu, return_addr.wrapping_sub(2));
                enter_hle_swi_arm7(emu, number, return_addr);
                return;
            }
            _ => {}
        }
    } else if !thumb && (instr & dldi::CALL_INSTR_MASK) == dldi::CALL_INSTR && emu.dldi.is_some() {
        let function = (instr & 0xF) as u8;
        if function < dldi::CALL_INSTR_FUNCTIONS {
            let args = [
                emu.arm7.engine_data.regs.cur[0],
                emu.arm7.engine_data.regs.cur[1],
                emu.arm7.engine_data.regs.cur[2],
            ];
            emu.arm7.engine_data.regs.cur[0] =
                dldi::handle_call_instr_function::<Jit, false>(emu, function, args) as u32;
            let lr = emu.arm7.engine_data.regs.cur[14];
            let t = lr & 1 != 0;
            emu.arm7.engine_data.regs.cpsr.set_thumb_state(t);
            emu.arm7.engine_data.regs.cur[15] = lr & !(3 >> t as u8);
            return;
        }
    }

    emu.diag
        .record(DiagId::CpuUndefInstr, 7, instr, cur_pc, instr);
    #[cfg(feature = "log")]
    slog::warn!(
        emu.arm7.logger,
        "Undefined instruction {instr:#010X} @ {cur_pc:#010X} ({} state, JIT)",
        if thumb { "Thumb" } else { "ARM" },
    );
    let prev_cpsr = emu.arm7.engine_data.regs.cpsr;
    let new_cpsr = prev_cpsr
        .with_mode(Mode::UNDEFINED)
        .with_thumb_state(false)
        .with_irqs_disabled(true);
    set_cpsr_arm7(emu, new_cpsr);
    emu.arm7.engine_data.regs.spsr = prev_cpsr;
    emu.arm7.engine_data.regs.cur[14] = cur_pc.wrapping_add(if thumb { 2 } else { 4 });
    emu.arm7.engine_data.regs.cur[15] = 0x04;
}

pub extern "C" fn arm9_spsr_to_cpsr(emu: *mut Emu<Jit>) {
    let emu = unsafe { &mut *emu };
    restore_spsr_arm9(emu);
}

pub extern "C" fn arm7_spsr_to_cpsr(emu: *mut Emu<Jit>) {
    let emu = unsafe { &mut *emu };
    restore_spsr_arm7(emu);
}
