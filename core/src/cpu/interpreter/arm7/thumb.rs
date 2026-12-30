mod data;
use data::*;
mod mem;
use mem::*;
mod branch;
use branch::*;
mod other;
use other::*;

use super::super::{
    common::{DpOpImm8Ty, DpOpRegTy, ShiftImmTy},
    Interpreter,
};
use crate::{cpu::Schedule as _, emu::Emu};

static INSTR_TABLE: [fn(&mut Emu<Interpreter>, u16); 0x400] =
    include!(concat!(env!("OUT_DIR"), "/interp_arm7_thumb.rs"));

#[inline]
pub fn handle_instr(emu: &mut Emu<Interpreter>, instr: u16) {
    if instr == 0xE7FE {
        let target = emu.arm7.schedule.target_time();
        emu.arm7.schedule.set_cur_time(target);
        return;
    }
    INSTR_TABLE[(instr >> 6) as usize](emu, instr);
}
