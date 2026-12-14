pub mod arm;
pub mod thumb;
pub mod vfp;

use crate::cpu::state::{Arm11State, MemoryBus};

/// Executes a single ARM or Thumb instruction and returns cycles consumed.
#[inline]
pub fn step_one(cpu: &mut Arm11State, bus: &mut dyn MemoryBus) -> u32 {
    if cpu.is_thumb() {
        thumb::step_thumb(cpu, bus)
    } else {
        arm::step_arm(cpu, bus)
    }
}

/// Runs up to `budget` cycles, stopping early on `halted` or pending `SVC`.
pub fn run_cycles(cpu: &mut Arm11State, bus: &mut dyn MemoryBus, budget: u64) -> u64 {
    let start = cpu.cycles;
    while cpu.cycles - start < budget && cpu.halted == 0 && cpu.has_pending_svc == 0 {
        step_one(cpu, bus);
    }
    cpu.cycles - start
}
