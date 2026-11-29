//! Step hosts (the desktop GUI showing agent steps) and breakpoints the host's own debugger adds
//! to the emulator, against the generated test ROM (see `breakpoints.rs` for its code).

mod common;

use common::test_rom;
use dust_agent::{Cpu, Error, ForeignStop, HookKind, MemRange, Session, SessionOptions, StepHost};
use dust_core::{
    cpu::interpreter::Interpreter,
    emu::{Emu, RunOutput},
};
use std::{cell::RefCell, ops::ControlFlow, rc::Rc};

const ARM9_ENTRY: u32 = 0x0200_0000;
const ARM9_STORE: u32 = 0x0200_0008;

#[derive(Default)]
struct Log {
    frames: Vec<u64>,
    runs: u32,
    stops: Vec<Vec<ForeignStop>>,
}

/// Records what it's called with; cancels after `cancel_after` frames.
struct Recorder {
    log: Rc<RefCell<Log>>,
    cancel_after: Option<usize>,
}

impl StepHost for Recorder {
    fn run(&mut self, emu: &mut Emu<Interpreter>) -> RunOutput {
        self.log.borrow_mut().runs += 1;
        let mut cycles = [1 << 60; 2];
        emu.run_with_cycles(&mut cycles)
    }

    fn frame_finished(&mut self, session: &mut Session) -> ControlFlow<()> {
        let mut log = self.log.borrow_mut();
        log.frames.push(session.status().frame);
        if self.cancel_after == Some(log.frames.len()) {
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    }

    fn stopped(&mut self, session: &mut Session, output: RunOutput) -> ControlFlow<()> {
        assert!(matches!(output, RunOutput::StoppedByDebugHook));
        let stops = session.take_foreign_stops();
        // The host's debugger resumes the CPU it stopped.
        assert!(session.emu().arm9.is_stopped);
        session.emu().arm9.is_stopped = false;
        self.log.borrow_mut().stops.push(stops);
        ControlFlow::Continue(())
    }
}

fn session_with_host(cancel_after: Option<usize>) -> (Session, Rc<RefCell<Log>>) {
    let mut session = Session::new(test_rom(), &SessionOptions::default()).unwrap();
    let log = Rc::new(RefCell::new(Log::default()));
    session.set_step_host(Some(Box::new(Recorder {
        log: Rc::clone(&log),
        cancel_after,
    })));
    (session, log)
}

#[test]
fn step_host_sees_every_frame() {
    let (mut session, log) = session_with_host(None);
    session.step(3).unwrap();
    session.press(dust_agent::Keys::A, 2).unwrap();
    let log = log.borrow();
    assert_eq!(log.frames, [1, 2, 3, 4, 5]);
    assert!(log.runs >= 5);
    assert!(log.stops.is_empty());
}

#[test]
fn step_host_can_cancel_a_step() {
    let (mut session, log) = session_with_host(Some(2));
    assert!(matches!(session.step(10), Err(Error::Cancelled)));
    assert_eq!(log.borrow().frames, [1, 2]);
    assert_eq!(session.status().frame, 2);
}

#[test]
fn host_breakpoints_stop_agent_steps() {
    let (mut session, log) = session_with_host(None);
    // A session breakpoint, and one the host's debugger adds to the emulator directly.
    let hits = Rc::new(RefCell::new(0));
    let hits_ = Rc::clone(&hits);
    session.set_hit_handler(Some(Box::new(move |_, _| {
        *hits_.borrow_mut() += 1;
        ControlFlow::Continue(())
    })));
    session
        .break_add(
            Cpu::Arm9,
            ARM9_ENTRY,
            vec![MemRange {
                addr: ARM9_ENTRY,
                len: 4,
            }],
        )
        .unwrap();
    session.emu().arm9.add_breakpoint(ARM9_STORE);
    session.emu().arm9.refresh_next_breakpoint();

    session.step(2).unwrap();
    assert_eq!(
        *hits.borrow(),
        1,
        "the session's own breakpoint still fires"
    );
    assert_eq!(
        log.borrow().stops,
        [vec![ForeignStop {
            cpu: Cpu::Arm9,
            kind: HookKind::Breakpoint,
            addr: ARM9_STORE,
            size: 0,
        }]],
    );
}

#[test]
fn without_a_host_foreign_breakpoints_are_skipped() {
    let mut session = Session::new(test_rom(), &SessionOptions::default()).unwrap();
    session.emu().arm9.add_breakpoint(ARM9_STORE);
    session.emu().arm9.refresh_next_breakpoint();
    session.step(2).unwrap();
    assert_eq!(session.status().frame, 2);
    assert!(session.take_foreign_stops().is_empty());
}
