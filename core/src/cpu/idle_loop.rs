//! Detection and runtime proof for side-effect-free CPU idle loops.
//!
//! Two cases are handled:
//!
//! * Trivial unconditional self-branches (`b .`, ARM `0xEAFF_FFFE`, Thumb
//!   `0xE7FE`), which cannot do anything until an external interrupt or DMA.
//!   These only need the raw-instruction helpers/constants.
//! * Short ARM polling loops ending in a conditional backward branch to their
//!   first instruction. The structural analyzer rejects stores, system and
//!   coprocessor instructions, calls, mid-body branches/PC writes, writeback
//!   and register-offset transfers, and loop-carried register/flag inputs
//!   (so counted delay loops are never mistaken for polls). The runtime proof
//!   then executes one lap on a copy of the CPU state, requires the terminal
//!   backward branch to be taken, every load to hit a caller-approved pure
//!   address, and the live register/flag inputs to be unchanged at the loop
//!   head.
//!
//! Correctness constraints for callers:
//!
//! * Check for pending IRQs and DMA (and trigger them in the normal order)
//!   before fast-forwarding. A skip must not delay an interrupt past the
//!   current slice; advance time only to the already-computed slice/event
//!   target, never past the next scheduled event.
//! * Never skip a loop whose exit condition already holds. The runtime proof
//!   checks that the backward branch is actually taken, so a loop that would
//!   exit immediately is rejected. `b .` is unconditional and has no exit
//!   condition.
//! * `is_poll_address` must only accept plain RAM or the allowlisted
//!   side-effect-free poll MMIO registers below. FIFO data ports, VCOUNT,
//!   timer counters and other devices whose reads either pop state or depend
//!   on unscheduled timing must be rejected. `read_poll` must be a pure read.
//! * The proof only establishes that the loop is spinning *now*. Sibling CPU
//!   writes or DMA can change RAM, so re-prove on the next slice/whenever the
//!   cached inputs or memory words change.

#![allow(dead_code)]

pub(crate) const MAX_IDLE_LOOP_INSNS: usize = 16;
pub(crate) const MAX_IDLE_LOOP_LOADS: usize = MAX_IDLE_LOOP_INSNS;

/// ARM `b .` (unconditional branch to the instruction itself).
pub(crate) const ARM_SELF_BRANCH: u32 = 0xEAFF_FFFE;
/// Thumb `b .` (unconditional branch to the instruction itself).
pub(crate) const THUMB_SELF_BRANCH: u16 = 0xE7FE;

#[inline]
pub(crate) const fn is_arm_self_branch(raw: u32) -> bool {
    raw == ARM_SELF_BRANCH
}

#[inline]
pub(crate) const fn is_thumb_self_branch(raw: u16) -> bool {
    raw == THUMB_SELF_BRANCH
}

#[inline]
pub(crate) const fn is_self_branch(raw: u32, thumb: bool) -> bool {
    if thumb {
        (raw as u16) == THUMB_SELF_BRANCH
    } else {
        raw == ARM_SELF_BRANCH
    }
}

/// Pure poll MMIO registers whose reads have no side effects and only change at
/// scheduled events: IPCSYNC, IPCFIFOCNT (status, not the FIFO data port), IME,
/// IE, IF and GXSTAT.
#[inline]
pub(crate) const fn is_allowlisted_poll_mmio(addr: u32) -> bool {
    matches!(
        addr & !3,
        0x0400_0180 | 0x0400_0184 | 0x0400_0208 | 0x0400_0210 | 0x0400_0214 | 0x0400_0600
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdleLoopReject {
    TooLong,
    NoBackEdge,
    NotConditionalBackEdge,
    BadInstruction,
    BranchMidBody,
    Call,
    Store,
    BlockTransfer,
    Swi,
    SystemOp,
    Coprocessor,
    PcWrite,
    Writeback,
    RegisterOffset,
    RegisterShift,
    UnsupportedInstruction,
    NoLoad,
    CarriedDependency,
    UnalignedLoad,
    MmioNotAllowed,
    ReadFailed,
    ExitConditionTaken,
    LiveInputsChanged,
}

impl IdleLoopReject {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::TooLong => "too-long",
            Self::NoBackEdge => "no-back-edge",
            Self::NotConditionalBackEdge => "not-conditional-back-edge",
            Self::BadInstruction => "bad-instruction",
            Self::BranchMidBody => "branch-mid-body",
            Self::Call => "call",
            Self::Store => "store",
            Self::BlockTransfer => "block-transfer",
            Self::Swi => "swi",
            Self::SystemOp => "system-op",
            Self::Coprocessor => "coprocessor",
            Self::PcWrite => "pc-write",
            Self::Writeback => "writeback",
            Self::RegisterOffset => "register-offset",
            Self::RegisterShift => "register-shift",
            Self::UnsupportedInstruction => "unsupported-instruction",
            Self::NoLoad => "no-load",
            Self::CarriedDependency => "carried-dependency",
            Self::UnalignedLoad => "unaligned-load",
            Self::MmioNotAllowed => "mmio-not-allowlisted",
            Self::ReadFailed => "read-failed",
            Self::ExitConditionTaken => "exit-condition-taken",
            Self::LiveInputsChanged => "live-inputs-changed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IdleLoopInfo {
    /// Number of instructions in the loop body, including the terminal branch.
    pub(crate) instr_count: u8,
    pub(crate) load_count: u8,
    /// Registers (bits 0..=14) read before being written in the same iteration.
    pub(crate) live_regs: u16,
    /// Whether the condition flags are read before being written.
    pub(crate) live_flags: bool,
    /// All registers (bits 0..=14) read anywhere in the body.
    pub(crate) reads_mask: u16,
    /// All registers (bits 0..=14) written anywhere in the body.
    pub(crate) writes_mask: u16,
    pub(crate) reads_flags: bool,
    pub(crate) writes_flags: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IdleLoopAnalysis {
    Skippable(IdleLoopInfo),
    Rejected(IdleLoopReject),
}

impl IdleLoopAnalysis {
    pub(crate) const fn info(self) -> Option<IdleLoopInfo> {
        match self {
            Self::Skippable(info) => Some(info),
            Self::Rejected(_) => None,
        }
    }

    pub(crate) const fn reject(self) -> Option<IdleLoopReject> {
        match self {
            Self::Skippable(_) => None,
            Self::Rejected(reason) => Some(reason),
        }
    }
}

/// Result of a successful runtime proof, including the loads observed during
/// the proven lap so callers can cache/revalidate them cheaply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IdleLoopProof {
    pub(crate) live_regs: u16,
    pub(crate) live_flags: bool,
    pub(crate) load_count: u8,
    pub(crate) load_addrs: [u32; MAX_IDLE_LOOP_LOADS],
    pub(crate) load_sizes: [u8; MAX_IDLE_LOOP_LOADS],
    pub(crate) load_values: [u32; MAX_IDLE_LOOP_LOADS],
}

/// Bit used internally for the condition flags pseudo-register in the
/// register dependency masks (bits 0..=14 are r0..r14).
const FLAGS_BIT: u32 = 1 << 15;
const REG_MASK: u32 = (1 << 15) - 1;

#[derive(Clone, Copy)]
struct ImmOp2 {
    value: u32,
    rotate: u8,
}

#[derive(Clone, Copy)]
struct ShiftOp2 {
    rm: u8,
    kind: u8,
    amount: u8,
}

#[derive(Clone, Copy)]
enum ArmOp2 {
    Imm(ImmOp2),
    Shift(ShiftOp2),
}

#[derive(Clone, Copy)]
enum ArmOp {
    Dp {
        opcode: u8,
        set_flags: bool,
        rn: u8,
        rd: u8,
        op2: ArmOp2,
    },
    Load {
        rd: u8,
        rn: u8,
        offset: i32,
        size: u8,
    },
    Branch {
        target: u32,
    },
}

/// Decode the conservative subset of ARM instructions allowed inside a poll
/// loop. Anything with observable side effects, a PC write, or a form we would
/// have to model precisely (writeback, register-offset transfers, block
/// transfers, multiplies, system/coprocessor ops) is rejected.
fn decode_arm(raw: u32, at_pc: u32) -> Result<(u8, ArmOp), IdleLoopReject> {
    let cond = (raw >> 28) as u8;
    if cond == 0xF {
        return Err(IdleLoopReject::BadInstruction);
    }

    // BX/BLX register: calls/interworking branches.
    if (raw & 0x0FFF_FFF0) == 0x012F_FF10 || (raw & 0x0FFF_FFF0) == 0x012F_FF30 {
        return Err(IdleLoopReject::Call);
    }

    let class = (raw >> 25) & 0x7;
    match class {
        // Branch / branch with link.
        0b101 => {
            if (raw >> 24) & 1 != 0 {
                return Err(IdleLoopReject::Call);
            }
            let imm24 = raw & 0x00FF_FFFF;
            let signed = if imm24 & 0x0080_0000 != 0 {
                (imm24 | 0xFF00_0000) as i32
            } else {
                imm24 as i32
            };
            let target = at_pc
                .wrapping_add(8)
                .wrapping_add((signed << 2) as u32);
            Ok((cond, ArmOp::Branch { target }))
        }
        // Block transfer: LDM/STM/PUSH/POP.
        0b100 => {
            if (raw >> 20) & 1 == 0 {
                Err(IdleLoopReject::Store)
            } else {
                Err(IdleLoopReject::BlockTransfer)
            }
        }
        // Coprocessor load/store.
        0b110 => Err(IdleLoopReject::Coprocessor),
        // Coprocessor data/register transfer or SWI.
        0b111 => {
            if (raw >> 24) & 1 != 0 {
                Err(IdleLoopReject::Swi)
            } else {
                Err(IdleLoopReject::Coprocessor)
            }
        }
        // Single data transfer: bits 27:26 = 01.
        0b010 | 0b011 => {
            if class == 0b011 {
                return Err(IdleLoopReject::RegisterOffset);
            }
            let load = (raw >> 20) & 1 != 0;
            if !load {
                return Err(IdleLoopReject::Store);
            }
            let pre = (raw >> 24) & 1 != 0;
            let writeback = (raw >> 21) & 1 != 0;
            if !pre || writeback {
                return Err(IdleLoopReject::Writeback);
            }
            let rd = ((raw >> 12) & 0xF) as u8;
            if rd == 15 {
                return Err(IdleLoopReject::PcWrite);
            }
            let rn = ((raw >> 16) & 0xF) as u8;
            let imm12 = (raw & 0xFFF) as i32;
            let offset = if (raw >> 23) & 1 != 0 {
                imm12
            } else {
                -imm12
            };
            let size = if (raw >> 22) & 1 != 0 { 1 } else { 4 };
            Ok((cond, ArmOp::Load { rd, rn, offset, size }))
        }
        // Data processing, multiply/extra load-store, or misc.
        0b000 | 0b001 => {
            if class == 0b000 {
                // Multiply / SWP and extra (halfword/signed/double) load/store
                // share bit 7 = bit 4 = 1.
                if (raw & 0x90) == 0x90 {
                    let sh = ((raw >> 5) & 0x3) as u8;
                    if sh == 0 {
                        // MUL/MLA/SWP: not needed for poll loops.
                        return Err(IdleLoopReject::UnsupportedInstruction);
                    }
                    // Only immediate pre-indexed, non-writeback unsigned
                    // halfword loads are supported.
                    if (raw >> 22) & 1 == 0 {
                        return Err(IdleLoopReject::RegisterOffset);
                    }
                    let load = (raw >> 20) & 1 != 0;
                    if !load {
                        return Err(IdleLoopReject::Store);
                    }
                    let pre = (raw >> 24) & 1 != 0;
                    let writeback = (raw >> 21) & 1 != 0;
                    if !pre || writeback {
                        return Err(IdleLoopReject::Writeback);
                    }
                    let rd = ((raw >> 12) & 0xF) as u8;
                    if rd == 15 {
                        return Err(IdleLoopReject::PcWrite);
                    }
                    if sh != 0b01 {
                        return Err(IdleLoopReject::UnsupportedInstruction);
                    }
                    let rn = ((raw >> 16) & 0xF) as u8;
                    let imm8 = (((raw >> 4) & 0xF0) | (raw & 0xF)) as i32;
                    let offset = if (raw >> 23) & 1 != 0 {
                        imm8
                    } else {
                        -imm8
                    };
                    return Ok((cond, ArmOp::Load { rd, rn, offset, size: 2 }));
                }
                // Data processing with register-specified shift.
                if (raw >> 4) & 1 != 0 {
                    return Err(IdleLoopReject::RegisterShift);
                }
            }

            let immediate = class == 0b001;
            let opcode = ((raw >> 21) & 0xF) as u8;
            let set_flags = (raw >> 20) & 1 != 0;
            let rn = ((raw >> 16) & 0xF) as u8;
            let rd = ((raw >> 12) & 0xF) as u8;
            let compare = (8..=11).contains(&opcode);
            // MRS/MSR reuse TST/TEQ/CMP/CMN with S=0. Treat them as system
            // instructions rather than comparisons.
            if compare && !set_flags {
                return Err(IdleLoopReject::SystemOp);
            }
            if !compare && rd == 15 {
                return Err(IdleLoopReject::PcWrite);
            }

            let op2 = if immediate {
                let imm = raw & 0xFF;
                let rotate = (((raw >> 8) & 0xF) * 2) as u8;
                ArmOp2::Imm(ImmOp2 {
                    value: imm.rotate_right(rotate as u32),
                    rotate,
                })
            } else {
                let rm = (raw & 0xF) as u8;
                let kind = ((raw >> 5) & 0x3) as u8;
                let amount = ((raw >> 7) & 0x1F) as u8;
                ArmOp2::Shift(ShiftOp2 { rm, kind, amount })
            };
            Ok((
                cond,
                ArmOp::Dp {
                    opcode,
                    set_flags,
                    rn,
                    rd,
                    op2,
                },
            ))
        }
        _ => unreachable!(),
    }
}

struct BodyScan {
    written: u32,
    read_before_write: u32,
    reads: u32,
    load_count: u8,
}

impl BodyScan {
    fn new() -> Self {
        Self {
            written: 0,
            read_before_write: 0,
            reads: 0,
            load_count: 0,
        }
    }

    fn read_reg(&mut self, reg: u8) {
        if reg == 15 {
            // R15 reads are instruction-address constants, not loop inputs.
            return;
        }
        let bit = 1u32 << reg;
        self.reads |= bit;
        if self.written & bit == 0 {
            self.read_before_write |= bit;
        }
    }

    fn read_flags(&mut self) {
        self.reads |= FLAGS_BIT;
        if self.written & FLAGS_BIT == 0 {
            self.read_before_write |= FLAGS_BIT;
        }
    }

    fn write_reg(&mut self, reg: u8) {
        if reg < 15 {
            self.written |= 1u32 << reg;
        }
    }

    fn write_flags(&mut self) {
        self.written |= FLAGS_BIT;
    }
}

/// Structurally analyze an ARM polling loop at `pc` whose last instruction is
/// a conditional backward branch to `pc`. `instrs` should contain exactly the
/// candidate body, including the terminal branch.
///
/// This only proves the loop is side-effect-free and not loop-carried. It does
/// not prove that the exit condition is currently false, nor that dynamic
/// load addresses are RAM/allowlisted MMIO; `prove_arm_idle_loop` does both.
pub(crate) fn analyze_arm_loop(pc: u32, instrs: &[u32]) -> IdleLoopAnalysis {
    if instrs.len() > MAX_IDLE_LOOP_INSNS {
        return IdleLoopAnalysis::Rejected(IdleLoopReject::TooLong);
    }
    let Some(&tail_raw) = instrs.last() else {
        return IdleLoopAnalysis::Rejected(IdleLoopReject::NoBackEdge);
    };
    let tail_idx = instrs.len() - 1;
    let tail_pc = pc.wrapping_add((tail_idx as u32) * 4);
    let tail_cond = (tail_raw >> 28) as u8;

    if tail_cond == 0xF {
        return IdleLoopAnalysis::Rejected(IdleLoopReject::BadInstruction);
    }
    if (tail_raw & 0x0E00_0000) != 0x0A00_0000 {
        return IdleLoopAnalysis::Rejected(IdleLoopReject::NoBackEdge);
    }
    if (tail_raw >> 24) & 1 != 0 {
        return IdleLoopAnalysis::Rejected(IdleLoopReject::Call);
    }
    let imm24 = tail_raw & 0x00FF_FFFF;
    let signed = if imm24 & 0x0080_0000 != 0 {
        (imm24 | 0xFF00_0000) as i32
    } else {
        imm24 as i32
    };
    let target = tail_pc.wrapping_add(8).wrapping_add((signed << 2) as u32);
    if tail_cond == 0xE {
        return IdleLoopAnalysis::Rejected(IdleLoopReject::NotConditionalBackEdge);
    }
    if target != pc {
        return IdleLoopAnalysis::Rejected(IdleLoopReject::NoBackEdge);
    }

    let mut scan = BodyScan::new();
    for (i, &raw) in instrs[..tail_idx].iter().enumerate() {
        let at = pc.wrapping_add((i as u32) * 4);
        let (cond, op) = match decode_arm(raw, at) {
            Ok(v) => v,
            Err(reason) => return IdleLoopAnalysis::Rejected(reason),
        };
        // Any predicated instruction reads the condition flags.
        if cond != 0xE {
            scan.read_flags();
        }

        match op {
            ArmOp::Dp {
                opcode,
                set_flags,
                rn,
                rd,
                op2,
            } => {
                let compare = (8..=11).contains(&opcode);
                let logical = matches!(opcode, 0 | 1 | 8 | 9 | 12 | 13 | 14 | 15);
                let is_mov = matches!(opcode, 13 | 15);

                if !is_mov {
                    scan.read_reg(rn);
                }

                match op2 {
                    ArmOp2::Imm(imm) => {
                        // Logical flag updates with no rotation preserve the
                        // old carry as the shifter carry out, so they depend on
                        // the incoming flags.
                        if (compare || set_flags) && logical && imm.rotate == 0 {
                            scan.read_flags();
                        }
                    }
                    ArmOp2::Shift(sh) => {
                        scan.read_reg(sh.rm);
                        if matches!(opcode, 5 | 6 | 7) || (sh.kind == 3 && sh.amount == 0) {
                            // ADC/SBC/RSC consume the carry input, and RRX
                            // consumes it for the shifted value.
                            scan.read_flags();
                        } else if (compare || set_flags)
                            && logical
                            && sh.kind == 0
                            && sh.amount == 0
                        {
                            // Logical LSL #0 preserves the old carry.
                            scan.read_flags();
                        }
                    }
                }

                if compare {
                    scan.write_flags();
                } else {
                    scan.write_reg(rd);
                    if set_flags {
                        scan.write_flags();
                    }
                }
            }
            ArmOp::Load {
                rd, rn, offset, ..
            } => {
                // A PC-relative load from an unlisted IO register is rejected
                // statically; RAM mappings are checked by the runtime proof.
                if rn == 15 {
                    let addr = at.wrapping_add(8).wrapping_add(offset as u32);
                    if (addr >> 24) == 0x04 && !is_allowlisted_poll_mmio(addr) {
                        return IdleLoopAnalysis::Rejected(IdleLoopReject::MmioNotAllowed);
                    }
                }
                scan.read_reg(rn);
                scan.write_reg(rd);
                scan.load_count = scan.load_count.saturating_add(1);
            }
            ArmOp::Branch { .. } => {
                return IdleLoopAnalysis::Rejected(IdleLoopReject::BranchMidBody);
            }
        }
    }
    // The terminal conditional branch reads the flags too.
    scan.read_flags();

    if scan.written & scan.read_before_write != 0 {
        return IdleLoopAnalysis::Rejected(IdleLoopReject::CarriedDependency);
    }
    if scan.load_count == 0 {
        return IdleLoopAnalysis::Rejected(IdleLoopReject::NoLoad);
    }

    let has_flags = scan.read_before_write & FLAGS_BIT != 0;
    let info = IdleLoopInfo {
        instr_count: instrs.len() as u8,
        load_count: scan.load_count,
        live_regs: (scan.read_before_write & REG_MASK) as u16,
        live_flags: has_flags,
        reads_mask: (scan.reads & REG_MASK) as u16,
        writes_mask: (scan.written & REG_MASK) as u16,
        reads_flags: scan.reads & FLAGS_BIT != 0,
        writes_flags: scan.written & FLAGS_BIT != 0,
    };
    IdleLoopAnalysis::Skippable(info)
}

fn condition_passed(cond: u8, cpsr: u32) -> bool {
    let n = (cpsr >> 31) & 1 != 0;
    let z = (cpsr >> 30) & 1 != 0;
    let c = (cpsr >> 29) & 1 != 0;
    let v = (cpsr >> 28) & 1 != 0;
    match cond {
        0x0 => z,              // EQ
        0x1 => !z,             // NE
        0x2 => c,              // CS/HS
        0x3 => !c,             // CC/LO
        0x4 => n,              // MI
        0x5 => !n,             // PL
        0x6 => v,              // VS
        0x7 => !v,             // VC
        0x8 => c && !z,        // HI
        0x9 => !c || z,        // LS
        0xA => n == v,         // GE
        0xB => n != v,         // LT
        0xC => !z && n == v,   // GT
        0xD => z || n != v,    // LE
        0xE => true,           // AL
        _ => false,
    }
}

fn execute_dp(
    regs: &mut [u32; 16],
    cpsr: &mut u32,
    opcode: u8,
    set_flags: bool,
    rn: u8,
    rd: u8,
    op2: ArmOp2,
) {
    let old_cpsr = *cpsr;
    let old_c = (old_cpsr >> 29) & 1;

    let (b, shifter_carry) = match op2 {
        ArmOp2::Imm(imm) => {
            let carry = if imm.rotate == 0 {
                old_c
            } else {
                (imm.value >> 31) & 1
            };
            (imm.value, carry)
        }
        ArmOp2::Shift(sh) => {
            let m = if sh.rm == 15 {
                regs[15]
            } else {
                regs[sh.rm as usize]
            };
            match sh.kind {
                0 => {
                    // LSL
                    if sh.amount == 0 {
                        (m, old_c)
                    } else {
                        (m << sh.amount, (m >> (32 - sh.amount)) & 1)
                    }
                }
                1 => {
                    // LSR
                    if sh.amount == 0 {
                        (0, (m >> 31) & 1)
                    } else {
                        (m >> sh.amount, (m >> (sh.amount - 1)) & 1)
                    }
                }
                2 => {
                    // ASR
                    if sh.amount == 0 {
                        let v = if m & 0x8000_0000 != 0 {
                            0xFFFF_FFFF
                        } else {
                            0
                        };
                        (v, (m >> 31) & 1)
                    } else {
                        (((m as i32) >> sh.amount) as u32, (m >> (sh.amount - 1)) & 1)
                    }
                }
                _ => {
                    // ROR / RRX
                    if sh.amount == 0 {
                        ((old_c << 31) | (m >> 1), m & 1)
                    } else {
                        let v = m.rotate_right(sh.amount as u32);
                        (v, (v >> 31) & 1)
                    }
                }
            }
        }
    };

    let a = if matches!(opcode, 13 | 15) {
        0
    } else if rn == 15 {
        regs[15]
    } else {
        regs[rn as usize]
    };
    let logical = matches!(opcode, 0 | 1 | 8 | 9 | 12 | 13 | 14 | 15);
    let compare = matches!(opcode, 8..=11);

    let res;
    let carry;
    let overflow;
    if logical {
        res = match opcode {
            0 | 8 => a & b,
            1 | 9 => a ^ b,
            12 => a | b,
            13 => b,
            14 => a & !b,
            _ => !b,
        };
        carry = shifter_carry;
        overflow = (old_cpsr >> 28) & 1;
    } else {
        let (x, y, cin) = match opcode {
            2 | 10 => (a, !b, 1),  // SUB / CMP
            3 => (b, !a, 1),       // RSB
            4 | 11 => (a, b, 0),   // ADD / CMN
            5 => (a, b, old_c),    // ADC
            6 => (a, !b, old_c),   // SBC
            7 => (b, !a, old_c),   // RSC
            _ => (a, b, 0),
        };
        let sum = (x as u64) + (y as u64) + (cin as u64);
        res = sum as u32;
        carry = ((sum >> 32) & 1) as u32;
        overflow = (((x ^ res) & (y ^ res)) >> 31) & 1;
    }

    if !compare {
        regs[rd as usize] = res;
    }
    if compare || set_flags {
        let n = (res >> 31) & 1;
        let z = (res == 0) as u32;
        *cpsr = (old_cpsr & 0x0FFF_FFFF)
            | (n << 31)
            | (z << 30)
            | (carry << 29)
            | (overflow << 28);
    }
}

/// Prove that an analyzed ARM poll loop is currently spinning.
///
/// Runs one lap on a private copy of `regs`/`cpsr` (starting at `pc`, which is
/// the loop head), reading memory only through `read_mem` after each load
/// address passes `is_poll_addr`. The terminal backward branch must be taken
/// (i.e. the exit condition is false), every load must succeed from a pure
/// address, and the live register/flag inputs must be unchanged at the loop
/// head.
///
/// `is_poll_addr` should accept plain RAM and [`is_allowlisted_poll_mmio`], and
/// nothing else. `read_mem(addr, size)` returns the little-endian value of 1,
/// 2 or 4 bytes and must have no side effects. `regs` is laid out like
/// `Regs::cur`; r15 is ignored/overwritten with each instruction's PC+8.
///
/// Callers must check/trigger IRQs and DMA before using the returned proof to
/// advance `cur_time`, and must only skip to the current slice/next-event
/// target. Re-run (or cache with revalidation) after the target or memory
/// changes.
pub(crate) fn prove_arm_idle_loop<I, R>(
    pc: u32,
    instrs: &[u32],
    regs: &[u32; 16],
    cpsr: u32,
    mut is_poll_addr: I,
    mut read_mem: R,
) -> Result<IdleLoopProof, IdleLoopReject>
where
    I: FnMut(u32) -> bool,
    R: FnMut(u32, u8) -> Option<u32>,
{
    let info = match analyze_arm_loop(pc, instrs) {
        IdleLoopAnalysis::Skippable(info) => info,
        IdleLoopAnalysis::Rejected(reason) => return Err(reason),
    };

    let mut local_regs = *regs;
    let mut local_cpsr = cpsr;
    let mut proof = IdleLoopProof {
        live_regs: info.live_regs,
        live_flags: info.live_flags,
        load_count: 0,
        load_addrs: [0; MAX_IDLE_LOOP_LOADS],
        load_sizes: [0; MAX_IDLE_LOOP_LOADS],
        load_values: [0; MAX_IDLE_LOOP_LOADS],
    };

    let body_len = info.instr_count as usize - 1;
    for i in 0..body_len {
        let at = pc.wrapping_add((i as u32) * 4);
        let raw = instrs[i];
        // ARM r15 reads PC+8 of the current instruction.
        local_regs[15] = at.wrapping_add(8);
        let (cond, op) = decode_arm(raw, at)?;
        if !condition_passed(cond, local_cpsr) {
            continue;
        }
        match op {
            ArmOp::Dp {
                opcode,
                set_flags,
                rn,
                rd,
                op2,
            } => {
                execute_dp(
                    &mut local_regs,
                    &mut local_cpsr,
                    opcode,
                    set_flags,
                    rn,
                    rd,
                    op2,
                );
            }
            ArmOp::Load {
                rd,
                rn,
                offset,
                size,
            } => {
                let base = if rn == 15 {
                    at.wrapping_add(8)
                } else {
                    local_regs[rn as usize]
                };
                let addr = base.wrapping_add(offset as u32);
                if addr & (size as u32 - 1) != 0 {
                    return Err(IdleLoopReject::UnalignedLoad);
                }
                if !is_poll_addr(addr) {
                    return Err(IdleLoopReject::MmioNotAllowed);
                }
                let Some(raw_val) = read_mem(addr, size) else {
                    return Err(IdleLoopReject::ReadFailed);
                };
                let value = match size {
                    1 => raw_val & 0xFF,
                    2 => raw_val & 0xFFFF,
                    _ => raw_val,
                };
                let n = proof.load_count as usize;
                if n < MAX_IDLE_LOOP_LOADS {
                    proof.load_addrs[n] = addr;
                    proof.load_sizes[n] = size;
                    proof.load_values[n] = value;
                    proof.load_count += 1;
                }
                local_regs[rd as usize] = value;
            }
            ArmOp::Branch { .. } => return Err(IdleLoopReject::BranchMidBody),
        }
    }

    // Require a load to have actually executed on the proven lap, not merely
    // appeared in the body behind a condition that was false.
    if proof.load_count == 0 {
        return Err(IdleLoopReject::NoLoad);
    }

    let tail_idx = instrs.len() - 1;
    let tail_cond = (instrs[tail_idx] >> 28) as u8;
    // The exit condition must NOT be taken; otherwise the loop exits now and
    // skipping it would lose the instructions after the branch.
    if !condition_passed(tail_cond, local_cpsr) {
        return Err(IdleLoopReject::ExitConditionTaken);
    }

    for reg in 0..15usize {
        if info.live_regs & (1u16 << reg) != 0 && local_regs[reg] != regs[reg] {
            return Err(IdleLoopReject::LiveInputsChanged);
        }
    }
    if info.live_flags && ((cpsr ^ local_cpsr) & 0xF000_0000) != 0 {
        return Err(IdleLoopReject::LiveInputsChanged);
    }

    Ok(proof)
}

#[cfg(test)]
mod tests {
    use super::*;

    const POLL_PC: u32 = 0x0200_0000;
    const POLL_RAM: u32 = 0x0200_4000;

    // ldr r0, [r1]; cmp r0, #1; bne POLL_PC
    const POLL_LOOP: [u32; 3] = [0xE591_0000, 0xE350_0001, 0x1AFF_FFFC];
    // subs r0, r0, #1; bne POLL_PC (delay/countdown loop)
    const DELAY_LOOP: [u32; 2] = [0xE250_0001, 0x1AFF_FFFD];
    // ldr r0, [r1]; str r0, [r2]; bne POLL_PC
    const STORE_LOOP: [u32; 3] = [0xE591_0000, 0xE582_0000, 0x1AFF_FFFC];

    #[test]
    fn self_branch_detection() {
        assert!(is_arm_self_branch(ARM_SELF_BRANCH));
        assert!(!is_arm_self_branch(0xEAFF_FFFD));
        assert!(!is_arm_self_branch(0x0AFF_FFFE));
        assert!(is_thumb_self_branch(THUMB_SELF_BRANCH));
        assert!(!is_thumb_self_branch(0xD1FE));
        assert!(is_self_branch(ARM_SELF_BRANCH, false));
        assert!(is_self_branch(THUMB_SELF_BRANCH as u32, true));
        assert!(!is_self_branch(ARM_SELF_BRANCH, true));
    }

    #[test]
    fn poll_mmio_allowlist() {
        for addr in [
            0x0400_0180, // IPCSYNC
            0x0400_0184, // IPCFIFOCNT
            0x0400_0208, // IME
            0x0400_0210, // IE
            0x0400_0214, // IF
            0x0400_0600, // GXSTAT
        ] {
            assert!(is_allowlisted_poll_mmio(addr), "addr {addr:#010x}");
        }
        // Byte/halfword accesses inside an allowlisted register word.
        assert!(is_allowlisted_poll_mmio(0x0400_0181));
        // Side-effecting or unscheduled registers are not allowlisted.
        assert!(!is_allowlisted_poll_mmio(0x0410_0000)); // IPC FIFO data
        assert!(!is_allowlisted_poll_mmio(0x0400_0006)); // VCOUNT
        assert!(!is_allowlisted_poll_mmio(0x0400_0100)); // timer counter
        assert!(!is_allowlisted_poll_mmio(0x0200_4000)); // RAM is not MMIO
    }

    #[test]
    fn detects_simple_poll_loop() {
        match analyze_arm_loop(POLL_PC, &POLL_LOOP) {
            IdleLoopAnalysis::Skippable(info) => {
                assert_eq!(info.instr_count, 3);
                assert_eq!(info.load_count, 1);
                assert_eq!(info.live_regs, 1 << 1); // r1 base is loop-invariant
                assert!(!info.live_flags); // cmp writes flags before branch reads
                assert!(info.writes_flags);
                assert!(info.reads_flags);
            }
            other => panic!("expected skippable poll loop, got {other:?}"),
        }
    }

    #[test]
    fn rejects_delay_loop() {
        assert_eq!(
            analyze_arm_loop(POLL_PC, &DELAY_LOOP),
            IdleLoopAnalysis::Rejected(IdleLoopReject::CarriedDependency)
        );
    }

    #[test]
    fn rejects_store_loop() {
        assert_eq!(
            analyze_arm_loop(POLL_PC, &STORE_LOOP),
            IdleLoopAnalysis::Rejected(IdleLoopReject::Store)
        );
    }

    #[test]
    fn rejects_non_loop_and_bad_forms() {
        // Unconditional backward branch is not a conditional poll loop.
        assert_eq!(
            analyze_arm_loop(POLL_PC, &[0xEAFF_FFFC]),
            IdleLoopAnalysis::Rejected(IdleLoopReject::NotConditionalBackEdge)
        );
        // Register-offset load: ldr r0, [r1, r2]; bne POLL_PC
        assert_eq!(
            analyze_arm_loop(POLL_PC, &[0xE791_0002, 0x1AFF_FFFD]),
            IdleLoopAnalysis::Rejected(IdleLoopReject::RegisterOffset)
        );
        // No memory load: add r0, r1, r2; bne POLL_PC
        assert_eq!(
            analyze_arm_loop(POLL_PC, &[0xE081_0002, 0x1AFF_FFFD]),
            IdleLoopAnalysis::Rejected(IdleLoopReject::NoLoad)
        );
    }

    #[test]
    fn proof_accepts_spinning_poll_and_rejects_satisfied_exit() {
        let mut regs = [0u32; 16];
        regs[1] = POLL_RAM;
        let is_poll = |addr: u32| addr == POLL_RAM || is_allowlisted_poll_mmio(addr);

        // [POLL_RAM] == 0 -> cmp sets Z=0 -> bne is taken -> spinning.
        let mut mem_zero = |addr: u32, size: u8| -> Option<u32> {
            (addr == POLL_RAM && size == 4).then_some(0)
        };
        let proof =
            prove_arm_idle_loop(POLL_PC, &POLL_LOOP, &regs, 0, is_poll, &mut mem_zero).unwrap();
        assert_eq!(proof.load_count, 1);
        assert_eq!(proof.load_addrs[0], POLL_RAM);
        assert_eq!(proof.load_sizes[0], 4);
        assert_eq!(proof.load_values[0], 0);

        // [POLL_RAM] == 1 -> bne is not taken -> loop would exit immediately.
        let mut mem_one = |addr: u32, size: u8| -> Option<u32> {
            (addr == POLL_RAM && size == 4).then_some(1)
        };
        assert_eq!(
            prove_arm_idle_loop(POLL_PC, &POLL_LOOP, &regs, 0, is_poll, &mut mem_one),
            Err(IdleLoopReject::ExitConditionTaken)
        );
    }

    #[test]
    fn proof_rejects_non_poll_mmio() {
        let mut regs = [0u32; 16];
        regs[1] = 0x0410_0000; // FIFO data port, not allowlisted
        let is_poll = |addr: u32| addr == POLL_RAM || is_allowlisted_poll_mmio(addr);
        let mut read_mem = |_addr: u32, _size: u8| -> Option<u32> { Some(0) };
        assert_eq!(
            prove_arm_idle_loop(POLL_PC, &POLL_LOOP, &regs, 0, is_poll, &mut read_mem),
            Err(IdleLoopReject::MmioNotAllowed)
        );
    }

    #[test]
    fn proof_accepts_allowlisted_mmio_and_ldrh() {
        // ldrh r0, [r1]; cmp r0, #1; bne POLL_PC
        let loop_insns = [0xE1D1_00B0, 0xE350_0001, 0x1AFF_FFFC];
        let mut regs = [0u32; 16];
        regs[1] = 0x0400_0180; // IPCSYNC
        let is_poll = |addr: u32| is_allowlisted_poll_mmio(addr);
        let mut read_mem = |addr: u32, size: u8| -> Option<u32> {
            (addr == 0x0400_0180 && size == 2).then_some(0)
        };
        let proof =
            prove_arm_idle_loop(POLL_PC, &loop_insns, &regs, 0, is_poll, &mut read_mem).unwrap();
        assert_eq!(proof.load_count, 1);
        assert_eq!(proof.load_sizes[0], 2);
    }
}
