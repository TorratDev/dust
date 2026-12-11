use super::cache::BlockCache;
use crate::{
    cpu::{interpreter::Regs, psr::Mode},
    utils::Savestate,
};

#[repr(C)]
#[derive(Savestate)]
#[load(in_place_only)]
pub struct CpuState {
    pub regs: Regs,
    pub exc_vectors_start: u32,
    pub t_bit_load_disabled: bool,
    #[savestate(skip)]
    pub cache: BlockCache,
    #[cfg(feature = "debugger-hooks")]
    #[savestate(skip)]
    pub next_breakpoint_addr: u32,
}

impl CpuState {
    pub fn new(is_arm9: bool) -> Self {
        let mut regs = Regs::STARTUP;
        regs.cur[15] = if is_arm9 { 0xFFFF_0000 } else { 0x0000_0000 };
        CpuState {
            regs,
            exc_vectors_start: if is_arm9 { 0xFFFF_0000 } else { 0x0000_0000 },
            t_bit_load_disabled: false,
            cache: BlockCache::new(is_arm9),
            #[cfg(feature = "debugger-hooks")]
            next_breakpoint_addr: 0xFFFF_FFFF,
        }
    }

    pub fn setup_direct_boot(&mut self, entry_addr: u32, is_arm9: bool) {
        let prev_mode = self.regs.cpsr.mode();
        self.regs.cpsr.set_mode(Mode::SYSTEM);
        self.regs.update_mode::<false>(prev_mode, Mode::SYSTEM);
        for reg in 0..12 {
            self.regs.cur[reg] = 0;
        }
        self.regs.cur[12] = entry_addr;
        self.regs.cur[13] = if is_arm9 { 0x0300_2F7C } else { 0x0380_FD80 };
        self.regs.cur[14] = entry_addr;
        self.regs.r13_14_irq[0] = if is_arm9 { 0x0300_3F80 } else { 0x0380_FF80 };
        self.regs.r13_14_svc[0] = if is_arm9 { 0x0300_3FC0 } else { 0x0380_FFC0 };
        let thumb = entry_addr & 1 != 0;
        self.regs.cpsr.set_thumb_state(thumb);
        self.regs.cur[15] = entry_addr & !(3 >> thumb as u8);
    }
}
