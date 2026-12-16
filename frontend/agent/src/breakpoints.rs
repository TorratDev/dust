//! Breakpoints (exec hooks) and read/write watchpoints.
//!
//! Hooks are registered on the [`Session`] and survive [`Session::reset`]. When one fires, the
//! emulator stops mid-frame right after the instruction that triggered it (before the instruction
//! at a breakpoint's address runs; after the access that hit a watchpoint) and the session's hit
//! handler (see [`Session::set_hit_handler`]) is called once per hit, with the CPU registers and
//! the results of the reads registered with the hook. Emulation goes on when the handler returns.
//!
//! What triggers a hook:
//! - Accesses by the hook's CPU and by its DMA controller (DMA writes fire write watchpoints).
//!   The agent's own [`Session::read`]/[`Session::write`] never do.
//! - Main RAM (0x0200_0000-0x02FF_FFFF) is matched through its mirrors: a hook at 0x0200_1000
//!   also fires for 0x0240_1000 (with 4 MiB of RAM) and so on. Hits report the address as the CPU
//!   issued it. Other regions are matched exactly.
//!
//! The emulator side reuses dust-core's debugger hooks, as set up by the desktop GDB server
//! (`frontend/desktop/src/emu/gdb_server.rs`).

use crate::{
    memory::{self, Cpu, Regs},
    Error, Session,
};
use dust_core::{
    cpu::{
        debug::{
            BreakpointHook, MemWatchpointHook, MemWatchpointRwMask, MemWatchpointTriggerCause,
            MWLT_BYTES_PER_ENTRY_SHIFT,
        },
        interpreter::Interpreter,
    },
    emu::{self, RunOutput},
};
use std::{
    cell::RefCell,
    ops::ControlFlow,
    rc::Rc,
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

/// Largest write watchpoint, in bytes.
pub const MAX_WATCH_SIZE: u32 = 0x1_0000;
/// Largest total length of the reads registered with one hook, in bytes.
pub const MAX_HOOK_READ_LEN: u32 = 0x10_0000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemRange {
    pub addr: u32,
    pub len: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookKind {
    Breakpoint,
    WriteWatchpoint,
    ReadWatchpoint,
}

impl HookKind {
    fn rw_mask(self) -> MemWatchpointRwMask {
        match self {
            HookKind::ReadWatchpoint => MemWatchpointRwMask::READ,
            _ => MemWatchpointRwMask::WRITE,
        }
    }
}

/// A registered breakpoint or write watchpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hook {
    pub id: u32,
    pub kind: HookKind,
    pub cpu: Cpu,
    pub addr: u32,
    /// Watched bytes for watchpoints; 0 for breakpoints.
    pub size: u32,
    /// Read (in the hook's CPU address space) on every hit and sent with it.
    pub reads: Vec<MemRange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HookHit {
    /// 1, 2, 3... for every hit of the session, to tell hits apart (see
    /// [`Session::request_continue`]).
    pub seq: u64,
    pub id: u32,
    pub kind: HookKind,
    pub cpu: Cpu,
    /// Executed address for breakpoints, accessed address for watchpoints (aligned to the
    /// access size, as the CPU issued it).
    pub addr: u32,
    /// Bytes accessed by the store or load (1, 2 or 4); 0 for breakpoints.
    pub size: u32,
    /// For write watchpoints, the value stored, as the CPU passed it to the bus (zero-extended,
    /// as wide as the store). For read watchpoints, the memory contents right after the load; 0
    /// for breakpoints.
    pub value: u32,
    /// Frames finished before the hit.
    pub frame: u64,
    /// As [`Session::regs`] reports them: r15 reads ahead of the next instruction to execute.
    pub regs: Regs,
    /// Results of the hook's reads, in order.
    pub reads: Vec<Vec<u8>>,
}

/// Called on every hook hit; returning `ControlFlow::Break` aborts the running step with
/// [`Error::Interrupted`].
pub type HitHandler = Box<dyn FnMut(&mut Session, &HookHit) -> ControlFlow<()>>;

#[derive(Clone, Copy, Debug)]
enum Trigger {
    Exec { addr: u32 },
    Write { addr: u32, size: u8, value: u32 },
    Read { addr: u32, size: u8 },
}

/// State shared with the closures installed in the emulator.
#[derive(Default)]
struct Shared {
    /// Triggers since the last stop, per core.
    triggers: [Vec<Trigger>; 2],
}

#[derive(Default)]
pub(crate) struct Hooks {
    hooks: Vec<Hook>,
    next_id: u32,
    shared: Rc<RefCell<Shared>>,
    handler: Option<HitHandler>,
    /// The hit being handled, while the handler runs.
    current: Option<HookHit>,
    continue_requested: bool,
    /// Sequence number of the last hit.
    hit_seq: u64,
    /// Main RAM mirror mask of the emulator the hooks are installed in.
    main_mem_mask: u32,
    /// Hits at addresses none of the hooks watch, for the host (see `host.rs`).
    pub(crate) foreign: Vec<crate::ForeignStop>,
}

macro_rules! core_hooks {
    ($emu: expr, $shared: expr, $core: ident, $cpu: expr) => {{
        let shared = Rc::clone($shared);
        $emu.$core
            .set_breakpoint_hook(Some(BreakpointHook::new(Box::new(move |_emu, addr| {
                shared.borrow_mut().triggers[$cpu as usize].push(Trigger::Exec { addr });
                true
            }))));
        let shared = Rc::clone($shared);
        $emu.$core
            .set_mem_watchpoint_hook(Some(MemWatchpointHook::new(Box::new(
                move |_emu, addr, size, cause, value| {
                    let trigger = match cause {
                        MemWatchpointTriggerCause::Write => Trigger::Write { addr, size, value },
                        MemWatchpointTriggerCause::Read => Trigger::Read { addr, size },
                    };
                    shared.borrow_mut().triggers[$cpu as usize].push(trigger);
                    true
                },
            ))));
    }};
}

fn read_bytes(emu: &mut emu::Emu<Interpreter>, cpu: Cpu, range: MemRange) -> Vec<u8> {
    memory::read_unchecked(emu, cpu, range.addr, range.len)
}

/// Address of the instruction `cpu` executes next.
fn next_pc(emu: &emu::Emu<Interpreter>, cpu: Cpu) -> u32 {
    let regs = memory::regs(emu, cpu);
    let thumb = regs.cpsr & 1 << 5 != 0;
    regs.gprs[15].wrapping_sub(8 >> thumb as u8)
}

const MAIN_RAM_START: u32 = 0x0200_0000;
const MAIN_RAM_END: u64 = 0x0300_0000;

fn main_mem_mask(emu: &emu::Emu<Interpreter>) -> u32 {
    emu.main_mem_mask().get()
}

/// Every address the range `addr..addr + size` is visible at: its main RAM mirrors, or just
/// itself outside main RAM (or if it doesn't fit in one mirror).
fn mirrors(mask: u32, addr: u32, size: u32) -> Vec<u32> {
    let offset = addr.wrapping_sub(MAIN_RAM_START);
    if addr >> 24 != 0x02 || (offset & mask) as u64 + size as u64 > mask as u64 + 1 {
        return vec![addr];
    }
    let base = MAIN_RAM_START + (offset & mask);
    (0..)
        .map(|i| base as u64 + i as u64 * (mask as u64 + 1))
        .take_while(|&start| start + size as u64 <= MAIN_RAM_END)
        .map(|start| start as u32)
        .collect()
}

/// Key for comparing addresses across main RAM mirrors.
fn normalize(mask: u32, addr: u32) -> u64 {
    if addr >> 24 == 0x02 {
        (MAIN_RAM_START + (addr.wrapping_sub(MAIN_RAM_START) & mask)) as u64
    } else {
        addr as u64
    }
}

fn add_breakpoint(emu: &mut emu::Emu<Interpreter>, cpu: Cpu, addr: u32) {
    for addr in mirrors(main_mem_mask(emu), addr, 4) {
        match cpu {
            Cpu::Arm9 => emu.arm9.add_breakpoint(addr),
            Cpu::Arm7 => emu.arm7.add_breakpoint(addr),
        }
    }
}

fn remove_breakpoint(emu: &mut emu::Emu<Interpreter>, cpu: Cpu, addr: u32) {
    for addr in mirrors(main_mem_mask(emu), addr, 4) {
        match cpu {
            Cpu::Arm9 => emu.arm9.remove_breakpoint(addr),
            Cpu::Arm7 => emu.arm7.remove_breakpoint(addr),
        }
    }
}

/// Largest chunk the core's watchpoint table takes in one call (one table entry).
const WATCH_CHUNK: u32 = 1 << MWLT_BYTES_PER_ENTRY_SHIFT;

/// Watches or unwatches `size` bytes from `addr` (and their mirrors) in naturally aligned chunks
/// of up to [`WATCH_CHUNK`] bytes.
fn watch_range(
    emu: &mut emu::Emu<Interpreter>,
    cpu: Cpu,
    addr: u32,
    size: u32,
    rw: MemWatchpointRwMask,
    add: bool,
) {
    for start in mirrors(main_mem_mask(emu), addr, size) {
        let (mut addr, end) = (start as u64, start as u64 + size as u64);
        while addr < end {
            let mut chunk = WATCH_CHUNK as u64;
            while addr % chunk != 0 || addr + chunk > end {
                chunk >>= 1;
            }
            let (a, c) = (addr as u32, chunk as u8);
            match (cpu, add) {
                (Cpu::Arm9, true) => emu.arm9.add_mem_watchpoint(a, c, rw),
                (Cpu::Arm9, false) => emu.arm9.remove_mem_watchpoint(a, c, rw),
                (Cpu::Arm7, true) => emu.arm7.add_mem_watchpoint(a, c, rw),
                (Cpu::Arm7, false) => emu.arm7.remove_mem_watchpoint(a, c, rw),
            }
            addr += chunk;
        }
    }
}

fn overlaps(start: u64, len: u32, other_start: u64, other_len: u32) -> bool {
    start < other_start + other_len as u64 && other_start < start + len as u64
}

/// The parts of `start..start + len` not covered by any of `others` (`(start, len)` pairs).
fn uncovered(start: u64, len: u32, mut others: Vec<(u64, u32)>) -> Vec<(u64, u32)> {
    others.sort_unstable();
    let (mut pos, end) = (start, start + len as u64);
    let mut gaps = Vec::new();
    for (other_start, other_len) in others {
        let other_end = other_start + other_len as u64;
        if other_end <= pos || other_start >= end {
            continue;
        }
        if other_start > pos {
            gaps.push((pos, (other_start - pos) as u32));
        }
        pos = pos.max(other_end);
    }
    if pos < end {
        gaps.push((pos, (end - pos) as u32));
    }
    gaps
}

fn check_reads(reads: &[MemRange]) -> Result<(), Error> {
    let total: u64 = reads.iter().map(|range| range.len as u64).sum();
    if total > MAX_HOOK_READ_LEN as u64 {
        return Err(Error::InvalidHook(format!(
            "reads total {total} B, more than {MAX_HOOK_READ_LEN} B"
        )));
    }
    Ok(())
}

impl Hooks {
    /// Installs the hook closures and every registered hook in a freshly built emulator.
    pub(crate) fn install(&mut self, emu: &mut emu::Emu<Interpreter>) {
        *self.shared.borrow_mut() = Shared::default();
        self.main_mem_mask = main_mem_mask(emu);
        core_hooks!(emu, &self.shared, arm9, Cpu::Arm9);
        core_hooks!(emu, &self.shared, arm7, Cpu::Arm7);
        for hook in &self.hooks {
            match hook.kind {
                HookKind::Breakpoint => add_breakpoint(emu, hook.cpu, hook.addr),
                HookKind::WriteWatchpoint | HookKind::ReadWatchpoint => watch_range(
                    emu,
                    hook.cpu,
                    hook.addr,
                    hook.size,
                    hook.kind.rw_mask(),
                    true,
                ),
            }
        }
        // Breakpoints added to an emulator that persists them across state loads aren't added
        // again; make sure the core looks for the next one from the current PC.
        emu.arm9.refresh_next_breakpoint();
        emu.arm7.refresh_next_breakpoint();
    }

    fn add(&mut self, hook: Hook) -> u32 {
        self.next_id += 1;
        let id = self.next_id;
        self.hooks.push(Hook { id, ..hook });
        id
    }
}

impl Hooks {
    /// Whether one of the session's hooks fired since the last stop was handled.
    pub(crate) fn has_triggers(&self) -> bool {
        self.shared
            .borrow()
            .triggers
            .iter()
            .any(|triggers| !triggers.is_empty())
    }
}

impl Session {
    pub(crate) fn check_not_stopped(&self) -> Result<(), Error> {
        if self.hooks.current.is_some() {
            return Err(Error::StoppedAtHook);
        }
        Ok(())
    }

    /// Stops before `cpu` executes the instruction at `addr` (bit 0 is ignored, so Thumb addresses
    /// may have it set). Returns the hook id.
    pub fn break_add(&mut self, cpu: Cpu, addr: u32, reads: Vec<MemRange>) -> Result<u32, Error> {
        check_reads(&reads)?;
        let addr = addr & !1;
        add_breakpoint(self.ds_emu_mut()?, cpu, addr);
        Ok(self.hooks.add(Hook {
            id: 0,
            kind: HookKind::Breakpoint,
            cpu,
            addr,
            size: 0,
            reads,
        }))
    }

    /// Stops after `cpu` (or a DMA transfer of its DMA controller) stores to any of the `size`
    /// bytes from `addr`. Returns the hook id.
    pub fn watch_write_add(
        &mut self,
        cpu: Cpu,
        addr: u32,
        size: u32,
        reads: Vec<MemRange>,
    ) -> Result<u32, Error> {
        self.watch_add(HookKind::WriteWatchpoint, cpu, addr, size, reads)
    }

    /// Stops after `cpu` (or a DMA transfer of its DMA controller) loads from any of the `size`
    /// bytes from `addr`. Returns the hook id.
    pub fn watch_read_add(
        &mut self,
        cpu: Cpu,
        addr: u32,
        size: u32,
        reads: Vec<MemRange>,
    ) -> Result<u32, Error> {
        self.watch_add(HookKind::ReadWatchpoint, cpu, addr, size, reads)
    }

    fn watch_add(
        &mut self,
        kind: HookKind,
        cpu: Cpu,
        addr: u32,
        size: u32,
        reads: Vec<MemRange>,
    ) -> Result<u32, Error> {
        if size == 0 || size > MAX_WATCH_SIZE {
            return Err(Error::InvalidHook(format!(
                "watchpoint size must be 1 to {MAX_WATCH_SIZE} B, got {size}"
            )));
        }
        if addr.checked_add(size - 1).is_none() {
            return Err(Error::InvalidHook(
                "watchpoint range wraps around the address space".to_owned(),
            ));
        }
        check_reads(&reads)?;
        watch_range(self.ds_emu_mut()?, cpu, addr, size, kind.rw_mask(), true);
        Ok(self.hooks.add(Hook {
            id: 0,
            kind,
            cpu,
            addr,
            size,
            reads,
        }))
    }

    fn hook_remove(&mut self, id: u32, kind: HookKind) -> Result<(), Error> {
        let i = self
            .hooks
            .hooks
            .iter()
            .position(|hook| hook.id == id && hook.kind == kind)
            .ok_or(Error::NoSuchHook(id))?;
        let hook = self.hooks.hooks.remove(i);
        let others = || {
            self.hooks
                .hooks
                .iter()
                .filter(|other| other.kind == kind && other.cpu == hook.cpu)
        };
        match kind {
            HookKind::Breakpoint => {
                let mask = self.hooks.main_mem_mask;
                if !others().any(|other| normalize(mask, other.addr) == normalize(mask, hook.addr))
                {
                    remove_breakpoint(self.ds_emu_mut()?, hook.cpu, hook.addr);
                }
            }
            HookKind::WriteWatchpoint | HookKind::ReadWatchpoint => {
                // The emulator tracks watched bytes, not watchpoints: only unwatch the bytes no
                // other watchpoint of the same kind still covers (compared across mirrors, so
                // unwatching one mirror range keeps another that overlaps it).
                let mask = self.hooks.main_mem_mask;
                let others: Vec<_> = others()
                    .map(|other| (normalize(mask, other.addr), other.size))
                    .collect();
                let start = normalize(mask, hook.addr);
                let base = start as i64 - hook.addr as i64;
                let gaps = uncovered(start, hook.size, others);
                let emu = self.ds_emu_mut()?;
                for (gap_start, gap_len) in gaps {
                    let addr = (gap_start as i64 - base) as u32;
                    watch_range(emu, hook.cpu, addr, gap_len, kind.rw_mask(), false);
                }
            }
        }
        Ok(())
    }

    pub fn break_remove(&mut self, id: u32) -> Result<(), Error> {
        self.hook_remove(id, HookKind::Breakpoint)
    }

    pub fn watch_write_remove(&mut self, id: u32) -> Result<(), Error> {
        self.hook_remove(id, HookKind::WriteWatchpoint)
    }

    pub fn watch_read_remove(&mut self, id: u32) -> Result<(), Error> {
        self.hook_remove(id, HookKind::ReadWatchpoint)
    }

    /// Registered breakpoints and watchpoints, oldest first.
    pub fn hooks(&self) -> &[Hook] {
        &self.hooks.hooks
    }

    /// Sets the function called on every hook hit. Without one, hits are ignored.
    /// Installs the session's hook closures and adds its breakpoints and watchpoints to the
    /// emulator again, after a host's debugger cleared them (the desktop's GDB server does on
    /// detaching).
    pub fn restore_hooks(&mut self) {
        if let crate::session::CoreBackend::Ds(emu) = &mut self.backend {
            self.hooks.install(emu);
        }
    }

    pub fn set_hit_handler(&mut self, handler: Option<HitHandler>) {
        self.hooks.handler = handler;
    }

    /// The hit being handled, while the hit handler runs.
    pub fn current_hit(&self) -> Option<&HookHit> {
        self.hooks.current.as_ref()
    }

    /// Asks a waiting hit handler to let emulation go on (see [`Session::take_continue`]); fails
    /// unless the session is stopped at a hit. With `seq`, fails with [`Error::NotCurrentHit`]
    /// unless the current hit is that one, so a listener that fell behind can't resume a later
    /// hit it hasn't seen.
    pub fn request_continue(&mut self, seq: Option<u64>) -> Result<(), Error> {
        let Some(current) = &self.hooks.current else {
            return Err(Error::NotStopped);
        };
        if let Some(seq) = seq {
            if seq != current.seq {
                return Err(Error::NotCurrentHit {
                    requested: seq,
                    current: current.seq,
                });
            }
        }
        self.hooks.continue_requested = true;
        Ok(())
    }

    /// Whether [`Session::request_continue`] was called since the current hit started, clearing
    /// the request.
    pub fn take_continue(&mut self) -> bool {
        std::mem::take(&mut self.hooks.continue_requested)
    }

    /// Emulates until the current frame finishes, handling hook hits on the way.
    pub(crate) fn run_frame(&mut self) -> Result<(), Error> {
        if let crate::session::CoreBackend::Console {
            core, last_frame, ..
        } = &mut self.backend
        {
            let start = Instant::now();
            let outcome = core
                .run_frame(last_frame)
                .map_err(|e| Error::InvalidRom(e.to_string()))?;
            self.stats.record_frame(start.elapsed());
            return match outcome {
                emu_api::FrameOutcome::Finished => Ok(()),
                emu_api::FrameOutcome::Shutdown => Err(Error::Shutdown),
            };
        }
        self.check_not_stopped()?;
        self.logs.frame.store(self.frame, Ordering::Relaxed);
        // Emulation time only: time stopped at hooks doesn't count towards the frame's stats.
        let mut emulation_time = Duration::ZERO;
        loop {
            // Effectively unlimited cycles (unless a step host limits them): unlike `Emu::run`,
            // this resumes mid-frame correctly after a stop.
            let start = Instant::now();
            let output = self.host_run();
            emulation_time += start.elapsed();
            match output {
                RunOutput::FrameFinished => {
                    self.stats.record_frame(emulation_time);
                    return Ok(());
                }
                RunOutput::Shutdown => return Err(Error::Shutdown),
                RunOutput::StoppedByDebugHook => {
                    let own = self.hooks.has_triggers();
                    if own {
                        self.handle_stop()?;
                    }
                    // A stop at the host debugger's own hooks.
                    if !own || !self.hooks.foreign.is_empty() {
                        self.host_stopped(output)?;
                    }
                }
                RunOutput::CyclesOver(_) => self.host_stopped(output)?,
            }
        }
    }

    fn hits_for(&mut self, cpu: Cpu, trigger: Trigger) -> Vec<HookHit> {
        let emu = match &mut self.backend {
            crate::session::CoreBackend::Ds(emu) => emu,
            crate::session::CoreBackend::Console { .. } => return Vec::new(),
        };
        let regs = memory::regs(emu, cpu);
        let (kind, addr, size, value) = match trigger {
            Trigger::Exec { addr } => (HookKind::Breakpoint, addr, 0, 0),
            Trigger::Write { addr, size, value } => {
                (HookKind::WriteWatchpoint, addr, size as u32, value)
            }
            Trigger::Read { addr, size } => {
                // The load has completed by the time the emulator stops.
                let bytes = read_bytes(
                    emu,
                    cpu,
                    MemRange {
                        addr,
                        len: size as u32,
                    },
                );
                let value = bytes
                    .iter()
                    .rev()
                    .fold(0, |value, &byte| value << 8 | byte as u32);
                (HookKind::ReadWatchpoint, addr, size as u32, value)
            }
        };
        let mask = self.hooks.main_mem_mask;
        let matching: Vec<_> = self
            .hooks
            .hooks
            .iter()
            .filter(|hook| {
                hook.kind == kind
                    && hook.cpu == cpu
                    && match kind {
                        HookKind::Breakpoint => normalize(mask, hook.addr) == normalize(mask, addr),
                        _ => overlaps(
                            normalize(mask, hook.addr),
                            hook.size,
                            normalize(mask, addr),
                            size,
                        ),
                    }
            })
            .map(|hook| (hook.id, hook.reads.clone()))
            .collect();
        matching
            .into_iter()
            .map(|(id, reads)| {
                self.hooks.hit_seq += 1;
                let read_values = {
                    let crate::session::CoreBackend::Ds(emu) = &mut self.backend else {
                        unreachable!()
                    };
                    reads
                        .into_iter()
                        .map(|range| read_bytes(emu, cpu, range))
                        .collect()
                };
                HookHit {
                    seq: self.hooks.hit_seq,
                    id,
                    kind,
                    cpu,
                    addr,
                    size,
                    value,
                    frame: self.frame,
                    regs,
                    reads: read_values,
                }
            })
            .collect()
    }

    pub(crate) fn handle_stop(&mut self) -> Result<(), Error> {
        let mut hits = Vec::new();
        let mut exec_addrs = [None; 2];
        let mut foreign = [false; 2];
        for cpu in [Cpu::Arm9, Cpu::Arm7] {
            let triggers =
                std::mem::take(&mut self.hooks.shared.borrow_mut().triggers[cpu as usize]);
            for trigger in triggers {
                if let Trigger::Exec { addr } = trigger {
                    exec_addrs[cpu as usize] = Some(addr);
                }
                let trigger_hits = self.hits_for(cpu, trigger);
                if trigger_hits.is_empty() {
                    // Added to the emulator by the host's debugger, not by this session.
                    foreign[cpu as usize] = true;
                    let (kind, addr, size) = match trigger {
                        Trigger::Exec { addr } => (HookKind::Breakpoint, addr, 0),
                        Trigger::Write { addr, size, .. } => {
                            (HookKind::WriteWatchpoint, addr, size)
                        }
                        Trigger::Read { addr, size } => (HookKind::ReadWatchpoint, addr, size),
                    };
                    self.hooks.foreign.push(crate::ForeignStop {
                        cpu,
                        kind,
                        addr,
                        size,
                    });
                }
                hits.extend(trigger_hits);
            }
        }

        let mut result = Ok(());
        if let Some(mut handler) = self.hooks.handler.take() {
            for hit in hits {
                self.hooks.current = Some(hit.clone());
                self.hooks.continue_requested = false;
                let flow = handler(self, &hit);
                self.hooks.current = None;
                self.hooks.continue_requested = false;
                if flow.is_break() {
                    result = Err(Error::Interrupted);
                    break;
                }
            }
            // The handler may have set another one.
            self.hooks.handler.get_or_insert(handler);
        }

        // Resume the stopped cores (except those at a foreign hook, which the host resumes); one
        // stopped at a breakpoint skips the check of its next instruction if it's still at that
        // address, so it doesn't hit the same breakpoint again, unless the handler moved the PC.
        // The core clears the skip once any instruction runs, so if an IRQ is taken on resume the
        // handler's breakpoints still fire, and the breakpoint fires again once the CPU returns to
        // it.
        let crate::session::CoreBackend::Ds(emu) = &mut self.backend else {
            return Ok(());
        };
        let pcs = [next_pc(emu, Cpu::Arm9), next_pc(emu, Cpu::Arm7)];
        for (cpu, is_stopped, skip) in [
            (
                Cpu::Arm9,
                &mut emu.arm9.is_stopped,
                &mut emu.arm9.skip_next_breakpoint,
            ),
            (
                Cpu::Arm7,
                &mut emu.arm7.is_stopped,
                &mut emu.arm7.skip_next_breakpoint,
            ),
        ] {
            if *is_stopped {
                *is_stopped = foreign[cpu as usize];
                let pc = pcs[cpu as usize];
                *skip = (exec_addrs[cpu as usize] == Some(pc)).then_some(pc);
            }
        }
        result
    }
}
