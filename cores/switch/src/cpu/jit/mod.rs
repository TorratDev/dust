//! Cranelift 0.116 AArch64 JIT compiler using `common/arm-jit`.

pub mod pptc;

#[cfg(feature = "jit")]
use crate::cpu::interp::int::step_instruction;
#[cfg(feature = "jit")]
use crate::cpu::state::{Arm64State, MemoryBus64, StepOutcome};
#[cfg(feature = "jit")]
use arm_jit::{
    BackendKind, BlockCache, BlockKey, CompiledBlock, CpuBackend, JitContext, JitContextBuilder,
    StepOutcome as JitStepOutcome,
};
#[cfg(feature = "jit")]
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, MemFlags};
#[cfg(feature = "jit")]
use cranelift_frontend::FunctionBuilder;
#[cfg(feature = "jit")]
use pptc::PptcCache;
#[cfg(feature = "jit")]
use std::mem::offset_of;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CpuMode {
    Interpreter,
    #[default]
    Jit,
    Nce,
}

#[cfg(feature = "jit")]
type JitBlockFn = extern "C" fn(*mut Arm64State, *mut u8) -> u64;

#[cfg(feature = "jit")]
pub struct Arm64Jit {
    ctx: JitContext,
    pub cache: BlockCache,
    pub pptc: Option<PptcCache>,
    pub compiled_blocks: u64,
    pub cache_hits: u64,
    block_seq: u64,
}

// `Arm64Jit` is owned exclusively by `NxCore` and never shared across threads concurrently.
#[cfg(feature = "jit")]
unsafe impl Send for Arm64Jit {}

#[cfg(feature = "jit")]
impl Arm64Jit {
    pub fn new() -> Result<Self, String> {
        let ctx = JitContextBuilder::new().opt_level("speed").build()?;
        Ok(Arm64Jit {
            ctx,
            cache: BlockCache::default(),
            pptc: None,
            compiled_blocks: 0,
            cache_hits: 0,
            block_seq: 0,
        })
    }

    pub fn invalidate_range(&mut self, addr: u64, len: usize) {
        self.cache
            .invalidate_range(addr, addr.saturating_add(len as u64));
    }

    pub fn flush_all(&mut self) {
        self.cache.flush_all();
    }

    /// Pre-compiles hot PCs from an attached [`PptcCache`].
    pub fn warmup_from_pptc<M: MemoryBus64>(&mut self, mem: &mut M) -> usize {
        let pcs = match &self.pptc {
            Some(pptc) => pptc.hot_pcs(1),
            None => return 0,
        };
        let mut warmed = 0usize;
        for pc in pcs.into_iter().take(256) {
            let key = BlockKey::new(pc, 0);
            if self.cache.get(key).is_none() {
                if let Ok((block, _)) = self.compile_block(pc, mem) {
                    self.cache.insert(key, block);
                    warmed += 1;
                }
            }
        }
        warmed
    }

    pub fn run_cycles<M: MemoryBus64>(
        &mut self,
        cpu: &mut Arm64State,
        mem: &mut M,
        budget: u64,
    ) -> (StepOutcome, u64) {
        let start = cpu.cycles;
        while cpu.cycles.wrapping_sub(start) < budget && !cpu.halted {
            let key = BlockKey::new(cpu.pc, 0);
            if let Some(block) = self.cache.get(key) {
                self.cache_hits += 1;
                let fn_ptr: JitBlockFn = unsafe { std::mem::transmute(block.code_ptr) };
                let executed = fn_ptr(cpu as *mut Arm64State, std::ptr::null_mut());
                if executed == 0 {
                    let out = step_instruction(cpu, mem);
                    if out != StepOutcome::Continue {
                        return (out, cpu.cycles.wrapping_sub(start));
                    }
                } else {
                    cpu.cycles = cpu.cycles.wrapping_add(executed);
                }
                continue;
            }

            if !can_emit_aarch64(mem.fetch32(cpu.pc)) {
                let out = step_instruction(cpu, mem);
                if out != StepOutcome::Continue {
                    return (out, cpu.cycles.wrapping_sub(start));
                }
                continue;
            }

            if let Ok((block, insn_count)) = self.compile_block(cpu.pc, mem) {
                if insn_count > 0 {
                    let fn_ptr: JitBlockFn = unsafe { std::mem::transmute(block.code_ptr) };
                    self.cache.insert(key, block);
                    self.compiled_blocks += 1;
                    if let Some(pptc) = &mut self.pptc {
                        pptc.record_block(cpu.pc, insn_count);
                    }
                    let executed = fn_ptr(cpu as *mut Arm64State, std::ptr::null_mut());
                    cpu.cycles = cpu.cycles.wrapping_add(executed);
                    continue;
                }
            }

            let out = step_instruction(cpu, mem);
            if out != StepOutcome::Continue {
                return (out, cpu.cycles.wrapping_sub(start));
            }
        }

        let outcome = if cpu.halted {
            StepOutcome::Halted
        } else {
            StepOutcome::Continue
        };
        (outcome, cpu.cycles.wrapping_sub(start))
    }

    fn compile_block<M: MemoryBus64>(
        &mut self,
        start_pc: u64,
        mem: &mut M,
    ) -> Result<(CompiledBlock, u32), String> {
        let first_insn = mem.fetch32(start_pc);
        if !can_emit_aarch64(first_insn) {
            return Err("cannot emit empty JIT block".to_string());
        }

        let mut insns = Vec::with_capacity(32);
        insns.push((start_pc, first_insn));
        let mut pc = start_pc.wrapping_add(4);
        if !is_branch(first_insn) {
            for _ in 1..32 {
                let insn = mem.fetch32(pc);
                if !can_emit_aarch64(insn) {
                    break;
                }
                insns.push((pc, insn));
                pc = pc.wrapping_add(4);
                if is_branch(insn) {
                    break;
                }
            }
        }

        let ptr_type = self.ctx.pointer_type();
        let mut sig = self.ctx.make_signature();
        sig.params.push(AbiParam::new(ptr_type)); // cpu: *mut Arm64State
        sig.params.push(AbiParam::new(ptr_type)); // fastmem: *mut u8
        sig.returns.push(AbiParam::new(types::I64));

        let seq = self.block_seq;
        self.block_seq += 1;
        let name = format!("arm64_blk_{start_pc:016x}_{seq}");

        let insn_count = insns.len() as u32;
        let end_addr = pc;

        let code_ptr = self.ctx.compile_function(&name, sig, |builder, _module| {
            let entry_bb = builder.create_block();
            builder.append_block_params_for_function_params(entry_bb);
            builder.switch_to_block(entry_bb);
            builder.seal_block(entry_bb);

            let cpu_ptr = builder.block_params(entry_bb)[0];

            let mut ended_with_branch = false;
            for &(cur_pc, insn) in &insns {
                emit_aarch64_insn(builder, cpu_ptr, cur_pc, insn);
                if is_branch(insn) {
                    ended_with_branch = true;
                }
            }

            if !ended_with_branch {
                let next_pc_val = builder.ins().iconst(types::I64, end_addr as i64);
                builder.ins().store(
                    MemFlags::trusted(),
                    next_pc_val,
                    cpu_ptr,
                    offset_of!(Arm64State, pc) as i32,
                );
            }
            let c = builder.ins().iconst(types::I64, insn_count as i64);
            builder.ins().return_(&[c]);
            Ok(())
        })?;

        Ok((
            CompiledBlock {
                code_ptr,
                start_addr: start_pc,
                end_addr,
                chain_slot: None,
            },
            insn_count,
        ))
    }
}

#[cfg(feature = "jit")]
impl CpuBackend for Arm64Jit {
    fn kind(&self) -> BackendKind {
        BackendKind::CraneliftJit
    }

    fn run_cycles(&mut self, _budget: u64) -> JitStepOutcome {
        JitStepOutcome {
            cycles_executed: 0,
            halted: false,
        }
    }

    fn invalidate_range(&mut self, start_addr: u64, end_addr: u64) {
        self.cache.invalidate_range(start_addr, end_addr);
    }

    fn flush_cache(&mut self) {
        self.cache.flush_all();
    }
}

#[cfg(feature = "jit")]
fn is_branch(insn: u32) -> bool {
    (insn & 0x7C00_0000) == 0x1400_0000 || (insn & 0xFE1F_FC1F) == 0xD61F_0000
}

#[cfg(feature = "jit")]
fn can_emit_aarch64(insn: u32) -> bool {
    if insn == 0xD503_201F {
        return true;
    }
    if (insn & 0x1F80_0000) == 0x1280_0000 {
        let opc = (insn >> 29) & 3;
        return opc == 2 || opc == 3;
    }
    if (insn & 0x1F00_0000) == 0x1100_0000 {
        let set_flags = ((insn >> 29) & 1) != 0;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        return !set_flags && rn < 31 && rd < 31;
    }
    if (insn & 0x1F20_0000) == 0x0B00_0000 {
        let set_flags = ((insn >> 29) & 1) != 0;
        let shift = (insn >> 22) & 3;
        let imm6 = (insn >> 10) & 0x3F;
        return !set_flags && shift == 0 && imm6 == 0;
    }
    if (insn & 0x1F00_0000) == 0x0A00_0000 {
        let opc = (insn >> 29) & 3;
        let shift = (insn >> 22) & 3;
        let invert = ((insn >> 21) & 1) != 0;
        let imm6 = (insn >> 10) & 0x3F;
        return opc < 3 && !invert && shift == 0 && imm6 == 0;
    }
    if (insn & 0x7C00_0000) == 0x1400_0000 {
        return true;
    }
    if (insn & 0xFE1F_FC1F) == 0xD61F_0000 {
        return true;
    }
    false
}

#[cfg(feature = "jit")]
fn load_x(
    builder: &mut FunctionBuilder,
    cpu_ptr: cranelift_codegen::ir::Value,
    reg: u32,
) -> cranelift_codegen::ir::Value {
    if reg >= 31 {
        builder.ins().iconst(types::I64, 0)
    } else {
        let off = offset_of!(Arm64State, x) + (reg as usize) * 8;
        builder
            .ins()
            .load(types::I64, MemFlags::trusted(), cpu_ptr, off as i32)
    }
}

#[cfg(feature = "jit")]
fn store_x(
    builder: &mut FunctionBuilder,
    cpu_ptr: cranelift_codegen::ir::Value,
    reg: u32,
    val: cranelift_codegen::ir::Value,
) {
    if reg < 31 {
        let off = offset_of!(Arm64State, x) + (reg as usize) * 8;
        builder
            .ins()
            .store(MemFlags::trusted(), val, cpu_ptr, off as i32);
    }
}

#[cfg(feature = "jit")]
fn emit_aarch64_insn(
    builder: &mut FunctionBuilder,
    cpu_ptr: cranelift_codegen::ir::Value,
    pc: u64,
    insn: u32,
) {
    if insn == 0xD503_201F {
        return;
    }

    if (insn & 0x1F80_0000) == 0x1280_0000 {
        let sf = (insn >> 31) & 1;
        let opc = (insn >> 29) & 3;
        let hw = ((insn >> 21) & 3) * 16;
        let imm16 = ((insn >> 5) & 0xFFFF) as u64;
        let rd = insn & 0x1F;
        if opc == 2 {
            let val = builder.ins().iconst(types::I64, (imm16 << hw) as i64);
            store_x(builder, cpu_ptr, rd, val);
            return;
        }
        if opc == 3 {
            let prev = load_x(builder, cpu_ptr, rd);
            let mask = builder.ins().iconst(types::I64, !(0xFFFFu64 << hw) as i64);
            let masked = builder.ins().band(prev, mask);
            let imm = builder.ins().iconst(types::I64, (imm16 << hw) as i64);
            let mut combined = builder.ins().bor(masked, imm);
            if sf == 0 {
                let m32 = builder.ins().iconst(types::I64, 0xFFFF_FFFFi64);
                combined = builder.ins().band(combined, m32);
            }
            store_x(builder, cpu_ptr, rd, combined);
            return;
        }
    }

    if (insn & 0x1F00_0000) == 0x1100_0000 {
        let sf = (insn >> 31) & 1;
        let is_sub = ((insn >> 30) & 1) != 0;
        let sh = (insn >> 22) & 1;
        let imm12 = ((insn >> 10) & 0xFFF) as u64;
        let imm = if sh != 0 { imm12 << 12 } else { imm12 };
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let a = load_x(builder, cpu_ptr, rn);
        let b = builder.ins().iconst(types::I64, imm as i64);
        let mut res = if is_sub {
            builder.ins().isub(a, b)
        } else {
            builder.ins().iadd(a, b)
        };
        if sf == 0 {
            let m32 = builder.ins().iconst(types::I64, 0xFFFF_FFFFi64);
            res = builder.ins().band(res, m32);
        }
        store_x(builder, cpu_ptr, rd, res);
        return;
    }

    if (insn & 0x1F20_0000) == 0x0B00_0000 {
        let sf = (insn >> 31) & 1;
        let is_sub = ((insn >> 30) & 1) != 0;
        let rm = (insn >> 16) & 0x1F;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let a = load_x(builder, cpu_ptr, rn);
        let b = load_x(builder, cpu_ptr, rm);
        let mut res = if is_sub {
            builder.ins().isub(a, b)
        } else {
            builder.ins().iadd(a, b)
        };
        if sf == 0 {
            let m32 = builder.ins().iconst(types::I64, 0xFFFF_FFFFi64);
            res = builder.ins().band(res, m32);
        }
        store_x(builder, cpu_ptr, rd, res);
        return;
    }

    if (insn & 0x1F00_0000) == 0x0A00_0000 {
        let sf = (insn >> 31) & 1;
        let opc = (insn >> 29) & 3;
        let rm = (insn >> 16) & 0x1F;
        let rn = (insn >> 5) & 0x1F;
        let rd = insn & 0x1F;
        let a = load_x(builder, cpu_ptr, rn);
        let b = load_x(builder, cpu_ptr, rm);
        let mut res = match opc {
            0 => builder.ins().band(a, b),
            1 => builder.ins().bor(a, b),
            _ => builder.ins().bxor(a, b),
        };
        if sf == 0 {
            let m32 = builder.ins().iconst(types::I64, 0xFFFF_FFFFi64);
            res = builder.ins().band(res, m32);
        }
        store_x(builder, cpu_ptr, rd, res);
        return;
    }

    if (insn & 0x7C00_0000) == 0x1400_0000 {
        let is_link = (insn >> 31) != 0;
        let imm26 = (((((insn & 0x03FF_FFFF) as i32) << 6) >> 6) as i64) << 2;
        if is_link {
            let lr = builder.ins().iconst(types::I64, pc.wrapping_add(4) as i64);
            store_x(builder, cpu_ptr, 30, lr);
        }
        let target = builder
            .ins()
            .iconst(types::I64, (pc as i64).wrapping_add(imm26));
        builder.ins().store(
            MemFlags::trusted(),
            target,
            cpu_ptr,
            offset_of!(Arm64State, pc) as i32,
        );
        return;
    }

    if (insn & 0xFE1F_FC1F) == 0xD61F_0000 {
        let op = (insn >> 21) & 3;
        let rn = (insn >> 5) & 0x1F;
        let target = load_x(builder, cpu_ptr, rn);
        if op == 1 {
            let lr = builder.ins().iconst(types::I64, pc.wrapping_add(4) as i64);
            store_x(builder, cpu_ptr, 30, lr);
        }
        builder.ins().store(
            MemFlags::trusted(),
            target,
            cpu_ptr,
            offset_of!(Arm64State, pc) as i32,
        );
    }
}

#[cfg(all(test, feature = "jit"))]
mod tests {
    use super::*;
    use crate::cpu::interp::run_cycles as interp_run_cycles;

    struct TestBus {
        mem: Vec<u8>,
    }

    impl TestBus {
        fn new(size: usize, code: &[u32]) -> Self {
            let mut mem = vec![0u8; size];
            for (i, &w) in code.iter().enumerate() {
                let off = i * 4;
                mem[off..off + 4].copy_from_slice(&w.to_le_bytes());
            }
            Self { mem }
        }
    }

    impl MemoryBus64 for TestBus {
        fn read8(&mut self, addr: u64) -> u8 {
            self.mem.get(addr as usize).copied().unwrap_or(0)
        }
        fn read16(&mut self, addr: u64) -> u16 {
            let a = addr as usize;
            u16::from_le_bytes(self.mem[a..a + 2].try_into().unwrap_or([0; 2]))
        }
        fn read32(&mut self, addr: u64) -> u32 {
            let a = addr as usize;
            u32::from_le_bytes(self.mem[a..a + 4].try_into().unwrap_or([0; 4]))
        }
        fn read64(&mut self, addr: u64) -> u64 {
            let a = addr as usize;
            u64::from_le_bytes(self.mem[a..a + 8].try_into().unwrap_or([0; 8]))
        }
        fn write8(&mut self, addr: u64, val: u8) {
            if let Some(b) = self.mem.get_mut(addr as usize) {
                *b = val;
            }
        }
        fn write16(&mut self, addr: u64, val: u16) {
            let a = addr as usize;
            if a + 2 <= self.mem.len() {
                self.mem[a..a + 2].copy_from_slice(&val.to_le_bytes());
            }
        }
        fn write32(&mut self, addr: u64, val: u32) {
            let a = addr as usize;
            if a + 4 <= self.mem.len() {
                self.mem[a..a + 4].copy_from_slice(&val.to_le_bytes());
            }
        }
        fn write64(&mut self, addr: u64, val: u64) {
            let a = addr as usize;
            if a + 8 <= self.mem.len() {
                self.mem[a..a + 8].copy_from_slice(&val.to_le_bytes());
            }
        }
        fn fetch32(&mut self, addr: u64) -> u32 {
            self.read32(addr)
        }
    }

    #[test]
    fn non_emittable_loop_skips_cranelift_compilation() {
        let code = [
            0xF940_0022, // 0: LDR X2, [X1, #0]
            0x4E04_0C40, // 1: DUP V0.4S, W2
            0xF900_0420, // 2: STR X0, [X1, #8]
            0xD400_03C1, // 3: SVC #0x1E
            0xF100_0400, // 4: SUBS X0, X0, #1
            0xB5FF_FF60, // 5: CBNZ X0, -20 -> pc = 0
            0xD420_0000, // 6: BRK #0
        ];
        for &insn in &code {
            assert!(
                !can_emit_aarch64(insn),
                "expected instruction {insn:#010x} to be non-JIT-emittable"
            );
        }

        let mut bus_interp = TestBus::new(0x2000, &code);
        bus_interp.write64(0x1000, 0x1234_5678_9ABC_DEF0);
        let mut cpu_interp = Arm64State::new();
        cpu_interp.x[0] = 8;
        cpu_interp.x[1] = 0x1000;

        let mut bus_jit = TestBus::new(0x2000, &code);
        bus_jit.write64(0x1000, 0x1234_5678_9ABC_DEF0);
        let mut cpu_jit = cpu_interp.clone();

        let mut jit = Arm64Jit::new().unwrap();
        let mut pptc = PptcCache::new(1, 2, None);
        for pc in [0u64, 4, 8, 12] {
            pptc.record_block(pc, 1);
            assert!(jit.compile_block(pc, &mut bus_jit).is_err());
        }
        jit.pptc = Some(pptc);
        assert_eq!(jit.warmup_from_pptc(&mut bus_jit), 0);
        for pc in [0u64, 4, 8, 12] {
            assert!(jit.cache.get(BlockKey::new(pc, 0)).is_none());
        }
        assert_eq!(jit.compiled_blocks, 0);
        assert_eq!(jit.block_seq, 0);

        let mut interp_cycles = 0u64;
        let mut jit_cycles = 0u64;
        let mut svc_count = 0u32;
        loop {
            let (out_i, ci) = interp_run_cycles(&mut cpu_interp, &mut bus_interp, 64);
            let (out_j, cj) = jit.run_cycles(&mut cpu_jit, &mut bus_jit, 64);
            interp_cycles += ci;
            jit_cycles += cj;
            assert_eq!(out_j, out_i);
            assert_eq!(cj, ci);
            assert_eq!(cpu_jit.serialize(), cpu_interp.serialize());
            assert_eq!(cpu_jit.exclusive_addr, cpu_interp.exclusive_addr);
            assert_eq!(bus_jit.mem, bus_interp.mem);
            match out_i {
                StepOutcome::Svc(0x1E) => svc_count += 1,
                StepOutcome::Halted => break,
                other => panic!("unexpected outcome: {other:?}"),
            }
        }

        assert_eq!(svc_count, 8);
        assert_eq!(jit_cycles, interp_cycles);
        assert_eq!(cpu_jit.cycles, cpu_interp.cycles);
        assert_eq!(jit.compiled_blocks, 0);
        assert_eq!(jit.block_seq, 0);
        assert_eq!(jit.cache_hits, 0);
    }
}

