//! `Emu::run` with dust-core's `debugger-hooks` on (as dust-agent builds it): frontends that use
//! it, such as dust-desktop without the GDB or agent server, get these hooks whenever they are
//! built together with dust-agent.

mod common;

use dust_agent::{Session, SessionOptions};

#[test]
fn run_emulates_a_whole_frame_per_call() {
    let mut session = Session::new(common::test_rom(), &SessionOptions::default()).unwrap();
    let emu = session.emu();
    let mut prev = emu.schedule.cur_time().0;
    let mut frame_cycles = Vec::new();
    for _ in 0..3 {
        emu.run();
        let now = emu.schedule.cur_time().0;
        frame_cycles.push(now - prev);
        prev = now;
    }
    // A DS frame is 560190 ARM9 cycles; without the fix, every call after the first returned
    // after a single 64-cycle batch.
    assert_eq!(frame_cycles, [560_190; 3]);
}

/// `run_with_cycles` without a cycle budget (`[0, 0]`, as the desktop GDB server calls it)
/// clears the previous debug stop: after a breakpoint stop and resume, the next call runs until
/// the next stop or frame end instead of returning `StoppedByDebugHook` right away.
#[test]
fn run_with_cycles_without_budget_clears_the_previous_stop() {
    use dust_core::{cpu::debug::BreakpointHook, emu::RunOutput};

    let mut session = Session::new(common::test_rom(), &SessionOptions::default()).unwrap();
    let emu = session.emu();
    // Stop once, at the entry point's second instruction.
    let mut fired = false;
    emu.arm9
        .set_breakpoint_hook(Some(BreakpointHook::new(Box::new(move |_emu, _addr| {
            !std::mem::replace(&mut fired, true)
        }))));
    emu.arm9.add_breakpoint(0x0200_0004);
    assert!(matches!(
        emu.run_with_cycles(&mut [0, 0]),
        RunOutput::StoppedByDebugHook
    ));
    emu.arm9.is_stopped = false;
    emu.arm9.skip_next_breakpoint = Some(0x0200_0004);
    assert!(matches!(
        emu.run_with_cycles(&mut [0, 0]),
        RunOutput::FrameFinished
    ));
}
