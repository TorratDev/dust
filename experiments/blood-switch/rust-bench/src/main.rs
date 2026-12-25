use dust_switch::cpu::interp::int::step_instruction;
use dust_switch::cpu::jit::Arm64Jit;
use dust_switch::cpu::nce::{NceScanner, TrapKind};
use dust_switch::cpu::state::{Arm64State, MemoryBus64, StepOutcome};
use maxwell_gpu::regs::ShaderStage;
use maxwell_gpu::shader::{decode_sass_to_ir, ir_to_wgsl};
use std::time::Instant;

const BENCH_BASE_ADDR: u64 = 0x1000;
const BENCH_LOOP_BUDGET: u64 = 16_000_004;
const BENCH_COMPILE_BLOCKS: u64 = 500;
const BENCH_NCE_WORDS: usize = 262_144;
const BENCH_NCE_ITERS: u64 = 200;
const BENCH_SHADER_ITERS: u64 = 10_000;

#[inline]
fn fnv1a_init() -> u64 {
    0xCBF2_9CE4_8422_2325
}

#[inline]
fn fnv1a_u64(mut hash: u64, mut val: u64) -> u64 {
    for _ in 0..8 {
        hash = (hash ^ (val & 0xFF)).wrapping_mul(0x0000_0100_0000_01B3);
        val >>= 8;
    }
    hash
}

#[inline]
fn fnv1a_bytes(mut hash: u64, data: &[u8]) -> u64 {
    for &b in data {
        hash = (hash ^ (b as u64)).wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

fn state_checksum(s: &Arm64State) -> u64 {
    let mut h = fnv1a_init();
    for &r in &s.x {
        h = fnv1a_u64(h, r);
    }
    h = fnv1a_u64(h, s.sp);
    h = fnv1a_u64(h, s.pc);
    h = fnv1a_u64(h, s.cycles);
    h
}

struct CodeMem {
    base_addr: u64,
    words: Vec<u32>,
}

impl CodeMem {
    fn new(base_addr: u64, words: Vec<u32>) -> Self {
        Self { base_addr, words }
    }
}

impl MemoryBus64 for CodeMem {
    fn read8(&mut self, _addr: u64) -> u8 {
        0
    }
    fn read16(&mut self, _addr: u64) -> u16 {
        0
    }
    fn read32(&mut self, addr: u64) -> u32 {
        self.fetch32(addr)
    }
    fn read64(&mut self, _addr: u64) -> u64 {
        0
    }
    fn write8(&mut self, _addr: u64, _val: u8) {}
    fn write16(&mut self, _addr: u64, _val: u16) {}
    fn write32(&mut self, _addr: u64, _val: u32) {}
    fn write64(&mut self, _addr: u64, _val: u64) {}

    fn fetch32(&mut self, addr: u64) -> u32 {
        if addr < self.base_addr {
            return 0xD420_0000;
        }
        let off = addr.wrapping_sub(self.base_addr);
        if (off & 3) != 0 {
            return 0xD420_0000;
        }
        let idx = (off >> 2) as usize;
        self.words.get(idx).copied().unwrap_or(0xD420_0000)
    }
}

fn run_interp_cycles(cpu: &mut Arm64State, mem: &mut CodeMem, budget: u64) -> u64 {
    let start = cpu.cycles;
    while cpu.cycles.wrapping_sub(start) < budget && !cpu.halted {
        let out = step_instruction(cpu, mem);
        if out != StepOutcome::Continue {
            break;
        }
    }
    cpu.cycles.wrapping_sub(start)
}

fn build_alu_loop_program() -> Vec<u32> {
    vec![
        // Setup block (0x1000..0x1010)
        0xD282_4681, // MOVZ X1, #0x1234
        0xD28A_CF02, // MOVZ X2, #0x5678
        0xD29F_FFE4, // MOVZ X4, #0xFFFF
        0x1400_0001, // B +4 -> 0x1010
        // Hot 16-instruction loop block (0x1010..0x1050)
        0x9100_1C21, // ADD X1, X1, #7
        0x8B01_0042, // ADD X2, X2, X1
        0xCA02_0063, // EOR X3, X3, X2
        0xD100_0C84, // SUB X4, X4, #3
        0xAA03_00A5, // ORR X5, X5, X3
        0x8A04_00A6, // AND X6, X5, X4
        0x1100_34E7, // ADD W7, W7, #13
        0x4B01_00E8, // SUB W8, W7, W1
        0x4A03_0109, // EOR W9, W8, W3
        0x8B06_0000, // ADD X0, X0, X6
        0x8B09_0000, // ADD X0, X0, X9
        0xF2A2_468A, // MOVK X10, #0x1234, LSL #16
        0x8B00_014A, // ADD X10, X10, X0
        0xCB0A_0042, // SUB X2, X2, X10
        0xD503_201F, // NOP
        0x17FF_FFF1, // B -60 -> 0x1010
    ]
}

fn build_compile_blocks(block_count: u64) -> Vec<u32> {
    let mut words = Vec::with_capacity((block_count * 16) as usize);
    for b in 0..block_count {
        let imm = (b & 0xFFF) as u32;
        let rd = (b % 15) as u32;
        let rn = ((b + 3) % 15) as u32;
        let rm = ((b + 7) % 15) as u32;
        words.push(0xD280_0000 | ((imm & 0xFFFF) << 5) | rd);
        words.push(0x9100_0000 | (imm << 10) | (rd << 5) | rd);
        words.push(0x8B00_0000 | (rm << 16) | (rd << 5) | rn);
        words.push(0xCA00_0000 | (rn << 16) | (rd << 5) | rm);
        words.push(0xD100_0400 | (rd << 5) | rd);
        words.push(0xAA00_0000 | (rd << 16) | (rm << 5) | rd);
        words.push(0x8A00_0000 | (rn << 16) | (rd << 5) | rn);
        words.push(0x1100_1C00 | (rn << 5) | rd);
        words.push(0x4B00_0000 | (rd << 16) | (rn << 5) | rm);
        words.push(0x4A00_0000 | (rm << 16) | (rd << 5) | rd);
        words.push(0x8B00_0000 | (rd << 16) | (rn << 5) | rn);
        words.push(0xF2A0_0000 | ((imm & 0xFFFF) << 5) | rm);
        words.push(0x8B00_0000 | (rn << 16) | (rm << 5) | rd);
        words.push(0xCB00_0000 | (rd << 16) | (rn << 5) | rm);
        words.push(0xD503_201F); // NOP
        words.push(0x1400_0001); // B +4 (next block)
    }
    words
}

fn build_nce_text(count: usize) -> Vec<u32> {
    let mut words = Vec::with_capacity(count);
    for i in 0..count as u64 {
        let m = i % 257;
        if m == 17 {
            words.push(0xD400_0001 | (((i & 0xFFFF) as u32) << 5)); // SVC #imm
        } else if m == 73 {
            words.push(0xD53B_D060 | (i & 0x1F) as u32); // MRS Xt, TPIDRRO_EL0
        } else if m == 191 {
            words.push(0xD53B_E020 | (i & 0x1F) as u32); // MRS Xt, CNTVCT_EL0
        } else if (i & 3) == 0 {
            words.push(0x9100_0400 | (((i & 0x1F) as u32) << 5) | (i & 0x1F) as u32);
        } else if (i & 3) == 1 {
            words.push(0x8B01_0042 ^ ((i.wrapping_mul(2_654_435_761)) & 0x001F_0000) as u32);
        } else if (i & 3) == 2 {
            words.push(0xD503_201F);
        } else {
            words.push(0xF940_0000 | (((i & 0x3FF) as u32) << 10) | (i & 0x1F) as u32);
        }
    }
    words
}

fn build_sass_shader_words() -> Vec<u64> {
    let mut words = Vec::with_capacity(64);
    for i in 0..63u64 {
        let dst = i % 24;
        let a = (i + 1) % 24;
        let b = (i + 2) % 24;
        let c = (i + 3) % 24;
        let kind = i % 12;
        let insn: u64 = match kind {
            0 => (0x5C90u64 << 48) | (b << 20) | dst,
            1 => (0xF0C0u64 << 48) | ((0x3F80_0000u64 + i) << 20) | dst,
            2 => (0x5C50u64 << 48) | (b << 20) | (a << 8) | dst,
            3 => (0x5C70u64 << 48) | (b << 20) | (a << 8) | dst,
            4 => (0x5980u64 << 48) | (c << 39) | (b << 20) | (a << 8) | dst,
            5 => (0x5C00u64 << 48) | (b << 20) | (a << 8) | dst,
            6 => (0xEF90u64 << 48) | ((i & 3) << 36) | (((i * 4) & 0xFF) << 20) | dst,
            7 => (0xEFD0u64 << 48) | (((i * 4) & 0x3FC) << 20) | dst,
            8 => (0xEFF0u64 << 48) | ((((i % 8) * 16) + ((i & 3) * 4)) << 20) | dst,
            9 => (0xC030u64 << 48) | ((i & 7) << 36) | (a << 8) | dst,
            10 => (0x5CA0u64 << 48) | ((i & 7) << 39) | (b << 20) | (a << 8) | dst,
            _ => 0x50B0_0000_0000_70F0,
        };
        words.push(insn);
    }
    words.push(0xE300_0000_0000_0000); // EXIT
    words
}

fn traps_checksum(traps: &[dust_switch::cpu::nce::TrapDescriptor]) -> u64 {
    let mut h = fnv1a_init();
    h = fnv1a_u64(h, traps.len() as u64);
    for t in traps {
        h = fnv1a_u64(h, t.offset);
        h = fnv1a_u64(h, t.raw_insn as u64);
        let tag = match t.kind {
            TrapKind::Svc(imm) => 1u64 | ((imm as u64) << 8),
            TrapKind::MrsTpidrro => 2u64,
            TrapKind::MrsCntvct => 3u64,
        };
        h = fnv1a_u64(h, tag);
    }
    h
}

fn main() {
    // ---- 1. arm64_interp
    let mut mem = CodeMem::new(BENCH_BASE_ADDR, build_alu_loop_program());

    let mut warm_cpu = Arm64State::new();
    warm_cpu.pc = BENCH_BASE_ADDR;
    let _ = run_interp_cycles(&mut warm_cpu, &mut mem, 160_004);

    let mut interp_cpu = Arm64State::new();
    interp_cpu.pc = BENCH_BASE_ADDR;
    let t0 = Instant::now();
    let interp_cycles = run_interp_cycles(&mut interp_cpu, &mut mem, BENCH_LOOP_BUDGET);
    let interp_ns = t0.elapsed().as_nanos();
    println!(
        "BENCH arm64_interp ns={} ops={} checksum={}",
        interp_ns,
        interp_cycles,
        state_checksum(&interp_cpu)
    );

    // ---- 2. arm64_jit_exec (warm cache, Cranelift 0.116)
    let mut jit = Arm64Jit::new().expect("failed to initialize Cranelift Arm64Jit");

    let mut jwarm = Arm64State::new();
    jwarm.pc = BENCH_BASE_ADDR;
    let _ = jit.run_cycles(&mut jwarm, &mut mem, 160_004);

    let mut jit_cpu = Arm64State::new();
    jit_cpu.pc = BENCH_BASE_ADDR;
    let t2 = Instant::now();
    let (_out, jit_cycles) = jit.run_cycles(&mut jit_cpu, &mut mem, BENCH_LOOP_BUDGET);
    let jit_ns = t2.elapsed().as_nanos();
    println!(
        "BENCH arm64_jit_exec ns={} ops={} checksum={}",
        jit_ns,
        jit_cycles,
        state_checksum(&jit_cpu)
    );

    // ---- 3. arm64_jit_compile_500 (cold Cranelift compile of 500 distinct 16-insn blocks)
    let mut cmem = CodeMem::new(0x10_0000, build_compile_blocks(BENCH_COMPILE_BLOCKS));
    let mut cjit = Arm64Jit::new().expect("failed to initialize Cranelift Arm64Jit for compile bench");
    let mut compiled_sum = fnv1a_init();
    let t4 = Instant::now();
    for b in 0..BENCH_COMPILE_BLOCKS {
        let pc = 0x10_0000 + b * 64;
        let mut cpu = Arm64State::new();
        cpu.pc = pc;
        let before = cjit.compiled_blocks;
        // Execute 16 instructions (one block) so Cranelift compiles and caches this block.
        let _ = cjit.run_cycles(&mut cpu, &mut cmem, 16);
        if cjit.compiled_blocks > before {
            compiled_sum = fnv1a_u64(compiled_sum, pc);
        }
    }
    let comp_ns = t4.elapsed().as_nanos();
    println!(
        "BENCH arm64_jit_compile_500 ns={} ops={} checksum={}",
        comp_ns, BENCH_COMPILE_BLOCKS, compiled_sum
    );

    // ---- 4. nce_scan (1 MiB .text x 200)
    let nce_words = build_nce_text(BENCH_NCE_WORDS);
    let _ = NceScanner::scan_text(0x8000_0000, &nce_words);
    let mut nce_sum = 0u64;
    let t6 = Instant::now();
    for _ in 0..BENCH_NCE_ITERS {
        let traps = NceScanner::scan_text(0x8000_0000, &nce_words);
        nce_sum = traps_checksum(&traps);
    }
    let nce_ns = t6.elapsed().as_nanos();
    println!(
        "BENCH nce_scan ns={} ops={} checksum={}",
        nce_ns,
        (BENCH_NCE_WORDS as u64) * BENCH_NCE_ITERS,
        nce_sum
    );

    // ---- 5. maxwell_shader (64-word SASS Vertex + Fragment x 10,000)
    let sass = build_sass_shader_words();
    let _ = ir_to_wgsl(&decode_sass_to_ir(ShaderStage::Vertex, &sass));
    let mut sh_sum = 0u64;
    let t8 = Instant::now();
    for _ in 0..BENCH_SHADER_ITERS {
        let vs_ir = decode_sass_to_ir(ShaderStage::Vertex, &sass);
        let fs_ir = decode_sass_to_ir(ShaderStage::Fragment, &sass);
        let vs = ir_to_wgsl(&vs_ir);
        let fs = ir_to_wgsl(&fs_ir);
        sh_sum = fnv1a_bytes(fnv1a_bytes(fnv1a_init(), vs.as_bytes()), fs.as_bytes());
    }
    let sh_ns = t8.elapsed().as_nanos();
    println!(
        "BENCH maxwell_shader ns={} ops={} checksum={}",
        sh_ns, BENCH_SHADER_ITERS, sh_sum
    );
}
