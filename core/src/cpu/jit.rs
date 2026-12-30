pub mod cache;
mod compiler;
mod helpers;
mod state;

use super::{
    arm7::{self, Arm7},
    arm9::{self, Arm9, Event},
    bus::w_disable_flags,
    psr::{Mode, Psr},
    Arm7Data, Arm9Data, CoreData, Engine, Regs as EngineRegs, Schedule as _,
};
#[cfg(feature = "debugger-hooks")]
use super::debug;
use crate::{
    ds_slot::DsSlot,
    emu::Emu,
    gpu::engine_3d::Engine3d,
    utils::{schedule::RawTimestamp, Savestate},
};
use cache::{canonical_addr, BlockCache, PAGE_SHIFT};
use state::CpuState;

#[inline]
fn is_shared_smc_region(addr: u32) -> bool {
    matches!(addr >> 24, 0x02 | 0x03 | 0x06)
}

fn for_each_alias_page(addr: u32, mut f: impl FnMut(u32)) {
    match addr >> 24 {
        0x02 => {
            let off = addr & 0x003F_FFFF;
            for k in 0..4 {
                f(0x0200_0000 + off + k * 0x0040_0000);
            }
        }
        0x03 => {
            let off = addr & 0x0000_3FFF;
            let mut logical = 0x0300_0000 + off;
            while logical < 0x0400_0000 {
                f(logical);
                logical = logical.wrapping_add(0x0000_4000);
            }
        }
        0x06 => {
            let off = addr & 0x0001_FFFF;
            for k in 0..128 {
                f(0x0600_0000 + off + k * 0x0002_0000);
            }
        }
        _ => f(addr),
    }
}

pub(super) fn disable_code_pages(emu: &mut Emu<Jit>, is_arm9: bool, start: u32, end: u32) {
    let canonical_start = canonical_addr(start);
    let len = end.saturating_sub(start).max(1);
    let canonical_end = canonical_start.saturating_add(len);
    let shared = is_shared_smc_region(start);
    if is_arm9 || shared {
        let first4 = canonical_start >> 12;
        let last4 = canonical_end.saturating_sub(1) >> 12;
        for page in first4..=last4 {
            for_each_alias_page(page << 12, |logical| {
                emu.arm9
                    .cp15
                    .ptrs
                    .disable_write(logical, w_disable_flags::JIT);
            });
        }
    }
    let first16 = canonical_start >> PAGE_SHIFT;
    let last16 = canonical_end.saturating_sub(1) >> PAGE_SHIFT;
    for page in first16..=last16 {
        for_each_alias_page(page << PAGE_SHIFT, |logical| {
            if is_arm9 || shared {
                emu.arm9
                    .bus_ptrs
                    .disable_write(logical, w_disable_flags::JIT);
            }
            if !is_arm9 || shared {
                emu.arm7
                    .bus_ptrs
                    .disable_write(logical, w_disable_flags::JIT);
            }
        });
    }
}

pub(super) fn enable_code_page(emu: &mut Emu<Jit>, is_arm9: bool, canonical_page: u32) {
    let shared = is_shared_smc_region(canonical_page);
    if is_arm9 || shared {
        for sub in 0..4 {
            let page4 = canonical_addr(canonical_page + (sub << 12));
            for_each_alias_page(page4, |logical| {
                emu.arm9
                    .cp15
                    .ptrs
                    .enable_write(logical, w_disable_flags::JIT);
            });
        }
    }
    for_each_alias_page(canonical_page, |logical| {
        if is_arm9 || shared {
            emu.arm9
                .bus_ptrs
                .enable_write(logical, w_disable_flags::JIT);
        }
        if !is_arm9 || shared {
            emu.arm7
                .bus_ptrs
                .enable_write(logical, w_disable_flags::JIT);
        }
    });
}

#[derive(Savestate)]
pub struct Jit;

impl Engine for Jit {
    type GlobalData = ();
    type Arm7Data = Arm7State;
    type Arm9Data = Arm9State;

    fn into_data(self) -> (Self::GlobalData, Self::Arm7Data, Self::Arm9Data) {
        ((), Arm7State(CpuState::new(false)), Arm9State(CpuState::new(true)))
    }
}

#[repr(transparent)]
#[derive(Savestate)]
#[load(in_place_only)]
pub struct Arm9State(pub CpuState);

impl std::ops::Deref for Arm9State {
    type Target = CpuState;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Arm9State {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

#[repr(transparent)]
#[derive(Savestate)]
#[load(in_place_only)]
pub struct Arm7State(pub CpuState);

impl std::ops::Deref for Arm7State {
    type Target = CpuState;
    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Arm7State {
    #[inline]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl CoreData for Arm9State {
    type Engine = Jit;

    #[inline]
    fn setup(emu: &mut Emu<Jit>) {
        emu.arm9.engine_data.regs.cpsr.set_thumb_state(false);
        emu.arm9.engine_data.regs.cur[15] = 0xFFFF_0000;
    }

    fn setup_direct_boot(emu: &mut Emu<Jit>, entry_addr: u32) {
        emu.arm9.engine_data.0.setup_direct_boot(entry_addr, true);
    }

    fn post_load(emu: &mut Emu<Jit>) {
        emu.arm9.engine_data.cache.flush_all();
        emu.arm9
            .cp15
            .ptrs
            .enable_write_all(w_disable_flags::JIT);
        emu.arm9
            .bus_ptrs
            .enable_write_all(w_disable_flags::JIT);
    }

    #[inline]
    fn invalidate_word(&mut self, addr: u32) {
        self.cache.invalidate_word(addr);
    }

    #[inline]
    fn invalidate_word_range(&mut self, bounds: (u32, u32)) {
        self.cache.invalidate_word_range(bounds);
    }

    #[inline]
    fn jump(emu: &mut Emu<Jit>, addr: u32) {
        let thumb = addr & 1 != 0;
        emu.arm9.engine_data.regs.cpsr.set_thumb_state(thumb);
        emu.arm9.engine_data.regs.cur[15] = addr & !(3 >> thumb as u8);
    }

    #[inline]
    fn r15(&self) -> u32 {
        self.regs
            .cur[15]
            .wrapping_add(8 >> self.regs.cpsr.thumb_state() as u8)
    }

    #[inline]
    fn cpsr(&self) -> Psr {
        self.regs.cpsr
    }

    #[inline]
    fn set_cpsr(emu: &mut Emu<Jit>, value: Psr) {
        helpers::set_cpsr_arm9(emu, value);
    }

    #[inline]
    fn regs(&self) -> EngineRegs {
        let mut r = self.regs.to_engine_regs();
        r.gprs[15] = self.r15();
        r
    }

    #[inline]
    fn set_regs(emu: &mut Emu<Jit>, regs: &EngineRegs) {
        emu.arm9.engine_data.regs.set_from_engine_regs(regs);
        let thumb = emu.arm9.engine_data.regs.cpsr.thumb_state();
        emu.arm9.engine_data.regs.cur[15] = regs.gprs[15]
            .wrapping_sub(8 >> thumb as u8)
            & !(3 >> thumb as u8);
    }

    #[inline]
    fn jump_and_link(emu: &mut Emu<Jit>, addr: u32, lr: u32) {
        emu.arm9.engine_data.regs.cur[14] = lr;
        Self::jump(emu, addr);
    }

    #[inline]
    fn return_from_hle_swi(emu: &mut Emu<Jit>, r0_3: [u32; 4]) {
        emu.arm9.engine_data.regs.set_r0_3(r0_3);
        helpers::return_from_hle_swi_arm9(emu);
    }

    cfg_if::cfg_if! {
        if #[cfg(feature = "debugger-hooks")] {
            fn set_swi_hook(&mut self, _hook: &Option<debug::SwiHook<Jit>>) {}
            fn set_undef_hook(&mut self, _hook: &Option<debug::UndefHook<Jit>>) {}
            fn add_breakpoint(&mut self, _addr: u32) {}
            fn remove_breakpoint(&mut self, _addr: u32, _i: usize, _breakpoints: &[u32]) {}
            fn clear_breakpoints(&mut self) {}
            fn refresh_next_breakpoint(&mut self, _breakpoints: &[u32]) {}
            fn set_breakpoint_hook(&mut self, _hook: &Option<debug::BreakpointHook<Jit>>) {}
            fn set_mem_watchpoint_hook(&mut self, _hook: &Option<debug::MemWatchpointHook<Jit>>) {}
            fn add_mem_watchpoint(&mut self, _addr: u32, _size: u8, _rw: debug::MemWatchpointRwMask) {}
            fn remove_mem_watchpoint(&mut self, _addr: u32, _size: u8, _rw: debug::MemWatchpointRwMask) {}
            fn clear_mem_watchpoints(&mut self) {}
        }
    }
}

macro_rules! handle_arm9_pending_events {
    ($emu: expr, $handle_gx_fifo_stall: expr) => {
        while let Some((event, time)) = $emu.arm9.schedule.pop_pending_event() {
            match event {
                Event::DsSlotRomDataReady => DsSlot::handle_rom_data_ready($emu),
                Event::DsSlotSpiDataReady => $emu.ds_slot.handle_spi_data_ready(),
                Event::DivResultReady => $emu.arm9.div_engine.handle_result_ready(),
                Event::SqrtResultReady => $emu.arm9.sqrt_engine.handle_result_ready(),
                Event::Timer(i) => $emu.arm9.timers.handle_scheduled_overflow(
                    i,
                    time,
                    &mut $emu.arm9.schedule,
                    &mut $emu.arm9.irqs,
                ),
                Event::GxFifoStall => $handle_gx_fifo_stall,
                Event::Engine3dCommandFinished => Engine3d::process_next_command($emu),
            }
        }
    };
}

impl Arm9Data for Arm9State {
    #[inline]
    fn set_high_exc_vectors(&mut self, value: bool) {
        self.exc_vectors_start = if value { 0xFFFF_0000 } else { 0 };
    }

    #[inline]
    fn set_t_bit_load_disabled(&mut self, value: bool) {
        self.t_bit_load_disabled = value;
    }

    cfg_if::cfg_if! {
        if #[cfg(feature = "debugger-hooks")] {
            fn set_prefetch_abort_hook(&mut self, _hook: &Option<debug::PrefetchAbortHook<Jit>>) {}
            fn set_data_abort_hook(&mut self, _hook: &Option<debug::DataAbortHook<Jit>>) {}
        }
    }

    #[inline]
    fn run_stalled_until(emu: &mut Emu<Jit>, end_time: arm9::Timestamp) {
        emu.arm9.schedule.set_cur_time(end_time);
        handle_arm9_pending_events!(emu, {});
    }

    fn run_until(emu: &mut Emu<Jit>, end_time: arm9::Timestamp) {
        while emu.arm9.schedule.cur_time() < end_time {
            #[cfg(feature = "debugger-hooks")]
            if emu.arm9.is_stopped {
                return;
            }
            handle_arm9_pending_events!(emu, return);

            if !emu.arm9.engine_data.cache.pages_to_reenable.is_empty() {
                let pages = std::mem::take(&mut emu.arm9.engine_data.cache.pages_to_reenable);
                for page in pages {
                    if emu.arm9.engine_data.cache.has_page(page)
                        || emu.arm7.engine_data.cache.has_page(page)
                    {
                        continue;
                    }
                    enable_code_page(emu, true, page << PAGE_SHIFT);
                }
            }

            let target = emu.arm9.schedule.schedule().next_event_time().min(end_time);
            emu.arm9.schedule.set_target_time(target);

            if let Some(channel) = emu.arm9.dma.cur_channel() {
                Arm9::run_dma_transfer(emu, channel);
                continue;
            }

            if emu.arm9.irqs.triggered() {
                let prev_cpsr = emu.arm9.engine_data.regs.cpsr;
                let return_addr = emu.arm9.engine_data.regs.cur[15].wrapping_add(4);
                if emu.arm9.hle_bios_enabled() && emu.arm9.cp15.control().high_exc_vectors() {
                    helpers::enter_hle_irq_arm9(emu, true, return_addr);
                } else {
                    let new_cpsr = prev_cpsr
                        .with_mode(Mode::IRQ)
                        .with_thumb_state(false)
                        .with_irqs_disabled(true);
                    helpers::set_cpsr_arm9(emu, new_cpsr);
                    emu.arm9.engine_data.regs.spsr = prev_cpsr;
                    emu.arm9.engine_data.regs.cur[14] = return_addr;
                    emu.arm9.engine_data.regs.cur[15] = emu.arm9.engine_data.exc_vectors_start | 0x18;
                }
            } else if emu.arm9.irqs.halted() {
                emu.arm9.schedule.set_cur_time(target);
                continue;
            }

            while emu.arm9.schedule.cur_time() < target {
                if emu.arm9.irqs.triggered() || emu.arm9.irqs.halted() || emu.arm9.dma.cur_channel().is_some() {
                    break;
                }
                let pc = emu.arm9.engine_data.regs.cur[15];
                let thumb = emu.arm9.engine_data.regs.cpsr.thumb_state();
                let key = BlockCache::pack_key(pc, thumb);
                let block_fn = if let Some(f) = emu.arm9.engine_data.cache.get(key) {
                    f
                } else {
                    compiler::compile_block(emu, true, pc, thumb)
                };

                let remaining = target
                    .0
                    .saturating_sub(emu.arm9.schedule.cur_time().0)
                    .clamp(1, u32::MAX as u64) as u32;
                let ptrs_ptr: *const u8 = &*emu.arm9.cp15.ptrs as *const _ as *const u8;
                let timings_ptr: *const u8 =
                    &*emu.arm9.cp15.timings as *const _ as *const u8;
                let emu_ptr = emu as *mut Emu<Jit>;
                let state_ptr = core::ptr::addr_of_mut!(emu.arm9.engine_data.0);
                let cycles = block_fn(emu_ptr, state_ptr, ptrs_ptr, timings_ptr, remaining);
                if cycles == compiler::IDLE_SPIN_SENTINEL {
                    emu.arm9.schedule.set_cur_time(target);
                    break;
                }
                let new_time = emu.arm9.schedule.cur_time() + arm9::Timestamp(cycles as RawTimestamp);
                emu.arm9.schedule.set_cur_time(new_time);

                if emu.arm9.schedule.cur_time() >= emu.arm9.schedule.target_time() {
                    break;
                }
            }
        }
    }
}

impl CoreData for Arm7State {
    type Engine = Jit;

    #[inline]
    fn setup(emu: &mut Emu<Jit>) {
        emu.arm7.engine_data.regs.cpsr.set_thumb_state(false);
        emu.arm7.engine_data.regs.cur[15] = 0x0000_0000;
    }

    fn setup_direct_boot(emu: &mut Emu<Jit>, entry_addr: u32) {
        emu.arm7.engine_data.0.setup_direct_boot(entry_addr, false);
    }

    fn post_load(emu: &mut Emu<Jit>) {
        emu.arm7.engine_data.cache.flush_all();
        emu.arm7.bus_ptrs.enable_write_all(w_disable_flags::JIT);
    }

    #[inline]
    fn invalidate_word(&mut self, addr: u32) {
        self.cache.invalidate_word(addr);
    }

    #[inline]
    fn invalidate_word_range(&mut self, bounds: (u32, u32)) {
        self.cache.invalidate_word_range(bounds);
    }

    #[inline]
    fn jump(emu: &mut Emu<Jit>, addr: u32) {
        let thumb = addr & 1 != 0;
        emu.arm7.engine_data.regs.cpsr.set_thumb_state(thumb);
        emu.arm7.engine_data.regs.cur[15] = addr & !(3 >> thumb as u8);
    }

    #[inline]
    fn r15(&self) -> u32 {
        self.regs
            .cur[15]
            .wrapping_add(8 >> self.regs.cpsr.thumb_state() as u8)
    }

    #[inline]
    fn cpsr(&self) -> Psr {
        self.regs.cpsr
    }

    #[inline]
    fn set_cpsr(emu: &mut Emu<Jit>, value: Psr) {
        helpers::set_cpsr_arm7(emu, value);
    }

    #[inline]
    fn regs(&self) -> EngineRegs {
        let mut r = self.regs.to_engine_regs();
        r.gprs[15] = self.r15();
        r
    }

    #[inline]
    fn set_regs(emu: &mut Emu<Jit>, regs: &EngineRegs) {
        emu.arm7.engine_data.regs.set_from_engine_regs(regs);
        let thumb = emu.arm7.engine_data.regs.cpsr.thumb_state();
        emu.arm7.engine_data.regs.cur[15] = regs.gprs[15]
            .wrapping_sub(8 >> thumb as u8)
            & !(3 >> thumb as u8);
    }

    #[inline]
    fn jump_and_link(emu: &mut Emu<Jit>, addr: u32, lr: u32) {
        emu.arm7.engine_data.regs.cur[14] = lr;
        Self::jump(emu, addr);
    }

    #[inline]
    fn return_from_hle_swi(emu: &mut Emu<Jit>, r0_3: [u32; 4]) {
        emu.arm7.engine_data.regs.set_r0_3(r0_3);
        helpers::return_from_hle_swi_arm7(emu);
    }

    cfg_if::cfg_if! {
        if #[cfg(feature = "debugger-hooks")] {
            fn set_swi_hook(&mut self, _hook: &Option<debug::SwiHook<Jit>>) {}
            fn set_undef_hook(&mut self, _hook: &Option<debug::UndefHook<Jit>>) {}
            fn add_breakpoint(&mut self, _addr: u32) {}
            fn remove_breakpoint(&mut self, _addr: u32, _i: usize, _breakpoints: &[u32]) {}
            fn clear_breakpoints(&mut self) {}
            fn refresh_next_breakpoint(&mut self, _breakpoints: &[u32]) {}
            fn set_breakpoint_hook(&mut self, _hook: &Option<debug::BreakpointHook<Jit>>) {}
            fn set_mem_watchpoint_hook(&mut self, _hook: &Option<debug::MemWatchpointHook<Jit>>) {}
            fn add_mem_watchpoint(&mut self, _addr: u32, _size: u8, _rw: debug::MemWatchpointRwMask) {}
            fn remove_mem_watchpoint(&mut self, _addr: u32, _size: u8, _rw: debug::MemWatchpointRwMask) {}
            fn clear_mem_watchpoints(&mut self) {}
        }
    }
}

impl Arm7Data for Arm7State {
    #[inline]
    fn run_stalled_until(emu: &mut Emu<Jit>, end_time: arm7::Timestamp) {
        emu.arm7.schedule.set_cur_time(end_time);
        arm7::Schedule::handle_pending_events(emu);
    }

    fn run_until(emu: &mut Emu<Jit>, end_time: arm7::Timestamp) {
        while emu.arm7.schedule.cur_time() < end_time {
            #[cfg(feature = "debugger-hooks")]
            if emu.arm7.is_stopped {
                return;
            }
            arm7::Schedule::handle_pending_events(emu);

            if !emu.arm7.engine_data.cache.pages_to_reenable.is_empty() {
                let pages = std::mem::take(&mut emu.arm7.engine_data.cache.pages_to_reenable);
                for page in pages {
                    if emu.arm7.engine_data.cache.has_page(page)
                        || emu.arm9.engine_data.cache.has_page(page)
                    {
                        continue;
                    }
                    enable_code_page(emu, false, page << PAGE_SHIFT);
                }
            }

            let target = emu.arm7.schedule.schedule().next_event_time().min(end_time);
            emu.arm7.schedule.set_target_time(target);

            if let Some(channel) = emu.arm7.dma.cur_channel {
                Arm7::run_dma_transfer(emu, channel);
                continue;
            }

            if emu.arm7.irqs.triggered() {
                let prev_cpsr = emu.arm7.engine_data.regs.cpsr;
                let return_addr = emu.arm7.engine_data.regs.cur[15].wrapping_add(4);
                if emu.arm7.hle_bios_enabled() {
                    helpers::enter_hle_irq_arm7(emu, true, return_addr);
                } else {
                    let new_cpsr = prev_cpsr
                        .with_mode(Mode::IRQ)
                        .with_thumb_state(false)
                        .with_irqs_disabled(true);
                    helpers::set_cpsr_arm7(emu, new_cpsr);
                    emu.arm7.engine_data.regs.spsr = prev_cpsr;
                    emu.arm7.engine_data.regs.cur[14] = return_addr;
                    emu.arm7.engine_data.regs.cur[15] = 0x18;
                }
            } else if emu.arm7.irqs.halted() {
                emu.arm7.schedule.set_cur_time(target);
                continue;
            }

            while emu.arm7.schedule.cur_time() < target {
                if emu.arm7.irqs.triggered() || emu.arm7.irqs.halted() || emu.arm7.dma.cur_channel.is_some() {
                    break;
                }
                let pc = emu.arm7.engine_data.regs.cur[15];
                let thumb = emu.arm7.engine_data.regs.cpsr.thumb_state();
                let key = BlockCache::pack_key(pc, thumb);
                let block_fn = if let Some(f) = emu.arm7.engine_data.cache.get(key) {
                    f
                } else {
                    compiler::compile_block(emu, false, pc, thumb)
                };

                let remaining = target
                    .0
                    .saturating_sub(emu.arm7.schedule.cur_time().0)
                    .clamp(1, u32::MAX as u64) as u32;
                let ptrs_ptr: *const u8 = &*emu.arm7.bus_ptrs as *const _ as *const u8;
                let timings_ptr: *const u8 =
                    &*emu.arm7.bus_timings as *const _ as *const u8;
                let emu_ptr = emu as *mut Emu<Jit>;
                let state_ptr = core::ptr::addr_of_mut!(emu.arm7.engine_data.0);
                let cycles = block_fn(emu_ptr, state_ptr, ptrs_ptr, timings_ptr, remaining);
                if cycles == compiler::IDLE_SPIN_SENTINEL {
                    emu.arm7.schedule.set_cur_time(target);
                    break;
                }
                let new_time = emu.arm7.schedule.cur_time() + arm7::Timestamp(cycles as RawTimestamp);
                emu.arm7.schedule.set_cur_time(new_time);

                if emu.arm7.schedule.cur_time() >= emu.arm7.schedule.target_time() {
                    break;
                }
            }
        }
    }
}
