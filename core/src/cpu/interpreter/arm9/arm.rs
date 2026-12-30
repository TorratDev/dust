mod branch;
use branch::*;
mod data;
use data::*;
mod mem;
use mem::*;
mod other;
use other::*;

use super::{add_bus_cycles, prefetch_arm};
use crate::{
    cpu::{
        interpreter::{
            common::{DpOpTy, DpOperand, MiscAddressing, ShiftTy, WbAddressing, WbOffTy},
            Interpreter,
        },
        Schedule as _,
    },
    emu::Emu,
};

static INSTR_TABLE_COND: [fn(&mut Emu<Interpreter>, u32); 0x1000] =
    include!(concat!(env!("OUT_DIR"), "/interp_arm9_arm_cond.rs"));

static INSTR_TABLE_UNCOND: [fn(&mut Emu<Interpreter>, u32); 0x1000] =
    include!(concat!(env!("OUT_DIR"), "/interp_arm9_arm_uncond.rs"));

#[inline]
pub fn handle_instr(emu: &mut Emu<Interpreter>, instr: u32) {
    if instr == 0xEAFF_FFFE {
        let target = emu.arm9.schedule.target_time();
        emu.arm9.schedule.set_cur_time(target);
        return;
    }
    let cond = (instr >> 28) as u8;
    let index = ((instr >> 16 & 0xFF0) | (instr >> 4 & 0xF)) as usize;
    if cond == 0xF {
        INSTR_TABLE_UNCOND[index](emu, instr);
    } else if cond == 0xE || emu.arm9.engine_data.regs.cpsr.satisfies_condition(cond) {
        #[cfg(not(feature = "interp-pipeline"))]
        let skip_idle = super::maybe_skip_idle_loop(emu, instr);
        #[cfg(feature = "interp-pipeline")]
        let skip_idle = false;
        INSTR_TABLE_COND[index](emu, instr);
        if skip_idle {
            let target_time = emu.arm9.schedule.target_time();
            if emu.arm9.schedule.cur_time() < target_time {
                emu.arm9.schedule.set_cur_time(target_time);
            }
        }
    } else {
        add_bus_cycles(emu, 1);
        prefetch_arm::<true, true>(emu);
    }
}
