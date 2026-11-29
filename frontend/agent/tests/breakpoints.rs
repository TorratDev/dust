//! Breakpoints and write watchpoints against the generated test ROM: its ARM9 code at 0x02000000
//! stores 0x5A as a word at 0x02001000 (`str` at 0x02000008), DMA-copies it to 0x02001004
//! (started by the `stmia` at 0x02000018), then spins at 0x0200001C. See
//! `tools/fetch_test_rom.sh`.

mod common;

use common::test_rom;
use dust_agent::{Cpu, Error, HookHit, HookKind, MemRange, Session, SessionOptions};
use dust_core::cpu::{arm9::Arm9, interpreter::Interpreter};
use std::{cell::RefCell, ops::ControlFlow, rc::Rc};

const ARM9_ENTRY: u32 = 0x0200_0000;
const ARM9_STORE: u32 = 0x0200_0008;
const ARM9_SPIN: u32 = 0x0200_001C;
const DMA_DST: u32 = 0x0200_1004;
const STORE_ADDR: u32 = 0x0200_1000;
const STORE_VALUE: u32 = 0x5A;
const ARM7_ENTRY: u32 = 0x0238_0000;

fn session() -> Session {
    if std::env::var_os("DUST_TEST_ROM").is_some() {
        eprintln!("note: these tests expect the generated test ROM");
    }
    Session::new(test_rom(), &SessionOptions::default()).unwrap()
}

/// Records every hit.
fn record(session: &mut Session) -> Rc<RefCell<Vec<HookHit>>> {
    let hits = Rc::new(RefCell::new(Vec::new()));
    let hits_ = Rc::clone(&hits);
    session.set_hit_handler(Some(Box::new(move |_session, hit| {
        hits_.borrow_mut().push(hit.clone());
        ControlFlow::Continue(())
    })));
    hits
}

#[test]
fn entry_breakpoint_fires_once_after_reset() {
    let mut session = session();
    let id = session
        .break_add(
            Cpu::Arm9,
            ARM9_ENTRY,
            vec![MemRange {
                addr: ARM9_ENTRY,
                len: 4,
            }],
        )
        .unwrap();
    session.reset().unwrap();
    let hits = record(&mut session);
    session.step(3).unwrap();

    let hits = hits.borrow();
    assert_eq!(hits.len(), 1, "{hits:?}");
    let hit = &hits[0];
    assert_eq!(hit.id, id);
    assert_eq!(hit.kind, HookKind::Breakpoint);
    assert_eq!(hit.cpu, Cpu::Arm9);
    assert_eq!(hit.addr, ARM9_ENTRY);
    assert_eq!(hit.frame, 0);
    // r15 reads 8 bytes ahead in ARM state.
    assert_eq!(hit.regs.gprs[15], ARM9_ENTRY + 8);
    // ldr r0, [pc, #0x18]
    assert_eq!(hit.reads, vec![0xE59F_0018u32.to_le_bytes().to_vec()]);
}

#[test]
fn write_watchpoint_fires_on_store() {
    let mut session = session();
    let id = session
        .watch_write_add(
            Cpu::Arm9,
            STORE_ADDR,
            4,
            vec![MemRange {
                addr: STORE_ADDR,
                len: 4,
            }],
        )
        .unwrap();
    let hits = record(&mut session);
    session.step(2).unwrap();

    let hits = hits.borrow();
    assert_eq!(hits.len(), 1, "{hits:?}");
    let hit = &hits[0];
    assert_eq!(hit.id, id);
    assert_eq!(hit.kind, HookKind::WriteWatchpoint);
    assert_eq!(hit.addr, STORE_ADDR);
    assert_eq!(hit.value, STORE_VALUE);
    // Stopped right after the store.
    assert_eq!(hit.regs.gprs[15], ARM9_STORE + 4 + 8);
    assert_eq!(hit.regs.gprs[0], STORE_ADDR);
    assert_eq!(hit.reads, vec![STORE_VALUE.to_le_bytes().to_vec()]);
}

#[test]
fn byte_watchpoint_inside_word_store() {
    let mut session = session();
    session
        .watch_write_add(Cpu::Arm9, STORE_ADDR + 2, 1, Vec::new())
        .unwrap();
    // Not written: just past the DMA destination word.
    session
        .watch_write_add(Cpu::Arm9, DMA_DST + 4, 4, Vec::new())
        .unwrap();
    let hits = record(&mut session);
    session.step(1).unwrap();
    let hits = hits.borrow();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!((hits[0].addr, hits[0].value), (STORE_ADDR, STORE_VALUE));
}

#[test]
fn spin_loop_breakpoint_hits_every_iteration_and_remove_stops_it() {
    let mut session = session();
    let id = session.break_add(Cpu::Arm9, ARM9_SPIN, Vec::new()).unwrap();
    let count = Rc::new(RefCell::new(0));
    let count_ = Rc::clone(&count);
    session.set_hit_handler(Some(Box::new(move |session, hit| {
        *count_.borrow_mut() += 1;
        if *count_.borrow() == 100 {
            session.break_remove(hit.id).unwrap();
        }
        ControlFlow::Continue(())
    })));
    session.step(2).unwrap();
    assert_eq!(*count.borrow(), 100);
    assert!(session.hooks().is_empty());
    assert!(matches!(
        session.break_remove(id),
        Err(Error::NoSuchHook(_))
    ));
}

#[test]
fn arm7_breakpoint_and_list() {
    let mut session = session();
    let a = session
        .break_add(Cpu::Arm7, ARM7_ENTRY, Vec::new())
        .unwrap();
    let b = session
        .watch_write_add(Cpu::Arm9, STORE_ADDR, 4, Vec::new())
        .unwrap();
    assert_eq!(
        session
            .hooks()
            .iter()
            .map(|hook| (hook.id, hook.kind))
            .collect::<Vec<_>>(),
        [(a, HookKind::Breakpoint), (b, HookKind::WriteWatchpoint)]
    );
    session.watch_write_remove(b).unwrap();
    // The ARM7 entry is its spin loop: stop after the first hit.
    let hits = Rc::new(RefCell::new(Vec::new()));
    let hits_ = Rc::clone(&hits);
    session.set_hit_handler(Some(Box::new(move |session, hit| {
        hits_.borrow_mut().push(hit.clone());
        session.break_remove(hit.id).unwrap();
        ControlFlow::Continue(())
    })));
    session.step(1).unwrap();
    let hits = hits.borrow();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!((hits[0].cpu, hits[0].addr), (Cpu::Arm7, ARM7_ENTRY));
    assert_eq!(hits[0].regs.gprs[15], ARM7_ENTRY + 8);
}

#[test]
fn handler_cannot_step_and_can_interrupt() {
    let mut session = session();
    session
        .break_add(Cpu::Arm9, ARM9_ENTRY, Vec::new())
        .unwrap();
    session.set_hit_handler(Some(Box::new(|session, _hit| {
        assert!(matches!(session.step(1), Err(Error::StoppedAtHook)));
        assert!(matches!(session.reset(), Err(Error::StoppedAtHook)));
        session.request_continue(None).unwrap();
        assert!(session.take_continue());
        ControlFlow::Break(())
    })));
    assert!(matches!(session.step(1), Err(Error::Interrupted)));
    assert!(matches!(
        session.request_continue(None),
        Err(Error::NotStopped)
    ));
    // The interrupted frame finishes on the next step.
    session.set_hit_handler(None);
    assert_eq!(session.step(1).unwrap().status.frame, 1);
}

fn exec_addrs(hits: &[HookHit]) -> Vec<u32> {
    hits.iter().map(|hit| hit.addr).collect()
}

/// Breakpoints after another one in the same straight-line code (no branch in between) fire.
#[test]
fn straight_line_breakpoints_all_fire() {
    let mut session = session();
    for addr in [ARM9_ENTRY + 4, ARM9_STORE, ARM9_ENTRY + 0x10] {
        session.break_add(Cpu::Arm9, addr, Vec::new()).unwrap();
    }
    let hits = record(&mut session);
    session.step(2).unwrap();
    assert_eq!(
        exec_addrs(&hits.borrow()),
        [ARM9_ENTRY + 4, ARM9_STORE, ARM9_ENTRY + 0x10]
    );
}

/// A breakpoint added ahead of the PC fires even when the core's next breakpoint has wrapped
/// around to one behind the PC.
#[test]
fn breakpoint_added_ahead_while_next_wrapped() {
    let mut session = session();
    session
        .break_add(Cpu::Arm9, ARM9_ENTRY + 4, Vec::new())
        .unwrap();
    // Stops after the `str` (PC 0x0200000C), past the only breakpoint.
    session
        .watch_write_add(Cpu::Arm9, STORE_ADDR, 4, Vec::new())
        .unwrap();
    let hits = Rc::new(RefCell::new(Vec::new()));
    let hits_ = Rc::clone(&hits);
    session.set_hit_handler(Some(Box::new(move |session, hit| {
        if hit.kind == HookKind::WriteWatchpoint {
            session
                .break_add(Cpu::Arm9, ARM9_ENTRY + 0x14, Vec::new())
                .unwrap();
        }
        hits_.borrow_mut().push(hit.clone());
        ControlFlow::Continue(())
    })));
    session.step(1).unwrap();
    let hits = hits.borrow();
    assert_eq!(
        exec_addrs(&hits),
        [ARM9_ENTRY + 4, STORE_ADDR, ARM9_ENTRY + 0x14],
        "{hits:?}"
    );
}

/// Resuming from a breakpoint only skips the instruction that runs first: if the CPU goes
/// elsewhere first (as when an IRQ is taken on resume) and comes back, the breakpoint fires
/// again. The detour is simulated by moving the PC back to the entry point.
#[test]
fn resume_skip_does_not_outlive_a_detour() {
    let mut session = session();
    session
        .break_add(Cpu::Arm9, ARM9_ENTRY + 4, Vec::new())
        .unwrap();
    let hits = Rc::new(RefCell::new(0));
    let hits_ = Rc::clone(&hits);
    session.set_hit_handler(Some(Box::new(move |session, _hit| {
        *hits_.borrow_mut() += 1;
        if *hits_.borrow() == 1 {
            let emu = session.emu();
            let mut regs = emu.arm9.regs();
            // r15 reads two ARM instructions ahead.
            regs.gprs[15] = ARM9_ENTRY + 8;
            Arm9::<Interpreter>::set_regs(emu, &regs);
        }
        ControlFlow::Continue(())
    })));
    session.step(1).unwrap();
    assert_eq!(*hits.borrow(), 2);
}

#[test]
fn write_watchpoint_fires_on_dma() {
    let mut session = session();
    let id = session
        .watch_write_add(Cpu::Arm9, DMA_DST, 4, Vec::new())
        .unwrap();
    let hits = record(&mut session);
    session.step(2).unwrap();
    let hits = hits.borrow();
    assert_eq!(hits.len(), 1, "{hits:?}");
    assert_eq!(
        (hits[0].id, hits[0].addr, hits[0].value),
        (id, DMA_DST, STORE_VALUE)
    );
}

/// Hooks aren't part of save states and keep working after loading one.
#[test]
fn hooks_survive_state_load() {
    let mut session = session();
    let state = session.save_state_bytes(false).unwrap();
    session
        .watch_write_add(Cpu::Arm9, STORE_ADDR, 4, Vec::new())
        .unwrap();
    session
        .break_add(Cpu::Arm9, ARM9_STORE, Vec::new())
        .unwrap();
    let hits = record(&mut session);
    session.step(1).unwrap();
    session.load_state_bytes(&state.state, None).unwrap();
    session.step(1).unwrap();
    let kinds: Vec<_> = hits.borrow().iter().map(|hit| hit.kind).collect();
    assert_eq!(
        kinds,
        [
            HookKind::Breakpoint,
            HookKind::WriteWatchpoint,
            HookKind::Breakpoint,
            HookKind::WriteWatchpoint
        ]
    );
}

#[test]
fn no_state_load_while_stopped() {
    let mut session = session();
    let state = session.save_state_bytes(false).unwrap();
    session
        .break_add(Cpu::Arm9, ARM9_ENTRY, Vec::new())
        .unwrap();
    session.set_hit_handler(Some(Box::new(move |session, _hit| {
        assert!(matches!(
            session.load_state_bytes(&state.state, None),
            Err(Error::StoppedAtHook)
        ));
        ControlFlow::Continue(())
    })));
    session.step(1).unwrap();
}

const LOOP: u32 = 0x0200_002C;
/// DMA3 source, destination and control, written by the `stmia` at 0x02000018.
const DMA3_REGS: u32 = 0x0400_00D4;
/// Literal pool word loaded by the first `ldr` (`ldr r0, =0x02001000`).
const LITERAL: u32 = 0x0200_0020;
/// Main RAM is 4 MiB on a DS, mirrored every 0x40_0000.
const MIRROR: u32 = 0x40_0000;

/// After loading a state, breakpoints ahead of its PC in straight-line code fire before the first
/// jump, even if the core's next breakpoint pointed elsewhere before the load.
#[test]
fn breakpoints_ahead_fire_after_state_load() {
    let mut session = session();
    let state = session.save_state_bytes(false).unwrap();
    for addr in [ARM9_ENTRY + 4, LOOP + 4] {
        session.break_add(Cpu::Arm9, addr, Vec::new()).unwrap();
    }
    let hits = record(&mut session);
    session.step(1).unwrap();
    assert_eq!(exec_addrs(&hits.borrow())[0], ARM9_ENTRY + 4);
    hits.borrow_mut().clear();
    session.load_state_bytes(&state.state, None).unwrap();
    session.step(1).unwrap();
    assert_eq!(exec_addrs(&hits.borrow())[0], ARM9_ENTRY + 4);
}

/// The value of each store is captured from the store itself: the DMA control word reads back
/// without its enable bit once the immediate transfer ran, but the hit reports what was written.
#[test]
fn write_watchpoint_value_is_the_stored_value() {
    let mut session = session();
    session
        .watch_write_add(Cpu::Arm9, DMA3_REGS, 12, Vec::new())
        .unwrap();
    let hits = record(&mut session);
    session.step(1).unwrap();
    let hits = hits.borrow();
    let writes: Vec<_> = hits
        .iter()
        .map(|hit| (hit.addr, hit.size, hit.value))
        .collect();
    assert_eq!(
        writes,
        [
            (DMA3_REGS, 4, STORE_ADDR),
            (DMA3_REGS + 4, 4, DMA_DST),
            (DMA3_REGS + 8, 4, 0x8400_0001),
        ]
    );
}

#[test]
fn read_watchpoints_fire_on_loads() {
    let mut session = session();
    let id = session
        .watch_read_add(Cpu::Arm9, LITERAL, 4, Vec::new())
        .unwrap();
    let hits = record(&mut session);
    session.step(1).unwrap();
    {
        let hits = hits.borrow();
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert_eq!(
            (
                hits[0].id,
                hits[0].kind,
                hits[0].addr,
                hits[0].size,
                hits[0].value
            ),
            (id, HookKind::ReadWatchpoint, LITERAL, 4, STORE_ADDR)
        );
    }
    // A read watchpoint isn't a write watchpoint.
    assert!(matches!(
        session.watch_write_remove(id),
        Err(Error::NoSuchHook(_))
    ));
    session.watch_read_remove(id).unwrap();
    hits.borrow_mut().clear();
    session.reset().unwrap();
    session.step(1).unwrap();
    assert!(hits.borrow().is_empty());
}

/// Hooks on a main RAM mirror fire for accesses through the canonical address (and back); hits
/// report the address the CPU used.
#[test]
fn main_ram_mirrors_match() {
    let mut session = session();
    let watch = session
        .watch_write_add(Cpu::Arm9, STORE_ADDR + MIRROR, 4, Vec::new())
        .unwrap();
    let brk = session
        .break_add(Cpu::Arm9, ARM9_STORE + 3 * MIRROR, Vec::new())
        .unwrap();
    let hits = record(&mut session);
    session.step(1).unwrap();
    let got: Vec<_> = hits.borrow().iter().map(|hit| (hit.id, hit.addr)).collect();
    assert_eq!(got, [(brk, ARM9_STORE), (watch, STORE_ADDR)]);
}

/// Agent writes don't trigger watchpoints.
#[test]
fn agent_writes_do_not_fire_watchpoints() {
    let mut session = session();
    session.step(1).unwrap();
    session
        .watch_write_add(Cpu::Arm9, 0x0200_2000, 4, Vec::new())
        .unwrap();
    let hits = record(&mut session);
    session
        .write(Cpu::Arm9, 0x0200_2000, &[1, 2, 3, 4])
        .unwrap();
    session.step(1).unwrap();
    assert!(hits.borrow().is_empty());
}

#[test]
fn hits_have_sequence_numbers_checked_by_continue() {
    let mut session = session();
    session.break_add(Cpu::Arm9, ARM9_SPIN, Vec::new()).unwrap();
    let seqs = Rc::new(RefCell::new(Vec::new()));
    let seqs_ = Rc::clone(&seqs);
    session.set_hit_handler(Some(Box::new(move |session, hit| {
        seqs_.borrow_mut().push(hit.seq);
        assert!(matches!(
            session.request_continue(Some(hit.seq + 1)),
            Err(Error::NotCurrentHit { .. })
        ));
        session.request_continue(Some(hit.seq)).unwrap();
        assert!(session.take_continue());
        ControlFlow::Continue(())
    })));
    session.step(1).unwrap();
    let seqs = seqs.borrow();
    assert!(seqs.len() > 1);
    assert!(seqs.iter().zip(1..).all(|(&seq, expected)| seq == expected));
}

/// Removing a watchpoint keeps the bytes other watchpoints still cover; large ones are cheap to
/// add and remove.
#[test]
fn overlapping_and_large_watchpoints() {
    let mut session = session();
    let big = session
        .watch_write_add(Cpu::Arm9, 0x0200_0000, 0x1_0000, Vec::new())
        .unwrap();
    let small = session
        .watch_write_add(Cpu::Arm9, STORE_ADDR, 1, Vec::new())
        .unwrap();
    let start = std::time::Instant::now();
    session.watch_write_remove(big).unwrap();
    let big_again = session
        .watch_write_add(Cpu::Arm9, 0x0200_0000, 0x1_0000, Vec::new())
        .unwrap();
    session.watch_write_remove(big_again).unwrap();
    assert!(start.elapsed() < std::time::Duration::from_secs(1));
    let hits = record(&mut session);
    session.step(1).unwrap();
    let ids: Vec<_> = hits.borrow().iter().map(|hit| hit.id).collect();
    // The DMA write to 0x02001004 isn't covered by `small` any more.
    assert_eq!(ids, [small]);
}
