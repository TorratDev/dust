//! Hooks for a host that shows a hosted session's agent steps as they run (the desktop GUI).
//!
//! Without a [`StepHost`], [`Session::step`] runs all its frames at once. With one, the host runs
//! each frame's emulation ([`StepHost::run`], so its own debugger can step and stop it), gets
//! every frame as it finishes ([`StepHost::frame_finished`], to present it, pace it and take human
//! input) and handles stops that aren't the session's ([`StepHost::stopped`]): its own debugger's
//! breakpoints and watchpoints ([`ForeignStop`]s) and other debugger hooks.

use crate::{session::CoreBackend, Cpu, Error, HookKind, Session};
use dust_core::{
    cpu::interpreter::Interpreter,
    emu::{Emu, RunOutput},
    utils::schedule::RawTimestamp,
};
use std::ops::ControlFlow;

/// A breakpoint or watchpoint hit that none of the session's hooks watch: one the host's own
/// debugger (such as the desktop's GDB server) added to the emulator. The CPU that hit it is left
/// stopped (`is_stopped`) for the host's debugger to resume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ForeignStop {
    pub cpu: Cpu,
    pub kind: HookKind,
    pub addr: u32,
    /// Access size in bytes (0 for breakpoints).
    pub size: u8,
}

/// See the [module docs](self). Returning `ControlFlow::Break` from a method cancels the running
/// step with [`Error::Cancelled`].
pub trait StepHost {
    /// Emulates until the current frame finishes or a debugger hook stops the emulator.
    fn run(&mut self, emu: &mut Emu<Interpreter>) -> RunOutput {
        let mut cycles: [RawTimestamp; 2] = [1 << 60; 2];
        emu.run_with_cycles(&mut cycles)
    }

    /// Called after every frame of an agent step (not of the host's own frames).
    fn frame_finished(&mut self, _session: &mut Session) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }

    /// Called when a step's emulation stopped for the host: `output` is `CyclesOver` or
    /// `StoppedByDebugHook`, with [`Session::take_foreign_stops`] holding the host's breakpoint and
    /// watchpoint hits, if any. The host resumes the stopped CPUs before returning `Continue`
    /// (or leaves them stopped, and emulation waits for them).
    fn stopped(&mut self, _session: &mut Session, _output: RunOutput) -> ControlFlow<()> {
        ControlFlow::Continue(())
    }
}

impl Session {
    /// Sets the host that runs and shows agent steps (see [`StepHost`]).
    pub fn set_step_host(&mut self, host: Option<Box<dyn StepHost>>) {
        self.step_host = host;
    }

    /// Takes the host debugger's breakpoint and watchpoint hits since the last call.
    pub fn take_foreign_stops(&mut self) -> Vec<ForeignStop> {
        std::mem::take(&mut self.hooks.foreign)
    }

    /// Runs the emulator through the step host, if any.
    pub(crate) fn host_run(&mut self) -> RunOutput {
        let CoreBackend::Ds(emu) = &mut self.backend else {
            return RunOutput::FrameFinished;
        };
        match &mut self.step_host {
            Some(host) => host.run(emu),
            None => {
                let mut cycles: [RawTimestamp; 2] = [1 << 60; 2];
                emu.run_with_cycles(&mut cycles)
            }
        }
    }

    /// Passes a stop that isn't the session's to the step host; without one, foreign stops are
    /// dropped and their CPUs resumed.
    pub(crate) fn host_stopped(&mut self, output: RunOutput) -> Result<(), Error> {
        let Some(mut host) = self.step_host.take() else {
            for stop in self.take_foreign_stops() {
                if let CoreBackend::Ds(emu) = &mut self.backend {
                    match stop.cpu {
                        Cpu::Arm9 => emu.arm9.is_stopped = false,
                        Cpu::Arm7 => emu.arm7.is_stopped = false,
                    }
                }
            }
            return Ok(());
        };
        let flow = host.stopped(self, output);
        self.step_host.get_or_insert(host);
        if flow.is_break() {
            return Err(Error::Cancelled);
        }
        Ok(())
    }

    /// Tells the step host that a step's frame finished.
    pub(crate) fn host_frame_finished(&mut self) -> Result<(), Error> {
        let Some(mut host) = self.step_host.take() else {
            return Ok(());
        };
        let flow = host.frame_finished(self);
        self.step_host.get_or_insert(host);
        if flow.is_break() {
            return Err(Error::Cancelled);
        }
        Ok(())
    }
}
