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
