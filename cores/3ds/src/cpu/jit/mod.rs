//! Cranelift 0.116 JIT compiler for ARM11 (ARMv6K + VFPv2) using `common/arm-jit`.

#[cfg(feature = "jit")]
use crate::cpu::interp::step_one;
#[cfg(feature = "jit")]
use crate::cpu::state::{Arm11State, MemoryBus};
#[cfg(feature = "jit")]
use arm_jit::{BlockCache, BlockKey, CompiledBlock, JitContext, JitContextBuilder};
#[cfg(feature = "jit")]
use cranelift_codegen::ir::condcodes::IntCC;
#[cfg(feature = "jit")]
use cranelift_codegen::ir::{types, AbiParam, InstBuilder, MemFlags};
#[cfg(feature = "jit")]
use cranelift_module::{FuncId, Module};
#[cfg(feature = "jit")]
use std::mem::offset_of;

#[cfg(feature = "jit")]
#[repr(C)]
pub struct JitBusCtx {
    bus: *mut dyn MemoryBus,
}

#[cfg(feature = "jit")]
extern "C" fn ctr_jit_read8(ctx: *mut JitBusCtx, addr: u32) -> u8 {
    unsafe { (&mut *(*ctx).bus).read8(addr) }
}

#[cfg(feature = "jit")]
extern "C" fn ctr_jit_read16(ctx: *mut JitBusCtx, addr: u32) -> u16 {
    unsafe { (&mut *(*ctx).bus).read16(addr) }
}

#[cfg(feature = "jit")]
extern "C" fn ctr_jit_read32(ctx: *mut JitBusCtx, addr: u32) -> u32 {
    unsafe { (&mut *(*ctx).bus).read32(addr) }
}

#[cfg(feature = "jit")]
extern "C" fn ctr_jit_write8(ctx: *mut JitBusCtx, addr: u32, val: u8) {
    unsafe { (&mut *(*ctx).bus).write8(addr, val) }
}

#[cfg(feature = "jit")]
extern "C" fn ctr_jit_write16(ctx: *mut JitBusCtx, addr: u32, val: u16) {
    unsafe { (&mut *(*ctx).bus).write16(addr, val) }
}

#[cfg(feature = "jit")]
extern "C" fn ctr_jit_write32(ctx: *mut JitBusCtx, addr: u32, val: u32) {
    unsafe { (&mut *(*ctx).bus).write32(addr, val) }
}

#[cfg(feature = "jit")]
extern "C" fn ctr_jit_interp_one(state: *mut Arm11State, ctx: *mut JitBusCtx) -> u32 {
    unsafe { step_one(&mut *state, &mut *(*ctx).bus) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CpuMode {
    Interpreter,
    #[default]
    Jit,
}

#[cfg(feature = "jit")]
pub struct Arm11Jit {
    ctx: JitContext,
    pub cache: BlockCache,
    fn_read32: FuncId,
    fn_write32: FuncId,
    fn_interp_one: FuncId,
    block_seq: u64,
}

// `Arm11Jit` is owned exclusively by `CtrCore` and never shared across threads concurrently.
#[cfg(feature = "jit")]
unsafe impl Send for Arm11Jit {}

#[cfg(feature = "jit")]
impl Arm11Jit {
    pub fn new() -> Result<Self, String> {
        let mut ctx = JitContextBuilder::new()
            .opt_level("speed")
            .symbol("ctr_jit_read8", ctr_jit_read8 as *const u8)
            .symbol("ctr_jit_read16", ctr_jit_read16 as *const u8)
            .symbol("ctr_jit_read32", ctr_jit_read32 as *const u8)
            .symbol("ctr_jit_write8", ctr_jit_write8 as *const u8)
            .symbol("ctr_jit_write16", ctr_jit_write16 as *const u8)
            .symbol("ctr_jit_write32", ctr_jit_write32 as *const u8)
            .symbol("ctr_jit_interp_one", ctr_jit_interp_one as *const u8)
            .build()?;

        let ptr_ty = ctx.pointer_type();

        let mut sig_r32 = ctx.make_signature();
        sig_r32.params.push(AbiParam::new(ptr_ty));
        sig_r32.params.push(AbiParam::new(types::I32));
        sig_r32.returns.push(AbiParam::new(types::I32));
        let fn_read32 = ctx.declare_import("ctr_jit_read32", &sig_r32)?;

        let mut sig_w32 = ctx.make_signature();
        sig_w32.params.push(AbiParam::new(ptr_ty));
        sig_w32.params.push(AbiParam::new(types::I32));
        sig_w32.params.push(AbiParam::new(types::I32));
        let fn_write32 = ctx.declare_import("ctr_jit_write32", &sig_w32)?;

        let mut sig_interp = ctx.make_signature();
        sig_interp.params.push(AbiParam::new(ptr_ty));
        sig_interp.params.push(AbiParam::new(ptr_ty));
        sig_interp.returns.push(AbiParam::new(types::I32));
        let fn_interp_one = ctx.declare_import("ctr_jit_interp_one", &sig_interp)?;

        Ok(Arm11Jit {
            ctx,
            cache: BlockCache::default(),
            fn_read32,
            fn_write32,
            fn_interp_one,
            block_seq: 0,
        })
    }

    pub fn invalidate_addr(&mut self, addr: u32, size: usize) {
        self.cache.invalidate_addr(addr as u64, size as u64);
    }

    pub fn invalidate_all(&mut self) {
        self.cache.flush_all();
    }

    pub fn run_cycles(&mut self, state: &mut Arm11State, bus: &mut dyn MemoryBus, budget: u64) -> u64 {
        let start_cycles = state.cycles;
        let bus_ptr: *mut (dyn MemoryBus + 'static) =
            unsafe { std::mem::transmute(bus as *mut dyn MemoryBus) };
        let mut bus_ctx = JitBusCtx { bus: bus_ptr };
        while state.cycles - start_cycles < budget && state.halted == 0 && state.has_pending_svc == 0 {
            let pc = state.r[15];
            let thumb = state.is_thumb();
            let key = BlockKey::new(pc as u64, u32::from(thumb));
            let code_ptr = if let Some(b) = self.cache.get(key) {
                b.code_ptr
            } else {
                match self.compile_block(pc, thumb, bus) {
                    Ok(block) => {
                        let ptr = block.code_ptr;
                        self.cache.insert(key, block);
                        ptr
                    }
                    Err(_) => {
                        step_one(state, bus);
                        continue;
                    }
                }
            };

            let func: extern "C" fn(*mut Arm11State, *mut JitBusCtx) -> u32 =
                unsafe { std::mem::transmute(code_ptr) };
            let _ran = func(state as *mut Arm11State, &mut bus_ctx as *mut JitBusCtx);
        }
        state.cycles - start_cycles
    }

    fn compile_block(
        &mut self,
        start_pc: u32,
        thumb: bool,
        bus: &mut dyn MemoryBus,
    ) -> Result<CompiledBlock, String> {
        let ptr_ty = self.ctx.pointer_type();
        let mut sig = self.ctx.make_signature();
        sig.params.push(AbiParam::new(ptr_ty));
        sig.params.push(AbiParam::new(ptr_ty));
        sig.returns.push(AbiParam::new(types::I32));

        let seq = self.block_seq;
        self.block_seq += 1;
        let name = format!("arm11_blk_{start_pc:08x}_{}", seq);

        let fn_read32 = self.fn_read32;
        let fn_write32 = self.fn_write32;
        let fn_interp_one = self.fn_interp_one;

        // Fetch instructions up to 32 instructions or branch/SVC
        let step_size: u32 = if thumb { 2 } else { 4 };
        let max_insns = 32usize;
        let mut insns = Vec::with_capacity(max_insns);
        let mut cur_pc = start_pc;
        for _ in 0..max_insns {
            let raw = if thumb {
                bus.fetch16(cur_pc) as u32
            } else {
                bus.fetch32(cur_pc)
            };
            insns.push((cur_pc, raw));
            cur_pc = cur_pc.wrapping_add(step_size);
            if thumb {
                // Stop block on branches or SVC
                let top3 = (raw >> 13) & 7;
                if top3 == 6 || top3 == 7 || (raw & 0xFC00) == 0x4400 || (raw & 0xF600) == 0xB400 {
                    break;
                }
            } else {
                let op_class = (raw >> 25) & 7;
                let cond = (raw >> 28) & 0xF;
                if cond == 0xF
                    || op_class == 0b101
                    || (op_class == 0b111 && ((raw >> 24) & 0xF) == 0xF)
                    || (op_class == 0b000 && (raw & 0x0FF0_00D0) == 0x0120_0010)
                    || ((op_class == 0b000 || op_class == 0b001) && ((raw >> 12) & 0xF) == 15)
                {
                    break;
                }
            }
        }
        let end_addr = cur_pc as u64;

        let code_ptr = self.ctx.compile_function(&name, sig, |builder, module| {
            let entry = builder.create_block();
            builder.append_block_params_for_function_params(entry);
            builder.switch_to_block(entry);
            builder.seal_block(entry);

            let state_ptr = builder.block_params(entry)[0];
            let bus_ptr = builder.block_params(entry)[1];
            let f_read32 = module.declare_func_in_func(fn_read32, builder.func);
            let f_write32 = module.declare_func_in_func(fn_write32, builder.func);
            let f_interp = module.declare_func_in_func(fn_interp_one, builder.func);

            let mut total_cycles = builder.ins().iconst(types::I32, 0);
            let mut terminated = false;

            for &(pc, instr) in &insns {
                if thumb {
                    // Thumb instructions delegate to interp_one to preserve exact flags/PC
                    let call = builder.ins().call(f_interp, &[state_ptr, bus_ptr]);
                    let cyc = builder.inst_results(call)[0];
                    total_cycles = builder.ins().iadd(total_cycles, cyc);

                    let svc_flag = builder.ins().load(
                        types::I32,
                        MemFlags::new(),
                        state_ptr,
                        offset_of!(Arm11State, has_pending_svc) as i32,
                    );
                    let halted_flag = builder.ins().load(
                        types::I32,
                        MemFlags::new(),
                        state_ptr,
                        offset_of!(Arm11State, halted) as i32,
                    );
                    let stop = builder.ins().bor(svc_flag, halted_flag);
                    let is_stop = builder.ins().icmp_imm(IntCC::NotEqual, stop, 0);
                    let cont_blk = builder.create_block();
                    let exit_blk = builder.create_block();
                    builder.ins().brif(is_stop, exit_blk, &[], cont_blk, &[]);
                    builder.seal_block(exit_blk);
                    builder.switch_to_block(exit_blk);
                    builder.ins().return_(&[total_cycles]);
                    builder.seal_block(cont_blk);
                    builder.switch_to_block(cont_blk);
                    continue;
                }

                let cond = (instr >> 28) & 0xF;
                if cond == 0xE {
                    if let Some(inline_terminated) = emit_arm_uncond(
                        builder,
                        state_ptr,
                        bus_ptr,
                        f_read32,
                        f_write32,
                        pc,
                        instr,
                    ) {
                        // Increment state.cycles by 1
                        let cyc64 = builder.ins().load(
                            types::I64,
                            MemFlags::new(),
                            state_ptr,
                            offset_of!(Arm11State, cycles) as i32,
                        );
                        let new_cyc64 = builder.ins().iadd_imm(cyc64, 1);
                        builder.ins().store(
                            MemFlags::new(),
                            new_cyc64,
                            state_ptr,
                            offset_of!(Arm11State, cycles) as i32,
                        );
                        total_cycles = builder.ins().iadd_imm(total_cycles, 1);
                        if inline_terminated {
                            terminated = true;
                            break;
                        }
                        continue;
                    }
                }

                // Fallback to `ctr_jit_interp_one` for complex/conditional instructions
                let call = builder.ins().call(f_interp, &[state_ptr, bus_ptr]);
                let cyc = builder.inst_results(call)[0];
                total_cycles = builder.ins().iadd(total_cycles, cyc);

                let svc_flag = builder.ins().load(
                    types::I32,
                    MemFlags::new(),
                    state_ptr,
                    offset_of!(Arm11State, has_pending_svc) as i32,
                );
                let halted_flag = builder.ins().load(
                    types::I32,
                    MemFlags::new(),
                    state_ptr,
                    offset_of!(Arm11State, halted) as i32,
                );
                let stop = builder.ins().bor(svc_flag, halted_flag);
                let is_stop = builder.ins().icmp_imm(IntCC::NotEqual, stop, 0);
                let cont_blk = builder.create_block();
                let exit_blk = builder.create_block();
                builder.ins().brif(is_stop, exit_blk, &[], cont_blk, &[]);
                builder.seal_block(exit_blk);
                builder.switch_to_block(exit_blk);
                builder.ins().return_(&[total_cycles]);
                builder.seal_block(cont_blk);
                builder.switch_to_block(cont_blk);
            }

            let _ = terminated;
            builder.ins().return_(&[total_cycles]);
            Ok(())
        })?;

        Ok(CompiledBlock {
            code_ptr,
            start_addr: start_pc as u64,
            end_addr,
            chain_slot: None,
        })
    }
}

#[cfg(feature = "jit")]
#[inline]
fn reg_offset(reg: usize) -> i32 {
    (offset_of!(Arm11State, r) + reg * 4) as i32
}

#[cfg(feature = "jit")]
#[inline]
fn vfp_s_offset(s: usize) -> i32 {
    (offset_of!(Arm11State, vfp_s) + (s & 31) * 4) as i32
}

#[cfg(feature = "jit")]
fn load_arm_reg(
    builder: &mut cranelift_frontend::FunctionBuilder,
    state_ptr: cranelift_codegen::ir::Value,
    reg: usize,
    pc: u32,
) -> cranelift_codegen::ir::Value {
    if reg == 15 {
        builder.ins().iconst(types::I32, pc.wrapping_add(8) as i64)
    } else {
        builder
            .ins()
            .load(types::I32, MemFlags::new(), state_ptr, reg_offset(reg))
    }
}

/// Emits Cranelift IR for hot unconditional ARMv6K + VFPv2 instructions.
/// Returns `Some(terminated)` if emitted inline, or `None` to fall back to `interp_one`.
#[cfg(feature = "jit")]
fn emit_arm_uncond(
    builder: &mut cranelift_frontend::FunctionBuilder,
    state_ptr: cranelift_codegen::ir::Value,
    bus_ptr: cranelift_codegen::ir::Value,
    f_read32: cranelift_codegen::ir::FuncRef,
    f_write32: cranelift_codegen::ir::FuncRef,
    pc: u32,
    instr: u32,
) -> Option<bool> {
    let op_class = (instr >> 25) & 7;

    // 1. Branch / Branch with Link (B / BL)
    if op_class == 0b101 {
        let link = ((instr >> 24) & 1) != 0;
        let imm24 = ((instr as i32) << 8) >> 6;
        let target = pc.wrapping_add(8).wrapping_add(imm24 as u32);
        if link {
            let lr_val = builder.ins().iconst(types::I32, pc.wrapping_add(4) as i64);
            builder
                .ins()
                .store(MemFlags::new(), lr_val, state_ptr, reg_offset(14));
        }
        let target_val = builder.ins().iconst(types::I32, target as i64);
        builder
            .ins()
            .store(MemFlags::new(), target_val, state_ptr, reg_offset(15));
        return Some(true);
    }

    // 2. Data processing (non-S-bit, Rd != 15, imm or unshifted reg)
    if op_class == 0b000 || op_class == 0b001 {
        // MUL (no S-bit)
        if op_class == 0b000 && (instr & 0x0FF0_00F0) == 0x0000_0090 {
            let rd = ((instr >> 16) & 0xF) as usize;
            let rs = ((instr >> 8) & 0xF) as usize;
            let rm = (instr & 0xF) as usize;
            if rd != 15 && rs != 15 && rm != 15 {
                let a = load_arm_reg(builder, state_ptr, rm, pc);
                let b = load_arm_reg(builder, state_ptr, rs, pc);
                let res = builder.ins().imul(a, b);
                builder
                    .ins()
                    .store(MemFlags::new(), res, state_ptr, reg_offset(rd));
                let next_pc = builder.ins().iconst(types::I32, pc.wrapping_add(4) as i64);
                builder
                    .ins()
                    .store(MemFlags::new(), next_pc, state_ptr, reg_offset(15));
                return Some(false);
            }
        }

        // Standard DP with S == 0 and Rd != 15
        let s = ((instr >> 20) & 1) != 0;
        let op = (instr >> 21) & 0xF;
        let rn = ((instr >> 16) & 0xF) as usize;
        let rd = ((instr >> 12) & 0xF) as usize;
        let is_dp_imm = op_class == 0b001;
        let is_dp_unshifted_reg = op_class == 0b000 && (instr & 0xFF0) == 0;
        let is_misc = op_class == 0b000 && (op & 0b1100) == 0b1000 && !s;
        if !s && !is_misc && rd != 15 && (is_dp_imm || is_dp_unshifted_reg) {
            let op2 = if is_dp_imm {
                let imm8 = instr & 0xFF;
                let rot = ((instr >> 8) & 0xF) * 2;
                builder
                    .ins()
                    .iconst(types::I32, imm8.rotate_right(rot) as i64)
            } else {
                let rm = (instr & 0xF) as usize;
                load_arm_reg(builder, state_ptr, rm, pc)
            };

            let res = match op {
                0x0 => {
                    let a = load_arm_reg(builder, state_ptr, rn, pc);
                    builder.ins().band(a, op2)
                }
                0x1 => {
                    let a = load_arm_reg(builder, state_ptr, rn, pc);
                    builder.ins().bxor(a, op2)
                }
                0x2 => {
                    let a = load_arm_reg(builder, state_ptr, rn, pc);
                    builder.ins().isub(a, op2)
                }
                0x4 => {
                    let a = load_arm_reg(builder, state_ptr, rn, pc);
                    builder.ins().iadd(a, op2)
                }
                0xC => {
                    let a = load_arm_reg(builder, state_ptr, rn, pc);
                    builder.ins().bor(a, op2)
                }
                0xD => op2, // MOV
                0xF => builder.ins().bnot(op2), // MVN
                _ => return None,
            };

            builder
                .ins()
                .store(MemFlags::new(), res, state_ptr, reg_offset(rd));
            let next_pc = builder.ins().iconst(types::I32, pc.wrapping_add(4) as i64);
            builder
                .ins()
                .store(MemFlags::new(), next_pc, state_ptr, reg_offset(15));
            return Some(false);
        }
    }

    // 3. LDR / STR immediate (32-bit word, pre-indexed, no writeback, Rd != 15)
    if op_class == 0b010 {
        let p = ((instr >> 24) & 1) != 0;
        let u = ((instr >> 23) & 1) != 0;
        let b = ((instr >> 22) & 1) != 0;
        let w = ((instr >> 21) & 1) != 0;
        let l = ((instr >> 20) & 1) != 0;
        let rn = ((instr >> 16) & 0xF) as usize;
        let rd = ((instr >> 12) & 0xF) as usize;
        if p && !w && !b && rd != 15 {
            let off = (instr & 0xFFF) as i64;
            let base = load_arm_reg(builder, state_ptr, rn, pc);
            let addr = if u {
                builder.ins().iadd_imm(base, off)
            } else {
                builder.ins().iadd_imm(base, -off)
            };
            if l {
                let call = builder.ins().call(f_read32, &[bus_ptr, addr]);
                let val = builder.inst_results(call)[0];
                builder
                    .ins()
                    .store(MemFlags::new(), val, state_ptr, reg_offset(rd));
            } else {
                let val = load_arm_reg(builder, state_ptr, rd, pc);
                builder.ins().call(f_write32, &[bus_ptr, addr, val]);
            }
            let next_pc = builder.ins().iconst(types::I32, pc.wrapping_add(4) as i64);
            builder
                .ins()
                .store(MemFlags::new(), next_pc, state_ptr, reg_offset(15));
            return Some(false);
        }
    }

    // 4. VFPv2 single-precision VADD.F32 / VSUB.F32 / VMUL.F32 / VDIV.F32
    if ((instr >> 24) & 0xF) == 0xE && ((instr >> 8) & 0xF) == 10 && ((instr >> 4) & 1) == 0 {
        let d_bit = (instr >> 22) & 1;
        let opc1 = ((instr >> 20) & 0x3) | (((instr >> 23) & 1) << 2);
        let opc2_bit6 = (instr >> 6) & 1;
        let vn = (instr >> 16) & 0xF;
        let vd = (instr >> 12) & 0xF;
        let n_bit = (instr >> 7) & 1;
        let m_bit = (instr >> 5) & 1;
        let vm = instr & 0xF;
        let sd = (((vd & 0xF) << 1) | d_bit) as usize;
        let sn = (((vn & 0xF) << 1) | n_bit) as usize;
        let sm = (((vm & 0xF) << 1) | m_bit) as usize;

        if matches!((opc1, opc2_bit6), (0b010, 0) | (0b011, 0) | (0b011, 1) | (0b100, 0)) {
            let a = builder
                .ins()
                .load(types::F32, MemFlags::new(), state_ptr, vfp_s_offset(sn));
            let b = builder
                .ins()
                .load(types::F32, MemFlags::new(), state_ptr, vfp_s_offset(sm));
            let res = match (opc1, opc2_bit6) {
                (0b010, 0) => builder.ins().fmul(a, b),
                (0b011, 0) => builder.ins().fadd(a, b),
                (0b011, 1) => builder.ins().fsub(a, b),
                (0b100, 0) => builder.ins().fdiv(a, b),
                _ => unreachable!(),
            };
            builder
                .ins()
                .store(MemFlags::new(), res, state_ptr, vfp_s_offset(sd));
            let next_pc = builder.ins().iconst(types::I32, pc.wrapping_add(4) as i64);
            builder
                .ins()
                .store(MemFlags::new(), next_pc, state_ptr, reg_offset(15));
            return Some(false);
        }
    }

    None
}
