//! ARM64 Native Code Execution (NCE) scanner, trap table, and optional `aarch64` host backend.

use arm_jit::{BackendKind, CpuBackend, StepOutcome};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrapKind {
    Svc(u16),
    MrsTpidrro,
    MrsCntvct,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrapDescriptor {
    pub offset: u64,
    pub raw_insn: u32,
    pub kind: TrapKind,
}

/// Scans guest AArch64 `.text` machine words for `SVC` and trapped `MRS` instructions
/// so NCE can patch them with branches to the host trap trampoline.
pub struct NceScanner;

impl NceScanner {
    pub fn scan_text(base_addr: u64, words: &[u32]) -> Vec<TrapDescriptor> {
        let mut traps = Vec::new();
        for (i, &insn) in words.iter().enumerate() {
            let offset = base_addr + (i as u64) * 4;
            if (insn & 0xFFE0_001F) == 0xD400_0001 {
                traps.push(TrapDescriptor {
                    offset,
                    raw_insn: insn,
                    kind: TrapKind::Svc(((insn >> 5) & 0xFFFF) as u16),
                });
            } else if (insn & 0xFFF0_0000) == 0xD530_0000 {
                let sysreg = (insn >> 5) & 0x7FFF;
                if sysreg == 0x5E83 {
                    traps.push(TrapDescriptor {
                        offset,
                        raw_insn: insn,
                        kind: TrapKind::MrsTpidrro,
                    });
                } else if sysreg == 0x5F01 {
                    traps.push(TrapDescriptor {
                        offset,
                        raw_insn: insn,
                        kind: TrapKind::MrsCntvct,
                    });
                }
            }
        }
        traps
    }
}

/// NCE backend stub/implementation. Native execution is active only when `target_arch = "aarch64"`.
pub struct NceBackend {
    pub traps: Vec<TrapDescriptor>,
}

impl NceBackend {
    pub fn new(base_addr: u64, text_words: &[u32]) -> Self {
        NceBackend {
            traps: NceScanner::scan_text(base_addr, text_words),
        }
    }

    pub const fn is_supported() -> bool {
        cfg!(target_arch = "aarch64")
    }
}

impl CpuBackend for NceBackend {
    fn kind(&self) -> BackendKind {
        if Self::is_supported() {
            BackendKind::Native
        } else {
            BackendKind::CraneliftJit
        }
    }

    fn run_cycles(&mut self, _budget: u64) -> StepOutcome {
        StepOutcome {
            cycles_executed: 0,
            halted: false,
        }
    }

    fn invalidate_range(&mut self, _start_addr: u64, _end_addr: u64) {}

    fn flush_cache(&mut self) {}
}
