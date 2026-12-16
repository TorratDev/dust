pub mod int;
pub mod neon;

use crate::cpu::state::{Arm64State, MemoryBus64, StepOutcome};

pub fn run_cycles<M: MemoryBus64>(
    cpu: &mut Arm64State,
    mem: &mut M,
    budget: u64,
) -> (StepOutcome, u64) {
    let start = cpu.cycles;
    while cpu.cycles.wrapping_sub(start) < budget {
        let out = int::step_instruction(cpu, mem);
        if out != StepOutcome::Continue {
            return (out, cpu.cycles.wrapping_sub(start));
        }
    }
    (StepOutcome::Continue, cpu.cycles.wrapping_sub(start))
}
