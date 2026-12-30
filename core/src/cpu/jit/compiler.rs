use super::{
    cache::{BlockCache, BlockFn, CompiledBlock, PAGE_SHIFT},
    state::CpuState,
    Jit,
};
use crate::{
    cpu::{
        arm7::bus::{self as arm7_bus, ptrs as arm7_ptrs},
        arm9::{bus as arm9_bus, cp15::ptrs as arm9_ptrs},
        bus::CpuAccess,
        interpreter::Regs,
    },
    emu::Emu,
};
use arm_decoder::{
    arm::{
        self, DpOpTy, DpOperand, Instr as ArmInstr, MiscAddressing, MiscTransferTy, ShiftTy,
        UncondInstr, WbAddressing, WbOff,
    },
    thumb::{
        self, DpOpImm8Type, DpOpRegType, DpOpSpecialType, Instr as ThumbInstr, LoadStoreRegTy,
        ShiftImmType,
    },
    Processor,
};
use cranelift_codegen::ir::{
    condcodes::IntCC, types, AbiParam, Block, InstBuilder, MemFlags, Signature, Value,
};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_module::{FuncId, Linkage, Module};
use std::{mem::offset_of, sync::OnceLock};

const MAX_BLOCK_INSTRS: usize = 64;

pub(crate) const IDLE_SPIN_SENTINEL: u32 = u32::MAX;

pub(crate) extern "C" fn idle_spin_block(
    _emu: *mut Emu<Jit>,
    _state: *mut CpuState,
    _ptrs: *const u8,
    _timings: *const u8,
    _max_cycles: u32,
) -> u32 {
    IDLE_SPIN_SENTINEL
}

fn arm9_cond_table() -> &'static [ArmInstr] {
    static TABLE: OnceLock<Box<[ArmInstr]>> = OnceLock::new();
    TABLE.get_or_init(|| Box::new(arm::cond(Processor::Arm9Es)))
}

fn arm9_uncond_table() -> &'static [UncondInstr] {
    static TABLE: OnceLock<Box<[UncondInstr]>> = OnceLock::new();
    TABLE.get_or_init(|| Box::new(arm::uncond(Processor::Arm9Es)))
}

fn arm9_thumb_table() -> &'static [ThumbInstr] {
    static TABLE: OnceLock<Box<[ThumbInstr]>> = OnceLock::new();
    TABLE.get_or_init(|| Box::new(thumb::thumb(Processor::Arm9Es)))
}

fn arm7_cond_table() -> &'static [ArmInstr] {
    static TABLE: OnceLock<Box<[ArmInstr]>> = OnceLock::new();
    TABLE.get_or_init(|| Box::new(arm::cond(Processor::Arm7Tdmi)))
}

fn arm7_thumb_table() -> &'static [ThumbInstr] {
    static TABLE: OnceLock<Box<[ThumbInstr]>> = OnceLock::new();
    TABLE.get_or_init(|| Box::new(thumb::thumb(Processor::Arm7Tdmi)))
}

fn code_fetch_cycles(emu: &Emu<Jit>, is_arm9: bool, pc: u32, thumb: bool) -> u32 {
    if is_arm9 {
        u32::from(emu.arm9.cp15.timings.get(pc).code)
    } else {
        let t = emu.arm7.bus_timings.get(pc);
        u32::from(if thumb { t.n16 } else { t.n32 })
    }
}

const REG_CUR_OFFSET: i32 = (offset_of!(CpuState, regs) + offset_of!(Regs, cur)) as i32;
const CPSR_OFFSET: i32 = (offset_of!(CpuState, regs) + offset_of!(Regs, cpsr)) as i32;
const T_BIT_DISABLED_OFFSET: i32 = offset_of!(CpuState, t_bit_load_disabled) as i32;

type Arm9TimingCycles = crate::cpu::arm9::cp15::timings::Cycles;
type Arm7TimingCycles = crate::cpu::arm7::bus::timings::Cycles;
const ARM9_TIMINGS_SHIFT: i64 = 12;
const ARM7_TIMINGS_SHIFT: i64 = 15;
const ARM9_TIMINGS_STRIDE: i64 = std::mem::size_of::<Arm9TimingCycles>() as i64;
const ARM7_TIMINGS_STRIDE: i64 = std::mem::size_of::<Arm7TimingCycles>() as i64;
const ARM9_TIMING_R32: i32 = offset_of!(Arm9TimingCycles, r_n32_data) as i32;
const ARM9_TIMING_R16: i32 = offset_of!(Arm9TimingCycles, r_n16_data) as i32;
const ARM9_TIMING_W32: i32 = offset_of!(Arm9TimingCycles, w_n32_data) as i32;
const ARM9_TIMING_W16: i32 = offset_of!(Arm9TimingCycles, w_n16_data) as i32;
const ARM7_TIMING_R32: i32 = offset_of!(Arm7TimingCycles, n32) as i32;
const ARM7_TIMING_R16: i32 = offset_of!(Arm7TimingCycles, n16) as i32;

struct HelperIds {
    read_8: FuncId,
    read_16: FuncId,
    read_32: FuncId,
    read_32_rot: FuncId,
    write_8: FuncId,
    write_16: FuncId,
    write_32: FuncId,
    ldm_stm: FuncId,
    thumb_ldmia_stmia: FuncId,
    thumb_push_pop: FuncId,
    ldrd_strd: Option<FuncId>,
    swp: FuncId,
    mrs: FuncId,
    msr: FuncId,
    swi: FuncId,
    mrc: FuncId,
    mcr: FuncId,
    dsp_mul: Option<FuncId>,
    qaddsub: Option<FuncId>,
    undef: FuncId,
    spsr_to_cpsr: FuncId,
}

fn declare_helpers(
    module: &mut cranelift_jit::JITModule,
    ptr_ty: types::Type,
    is_arm9: bool,
) -> HelperIds {
    let cc = module.target_config().default_call_conv;
    let p = if is_arm9 { "arm9" } else { "arm7" };

    let mut decl = |name: String, params: &[types::Type], ret: Option<types::Type>| -> FuncId {
        let mut sig = Signature::new(cc);
        for &ty in params {
            sig.params.push(AbiParam::new(ty));
        }
        if let Some(r) = ret {
            sig.returns.push(AbiParam::new(r));
        }
        module
            .declare_function(&name, Linkage::Import, &sig)
            .expect("failed to declare helper")
    };

    HelperIds {
        read_8: decl(format!("{p}_read_8"), &[ptr_ty, types::I32], Some(types::I32)),
        read_16: decl(format!("{p}_read_16"), &[ptr_ty, types::I32], Some(types::I32)),
        read_32: decl(format!("{p}_read_32"), &[ptr_ty, types::I32], Some(types::I32)),
        read_32_rot: decl(
            format!("{p}_read_32_rot"),
            &[ptr_ty, types::I32],
            Some(types::I32),
        ),
        write_8: decl(format!("{p}_write_8"), &[ptr_ty, types::I32, types::I32], None),
        write_16: decl(format!("{p}_write_16"), &[ptr_ty, types::I32, types::I32], None),
        write_32: decl(format!("{p}_write_32"), &[ptr_ty, types::I32, types::I32], None),
        ldm_stm: decl(
            format!("{p}_ldm_stm"),
            &[ptr_ty, types::I32, types::I32],
            None,
        ),
        thumb_ldmia_stmia: decl(
            format!("{p}_thumb_ldmia_stmia"),
            &[ptr_ty, types::I32, types::I32],
            None,
        ),
        thumb_push_pop: decl(
            format!("{p}_thumb_push_pop"),
            &[ptr_ty, types::I32, types::I32],
            None,
        ),
        ldrd_strd: is_arm9.then(|| {
            decl(
                "arm9_ldrd_strd".to_string(),
                &[ptr_ty, types::I32, types::I32],
                None,
            )
        }),
        swp: decl(format!("{p}_swp"), &[ptr_ty, types::I32], None),
        mrs: decl(format!("{p}_mrs"), &[ptr_ty, types::I32], None),
        msr: decl(format!("{p}_msr"), &[ptr_ty, types::I32], None),
        swi: decl(
            format!("{p}_swi"),
            &[ptr_ty, types::I32, types::I32, types::I32],
            None,
        ),
        mrc: decl(format!("{p}_mrc"), &[ptr_ty, types::I32], None),
        mcr: decl(format!("{p}_mcr"), &[ptr_ty, types::I32], None),
        dsp_mul: is_arm9.then(|| decl("arm9_dsp_mul".to_string(), &[ptr_ty, types::I32], None)),
        qaddsub: is_arm9.then(|| decl("arm9_qaddsub".to_string(), &[ptr_ty, types::I32], None)),
        undef: decl(
            format!("{p}_undef"),
            &[ptr_ty, types::I32, types::I32, types::I32],
            None,
        ),
        spsr_to_cpsr: decl(format!("{p}_spsr_to_cpsr"), &[ptr_ty], None),
    }
}

pub fn compile_block(emu: &mut Emu<Jit>, is_arm9: bool, start_pc: u32, thumb: bool) -> BlockFn {
    // 1. Fetch instructions for the basic block (staying within a single 16 KiB page).
    let start_page = start_pc >> PAGE_SHIFT;
    let mut arm_instrs = Vec::new();
    let mut thumb_instrs = Vec::new();

    if thumb {
        let mut cur_pc = start_pc & !1;
        for _ in 0..MAX_BLOCK_INSTRS {
            if (cur_pc >> PAGE_SHIFT) != start_page {
                break;
            }
            let raw = if is_arm9 {
                arm9_bus::read_16::<CpuAccess, _>(emu, cur_pc)
            } else {
                arm7_bus::read_16::<CpuAccess, _>(emu, cur_pc)
            };
            let decoded = if is_arm9 {
                arm9_thumb_table()[(raw >> 6) as usize]
            } else {
                arm7_thumb_table()[(raw >> 6) as usize]
            };
            let ends_block = thumb_ends_block(&decoded);
            thumb_instrs.push((cur_pc, raw, decoded, code_fetch_cycles(emu, is_arm9, cur_pc, true)));
            cur_pc = cur_pc.wrapping_add(2);
            if ends_block {
                break;
            }
        }
    } else {
        let mut cur_pc = start_pc & !3;
        for _ in 0..MAX_BLOCK_INSTRS {
            if (cur_pc >> PAGE_SHIFT) != start_page {
                break;
            }
            let raw = if is_arm9 {
                arm9_bus::read_32::<CpuAccess, _, true>(emu, cur_pc)
            } else {
                arm7_bus::read_32::<CpuAccess, _>(emu, cur_pc)
            };
            let cond = raw >> 28;
            let key = ((raw >> 16 & 0xFF0) | (raw >> 4 & 0xF)) as usize;
            let ends_block = if cond == 0xF && is_arm9 {
                let d = arm9_uncond_table()[key];
                arm_uncond_ends_block(&d)
            } else {
                let d = if is_arm9 {
                    arm9_cond_table()[key]
                } else {
                    arm7_cond_table()[key]
                };
                arm_cond_ends_block(&d, raw)
            };
            arm_instrs.push((cur_pc, raw, code_fetch_cycles(emu, is_arm9, cur_pc, false)));
            cur_pc = cur_pc.wrapping_add(4);
            if ends_block {
                break;
            }
        }
    }

    let end_addr = if thumb {
        start_pc.wrapping_add((thumb_instrs.len() as u32) * 2)
    } else {
        start_pc.wrapping_add((arm_instrs.len() as u32) * 4)
    };

    // Disable fast writes on every mirror of the pages containing this block so self-modifying
    // code through any alias invalidates it.
    super::disable_code_pages(emu, is_arm9, start_pc & !1, end_addr);

    let cache = if is_arm9 {
        &mut emu.arm9.engine_data.cache
    } else {
        &mut emu.arm7.engine_data.cache
    };
    if cache.should_flush() {
        cache.flush_all();
    }

    let idle_spin = if thumb {
        thumb_instrs.len() == 1 && thumb_instrs[0].1 == 0xE7FE
    } else {
        arm_instrs.len() == 1 && arm_instrs[0].1 == 0xEAFF_FFFE
    };
    if idle_spin {
        let key = BlockCache::pack_key(start_pc, thumb);
        cache.insert(
            key,
            CompiledBlock {
                fn_ptr: idle_spin_block,
                start_addr: start_pc & !(if thumb { 1 } else { 3 }),
                end_addr,
            },
        );
        return idle_spin_block;
    }

    // Detect a tight loop whose backward branch returns to the block's first instruction.
    let loop_target_pc = if thumb {
        if thumb_instrs.len() > 1 {
            if let Some(&(cur_pc, raw, decoded, _)) = thumb_instrs.last() {
                match decoded {
                    ThumbInstr::Branch => {
                        let target = cur_pc
                            .wrapping_add(4)
                            .wrapping_add(((raw as i32) << 21 >> 20) as u32)
                            & !1;
                        (target == (start_pc & !1)).then_some(target)
                    }
                    ThumbInstr::CondBranch { .. } => {
                        let target = cur_pc
                            .wrapping_add(4)
                            .wrapping_add(((raw as i8 as i32) << 1) as u32)
                            & !1;
                        (target == (start_pc & !1)).then_some(target)
                    }
                    _ => None,
                }
            } else {
                None
            }
        } else {
            None
        }
    } else if arm_instrs.len() > 1 {
        if let Some(&(cur_pc, raw, _)) = arm_instrs.last() {
            let cond = raw >> 28;
            let key = ((raw >> 16 & 0xFF0) | (raw >> 4 & 0xF)) as usize;
            let decoded = if cond == 0xF && is_arm9 {
                None
            } else if is_arm9 {
                Some(arm9_cond_table()[key])
            } else {
                Some(arm7_cond_table()[key])
            };
            if let Some(ArmInstr::Branch { link: false }) = decoded {
                let target = cur_pc
                    .wrapping_add(8)
                    .wrapping_add(((raw as i32) << 8 >> 6) as u32)
                    & !3;
                (target == (start_pc & !3)).then_some(target)
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    let idle_poll_loop = if !thumb {
        if loop_target_pc.is_some() {
            let raws: Vec<u32> = arm_instrs.iter().map(|entry| entry.1).collect();
            matches!(
                crate::cpu::idle_loop::analyze_arm_loop(start_pc & !3, &raws),
                crate::cpu::idle_loop::IdleLoopAnalysis::Skippable(_)
            )
        } else {
            false
        }
    } else {
        false
    };

    let module = cache.ensure_module();
    let ptr_ty = module.target_config().pointer_type();
    let cc = module.target_config().default_call_conv;

    let helpers = declare_helpers(module, ptr_ty, is_arm9);

    let mut sig = Signature::new(cc);
    sig.params.push(AbiParam::new(ptr_ty)); // emu: *mut Emu<Jit>
    sig.params.push(AbiParam::new(ptr_ty)); // state: *mut CpuState
    sig.params.push(AbiParam::new(ptr_ty)); // ptrs: *const u8 (cp15 or bus page table)
    sig.params.push(AbiParam::new(ptr_ty)); // timings: *const u8
    sig.params.push(AbiParam::new(types::I32)); // max_cycles
    sig.returns.push(AbiParam::new(types::I32)); // cycles

    let mut ctx = module.make_context();
    ctx.func.signature = sig;

    let mut fb_ctx = FunctionBuilderContext::new();
    {
        let mut builder = FunctionBuilder::new(&mut ctx.func, &mut fb_ctx);
        let entry = builder.create_block();
        builder.append_block_params_for_function_params(entry);
        builder.switch_to_block(entry);
        builder.seal_block(entry);

        let emu_ptr = builder.block_params(entry)[0];
        let state_ptr = builder.block_params(entry)[1];
        let ptrs_ptr = builder.block_params(entry)[2];
        let timings_ptr = builder.block_params(entry)[3];
        let max_cycles = builder.block_params(entry)[4];

        let reg_vars: Vec<Variable> = (0..15)
            .map(|i| {
                let var = Variable::from_u32(i as u32);
                builder.declare_var(var, types::I32);
                var
            })
            .collect();
        let cpsr_var = Variable::from_u32(15);
        builder.declare_var(cpsr_var, types::I32);
        let cycles_var = Variable::from_u32(16);
        builder.declare_var(cycles_var, types::I32);
        let zero = builder.ins().iconst(types::I32, 0);
        builder.def_var(cycles_var, zero);

        let mut cg = Codegen {
            builder,
            module,
            helpers: &helpers,
            emu_ptr,
            state_ptr,
            ptrs_ptr,
            timings_ptr,
            ptr_ty,
            is_arm9,
            terminated: false,
            reg_vars,
            cpsr_var,
            regs_loaded: 0,
            regs_dirty: 0,
            cpsr_loaded: false,
            cpsr_dirty: false,
            cycles_var,
            max_cycles,
            loop_header: None,
            loop_target_pc: 0,
            idle_poll_loop,
            current_code_cycles: 0,
        };
        cg.init_cache();
        if let Some(target) = loop_target_pc {
            let header = cg.builder.create_block();
            cg.builder.ins().jump(header, &[]);
            cg.builder.switch_to_block(header);
            cg.loop_header = Some(header);
            cg.loop_target_pc = target;
        }

        if thumb {
            for &(cur_pc, raw, decoded, code_cycles) in &thumb_instrs {
                if cg.terminated {
                    break;
                }
                cg.compile_thumb_instr(cur_pc, raw, decoded, code_cycles);
            }
            if !cg.terminated {
                let next_pc = cg
                    .builder
                    .ins()
                    .iconst(types::I32, end_addr as i64);
                cg.store_reg(15, next_pc);
                cg.emit_return_cycles();
            }
        } else {
            for &(cur_pc, raw, code_cycles) in &arm_instrs {
                if cg.terminated {
                    break;
                }
                cg.compile_arm_instr(cur_pc, raw, code_cycles);
            }
            if !cg.terminated {
                let next_pc = cg
                    .builder
                    .ins()
                    .iconst(types::I32, end_addr as i64);
                cg.store_reg(15, next_pc);
                cg.emit_return_cycles();
            }
        }

        if let Some(header) = cg.loop_header {
            cg.builder.seal_block(header);
        }
        cg.builder.finalize();
    }

    let func_id = module
        .declare_anonymous_function(&ctx.func.signature)
        .expect("failed to declare block function");
    module
        .define_function(func_id, &mut ctx)
        .expect("failed to define block function");
    module.clear_context(&mut ctx);
    module
        .finalize_definitions()
        .expect("failed to finalize JIT definitions");

    let raw_ptr = module.get_finalized_function(func_id);
    let fn_ptr: BlockFn = unsafe { std::mem::transmute(raw_ptr) };

    let key = BlockCache::pack_key(start_pc, thumb);
    cache.insert(
        key,
        CompiledBlock {
            fn_ptr,
            start_addr: start_pc & !(if thumb { 1 } else { 3 }),
            end_addr,
        },
    );

    fn_ptr
}

fn arm_cond_ends_block(instr: &ArmInstr, raw: u32) -> bool {
    match *instr {
        ArmInstr::Branch { .. }
        | ArmInstr::Bx { .. }
        | ArmInstr::Swi
        | ArmInstr::Bkpt
        | ArmInstr::Mcr
        | ArmInstr::Undefined { .. } => true,
        ArmInstr::Msr { spsr, .. } => !spsr,
        ArmInstr::TransferMultiple { load, .. } => load && (raw & (1 << 15)) != 0,
        ArmInstr::DpOp { ty, .. } => {
            let rd = (raw >> 12) & 0xF;
            !matches!(ty, DpOpTy::Tst | DpOpTy::Teq | DpOpTy::Cmp | DpOpTy::Cmn) && rd == 15
        }
        ArmInstr::WbTransfer { load, .. } => load && ((raw >> 12) & 0xF) == 15,
        ArmInstr::MiscTransfer {
            ty: MiscTransferTy::Ldrd | MiscTransferTy::Strd,
            ..
        } => false,
        ArmInstr::MiscTransfer { ty, .. } => {
            !matches!(ty, MiscTransferTy::Strh) && ((raw >> 12) & 0xF) == 15
        }
        _ => false,
    }
}

fn arm_uncond_ends_block(instr: &UncondInstr) -> bool {
    matches!(
        instr,
        UncondInstr::BlxImm | UncondInstr::Mcr | UncondInstr::Undefined
    )
}

fn thumb_ends_block(instr: &ThumbInstr) -> bool {
    match *instr {
        ThumbInstr::Branch
        | ThumbInstr::CondBranch { .. }
        | ThumbInstr::Bx { .. }
        | ThumbInstr::BlSuffix { .. }
        | ThumbInstr::Swi
        | ThumbInstr::Bkpt
        | ThumbInstr::Undefined { .. } => true,
        ThumbInstr::PushPop {
            pop,
            push_r14_pop_r15,
        } => pop && push_r14_pop_r15,
        ThumbInstr::DpOpSpecial { ty, h1, .. } => !matches!(ty, DpOpSpecialType::Cmp) && h1,
        _ => false,
    }
}

struct Codegen<'a> {
    builder: FunctionBuilder<'a>,
    module: &'a mut cranelift_jit::JITModule,
    helpers: &'a HelperIds,
    emu_ptr: Value,
    state_ptr: Value,
    ptrs_ptr: Value,
    timings_ptr: Value,
    ptr_ty: types::Type,
    is_arm9: bool,
    terminated: bool,
    reg_vars: Vec<Variable>,
    cpsr_var: Variable,
    regs_loaded: u16,
    regs_dirty: u16,
    cpsr_loaded: bool,
    cpsr_dirty: bool,
    cycles_var: Variable,
    max_cycles: Value,
    loop_header: Option<Block>,
    loop_target_pc: u32,
    idle_poll_loop: bool,
    current_code_cycles: u32,
}

impl<'a> Codegen<'a> {
    fn init_cache(&mut self) {
        for reg in 0..15 {
            let off = REG_CUR_OFFSET + (reg as i32) * 4;
            let val = self
                .builder
                .ins()
                .load(types::I32, MemFlags::trusted(), self.state_ptr, off);
            self.builder.def_var(self.reg_vars[reg], val);
        }
        let cpsr = self
            .builder
            .ins()
            .load(types::I32, MemFlags::trusted(), self.state_ptr, CPSR_OFFSET);
        self.builder.def_var(self.cpsr_var, cpsr);
        self.regs_loaded = 0x7FFF;
        self.cpsr_loaded = true;
    }

    fn load_reg(&mut self, reg: u8, pc_val: u32) -> Value {
        if reg == 15 {
            self.builder.ins().iconst(types::I32, pc_val as i64)
        } else {
            let idx = reg as usize;
            let bit = 1u16 << idx;
            if self.regs_loaded & bit == 0 {
                let off = REG_CUR_OFFSET + (idx as i32) * 4;
                let val = self
                    .builder
                    .ins()
                    .load(types::I32, MemFlags::trusted(), self.state_ptr, off);
                self.builder.def_var(self.reg_vars[idx], val);
                self.regs_loaded |= bit;
            }
            self.builder.use_var(self.reg_vars[idx])
        }
    }

    fn store_reg(&mut self, reg: u8, val: Value) {
        if reg == 15 {
            let off = REG_CUR_OFFSET + 15 * 4;
            self.builder
                .ins()
                .store(MemFlags::trusted(), val, self.state_ptr, off);
        } else {
            let idx = reg as usize;
            let bit = 1u16 << idx;
            self.builder.def_var(self.reg_vars[idx], val);
            self.regs_loaded |= bit;
            self.regs_dirty |= bit;
        }
    }

    fn load_cpsr(&mut self) -> Value {
        if !self.cpsr_loaded {
            let val = self
                .builder
                .ins()
                .load(types::I32, MemFlags::trusted(), self.state_ptr, CPSR_OFFSET);
            self.builder.def_var(self.cpsr_var, val);
            self.cpsr_loaded = true;
        }
        self.builder.use_var(self.cpsr_var)
    }

    fn store_cpsr(&mut self, val: Value) {
        self.builder.def_var(self.cpsr_var, val);
        self.cpsr_loaded = true;
        self.cpsr_dirty = true;
    }

    fn flush_dirty(&mut self) {
        let mut mask = self.regs_dirty;
        while mask != 0 {
            let idx = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let val = self.builder.use_var(self.reg_vars[idx]);
            let off = REG_CUR_OFFSET + (idx as i32) * 4;
            self.builder
                .ins()
                .store(MemFlags::trusted(), val, self.state_ptr, off);
        }
        self.regs_dirty = 0;
        if self.cpsr_dirty {
            let val = self.builder.use_var(self.cpsr_var);
            self.builder
                .ins()
                .store(MemFlags::trusted(), val, self.state_ptr, CPSR_OFFSET);
            self.cpsr_dirty = false;
        }
    }

    fn current_cycles(&mut self) -> Value {
        self.builder.use_var(self.cycles_var)
    }

    fn add_data_timing(&mut self, addr: Value, is_write: bool, size: u8) {
        let (shift, stride_shift, field_off) = if self.is_arm9 {
            let off = match (is_write, size == 4) {
                (false, true) => ARM9_TIMING_R32,
                (false, false) => ARM9_TIMING_R16,
                (true, true) => ARM9_TIMING_W32,
                (true, false) => ARM9_TIMING_W16,
            };
            (ARM9_TIMINGS_SHIFT, if ARM9_TIMINGS_STRIDE == 8 { 3 } else { 2 }, off)
        } else {
            let off = if size == 4 {
                ARM7_TIMING_R32
            } else {
                ARM7_TIMING_R16
            };
            (ARM7_TIMINGS_SHIFT, if ARM7_TIMINGS_STRIDE == 4 { 2 } else { 1 }, off)
        };
        let idx = self.builder.ins().ushr_imm(addr, shift);
        let idx_ptr = self.extend_to_ptr(idx);
        let scaled = self.builder.ins().ishl_imm(idx_ptr, stride_shift);
        let slot = self.builder.ins().iadd(self.timings_ptr, scaled);
        let timing = self
            .builder
            .ins()
            .load(types::I8, MemFlags::trusted(), slot, field_off);
        let timing = self.builder.ins().uextend(types::I32, timing);
        let code = self
            .builder
            .ins()
            .iconst(types::I32, i64::from(self.current_code_cycles));
        let diff = self.builder.ins().isub(timing, code);
        let zero = self.builder.ins().iconst(types::I32, 0);
        let pos = self
            .builder
            .ins()
            .icmp(IntCC::SignedGreaterThan, diff, zero);
        let extra = self.builder.ins().select(pos, diff, zero);
        let prev = self.current_cycles();
        let next = self.builder.ins().iadd(prev, extra);
        self.builder.def_var(self.cycles_var, next);
    }

    fn add_cycles(&mut self, n: u32) {
        if n != 0 {
            let prev = self.current_cycles();
            let next = self.builder.ins().iadd_imm(prev, i64::from(n));
            self.builder.def_var(self.cycles_var, next);
        }
    }

    fn emit_return_cycles(&mut self) {
        self.flush_dirty();
        let cyc = self.current_cycles();
        self.builder.ins().return_(&[cyc]);
    }

    fn emit_loop_backedge(&mut self, header: Block) {
        let total = self.current_cycles();
        let keep = self
            .builder
            .ins()
            .icmp(IntCC::SignedLessThan, total, self.max_cycles);
        let exit = self.builder.create_block();
        self.builder.ins().brif(keep, header, &[], exit, &[]);
        self.builder.seal_block(exit);
        self.builder.switch_to_block(exit);
        self.flush_dirty();
        self.builder.ins().return_(&[total]);
    }

    fn call_helper(&mut self, id: FuncId, args: &[Value]) -> Option<Value> {
        let func_ref = self.module.declare_func_in_func(id, self.builder.func);
        let call = self.builder.ins().call(func_ref, args);
        self.builder.inst_results(call).first().copied()
    }

    fn call_helper_sync(&mut self, id: FuncId, args: &[Value]) -> Option<Value> {
        self.flush_dirty();
        let result = self.call_helper(id, args);
        self.regs_loaded = 0;
        self.regs_dirty = 0;
        self.cpsr_loaded = false;
        self.cpsr_dirty = false;
        result
    }

    fn extend_to_ptr(&mut self, value: Value) -> Value {
        if self.ptr_ty == types::I32 {
            value
        } else {
            self.builder.ins().uextend(self.ptr_ty, value)
        }
    }

    /// Emits an inline fast path through the CPU page tables, falling back to `helper` on
    /// MMIO/unmapped/TCM-special/disabled pages. Mirrors `bus::read_*` for the fast case.
    fn emit_mem_read(&mut self, addr: Value, size: u8, rotate: bool, helper: FuncId) -> Value {
        let (page_shift, page_mask, attrs_offset, ptrs_offset, attr_mask) = if self.is_arm9 {
            (
                12i64,
                0xFFFu32,
                arm9_ptrs::Ptrs::ATTRS_OFFSET,
                arm9_ptrs::Ptrs::R_DATA_PTRS_OFFSET,
                arm9_ptrs::ATTR_R_DATA,
            )
        } else {
            (
                14i64,
                0x3FFFu32,
                arm7_ptrs::Ptrs::ATTRS_OFFSET,
                arm7_ptrs::Ptrs::PTRS_OFFSET,
                arm7_ptrs::ATTR_R,
            )
        };
        let offset_mask = match size {
            1 => page_mask,
            2 => page_mask & !1,
            _ => page_mask & !3,
        };
        let load_ty = match size {
            1 => types::I8,
            2 => types::I16,
            _ => types::I32,
        };

        let ptrs_box = self.ptrs_ptr;
        let idx = self.builder.ins().ushr_imm(addr, page_shift);
        let idx_ptr = self.extend_to_ptr(idx);
        let attrs_base = self
            .builder
            .ins()
            .iadd_imm(ptrs_box, i64::from(attrs_offset));
        let attrs_addr = self.builder.ins().iadd(attrs_base, idx_ptr);
        let attrs = self
            .builder
            .ins()
            .load(types::I8, MemFlags::trusted(), attrs_addr, 0);
        let masked = self.builder.ins().band_imm(attrs, i64::from(attr_mask));
        let ok = self
            .builder
            .ins()
            .icmp_imm(IntCC::NotEqual, masked, 0);

        let fast = self.builder.create_block();
        let slow = self.builder.create_block();
        let merge = self.builder.create_block();
        self.builder.set_cold_block(slow);
        self.builder.append_block_param(merge, types::I32);
        self.builder.ins().brif(ok, fast, &[], slow, &[]);
        self.builder.seal_block(fast);
        self.builder.seal_block(slow);

        self.builder.switch_to_block(fast);
        let ptrs_base = self
            .builder
            .ins()
            .iadd_imm(ptrs_box, i64::from(ptrs_offset));
        let scaled = self.builder.ins().ishl_imm(idx_ptr, 3);
        let slot = self.builder.ins().iadd(ptrs_base, scaled);
        let page_ptr = self
            .builder
            .ins()
            .load(self.ptr_ty, MemFlags::trusted(), slot, 0);
        let page_off = self.builder.ins().band_imm(addr, i64::from(offset_mask));
        let page_off_ptr = self.extend_to_ptr(page_off);
        let elem_addr = self.builder.ins().iadd(page_ptr, page_off_ptr);
        let raw = self
            .builder
            .ins()
            .load(load_ty, MemFlags::trusted(), elem_addr, 0);
        let mut val = if size == 4 {
            raw
        } else {
            self.builder.ins().uextend(types::I32, raw)
        };
        if rotate {
            let rot = self.builder.ins().band_imm(addr, 3);
            let rot_bits = self.builder.ins().ishl_imm(rot, 3);
            val = self.builder.ins().rotr(val, rot_bits);
        }
        self.builder.ins().jump(merge, &[val]);

        self.builder.switch_to_block(slow);
        let slow_val = self.call_helper(helper, &[self.emu_ptr, addr]).unwrap();
        self.builder.ins().jump(merge, &[slow_val]);

        self.builder.seal_block(merge);
        self.builder.switch_to_block(merge);
        let result = self.builder.block_params(merge)[0];
        self.add_data_timing(addr, false, size);
        result
    }

    /// Inline fast write path mirroring `emit_mem_read`.
    fn emit_mem_write(&mut self, addr: Value, value: Value, size: u8, helper: FuncId) {
        let (page_shift, page_mask, attrs_offset, ptrs_offset, attr_mask) = if self.is_arm9 {
            (
                12i64,
                0xFFFu32,
                arm9_ptrs::Ptrs::ATTRS_OFFSET,
                arm9_ptrs::Ptrs::W_PTRS_OFFSET,
                match size {
                    1 => arm9_ptrs::ATTR_W_8,
                    _ => arm9_ptrs::ATTR_W_16_32,
                },
            )
        } else {
            (
                14i64,
                0x3FFFu32,
                arm7_ptrs::Ptrs::ATTRS_OFFSET,
                arm7_ptrs::Ptrs::PTRS_OFFSET,
                arm7_ptrs::ATTR_W,
            )
        };
        let offset_mask = match size {
            1 => page_mask,
            2 => page_mask & !1,
            _ => page_mask & !3,
        };

        let ptrs_box = self.ptrs_ptr;
        let idx = self.builder.ins().ushr_imm(addr, page_shift);
        let idx_ptr = self.extend_to_ptr(idx);
        let attrs_base = self
            .builder
            .ins()
            .iadd_imm(ptrs_box, i64::from(attrs_offset));
        let attrs_addr = self.builder.ins().iadd(attrs_base, idx_ptr);
        let attrs = self
            .builder
            .ins()
            .load(types::I8, MemFlags::trusted(), attrs_addr, 0);
        let masked = self.builder.ins().band_imm(attrs, i64::from(attr_mask));
        let ok = self
            .builder
            .ins()
            .icmp_imm(IntCC::NotEqual, masked, 0);

        let fast = self.builder.create_block();
        let slow = self.builder.create_block();
        let merge = self.builder.create_block();
        self.builder.set_cold_block(slow);
        self.builder.ins().brif(ok, fast, &[], slow, &[]);
        self.builder.seal_block(fast);
        self.builder.seal_block(slow);

        self.builder.switch_to_block(fast);
        let ptrs_base = self
            .builder
            .ins()
            .iadd_imm(ptrs_box, i64::from(ptrs_offset));
        let scaled = self.builder.ins().ishl_imm(idx_ptr, 3);
        let slot = self.builder.ins().iadd(ptrs_base, scaled);
        let page_ptr = self
            .builder
            .ins()
            .load(self.ptr_ty, MemFlags::trusted(), slot, 0);
        let page_off = self.builder.ins().band_imm(addr, i64::from(offset_mask));
        let page_off_ptr = self.extend_to_ptr(page_off);
        let elem_addr = self.builder.ins().iadd(page_ptr, page_off_ptr);
        match size {
            1 => {
                let v = self.builder.ins().ireduce(types::I8, value);
                self.builder
                    .ins()
                    .store(MemFlags::trusted(), v, elem_addr, 0);
            }
            2 => {
                let v = self.builder.ins().ireduce(types::I16, value);
                self.builder
                    .ins()
                    .store(MemFlags::trusted(), v, elem_addr, 0);
            }
            _ => {
                self.builder
                    .ins()
                    .store(MemFlags::trusted(), value, elem_addr, 0);
            }
        }
        self.builder.ins().jump(merge, &[]);

        self.builder.switch_to_block(slow);
        self.call_helper(helper, &[self.emu_ptr, addr, value]);
        self.builder.ins().jump(merge, &[]);

        self.builder.seal_block(merge);
        self.builder.switch_to_block(merge);
        self.add_data_timing(addr, true, size);
    }

    fn emit_cond_check(&mut self, cond: u32) -> Option<Value> {
        if cond >= 0xE {
            return None;
        }
        let cpsr = self.load_cpsr();
        // Test only the flag bit(s) the condition actually reads instead of materialising all four.
        let bits = self.builder.ins().ushr_imm(cpsr, 28);
        let flag = match cond >> 1 {
            0 => {
                let masked = self.builder.ins().band_imm(bits, 4);
                let b = self.builder.ins().icmp_imm(IntCC::NotEqual, masked, 0);
                self.builder.ins().uextend(types::I32, b)
            }
            1 => {
                let masked = self.builder.ins().band_imm(bits, 2);
                let b = self.builder.ins().icmp_imm(IntCC::NotEqual, masked, 0);
                self.builder.ins().uextend(types::I32, b)
            }
            2 => {
                let masked = self.builder.ins().band_imm(bits, 8);
                let b = self.builder.ins().icmp_imm(IntCC::NotEqual, masked, 0);
                self.builder.ins().uextend(types::I32, b)
            }
            3 => {
                let masked = self.builder.ins().band_imm(bits, 1);
                let b = self.builder.ins().icmp_imm(IntCC::NotEqual, masked, 0);
                self.builder.ins().uextend(types::I32, b)
            }
            4 => {
                // C && !Z
                let masked = self.builder.ins().band_imm(bits, 6);
                let b = self.builder.ins().icmp_imm(IntCC::Equal, masked, 2);
                self.builder.ins().uextend(types::I32, b)
            }
            5 => {
                // N == V
                let n = self.builder.ins().ushr_imm(bits, 3);
                let diff = self.builder.ins().bxor(bits, n);
                let masked = self.builder.ins().band_imm(diff, 1);
                let b = self.builder.ins().icmp_imm(IntCC::Equal, masked, 0);
                self.builder.ins().uextend(types::I32, b)
            }
            6 => {
                // !Z && N == V
                let z = self.builder.ins().band_imm(bits, 4);
                let n = self.builder.ins().ushr_imm(bits, 3);
                let diff = self.builder.ins().bxor(bits, n);
                let nv = self.builder.ins().band_imm(diff, 1);
                let bad = self.builder.ins().bor(z, nv);
                let b = self.builder.ins().icmp_imm(IntCC::Equal, bad, 0);
                self.builder.ins().uextend(types::I32, b)
            }
            _ => self.builder.ins().iconst(types::I32, 1),
        };
        let res = if cond & 1 != 0 {
            let one = self.builder.ins().iconst(types::I32, 1);
            self.builder.ins().bxor(flag, one)
        } else {
            flag
        };
        Some(res)
    }

    fn update_nz(&mut self, res: Value) {
        let cpsr = self.load_cpsr();
        let mask = self.builder.ins().iconst(types::I32, 0x3FFF_FFFF_u32 as i64);
        let cleared = self.builder.ins().band(cpsr, mask);
        let n = self.builder.ins().band_imm(res, 0x8000_0000_u32 as i64);
        let is_z = self.builder.ins().icmp_imm(IntCC::Equal, res, 0);
        let z32 = self.builder.ins().uextend(types::I32, is_z);
        let z_bit = self.builder.ins().ishl_imm(z32, 30);
        let nz = self.builder.ins().bor(n, z_bit);
        let new_cpsr = self.builder.ins().bor(cleared, nz);
        self.store_cpsr(new_cpsr);
    }

    fn update_nzc(&mut self, res: Value, carry: Value) {
        let cpsr = self.load_cpsr();
        let mask = self.builder.ins().iconst(types::I32, 0x1FFF_FFFF_u32 as i64);
        let cleared = self.builder.ins().band(cpsr, mask);
        let n = self.builder.ins().band_imm(res, 0x8000_0000_u32 as i64);
        let is_z = self.builder.ins().icmp_imm(IntCC::Equal, res, 0);
        let z32 = self.builder.ins().uextend(types::I32, is_z);
        let z_bit = self.builder.ins().ishl_imm(z32, 30);
        let c_bit = self.builder.ins().ishl_imm(carry, 29);
        let nz = self.builder.ins().bor(n, z_bit);
        let nzc = self.builder.ins().bor(nz, c_bit);
        let new_cpsr = self.builder.ins().bor(cleared, nzc);
        self.store_cpsr(new_cpsr);
    }

    fn update_nzcv(&mut self, res: Value, carry: Value, overflow: Value) {
        let cpsr = self.load_cpsr();
        let mask = self.builder.ins().iconst(types::I32, 0x0FFF_FFFF_u32 as i64);
        let cleared = self.builder.ins().band(cpsr, mask);
        let n = self.builder.ins().band_imm(res, 0x8000_0000_u32 as i64);
        let is_z = self.builder.ins().icmp_imm(IntCC::Equal, res, 0);
        let z32 = self.builder.ins().uextend(types::I32, is_z);
        let z_bit = self.builder.ins().ishl_imm(z32, 30);
        let c_bit = self.builder.ins().ishl_imm(carry, 29);
        let v_bit = self.builder.ins().ishl_imm(overflow, 28);
        let nz = self.builder.ins().bor(n, z_bit);
        let cv = self.builder.ins().bor(c_bit, v_bit);
        let nzcv = self.builder.ins().bor(nz, cv);
        let new_cpsr = self.builder.ins().bor(cleared, nzcv);
        self.store_cpsr(new_cpsr);
    }

    fn get_cpsr_c(&mut self) -> Value {
        let cpsr = self.load_cpsr();
        let s = self.builder.ins().ushr_imm(cpsr, 29);
        self.builder.ins().band_imm(s, 1)
    }

    fn emit_shift_imm(&mut self, val: Value, ty: ShiftTy, shift: u8) -> (Value, Value) {
        match ty {
            ShiftTy::Lsl => {
                if shift == 0 {
                    let old_c = self.get_cpsr_c();
                    (val, old_c)
                } else {
                    let res = self.builder.ins().ishl_imm(val, shift as i64);
                    let c = self.builder.ins().ushr_imm(val, (32 - shift) as i64);
                    let c = self.builder.ins().band_imm(c, 1);
                    (res, c)
                }
            }
            ShiftTy::Lsr => {
                if shift == 0 {
                    let zero = self.builder.ins().iconst(types::I32, 0);
                    let c = self.builder.ins().ushr_imm(val, 31);
                    (zero, c)
                } else {
                    let res = self.builder.ins().ushr_imm(val, shift as i64);
                    let c = self.builder.ins().ushr_imm(val, (shift - 1) as i64);
                    let c = self.builder.ins().band_imm(c, 1);
                    (res, c)
                }
            }
            ShiftTy::Asr => {
                if shift == 0 {
                    let res = self.builder.ins().sshr_imm(val, 31);
                    let c = self.builder.ins().ushr_imm(val, 31);
                    (res, c)
                } else {
                    let res = self.builder.ins().sshr_imm(val, shift as i64);
                    let c = self.builder.ins().ushr_imm(val, (shift - 1) as i64);
                    let c = self.builder.ins().band_imm(c, 1);
                    (res, c)
                }
            }
            ShiftTy::Ror => {
                if shift == 0 {
                    // RRX
                    let old_c = self.get_cpsr_c();
                    let shr1 = self.builder.ins().ushr_imm(val, 1);
                    let c_in = self.builder.ins().ishl_imm(old_c, 31);
                    let res = self.builder.ins().bor(shr1, c_in);
                    let c = self.builder.ins().band_imm(val, 1);
                    (res, c)
                } else {
                    let res = self.builder.ins().rotr_imm(val, shift as i64);
                    let c = self.builder.ins().ushr_imm(val, (shift - 1) as i64);
                    let c = self.builder.ins().band_imm(c, 1);
                    (res, c)
                }
            }
        }
    }

    fn emit_shift_reg(&mut self, val: Value, ty: ShiftTy, amount: Value) -> (Value, Value) {
        let amt8 = self.builder.ins().band_imm(amount, 0xFF);
        let old_c = self.get_cpsr_c();
        let zero = self.builder.ins().iconst(types::I32, 0);

        let is_zero = self.builder.ins().icmp_imm(IntCC::Equal, amt8, 0);
        let lt_32 = self.builder.ins().icmp_imm(IntCC::UnsignedLessThan, amt8, 32);
        let eq_32 = self.builder.ins().icmp_imm(IntCC::Equal, amt8, 32);

        match ty {
            ShiftTy::Lsl => {
                let shl = self.builder.ins().ishl(val, amt8);
                let amt_m1 = self.builder.ins().iadd_imm(amt8, -1);
                let c_lt = self.builder.ins().ishl(val, amt_m1);
                let c_lt = self.builder.ins().ushr_imm(c_lt, 31);

                let c_eq32 = self.builder.ins().band_imm(val, 1);
                let res_nz = self.builder.ins().select(lt_32, shl, zero);
                let c_ge32 = self.builder.ins().select(eq_32, c_eq32, zero);
                let c_nz = self.builder.ins().select(lt_32, c_lt, c_ge32);

                let res = self.builder.ins().select(is_zero, val, res_nz);
                let c = self.builder.ins().select(is_zero, old_c, c_nz);
                (res, c)
            }
            ShiftTy::Lsr => {
                let shr = self.builder.ins().ushr(val, amt8);
                let amt_m1 = self.builder.ins().iadd_imm(amt8, -1);
                let c_lt = self.builder.ins().ushr(val, amt_m1);
                let c_lt = self.builder.ins().band_imm(c_lt, 1);

                let c_eq32 = self.builder.ins().ushr_imm(val, 31);
                let res_nz = self.builder.ins().select(lt_32, shr, zero);
                let c_ge32 = self.builder.ins().select(eq_32, c_eq32, zero);
                let c_nz = self.builder.ins().select(lt_32, c_lt, c_ge32);

                let res = self.builder.ins().select(is_zero, val, res_nz);
                let c = self.builder.ins().select(is_zero, old_c, c_nz);
                (res, c)
            }
            ShiftTy::Asr => {
                let sar = self.builder.ins().sshr(val, amt8);
                let amt_m1 = self.builder.ins().iadd_imm(amt8, -1);
                let c_lt = self.builder.ins().ushr(val, amt_m1);
                let c_lt = self.builder.ins().band_imm(c_lt, 1);

                let sign = self.builder.ins().sshr_imm(val, 31);
                let sign_bit = self.builder.ins().ushr_imm(val, 31);

                let res_nz = self.builder.ins().select(lt_32, sar, sign);
                let c_nz = self.builder.ins().select(lt_32, c_lt, sign_bit);

                let res = self.builder.ins().select(is_zero, val, res_nz);
                let c = self.builder.ins().select(is_zero, old_c, c_nz);
                (res, c)
            }
            ShiftTy::Ror => {
                let amt5 = self.builder.ins().band_imm(amt8, 31);
                let ror = self.builder.ins().rotr(val, amt5);
                let c_nz = self.builder.ins().ushr_imm(ror, 31);
                let res = self.builder.ins().select(is_zero, val, ror);
                let c = self.builder.ins().select(is_zero, old_c, c_nz);
                (res, c)
            }
        }
    }

    fn emit_dp_op(
        &mut self,
        ty: DpOpTy,
        set_flags: bool,
        lhs: Value,
        rhs: Value,
        shifter_carry: Value,
        rd: u8,
        next_pc: u32,
        is_arm: bool,
    ) {
        let one = self.builder.ins().iconst(types::I32, 1);

        let (res, write_rd) = match ty {
            DpOpTy::And | DpOpTy::Tst => {
                let r = self.builder.ins().band(lhs, rhs);
                if set_flags {
                    self.update_nzc(r, shifter_carry);
                }
                (r, matches!(ty, DpOpTy::And))
            }
            DpOpTy::Eor | DpOpTy::Teq => {
                let r = self.builder.ins().bxor(lhs, rhs);
                if set_flags {
                    self.update_nzc(r, shifter_carry);
                }
                (r, matches!(ty, DpOpTy::Eor))
            }
            DpOpTy::Orr => {
                let r = self.builder.ins().bor(lhs, rhs);
                if set_flags {
                    self.update_nzc(r, shifter_carry);
                }
                (r, true)
            }
            DpOpTy::Bic => {
                let not_rhs = self.builder.ins().bnot(rhs);
                let r = self.builder.ins().band(lhs, not_rhs);
                if set_flags {
                    self.update_nzc(r, shifter_carry);
                }
                (r, true)
            }
            DpOpTy::Mov => {
                if set_flags {
                    self.update_nzc(rhs, shifter_carry);
                }
                (rhs, true)
            }
            DpOpTy::Mvn => {
                let r = self.builder.ins().bnot(rhs);
                if set_flags {
                    self.update_nzc(r, shifter_carry);
                }
                (r, true)
            }
            DpOpTy::Add | DpOpTy::Cmn => {
                let lhs64 = self.builder.ins().uextend(types::I64, lhs);
                let rhs64 = self.builder.ins().uextend(types::I64, rhs);
                let sum64 = self.builder.ins().iadd(lhs64, rhs64);
                let r = self.builder.ins().ireduce(types::I32, sum64);
                if set_flags {
                    let c64 = self.builder.ins().ushr_imm(sum64, 32);
                    let c = self.builder.ins().ireduce(types::I32, c64);
                    let (_, ov) = self.builder.ins().sadd_overflow(lhs, rhs);
                    let v = self.builder.ins().uextend(types::I32, ov);
                    self.update_nzcv(r, c, v);
                }
                (r, matches!(ty, DpOpTy::Add))
            }
            DpOpTy::Adc => {
                let old_c = self.get_cpsr_c();
                let lhs64 = self.builder.ins().uextend(types::I64, lhs);
                let rhs64 = self.builder.ins().uextend(types::I64, rhs);
                let c64 = self.builder.ins().uextend(types::I64, old_c);
                let s1 = self.builder.ins().iadd(lhs64, rhs64);
                let sum64 = self.builder.ins().iadd(s1, c64);
                let r = self.builder.ins().ireduce(types::I32, sum64);
                if set_flags {
                    let c = self.builder.ins().ushr_imm(sum64, 32);
                    let c = self.builder.ins().ireduce(types::I32, c);
                    // V = (~(lhs ^ rhs) & (lhs ^ r)) >> 31
                    let x1 = self.builder.ins().bxor(lhs, rhs);
                    let nx1 = self.builder.ins().bnot(x1);
                    let x2 = self.builder.ins().bxor(lhs, r);
                    let v_raw = self.builder.ins().band(nx1, x2);
                    let v = self.builder.ins().ushr_imm(v_raw, 31);
                    self.update_nzcv(r, c, v);
                }
                (r, true)
            }
            DpOpTy::Sub | DpOpTy::Cmp => {
                let r = self.builder.ins().isub(lhs, rhs);
                if set_flags {
                    let no_borrow = self.builder.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, lhs, rhs);
                    let c = self.builder.ins().uextend(types::I32, no_borrow);
                    let (_, ov) = self.builder.ins().ssub_overflow(lhs, rhs);
                    let v = self.builder.ins().uextend(types::I32, ov);
                    self.update_nzcv(r, c, v);
                }
                (r, matches!(ty, DpOpTy::Sub))
            }
            DpOpTy::Rsb => {
                let r = self.builder.ins().isub(rhs, lhs);
                if set_flags {
                    let no_borrow = self.builder.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, rhs, lhs);
                    let c = self.builder.ins().uextend(types::I32, no_borrow);
                    let (_, ov) = self.builder.ins().ssub_overflow(rhs, lhs);
                    let v = self.builder.ins().uextend(types::I32, ov);
                    self.update_nzcv(r, c, v);
                }
                (r, true)
            }
            DpOpTy::Sbc | DpOpTy::Rsc => {
                let old_c = self.get_cpsr_c();
                let (a, b) = if matches!(ty, DpOpTy::Sbc) {
                    (lhs, rhs)
                } else {
                    (rhs, lhs)
                };
                let borrow = self.builder.ins().bxor(old_c, one);
                let a64 = self.builder.ins().uextend(types::I64, a);
                let b64 = self.builder.ins().uextend(types::I64, b);
                let br64 = self.builder.ins().uextend(types::I64, borrow);
                let sub_b = self.builder.ins().iadd(b64, br64);
                let diff64 = self.builder.ins().isub(a64, sub_b);
                let r = self.builder.ins().ireduce(types::I32, diff64);
                if set_flags {
                    let no_borrow = self.builder.ins().icmp(IntCC::UnsignedGreaterThanOrEqual, a64, sub_b);
                    let c = self.builder.ins().uextend(types::I32, no_borrow);
                    // V = ((a ^ b) & (a ^ r)) >> 31
                    let x1 = self.builder.ins().bxor(a, b);
                    let x2 = self.builder.ins().bxor(a, r);
                    let v_raw = self.builder.ins().band(x1, x2);
                    let v = self.builder.ins().ushr_imm(v_raw, 31);
                    self.update_nzcv(r, c, v);
                }
                (r, true)
            }
        };

        if write_rd {
            if rd == 15 {
                if set_flags && is_arm {
                    self.call_helper_sync(self.helpers.spsr_to_cpsr, &[self.emu_ptr]);
                    let cpsr = self.load_cpsr();
                    let t_bit = self.builder.ins().ushr_imm(cpsr, 5);
                    let t_bit = self.builder.ins().band(t_bit, one);
                    let two = self.builder.ins().iconst(types::I32, 2);
                    let three = self.builder.ins().iconst(types::I32, 3);
                    let mask_amt = self.builder.ins().ushr(three, t_bit);
                    let mask = self.builder.ins().bnot(mask_amt);
                    let aligned = self.builder.ins().band(res, mask);
                    let _ = two;
                    self.store_reg(15, aligned);
                } else {
                    let align = if is_arm { !3i64 } else { !1i64 };
                    let aligned = self.builder.ins().band_imm(res, align);
                    self.store_reg(15, aligned);
                }
                self.emit_return_cycles();
                self.terminated = true;
            } else {
                self.store_reg(rd, res);
            }
        }
        let _ = next_pc;
    }

    fn compile_arm_instr(&mut self, cur_pc: u32, raw: u32, code_cycles: u32) {
        self.current_code_cycles = code_cycles;
        self.add_cycles(code_cycles);
        let cond = raw >> 28;
        let key = ((raw >> 16 & 0xFF0) | (raw >> 4 & 0xF)) as usize;

        if cond == 0xF && self.is_arm9 {
            let decoded = arm9_uncond_table()[key];
            self.add_cycles(2);
            match decoded {
                UncondInstr::Pld => {}
                UncondInstr::BlxImm => {
                    let lr = self.builder.ins().iconst(types::I32, cur_pc.wrapping_add(4) as i64);
                    self.store_reg(14, lr);
                    let imm24 = (((raw as i32) << 8) >> 6) as u32;
                    let h = ((raw >> 24) & 1) << 1;
                    let target = cur_pc.wrapping_add(8).wrapping_add(imm24).wrapping_add(h);
                    let cpsr = self.load_cpsr();
                    let new_cpsr = self.builder.ins().bor_imm(cpsr, 0x20);
                    self.store_cpsr(new_cpsr);
                    let t_val = self.builder.ins().iconst(types::I32, (target & !1) as i64);
                    self.store_reg(15, t_val);
                    self.emit_return_cycles();
                    self.terminated = true;
                }
                UncondInstr::Mcr => {
                    let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                    self.call_helper_sync(self.helpers.mcr, &[self.emu_ptr, raw_v]);
                    let next_pc = self.builder.ins().iconst(types::I32, cur_pc.wrapping_add(4) as i64);
                    self.store_reg(15, next_pc);
                    self.emit_return_cycles();
                    self.terminated = true;
                }
                UncondInstr::Mrc => {
                    let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                    self.call_helper_sync(self.helpers.mrc, &[self.emu_ptr, raw_v]);
                }
                UncondInstr::Undefined | UncondInstr::Cdp | UncondInstr::Ldc | UncondInstr::Stc
                | UncondInstr::Mcrr | UncondInstr::Mrrc | _ => {
                    let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                    let pc_v = self.builder.ins().iconst(types::I32, cur_pc as i64);
                    let zero = self.builder.ins().iconst(types::I32, 0);
                    self.call_helper_sync(self.helpers.undef, &[self.emu_ptr, raw_v, pc_v, zero]);
                    self.emit_return_cycles();
                    self.terminated = true;
                }
            }
            return;
        }

        let decoded = if self.is_arm9 {
            arm9_cond_table()[key]
        } else {
            arm7_cond_table()[key]
        };

        let cond_val = self.emit_cond_check(cond);
        if cond_val.is_some() {
            self.flush_dirty();
        }
        let mut skip_block: Option<Block> = None;
        if let Some(cv) = cond_val {
            let exec_block = self.builder.create_block();
            let cont_block = self.builder.create_block();
            self.builder.ins().brif(cv, exec_block, &[], cont_block, &[]);
            self.builder.seal_block(exec_block);
            self.builder.switch_to_block(exec_block);
            skip_block = Some(cont_block);
        }

        let pc_p8 = cur_pc.wrapping_add(8);
        let next_pc = cur_pc.wrapping_add(4);

        match decoded {
            ArmInstr::Branch { link } => {
                self.add_cycles(code_cycles.saturating_mul(2));
                if link {
                    let lr = self.builder.ins().iconst(types::I32, next_pc as i64);
                    self.store_reg(14, lr);
                }
                let off = (((raw as i32) << 8) >> 6) as u32;
                let target = pc_p8.wrapping_add(off) & !3;
                let t_val = self.builder.ins().iconst(types::I32, target as i64);
                self.store_reg(15, t_val);
                if !link && target == self.loop_target_pc {
                    if self.idle_poll_loop {
                        self.builder.def_var(self.cycles_var, self.max_cycles);
                        self.emit_return_cycles();
                    } else if let Some(header) = self.loop_header {
                        self.emit_loop_backedge(header);
                    } else {
                        self.emit_return_cycles();
                    }
                } else {
                    self.emit_return_cycles();
                }
                self.terminated = true;
            }
            ArmInstr::Bx { link } => {
                self.add_cycles(code_cycles.saturating_mul(2));
                let rm = (raw & 0xF) as u8;
                let target = self.load_reg(rm, pc_p8);
                if link && self.is_arm9 {
                    let lr = self.builder.ins().iconst(types::I32, next_pc as i64);
                    self.store_reg(14, lr);
                }
                let t_bit = self.builder.ins().band_imm(target, 1);
                let cpsr = self.load_cpsr();
                let cpsr_no_t = self.builder.ins().band_imm(cpsr, !0x20i64);
                let t_shifted = self.builder.ins().ishl_imm(t_bit, 5);
                let new_cpsr = self.builder.ins().bor(cpsr_no_t, t_shifted);
                self.store_cpsr(new_cpsr);

                let three = self.builder.ins().iconst(types::I32, 3);
                let mask_amt = self.builder.ins().ushr(three, t_bit);
                let mask = self.builder.ins().bnot(mask_amt);
                let aligned = self.builder.ins().band(target, mask);
                self.store_reg(15, aligned);
                self.emit_return_cycles();
                self.terminated = true;
            }
            ArmInstr::DpOp { ty, set_flags, op } => {
                let rn = (raw >> 16 & 0xF) as u8;
                let rd = (raw >> 12 & 0xF) as u8;
                let (rhs, shifter_carry, reg_shift) = match op {
                    DpOperand::Imm => {
                        let imm = raw & 0xFF;
                        let rot = ((raw >> 7) & 0x1E) as u32;
                        let val = imm.rotate_right(rot);
                        let v = self.builder.ins().iconst(types::I32, val as i64);
                        let c = if rot == 0 {
                            self.get_cpsr_c()
                        } else {
                            self.builder.ins().iconst(types::I32, (val >> 31) as i64)
                        };
                        (v, c, false)
                    }
                    DpOperand::Reg { shift_ty, shift_imm } => {
                        let rm = (raw & 0xF) as u8;
                        if shift_imm {
                            let val = self.load_reg(rm, pc_p8);
                            let sh = ((raw >> 7) & 0x1F) as u8;
                            let (v, c) = self.emit_shift_imm(val, shift_ty, sh);
                            (v, c, false)
                        } else {
                            let pc_p12 = cur_pc.wrapping_add(12);
                            let val = self.load_reg(rm, pc_p12);
                            let rs = (raw >> 8 & 0xF) as u8;
                            let amt = self.load_reg(rs, pc_p8);
                            let (v, c) = self.emit_shift_reg(val, shift_ty, amt);
                            (v, c, true)
                        }
                    }
                };
                let lhs_pc = if reg_shift { cur_pc.wrapping_add(12) } else { pc_p8 };
                let lhs = self.load_reg(rn, lhs_pc);
                self.emit_dp_op(ty, set_flags, lhs, rhs, shifter_carry, rd, next_pc, true);
            }
            ArmInstr::Mul { acc, set_flags } => {
                self.add_cycles(1);
                let rd = (raw >> 16 & 0xF) as u8;
                let rn = (raw >> 12 & 0xF) as u8;
                let rs = (raw >> 8 & 0xF) as u8;
                let rm = (raw & 0xF) as u8;
                let op1 = self.load_reg(rm, pc_p8);
                let op2 = self.load_reg(rs, pc_p8);
                let mut res = self.builder.ins().imul(op1, op2);
                if acc {
                    let a = self.load_reg(rn, pc_p8);
                    res = self.builder.ins().iadd(res, a);
                }
                if rd != 15 {
                    self.store_reg(rd, res);
                }
                if set_flags {
                    self.update_nz(res);
                }
            }
            ArmInstr::MulLong { signed, acc, set_flags } => {
                self.add_cycles(2);
                let rd_hi = (raw >> 16 & 0xF) as u8;
                let rd_lo = (raw >> 12 & 0xF) as u8;
                let rs = (raw >> 8 & 0xF) as u8;
                let rm = (raw & 0xF) as u8;
                let op1 = self.load_reg(rm, pc_p8);
                let op2 = self.load_reg(rs, pc_p8);
                let (e1, e2) = if signed {
                    (
                        self.builder.ins().sextend(types::I64, op1),
                        self.builder.ins().sextend(types::I64, op2),
                    )
                } else {
                    (
                        self.builder.ins().uextend(types::I64, op1),
                        self.builder.ins().uextend(types::I64, op2),
                    )
                };
                let mut prod = self.builder.ins().imul(e1, e2);
                if acc {
                    let lo = self.load_reg(rd_lo, pc_p8);
                    let hi = self.load_reg(rd_hi, pc_p8);
                    let lo64 = self.builder.ins().uextend(types::I64, lo);
                    let hi64 = self.builder.ins().uextend(types::I64, hi);
                    let hi_sh = self.builder.ins().ishl_imm(hi64, 32);
                    let acc64 = self.builder.ins().bor(hi_sh, lo64);
                    prod = self.builder.ins().iadd(prod, acc64);
                }
                let res_lo = self.builder.ins().ireduce(types::I32, prod);
                let hi_s = self.builder.ins().ushr_imm(prod, 32);
                let res_hi = self.builder.ins().ireduce(types::I32, hi_s);
                if rd_lo != 15 {
                    self.store_reg(rd_lo, res_lo);
                }
                if rd_hi != 15 {
                    self.store_reg(rd_hi, res_hi);
                }
                if set_flags {
                    let cpsr = self.load_cpsr();
                    let cleared = self.builder.ins().band_imm(cpsr, 0x3FFF_FFFF_u32 as i64);
                    let n = self.builder.ins().band_imm(res_hi, 0x8000_0000_u32 as i64);
                    let is_z = self.builder.ins().icmp_imm(IntCC::Equal, prod, 0);
                    let z32 = self.builder.ins().uextend(types::I32, is_z);
                    let z_bit = self.builder.ins().ishl_imm(z32, 30);
                    let nz = self.builder.ins().bor(n, z_bit);
                    let new_cpsr = self.builder.ins().bor(cleared, nz);
                    self.store_cpsr(new_cpsr);
                }
            }
            ArmInstr::Clz => {
                if self.is_arm9 {
                    let rm = (raw & 0xF) as u8;
                    let rd = (raw >> 12 & 0xF) as u8;
                    let v = self.load_reg(rm, pc_p8);
                    let res = self.builder.ins().clz(v);
                    if rd != 15 {
                        self.store_reg(rd, res);
                    }
                }
            }
            ArmInstr::WbTransfer {
                load,
                byte,
                offset_upwards,
                addressing,
                offset,
            } => {
                self.add_cycles(1);
                let rn = (raw >> 16 & 0xF) as u8;
                let rd = (raw >> 12 & 0xF) as u8;
                let base = self.load_reg(rn, pc_p8);
                let abs_off = match offset {
                    WbOff::Imm => self.builder.ins().iconst(types::I32, (raw & 0xFFF) as i64),
                    WbOff::Reg(shift_ty) => {
                        let rm = (raw & 0xF) as u8;
                        let v = self.load_reg(rm, pc_p8);
                        let sh = (raw >> 7 & 0x1F) as u8;
                        self.emit_shift_imm(v, shift_ty, sh).0
                    }
                };
                let wb_addr = if offset_upwards {
                    self.builder.ins().iadd(base, abs_off)
                } else {
                    self.builder.ins().isub(base, abs_off)
                };
                let pre = !matches!(addressing, WbAddressing::Post | WbAddressing::PostUser);
                let writeback = matches!(
                    addressing,
                    WbAddressing::Pre | WbAddressing::Post | WbAddressing::PostUser
                );
                let addr = if pre { wb_addr } else { base };

                if load {
                    let val = if byte {
                        self.emit_mem_read(addr, 1, false, self.helpers.read_8)
                    } else {
                        self.emit_mem_read(addr, 4, true, self.helpers.read_32_rot)
                    };
                    if writeback && rn != 15 && (self.is_arm9 || rn != rd) {
                        self.store_reg(rn, wb_addr);
                    }
                    if rd == 15 {
                        if self.is_arm9 {
                            let t_dis = self.builder.ins().load(
                                types::I8,
                                MemFlags::trusted(),
                                self.state_ptr,
                                T_BIT_DISABLED_OFFSET,
                            );
                            let one8 = self.builder.ins().iconst(types::I8, 1);
                            let t_en = self.builder.ins().bxor(t_dis, one8);
                            let t_en32 = self.builder.ins().uextend(types::I32, t_en);
                            let lsb = self.builder.ins().band(val, t_en32);

                            let cpsr = self.load_cpsr();
                            let cpsr_no_t = self.builder.ins().band_imm(cpsr, !0x20i64);
                            let t_sh = self.builder.ins().ishl_imm(lsb, 5);
                            let new_cpsr = self.builder.ins().bor(cpsr_no_t, t_sh);
                            self.store_cpsr(new_cpsr);

                            let three = self.builder.ins().iconst(types::I32, 3);
                            let mask_amt = self.builder.ins().ushr(three, lsb);
                            let mask = self.builder.ins().bnot(mask_amt);
                            let aligned = self.builder.ins().band(val, mask);
                            self.store_reg(15, aligned);
                        } else {
                            let aligned = self.builder.ins().band_imm(val, !3i64);
                            self.store_reg(15, aligned);
                        }
                        self.emit_return_cycles();
                        self.terminated = true;
                    } else {
                        self.store_reg(rd, val);
                    }
                } else {
                    let src = self.load_reg(rd, cur_pc.wrapping_add(12));
                    if byte {
                        self.emit_mem_write(addr, src, 1, self.helpers.write_8);
                    } else {
                        self.emit_mem_write(addr, src, 4, self.helpers.write_32);
                    }
                    if writeback && rn != 15 {
                        self.store_reg(rn, wb_addr);
                    }
                }
            }
            ArmInstr::MiscTransfer {
                ty,
                offset_upwards,
                addressing,
                offset_imm,
            } => {
                self.add_cycles(1);
                if matches!(ty, MiscTransferTy::Ldrd | MiscTransferTy::Strd) {
                    if let Some(h) = self.helpers.ldrd_strd {
                        let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                        let pc_v = self.builder.ins().iconst(types::I32, cur_pc as i64);
                        self.call_helper_sync(h, &[self.emu_ptr, raw_v, pc_v]);
                    }
                } else {
                    let rn = (raw >> 16 & 0xF) as u8;
                    let rd = (raw >> 12 & 0xF) as u8;
                    let base = self.load_reg(rn, pc_p8);
                    let abs_off = if offset_imm {
                        let imm = ((raw >> 4 & 0xF0) | (raw & 0xF)) as i64;
                        self.builder.ins().iconst(types::I32, imm)
                    } else {
                        let rm = (raw & 0xF) as u8;
                        self.load_reg(rm, pc_p8)
                    };
                    let wb_addr = if offset_upwards {
                        self.builder.ins().iadd(base, abs_off)
                    } else {
                        self.builder.ins().isub(base, abs_off)
                    };
                    let pre = !matches!(addressing, MiscAddressing::Post);
                    let writeback =
                        matches!(addressing, MiscAddressing::Pre | MiscAddressing::Post);
                    let addr = if pre { wb_addr } else { base };

                    match ty {
                        MiscTransferTy::Strh => {
                            let src = self.load_reg(rd, cur_pc.wrapping_add(12));
                            self.emit_mem_write(addr, src, 2, self.helpers.write_16);
                            if writeback && rn != 15 {
                                self.store_reg(rn, wb_addr);
                            }
                        }
                        MiscTransferTy::Ldrh => {
                            let mut val = self.emit_mem_read(addr, 2, false, self.helpers.read_16);
                            if !self.is_arm9 {
                                let rot = self.builder.ins().band_imm(addr, 1);
                                let rot_bits = self.builder.ins().ishl_imm(rot, 3);
                                val = self.builder.ins().rotr(val, rot_bits);
                            }
                            if writeback && rn != 15 && (self.is_arm9 || rn != rd) {
                                self.store_reg(rn, wb_addr);
                            }
                            if rd == 15 {
                                let aligned = self.builder.ins().band_imm(val, !3i64);
                                self.store_reg(15, aligned);
                                self.emit_return_cycles();
                                self.terminated = true;
                            } else {
                                self.store_reg(rd, val);
                            }
                        }
                        MiscTransferTy::Ldrsb => {
                            let val = self.emit_mem_read(addr, 1, false, self.helpers.read_8);
                            let val8 = self.builder.ins().ireduce(types::I8, val);
                            let sval = self.builder.ins().sextend(types::I32, val8);
                            if writeback && rn != 15 && (self.is_arm9 || rn != rd) {
                                self.store_reg(rn, wb_addr);
                            }
                            if rd == 15 {
                                let aligned = self.builder.ins().band_imm(sval, !3i64);
                                self.store_reg(15, aligned);
                                self.emit_return_cycles();
                                self.terminated = true;
                            } else {
                                self.store_reg(rd, sval);
                            }
                        }
                        MiscTransferTy::Ldrsh => {
                            let sval = if self.is_arm9 {
                                let val = self.emit_mem_read(addr, 2, false, self.helpers.read_16);
                                let val16 = self.builder.ins().ireduce(types::I16, val);
                                self.builder.ins().sextend(types::I32, val16)
                            } else {
                                // ARM7 unaligned LDRSH falls back to sign-extended byte
                                let v16 = self.emit_mem_read(addr, 2, false, self.helpers.read_16);
                                let v8 = self.emit_mem_read(addr, 1, false, self.helpers.read_8);
                                let s16 = {
                                    let r = self.builder.ins().ireduce(types::I16, v16);
                                    self.builder.ins().sextend(types::I32, r)
                                };
                                let s8 = {
                                    let r = self.builder.ins().ireduce(types::I8, v8);
                                    self.builder.ins().sextend(types::I32, r)
                                };
                                let odd = self.builder.ins().band_imm(addr, 1);
                                let is_odd = self.builder.ins().icmp_imm(IntCC::NotEqual, odd, 0);
                                self.builder.ins().select(is_odd, s8, s16)
                            };
                            if writeback && rn != 15 && (self.is_arm9 || rn != rd) {
                                self.store_reg(rn, wb_addr);
                            }
                            if rd == 15 {
                                let aligned = self.builder.ins().band_imm(sval, !3i64);
                                self.store_reg(15, aligned);
                                self.emit_return_cycles();
                                self.terminated = true;
                            } else {
                                self.store_reg(rd, sval);
                            }
                        }
                        MiscTransferTy::Ldrd | MiscTransferTy::Strd => unreachable!(),
                    }
                }
            }
            ArmInstr::TransferMultiple { .. } => {
                self.add_cycles(3);
                let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                let pc_v = self.builder.ins().iconst(types::I32, cur_pc as i64);
                self.call_helper_sync(self.helpers.ldm_stm, &[self.emu_ptr, raw_v, pc_v]);
                if raw & (1 << 20) != 0 && raw & (1 << 15) != 0 {
                    self.emit_return_cycles();
                    self.terminated = true;
                }
            }
            ArmInstr::Swp { .. } => {
                self.add_cycles(2);
                let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                self.call_helper_sync(self.helpers.swp, &[self.emu_ptr, raw_v]);
            }
            ArmInstr::Mrs { .. } => {
                let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                self.call_helper_sync(self.helpers.mrs, &[self.emu_ptr, raw_v]);
            }
            ArmInstr::Msr { spsr, .. } => {
                let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                self.call_helper_sync(self.helpers.msr, &[self.emu_ptr, raw_v]);
                if !spsr {
                    let npc = self.builder.ins().iconst(types::I32, next_pc as i64);
                    self.store_reg(15, npc);
                    self.emit_return_cycles();
                    self.terminated = true;
                }
            }
            ArmInstr::Swi => {
                self.add_cycles(2);
                let num = self.builder.ins().iconst(types::I32, ((raw >> 16) & 0xFF) as i64);
                let pc_v = self.builder.ins().iconst(types::I32, cur_pc as i64);
                let zero = self.builder.ins().iconst(types::I32, 0);
                self.call_helper_sync(self.helpers.swi, &[self.emu_ptr, num, pc_v, zero]);
                self.emit_return_cycles();
                self.terminated = true;
            }
            ArmInstr::Mrc => {
                self.add_cycles(1);
                let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                self.call_helper_sync(self.helpers.mrc, &[self.emu_ptr, raw_v]);
            }
            ArmInstr::Mcr => {
                self.add_cycles(1);
                let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                self.call_helper_sync(self.helpers.mcr, &[self.emu_ptr, raw_v]);
                let npc = self.builder.ins().iconst(types::I32, next_pc as i64);
                self.store_reg(15, npc);
                self.emit_return_cycles();
                self.terminated = true;
            }
            ArmInstr::DspMul(_) => {
                if let Some(h) = self.helpers.dsp_mul {
                    let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                    self.call_helper_sync(h, &[self.emu_ptr, raw_v]);
                }
            }
            ArmInstr::SatAddSub { .. } => {
                if let Some(h) = self.helpers.qaddsub {
                    let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                    self.call_helper_sync(h, &[self.emu_ptr, raw_v]);
                }
            }
            ArmInstr::Bkpt | ArmInstr::Undefined { .. } | ArmInstr::Cdp | ArmInstr::Ldc
            | ArmInstr::Stc | ArmInstr::Mcrr | ArmInstr::Mrrc | _ => {
                let raw_v = self.builder.ins().iconst(types::I32, raw as i64);
                let pc_v = self.builder.ins().iconst(types::I32, cur_pc as i64);
                let zero = self.builder.ins().iconst(types::I32, 0);
                self.call_helper_sync(self.helpers.undef, &[self.emu_ptr, raw_v, pc_v, zero]);
                self.emit_return_cycles();
                self.terminated = true;
            }
        }

        if let Some(cont_block) = skip_block {
            if !self.terminated {
                self.builder.ins().jump(cont_block, &[]);
            }
            self.builder.seal_block(cont_block);
            self.builder.switch_to_block(cont_block);
            // If the executed branch terminated (e.g. conditional B/BX), the fallthrough path
            // continues the block!
            self.terminated = false;
        }
    }

    fn compile_thumb_instr(&mut self, cur_pc: u32, raw: u16, decoded: ThumbInstr, code_cycles: u32) {
        self.current_code_cycles = code_cycles;
        self.add_cycles(if cur_pc & 2 == 0 { code_cycles } else { 1 });
        let pc_p4 = cur_pc.wrapping_add(4);
        let next_pc = cur_pc.wrapping_add(2);
        let raw32 = raw as u32;

        match decoded {
            ThumbInstr::ShiftImm { ty, shift } => {
                let rs = (raw32 >> 3 & 7) as u8;
                let rd = (raw32 & 7) as u8;
                let val = self.load_reg(rs, pc_p4);
                let shift_ty = match ty {
                    ShiftImmType::Lsl => ShiftTy::Lsl,
                    ShiftImmType::Lsr => ShiftTy::Lsr,
                    ShiftImmType::Asr => ShiftTy::Asr,
                };
                let (res, c) = self.emit_shift_imm(val, shift_ty, shift);
                self.store_reg(rd, res);
                self.update_nzc(res, c);
            }
            ThumbInstr::AddSubRegImm3 { sub, imm3, op } => {
                let rn = (raw32 >> 3 & 7) as u8;
                let rd = (raw32 & 7) as u8;
                let lhs = self.load_reg(rn, pc_p4);
                let rhs = if imm3 {
                    self.builder.ins().iconst(types::I32, op as i64)
                } else {
                    self.load_reg(op, pc_p4)
                };
                let ty = if sub { DpOpTy::Sub } else { DpOpTy::Add };
                let dummy_c = self.get_cpsr_c();
                self.emit_dp_op(ty, true, lhs, rhs, dummy_c, rd, next_pc, false);
            }
            ThumbInstr::DpOpImm8 { ty, reg } => {
                let imm = self.builder.ins().iconst(types::I32, (raw32 & 0xFF) as i64);
                let lhs = self.load_reg(reg, pc_p4);
                let dp_ty = match ty {
                    DpOpImm8Type::Mov => DpOpTy::Mov,
                    DpOpImm8Type::Cmp => DpOpTy::Cmp,
                    DpOpImm8Type::Add => DpOpTy::Add,
                    DpOpImm8Type::Sub => DpOpTy::Sub,
                };
                let old_c = self.get_cpsr_c();
                self.emit_dp_op(dp_ty, true, lhs, imm, old_c, reg, next_pc, false);
            }
            ThumbInstr::DpOpReg(ty) => {
                let rs = (raw32 >> 3 & 7) as u8;
                let rd = (raw32 & 7) as u8;
                let lhs = self.load_reg(rd, pc_p4);
                let rhs = self.load_reg(rs, pc_p4);
                let old_c = self.get_cpsr_c();
                match ty {
                    DpOpRegType::And => self.emit_dp_op(DpOpTy::And, true, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpRegType::Eor => self.emit_dp_op(DpOpTy::Eor, true, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpRegType::Lsl => {
                        let (res, c) = self.emit_shift_reg(lhs, ShiftTy::Lsl, rhs);
                        self.store_reg(rd, res);
                        self.update_nzc(res, c);
                    }
                    DpOpRegType::Lsr => {
                        let (res, c) = self.emit_shift_reg(lhs, ShiftTy::Lsr, rhs);
                        self.store_reg(rd, res);
                        self.update_nzc(res, c);
                    }
                    DpOpRegType::Asr => {
                        let (res, c) = self.emit_shift_reg(lhs, ShiftTy::Asr, rhs);
                        self.store_reg(rd, res);
                        self.update_nzc(res, c);
                    }
                    DpOpRegType::Adc => self.emit_dp_op(DpOpTy::Adc, true, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpRegType::Sbc => self.emit_dp_op(DpOpTy::Sbc, true, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpRegType::Ror => {
                        let (res, c) = self.emit_shift_reg(lhs, ShiftTy::Ror, rhs);
                        self.store_reg(rd, res);
                        self.update_nzc(res, c);
                    }
                    DpOpRegType::Tst => self.emit_dp_op(DpOpTy::Tst, true, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpRegType::Neg => {
                        let zero = self.builder.ins().iconst(types::I32, 0);
                        self.emit_dp_op(DpOpTy::Sub, true, zero, rhs, old_c, rd, next_pc, false);
                    }
                    DpOpRegType::Cmp => self.emit_dp_op(DpOpTy::Cmp, true, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpRegType::Cmn => self.emit_dp_op(DpOpTy::Cmn, true, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpRegType::Orr => self.emit_dp_op(DpOpTy::Orr, true, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpRegType::Mul => {
                        self.add_cycles(1);
                        let res = self.builder.ins().imul(lhs, rhs);
                        self.store_reg(rd, res);
                        self.update_nz(res);
                    }
                    DpOpRegType::Bic => self.emit_dp_op(DpOpTy::Bic, true, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpRegType::Mvn => self.emit_dp_op(DpOpTy::Mvn, true, lhs, rhs, old_c, rd, next_pc, false),
                }
            }
            ThumbInstr::DpOpSpecial { ty, h1, h2 } => {
                let rd = (raw32 & 7) as u8 | ((h1 as u8) << 3);
                let rs = (raw32 >> 3 & 7) as u8 | ((h2 as u8) << 3);
                let lhs = self.load_reg(rd, pc_p4);
                let rhs = self.load_reg(rs, pc_p4);
                let old_c = self.get_cpsr_c();
                match ty {
                    DpOpSpecialType::Add => self.emit_dp_op(DpOpTy::Add, false, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpSpecialType::Cmp => self.emit_dp_op(DpOpTy::Cmp, true, lhs, rhs, old_c, rd, next_pc, false),
                    DpOpSpecialType::Mov => self.emit_dp_op(DpOpTy::Mov, false, lhs, rhs, old_c, rd, next_pc, false),
                }
            }
            ThumbInstr::Bx { link, addr_high_reg } => {
                self.add_cycles(code_cycles);
                let rm = (raw32 >> 3 & 7) as u8 | ((addr_high_reg as u8) << 3);
                let target = self.load_reg(rm, pc_p4);
                if link && self.is_arm9 {
                    let lr = self.builder.ins().iconst(types::I32, (next_pc | 1) as i64);
                    self.store_reg(14, lr);
                }
                let t_bit = self.builder.ins().band_imm(target, 1);
                let cpsr = self.load_cpsr();
                let cpsr_no_t = self.builder.ins().band_imm(cpsr, !0x20i64);
                let t_sh = self.builder.ins().ishl_imm(t_bit, 5);
                let new_cpsr = self.builder.ins().bor(cpsr_no_t, t_sh);
                self.store_cpsr(new_cpsr);

                let three = self.builder.ins().iconst(types::I32, 3);
                let mask_amt = self.builder.ins().ushr(three, t_bit);
                let mask = self.builder.ins().bnot(mask_amt);
                let aligned = self.builder.ins().band(target, mask);
                self.store_reg(15, aligned);
                self.emit_return_cycles();
                self.terminated = true;
            }
            ThumbInstr::LoadPcRel { reg } => {
                self.add_cycles(1);
                let addr = (pc_p4 & !3).wrapping_add((raw32 & 0xFF) << 2);
                let addr_v = self.builder.ins().iconst(types::I32, addr as i64);
                let val = self.emit_mem_read(addr_v, 4, false, self.helpers.read_32);
                self.store_reg(reg, val);
            }
            ThumbInstr::LoadStoreReg { ty, offset_reg } => {
                self.add_cycles(1);
                let rn = (raw32 >> 3 & 7) as u8;
                let rd = (raw32 & 7) as u8;
                let base = self.load_reg(rn, pc_p4);
                let off = self.load_reg(offset_reg, pc_p4);
                let addr = self.builder.ins().iadd(base, off);
                match ty {
                    LoadStoreRegTy::Str => {
                        let v = self.load_reg(rd, pc_p4);
                        self.emit_mem_write(addr, v, 4, self.helpers.write_32);
                    }
                    LoadStoreRegTy::Strh => {
                        let v = self.load_reg(rd, pc_p4);
                        self.emit_mem_write(addr, v, 2, self.helpers.write_16);
                    }
                    LoadStoreRegTy::Strb => {
                        let v = self.load_reg(rd, pc_p4);
                        self.emit_mem_write(addr, v, 1, self.helpers.write_8);
                    }
                    LoadStoreRegTy::Ldrsb => {
                        let v = self.emit_mem_read(addr, 1, false, self.helpers.read_8);
                        let v8 = self.builder.ins().ireduce(types::I8, v);
                        let sv = self.builder.ins().sextend(types::I32, v8);
                        self.store_reg(rd, sv);
                    }
                    LoadStoreRegTy::Ldr => {
                        let v = self.emit_mem_read(addr, 4, true, self.helpers.read_32_rot);
                        self.store_reg(rd, v);
                    }
                    LoadStoreRegTy::Ldrh => {
                        let mut v = self.emit_mem_read(addr, 2, false, self.helpers.read_16);
                        if !self.is_arm9 {
                            let rot = self.builder.ins().band_imm(addr, 1);
                            let rot_bits = self.builder.ins().ishl_imm(rot, 3);
                            v = self.builder.ins().rotr(v, rot_bits);
                        }
                        self.store_reg(rd, v);
                    }
                    LoadStoreRegTy::Ldrb => {
                        let v = self.emit_mem_read(addr, 1, false, self.helpers.read_8);
                        self.store_reg(rd, v);
                    }
                    LoadStoreRegTy::Ldrsh => {
                        let sv = if self.is_arm9 {
                            let v = self.emit_mem_read(addr, 2, false, self.helpers.read_16);
                            let v16 = self.builder.ins().ireduce(types::I16, v);
                            self.builder.ins().sextend(types::I32, v16)
                        } else {
                            let v16 = self.emit_mem_read(addr, 2, false, self.helpers.read_16);
                            let v8 = self.emit_mem_read(addr, 1, false, self.helpers.read_8);
                            let s16 = {
                                let r = self.builder.ins().ireduce(types::I16, v16);
                                self.builder.ins().sextend(types::I32, r)
                            };
                            let s8 = {
                                let r = self.builder.ins().ireduce(types::I8, v8);
                                self.builder.ins().sextend(types::I32, r)
                            };
                            let odd = self.builder.ins().band_imm(addr, 1);
                            let is_odd = self.builder.ins().icmp_imm(IntCC::NotEqual, odd, 0);
                            self.builder.ins().select(is_odd, s8, s16)
                        };
                        self.store_reg(rd, sv);
                    }
                }
            }
            ThumbInstr::LoadStoreWbImm { byte, load, offset } => {
                self.add_cycles(1);
                let rn = (raw32 >> 3 & 7) as u8;
                let rd = (raw32 & 7) as u8;
                let base = self.load_reg(rn, pc_p4);
                let imm = if byte { offset as i64 } else { (offset as i64) << 2 };
                let addr = self.builder.ins().iadd_imm(base, imm);
                if load {
                    let v = if byte {
                        self.emit_mem_read(addr, 1, false, self.helpers.read_8)
                    } else {
                        self.emit_mem_read(addr, 4, true, self.helpers.read_32_rot)
                    };
                    self.store_reg(rd, v);
                } else {
                    let v = self.load_reg(rd, pc_p4);
                    if byte {
                        self.emit_mem_write(addr, v, 1, self.helpers.write_8);
                    } else {
                        self.emit_mem_write(addr, v, 4, self.helpers.write_32);
                    }
                }
            }
            ThumbInstr::LoadStoreHalfImm { load, offset } => {
                self.add_cycles(1);
                let rn = (raw32 >> 3 & 7) as u8;
                let rd = (raw32 & 7) as u8;
                let base = self.load_reg(rn, pc_p4);
                let addr = self.builder.ins().iadd_imm(base, (offset as i64) << 1);
                if load {
                    let mut v = self.emit_mem_read(addr, 2, false, self.helpers.read_16);
                    if !self.is_arm9 {
                        let rot = self.builder.ins().band_imm(addr, 1);
                        let rot_bits = self.builder.ins().ishl_imm(rot, 3);
                        v = self.builder.ins().rotr(v, rot_bits);
                    }
                    self.store_reg(rd, v);
                } else {
                    let v = self.load_reg(rd, pc_p4);
                    self.emit_mem_write(addr, v, 2, self.helpers.write_16);
                }
            }
            ThumbInstr::LoadStoreStack { load, reg } => {
                self.add_cycles(1);
                let sp = self.load_reg(13, pc_p4);
                let addr = self.builder.ins().iadd_imm(sp, ((raw32 & 0xFF) << 2) as i64);
                if load {
                    let v = self.emit_mem_read(addr, 4, true, self.helpers.read_32_rot);
                    self.store_reg(reg, v);
                } else {
                    let v = self.load_reg(reg, pc_p4);
                    self.emit_mem_write(addr, v, 4, self.helpers.write_32);
                }
            }
            ThumbInstr::AddSpPcImm { sp, dst_reg } => {
                let imm = ((raw32 & 0xFF) << 2) as i64;
                let res = if sp {
                    let sp_v = self.load_reg(13, pc_p4);
                    self.builder.ins().iadd_imm(sp_v, imm)
                } else {
                    self.builder.ins().iconst(types::I32, ((pc_p4 & !3) as i64) + imm)
                };
                self.store_reg(dst_reg, res);
            }
            ThumbInstr::AddSubSpImm7 { sub } => {
                let imm = ((raw32 & 0x7F) << 2) as i64;
                let sp_v = self.load_reg(13, pc_p4);
                let res = self.builder.ins().iadd_imm(sp_v, if sub { -imm } else { imm });
                self.store_reg(13, res);
            }
            ThumbInstr::PushPop { pop, push_r14_pop_r15 } => {
                self.add_cycles(2);
                let raw_v = self.builder.ins().iconst(types::I32, raw32 as i64);
                let pc_v = self.builder.ins().iconst(types::I32, cur_pc as i64);
                self.call_helper_sync(self.helpers.thumb_push_pop, &[self.emu_ptr, raw_v, pc_v]);
                if pop && push_r14_pop_r15 {
                    self.emit_return_cycles();
                    self.terminated = true;
                }
            }
            ThumbInstr::LoadStoreMultiple { .. } => {
                self.add_cycles(2);
                let raw_v = self.builder.ins().iconst(types::I32, raw32 as i64);
                let pc_v = self.builder.ins().iconst(types::I32, cur_pc as i64);
                self.call_helper_sync(self.helpers.thumb_ldmia_stmia, &[self.emu_ptr, raw_v, pc_v]);
            }
            ThumbInstr::CondBranch { cond } => {
                let off = (((raw as i8) as i32) << 1) as u32;
                let target = pc_p4.wrapping_add(off) & !1;
                let cond_val = self.emit_cond_check(cond as u32).unwrap();
                let taken_blk = self.builder.create_block();
                let fall_blk = self.builder.create_block();
                self.builder.ins().brif(cond_val, taken_blk, &[], fall_blk, &[]);
                self.builder.seal_block(taken_blk);
                self.builder.seal_block(fall_blk);

                self.builder.switch_to_block(taken_blk);
                let t_val = self.builder.ins().iconst(types::I32, target as i64);
                self.store_reg(15, t_val);
                if target == self.loop_target_pc {
                    if let Some(header) = self.loop_header {
                        self.add_cycles(code_cycles);
                        self.emit_loop_backedge(header);
                    } else {
                        self.add_cycles(code_cycles);
                        self.emit_return_cycles();
                    }
                } else {
                    self.add_cycles(code_cycles);
                    self.emit_return_cycles();
                }

                self.builder.switch_to_block(fall_blk);
                let f_val = self.builder.ins().iconst(types::I32, next_pc as i64);
                self.store_reg(15, f_val);
                self.emit_return_cycles();
                self.terminated = true;
            }
            ThumbInstr::Branch => {
                self.add_cycles(code_cycles);
                let off = (((raw as i32) << 21) >> 20) as u32;
                let target = pc_p4.wrapping_add(off) & !1;
                let t_val = self.builder.ins().iconst(types::I32, target as i64);
                self.store_reg(15, t_val);
                if target == self.loop_target_pc {
                    if let Some(header) = self.loop_header {
                        self.emit_loop_backedge(header);
                    } else {
                        self.emit_return_cycles();
                    }
                } else {
                    self.emit_return_cycles();
                }
                self.terminated = true;
            }
            ThumbInstr::BlPrefix => {
                let off = ((((raw as i32) << 21) >> 9) as u32) & !0xFFF;
                let res = self.builder.ins().iconst(types::I32, pc_p4.wrapping_add(off) as i64);
                self.store_reg(14, res);
            }
            ThumbInstr::BlSuffix { exchange } => {
                self.add_cycles(code_cycles);
                let lr = self.load_reg(14, pc_p4);
                let off = (raw32 & 0x7FF) << 1;
                let target = self.builder.ins().iadd_imm(lr, off as i64);
                let new_lr = self.builder.ins().iconst(types::I32, (next_pc | 1) as i64);
                self.store_reg(14, new_lr);

                if exchange && self.is_arm9 {
                    let cpsr = self.load_cpsr();
                    let new_cpsr = self.builder.ins().band_imm(cpsr, !0x20i64);
                    self.store_cpsr(new_cpsr);
                    let aligned = self.builder.ins().band_imm(target, !3i64);
                    self.store_reg(15, aligned);
                } else {
                    let aligned = self.builder.ins().band_imm(target, !1i64);
                    self.store_reg(15, aligned);
                }
                self.emit_return_cycles();
                self.terminated = true;
            }
            ThumbInstr::Swi => {
                self.add_cycles(2);
                let num = self.builder.ins().iconst(types::I32, (raw32 & 0xFF) as i64);
                let pc_v = self.builder.ins().iconst(types::I32, cur_pc as i64);
                let one = self.builder.ins().iconst(types::I32, 1);
                self.call_helper_sync(self.helpers.swi, &[self.emu_ptr, num, pc_v, one]);
                self.emit_return_cycles();
                self.terminated = true;
            }
            ThumbInstr::Bkpt | ThumbInstr::Undefined { .. } | _ => {
                let raw_v = self.builder.ins().iconst(types::I32, raw32 as i64);
                let pc_v = self.builder.ins().iconst(types::I32, cur_pc as i64);
                let one = self.builder.ins().iconst(types::I32, 1);
                self.call_helper_sync(self.helpers.undef, &[self.emu_ptr, raw_v, pc_v, one]);
                self.emit_return_cycles();
                self.terminated = true;
            }
        }
    }
}
