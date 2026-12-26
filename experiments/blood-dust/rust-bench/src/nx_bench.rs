//! Nintendo Switch micro-benchmark suite matching `packages/nx` and `packages/nx_jit`.

use crate::common::{
    fnv1a_bytes, fnv1a_init, fnv1a_u32, fnv1a_u64, percentiles_ns, BenchResult,
};
use dust_switch::cpu::interp::int::step_instruction;
use dust_switch::cpu::jit::Arm64Jit;
use dust_switch::cpu::nce::{NceTrampolineTable, TrapKind};
use dust_switch::cpu::state::{Arm64State, MemoryBus64, StepOutcome};
use dust_switch::{CpuMode, NxConfig, NxCore};
use emu_api::{Buttons, ConsoleCore, ConsoleKind, FrameBuffer, FrameOutcome, InputState, Stick};
use maxwell_gpu::dma::{block_linear_to_linear, linear_to_block_linear};
use maxwell_gpu::regs::ShaderStage;
use maxwell_gpu::shader::{decode_sass_to_ir, ir_to_wgsl};
use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

const BENCH_BASE_ADDR: u64 = 0x1000;
const BENCH_LOOP_BUDGET: u64 = 16_000_004;
const BENCH_NEON_BASE_ADDR: u64 = 0x2000;
const BENCH_NEON_RAM_BASE: u64 = 0x10_0000;
const BENCH_NEON_RAM_SIZE: usize = 256;
const BENCH_NEON_ITERS: u64 = 200_000;
const BENCH_NEON_LOOP_LEN: u64 = 24;
const BENCH_NEON_BUDGET: u64 = BENCH_NEON_ITERS * BENCH_NEON_LOOP_LEN; // 4,800,000
const BENCH_COMPILE_BLOCKS: u64 = 500;
const BENCH_NCE_BASE_ADDR: u64 = 0x8000_0000;
const BENCH_NCE_WORDS: usize = 262_144;
const BENCH_NCE_ITERS: u64 = 100;
const BENCH_SHADER_ITERS: u64 = 10_000;
const BENCH_DMA_WIDTH_BYTES: usize = 5_120; // 1280 * 4 (RGBA8)
const BENCH_DMA_HEIGHT: usize = 720;
const BENCH_DMA_BLOCK_HEIGHT_GOBS: usize = 4;
const BENCH_DMA_ROUND_TRIPS: u64 = 20;

const BENCH_SAMPLES: usize = 5;
const JIT_COMPILE_SAMPLES: usize = 3;

struct CodeMem {
    base_addr: u64,
    words: Vec<u32>,
    ram_base: u64,
    ram: Vec<u8>,
}

impl CodeMem {
    fn new(base_addr: u64, words: Vec<u32>) -> Self {
        Self {
            base_addr,
            words,
            ram_base: 0,
            ram: Vec::new(),
        }
    }

    fn with_ram(base_addr: u64, words: Vec<u32>, ram_base: u64, ram: Vec<u8>) -> Self {
        Self {
            base_addr,
            words,
            ram_base,
            ram,
        }
    }
}

impl MemoryBus64 for CodeMem {
    fn read8(&mut self, addr: u64) -> u8 {
        let Some(off) = addr.checked_sub(self.ram_base) else {
            return 0;
        };
        self.ram.get(off as usize).copied().unwrap_or(0)
    }

    fn read16(&mut self, addr: u64) -> u16 {
        let Some(off) = addr.checked_sub(self.ram_base) else {
            return 0;
        };
        let off = off as usize;
        if off + 2 > self.ram.len() {
            return 0;
        }
        u16::from_le_bytes([self.ram[off], self.ram[off + 1]])
    }

    fn read32(&mut self, addr: u64) -> u32 {
        if addr >= self.ram_base && (addr - self.ram_base) < (self.ram.len() as u64) {
            let off = (addr - self.ram_base) as usize;
            if off + 4 <= self.ram.len() {
                return u32::from_le_bytes([
                    self.ram[off],
                    self.ram[off + 1],
                    self.ram[off + 2],
                    self.ram[off + 3],
                ]);
            }
            return 0;
        }
        self.fetch32(addr)
    }

    fn read64(&mut self, addr: u64) -> u64 {
        let Some(off) = addr.checked_sub(self.ram_base) else {
            return 0;
        };
        let off = off as usize;
        if off + 8 > self.ram.len() {
            return 0;
        }
        u64::from_le_bytes(self.ram[off..off + 8].try_into().unwrap())
    }

    fn read128(&mut self, addr: u64) -> u128 {
        let Some(off) = addr.checked_sub(self.ram_base) else {
            return 0;
        };
        let off = off as usize;
        if off + 16 > self.ram.len() {
            return 0;
        }
        u128::from_le_bytes(self.ram[off..off + 16].try_into().unwrap())
    }

    fn write8(&mut self, addr: u64, val: u8) {
        let Some(off) = addr.checked_sub(self.ram_base) else {
            return;
        };
        if let Some(slot) = self.ram.get_mut(off as usize) {
            *slot = val;
        }
    }

    fn write16(&mut self, addr: u64, val: u16) {
        let Some(off) = addr.checked_sub(self.ram_base) else {
            return;
        };
        let off = off as usize;
        if off + 2 <= self.ram.len() {
            self.ram[off..off + 2].copy_from_slice(&val.to_le_bytes());
        }
    }

    fn write32(&mut self, addr: u64, val: u32) {
        let Some(off) = addr.checked_sub(self.ram_base) else {
            return;
        };
        let off = off as usize;
        if off + 4 <= self.ram.len() {
            self.ram[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }
    }

    fn write64(&mut self, addr: u64, val: u64) {
        let Some(off) = addr.checked_sub(self.ram_base) else {
            return;
        };
        let off = off as usize;
        if off + 8 <= self.ram.len() {
            self.ram[off..off + 8].copy_from_slice(&val.to_le_bytes());
        }
    }

    fn write128(&mut self, addr: u64, val: u128) {
        let Some(off) = addr.checked_sub(self.ram_base) else {
            return;
        };
        let off = off as usize;
        if off + 16 <= self.ram.len() {
            self.ram[off..off + 16].copy_from_slice(&val.to_le_bytes());
        }
    }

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

fn neon_state_checksum(s: &Arm64State, mem: &CodeMem) -> u64 {
    let mut h = fnv1a_init();
    for i in 0..8 {
        h = fnv1a_bytes(h, &s.v[i].to_le_bytes());
    }
    for i in 0..4 {
        h = fnv1a_u64(h, s.x[i]);
    }
    h = fnv1a_u64(h, s.cycles);
    h = fnv1a_bytes(h, &mem.ram[64..128]);
    h
}

fn table_checksum(table: &NceTrampolineTable) -> u64 {
    let mut h = fnv1a_init();
    h = fnv1a_u64(h, table.trampoline_base_addr);
    h = fnv1a_u64(h, table.traps.len() as u64);
    for t in &table.traps {
        h = fnv1a_u64(h, t.offset);
        h = fnv1a_u64(h, t.raw_insn as u64);
        let tag = match t.kind {
            TrapKind::Svc(imm) => 1u64 | ((imm as u64) << 8),
            TrapKind::MrsTpidrro => 2u64,
            TrapKind::MrsCntvct => 3u64,
        };
        h = fnv1a_u64(h, tag);
    }
    h = fnv1a_u64(h, table.patched_text.len() as u64);
    for &w in &table.patched_text {
        h = fnv1a_u32(h, w);
    }
    h = fnv1a_u64(h, table.trampoline_words.len() as u64);
    for &w in &table.trampoline_words {
        h = fnv1a_u32(h, w);
    }
    h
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

fn build_neon_loop_program() -> Vec<u32> {
    vec![
        0x3DC0_0000, //  0: LDR Q0, [X0, #0]
        0x3DC0_0401, //  1: LDR Q1, [X0, #16]
        0x3DC0_0802, //  2: LDR Q2, [X0, #32]
        0x3DC0_0C03, //  3: LDR Q3, [X0, #48]
        0x4E21_D404, //  4: FADD V4.4S, V0.4S, V1.4S
        0x6E22_DC84, //  5: FMUL V4.4S, V4.4S, V2.4S
        0x4E23_D485, //  6: FADD V5.4S, V4.4S, V3.4S
        0x4E04_0C66, //  7: DUP V6.4S, W3
        0x4EA6_84A6, //  8: ADD V6.4S, V5.4S, V6.4S
        0x4EA4_1CC7, //  9: ORR V7.16B, V6.16B, V4.16B
        0x6E23_1CE7, // 10: EOR V7.16B, V7.16B, V3.16B
        0x3DC0_1002, // 11: LDR Q2, [X0, #64]
        0x4EA7_8442, // 12: ADD V2.4S, V2.4S, V7.4S
        0x3D80_1002, // 13: STR Q2, [X0, #64]
        0x1E27_0023, // 14: FMOV S3, W1
        0x1E20_2863, // 15: FADD S3, S3, S0
        0x1E21_0863, // 16: FMUL S3, S3, S1
        0x1E20_3863, // 17: FSUB S3, S3, S0
        0x1E26_0062, // 18: FMOV W2, S3
        0x3D80_1404, // 19: STR Q4, [X0, #80]
        0x3D80_1807, // 20: STR Q7, [X0, #96]
        0x3D80_1C03, // 21: STR Q3, [X0, #112]
        0x1100_1C63, // 22: ADD W3, W3, #7
        0x17FF_FFE9, // 23: B -92 -> 0x2000
    ]
}

fn build_neon_ram() -> Vec<u8> {
    let mut ram = vec![0u8; BENCH_NEON_RAM_SIZE];
    let words: [u32; 20] = [
        // Slot 0 ([X0, #0]): [1.5, 0.5, 2.0, -0.25]
        0x3FC0_0000, 0x3F00_0000, 0x4000_0000, 0xBE80_0000,
        // Slot 1 ([X0, #16]): [0.5, 1.5, -0.25, 2.0]
        0x3F00_0000, 0x3FC0_0000, 0xBE80_0000, 0x4000_0000,
        // Slot 2 ([X0, #32]): [2.0, 2.0, 0.5, 0.5]
        0x4000_0000, 0x4000_0000, 0x3F00_0000, 0x3F00_0000,
        // Slot 3 ([X0, #48]): [1.0, -0.25, 1.5, 0.5]
        0x3F80_0000, 0xBE80_0000, 0x3FC0_0000, 0x3F00_0000,
        // Slot 4 ([X0, #64]): rolling accumulator seed
        0x1122_3344, 0x5566_7788, 0x99AA_BBCC, 0xDDEE_FF00,
    ];
    for (i, w) in words.iter().enumerate() {
        ram[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    ram
}

fn init_neon_state() -> Arm64State {
    let mut cpu = Arm64State::new();
    cpu.pc = BENCH_NEON_BASE_ADDR;
    cpu.x[0] = BENCH_NEON_RAM_BASE;
    cpu.x[1] = 0x3F00_0000; // 0.5f32
    cpu.x[2] = 0x4000_0000; // 2.0f32
    cpu.x[3] = 0x0001_0003;
    cpu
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

fn build_dma_source(len: usize) -> Vec<u8> {
    let mut buf = Vec::with_capacity(len);
    for i in 0..len as u64 {
        let v = ((i.wrapping_mul(31)) ^ ((i >> 8).wrapping_mul(17)) ^ 0x5A) & 0xFF;
        buf.push(v as u8);
    }
    buf
}

pub fn run_all() -> Vec<BenchResult> {
    let mut results = Vec::with_capacity(7);

    // ---- 1. nx_arm64_interp
    let mut mem = CodeMem::new(BENCH_BASE_ADDR, build_alu_loop_program());
    let mut warm_cpu = Arm64State::new();
    warm_cpu.pc = BENCH_BASE_ADDR;
    let _ = run_interp_cycles(&mut warm_cpu, &mut mem, 160_004);

    let mut interp_samples = Vec::with_capacity(BENCH_SAMPLES);
    let mut interp_ops = BENCH_LOOP_BUDGET;
    let mut interp_sum = 0u64;
    for _ in 0..BENCH_SAMPLES {
        let mut cpu = Arm64State::new();
        cpu.pc = BENCH_BASE_ADDR;
        let t0 = Instant::now();
        let executed = run_interp_cycles(&mut cpu, &mut mem, BENCH_LOOP_BUDGET);
        interp_samples.push(t0.elapsed().as_nanos() as u64);
        interp_ops = executed;
        interp_sum = state_checksum(&cpu);
    }
    let (i_p50, i_p99) = percentiles_ns(&mut interp_samples);
    results.push(BenchResult {
        console: "switch",
        name: "nx_arm64_interp",
        unit: "MIPS",
        ns: i_p50,
        ops: interp_ops,
        p50_ns: i_p50,
        p99_ns: i_p99,
        checksum: interp_sum,
    });

    // ---- 2. nx_arm64_neon_matrix
    let mut warm_nmem = CodeMem::with_ram(
        BENCH_NEON_BASE_ADDR,
        build_neon_loop_program(),
        BENCH_NEON_RAM_BASE,
        build_neon_ram(),
    );
    let mut warm_ncpu = init_neon_state();
    let _ = run_interp_cycles(&mut warm_ncpu, &mut warm_nmem, 2_000 * BENCH_NEON_LOOP_LEN);

    let mut neon_samples = Vec::with_capacity(BENCH_SAMPLES);
    let mut neon_ops = BENCH_NEON_BUDGET;
    let mut neon_sum = 0u64;
    for _ in 0..BENCH_SAMPLES {
        let mut nmem = CodeMem::with_ram(
            BENCH_NEON_BASE_ADDR,
            build_neon_loop_program(),
            BENCH_NEON_RAM_BASE,
            build_neon_ram(),
        );
        let mut ncpu = init_neon_state();
        let t0 = Instant::now();
        let executed = run_interp_cycles(&mut ncpu, &mut nmem, BENCH_NEON_BUDGET);
        neon_samples.push(t0.elapsed().as_nanos() as u64);
        neon_ops = executed;
        neon_sum = neon_state_checksum(&ncpu, &nmem);
    }
    let (n_p50, n_p99) = percentiles_ns(&mut neon_samples);
    results.push(BenchResult {
        console: "switch",
        name: "nx_arm64_neon_matrix",
        unit: "MIPS",
        ns: n_p50,
        ops: neon_ops,
        p50_ns: n_p50,
        p99_ns: n_p99,
        checksum: neon_sum,
    });

    // ---- 3. nx_arm64_jit_exec (warm cache, Cranelift 0.116 + L1 cache)
    let mut jit = Arm64Jit::new().expect("failed to initialize Cranelift Arm64Jit");
    let mut jwarm = Arm64State::new();
    jwarm.pc = BENCH_BASE_ADDR;
    let _ = jit.run_cycles(&mut jwarm, &mut mem, 160_004);

    let mut jexec_samples = Vec::with_capacity(BENCH_SAMPLES);
    let mut jexec_ops = BENCH_LOOP_BUDGET;
    let mut jexec_sum = 0u64;
    for _ in 0..BENCH_SAMPLES {
        let mut jit_cpu = Arm64State::new();
        jit_cpu.pc = BENCH_BASE_ADDR;
        let t0 = Instant::now();
        let (_out, executed) = jit.run_cycles(&mut jit_cpu, &mut mem, BENCH_LOOP_BUDGET);
        jexec_samples.push(t0.elapsed().as_nanos() as u64);
        jexec_ops = executed;
        jexec_sum = state_checksum(&jit_cpu);
    }
    let (je_p50, je_p99) = percentiles_ns(&mut jexec_samples);
    results.push(BenchResult {
        console: "switch",
        name: "nx_arm64_jit_exec",
        unit: "MIPS",
        ns: je_p50,
        ops: jexec_ops,
        p50_ns: je_p50,
        p99_ns: je_p99,
        checksum: jexec_sum,
    });

    // ---- 4. nx_arm64_jit_compile_500 (cold Cranelift compile of 500 distinct 16-insn blocks)
    let mut cmem = CodeMem::new(0x10_0000, build_compile_blocks(BENCH_COMPILE_BLOCKS));
    let mut comp_samples = Vec::with_capacity(JIT_COMPILE_SAMPLES);
    let mut compiled_sum = fnv1a_init();
    for _ in 0..JIT_COMPILE_SAMPLES {
        let mut cjit =
            Arm64Jit::new().expect("failed to initialize Cranelift Arm64Jit for compile bench");
        let mut sum = fnv1a_init();
        let t0 = Instant::now();
        for b in 0..BENCH_COMPILE_BLOCKS {
            let pc = 0x10_0000 + b * 64;
            let mut cpu = Arm64State::new();
            cpu.pc = pc;
            let before = cjit.compiled_blocks;
            let _ = cjit.run_cycles(&mut cpu, &mut cmem, 16);
            if cjit.compiled_blocks > before {
                sum = fnv1a_u64(sum, pc);
            }
        }
        comp_samples.push(t0.elapsed().as_nanos() as u64);
        compiled_sum = sum;
    }
    let (jc_p50, jc_p99) = percentiles_ns(&mut comp_samples);
    results.push(BenchResult {
        console: "switch",
        name: "nx_arm64_jit_compile_500",
        unit: "blk/s",
        ns: jc_p50,
        ops: BENCH_COMPILE_BLOCKS,
        p50_ns: jc_p50,
        p99_ns: jc_p99,
        checksum: compiled_sum,
    });

    // ---- 5. nx_nce_table (1 MiB .text x 100 builds)
    let nce_words = build_nce_text(BENCH_NCE_WORDS);
    let warm_tbl = NceTrampolineTable::build(BENCH_NCE_BASE_ADDR, &nce_words);
    let nce_sum = table_checksum(&warm_tbl);
    let mut nce_samples = Vec::with_capacity(BENCH_SAMPLES);
    let nce_ops = (BENCH_NCE_WORDS as u64) * BENCH_NCE_ITERS;
    for _ in 0..BENCH_SAMPLES {
        let t0 = Instant::now();
        for _ in 0..BENCH_NCE_ITERS {
            let tbl = NceTrampolineTable::build(BENCH_NCE_BASE_ADDR, &nce_words);
            black_box(&tbl);
        }
        nce_samples.push(t0.elapsed().as_nanos() as u64);
    }
    let (nce_p50, nce_p99) = percentiles_ns(&mut nce_samples);
    results.push(BenchResult {
        console: "switch",
        name: "nx_nce_table",
        unit: "Mword/s",
        ns: nce_p50,
        ops: nce_ops,
        p50_ns: nce_p50,
        p99_ns: nce_p99,
        checksum: nce_sum,
    });

    // ---- 6. nx_maxwell_shader (64-word SASS Vertex + Fragment x 10,000)
    let sass = build_sass_shader_words();
    let _ = ir_to_wgsl(&decode_sass_to_ir(ShaderStage::Vertex, &sass));
    let mut sh_samples = Vec::with_capacity(BENCH_SAMPLES);
    let mut sh_sum = 0u64;
    for _ in 0..BENCH_SAMPLES {
        let t0 = Instant::now();
        for _ in 0..BENCH_SHADER_ITERS {
            let vs_ir = decode_sass_to_ir(ShaderStage::Vertex, &sass);
            let fs_ir = decode_sass_to_ir(ShaderStage::Fragment, &sass);
            let vs = ir_to_wgsl(&vs_ir);
            let fs = ir_to_wgsl(&fs_ir);
            sh_sum = fnv1a_bytes(fnv1a_bytes(fnv1a_init(), vs.as_bytes()), fs.as_bytes());
        }
        sh_samples.push(t0.elapsed().as_nanos() as u64);
    }
    let (sh_p50, sh_p99) = percentiles_ns(&mut sh_samples);
    results.push(BenchResult {
        console: "switch",
        name: "nx_maxwell_shader",
        unit: "sh/s",
        ns: sh_p50,
        ops: BENCH_SHADER_ITERS,
        p50_ns: sh_p50,
        p99_ns: sh_p99,
        checksum: sh_sum,
    });

    // ---- 7. nx_maxwell_dma (1280x720 RGBA8, block_height_gobs=4, 20 round-trips = 147.456 MB)
    let dma_len = BENCH_DMA_WIDTH_BYTES * BENCH_DMA_HEIGHT;
    let dma_src = build_dma_source(dma_len);
    let warm_bl = linear_to_block_linear(
        &dma_src,
        BENCH_DMA_WIDTH_BYTES,
        BENCH_DMA_HEIGHT,
        BENCH_DMA_BLOCK_HEIGHT_GOBS,
    );
    let warm_rt = block_linear_to_linear(
        &warm_bl,
        BENCH_DMA_WIDTH_BYTES,
        BENCH_DMA_HEIGHT,
        BENCH_DMA_BLOCK_HEIGHT_GOBS,
    );
    assert_eq!(dma_src, warm_rt, "maxwell dma round-trip mismatch");
    let dma_sum = fnv1a_bytes(fnv1a_bytes(fnv1a_init(), &warm_bl), &warm_rt);

    let mut dma_samples = Vec::with_capacity(BENCH_SAMPLES);
    let dma_ops = BENCH_DMA_ROUND_TRIPS * 2 * (dma_len as u64);
    for _ in 0..BENCH_SAMPLES {
        let t0 = Instant::now();
        for _ in 0..BENCH_DMA_ROUND_TRIPS {
            let bl = linear_to_block_linear(
                &dma_src,
                BENCH_DMA_WIDTH_BYTES,
                BENCH_DMA_HEIGHT,
                BENCH_DMA_BLOCK_HEIGHT_GOBS,
            );
            let rt = block_linear_to_linear(
                &bl,
                BENCH_DMA_WIDTH_BYTES,
                BENCH_DMA_HEIGHT,
                BENCH_DMA_BLOCK_HEIGHT_GOBS,
            );
            black_box(&rt);
        }
        dma_samples.push(t0.elapsed().as_nanos() as u64);
    }
    let (dma_p50, dma_p99) = percentiles_ns(&mut dma_samples);
    results.push(BenchResult {
        console: "switch",
        name: "nx_maxwell_dma",
        unit: "MB/s",
        ns: dma_p50,
        ops: dma_ops,
        p50_ns: dma_p50,
        p99_ns: dma_p99,
        checksum: dma_sum,
    });

    results
}

pub fn run_nx_benches() -> Vec<BenchResult> {
    run_all()
}

const NX_E2E_CYCLES_PER_FRAME: u64 = 20_000;
const NX_E2E_TITLE: &str = "DustBenchNX";

const NX_E2E_CODE: [u32; 105] = [
    // Setup (16 words, 0x0800_0080..0x0800_00C0)
    0xD280_0001, //   0: MOVZ X1, #0
    0xF2A3_0001, //   1: MOVK X1, #0x1800, LSL #16  (X1 = HID_SHARED_MEM_ADDR = 0x1800_0000)
    0xD29E_000B, //   2: MOVZ X11, #0xF000
    0xF2A1_DFEB, //   3: MOVK X11, #0x0EFF, LSL #16 (X11 = 0x0EFF_F000 stack scratch RAM)
    0xD28A_CF04, //   4: MOVZ X4, #0x5678
    0xF2A2_4684, //   5: MOVK X4, #0x1234, LSL #16  (X4 = 0x1234_5678)
    0xD280_0005, //   6: MOVZ X5, #0                (iter = 0)
    0xD28F_3627, //   7: MOVZ X7, #0x79B1
    0xF2B3_C6E7, //   8: MOVK X7, #0x9E37, LSL #16  (X7 = 0x9E37_79B1)
    0xD297_DDE8, //   9: MOVZ X8, #0xBEEF
    0xF2B9_5FC8, //  10: MOVK X8, #0xCAFE, LSL #16  (X8 = 0xCAFE_BEEF)
    0xF900_0168, //  11: STR X8, [X11, #0]          (init scratch RAM word)
    0x4E04_0C80, //  12: DUP V0.4S, W4              (V0 = [0x1234_5678; 4])
    0x4E04_0CE1, //  13: DUP V1.4S, W7              (V1 = [0x9E37_79B1; 4])
    0xD280_0009, //  14: MOVZ X9, #0
    0xD280_000A, //  15: MOVZ X10, #0
    // Main loop body (words 16..43; 15 + 7*2852 + 5 = 19,984 cycles)
    0xF940_0422, //  16: LDR X2, [X1, #8]           (read HID nx_buttons)
    0xF940_0823, //  17: LDR X3, [X1, #16]          (read HID left_stick x/y)
    0x9100_04A5, //  18: ADD X5, X5, #1             (iter += 1)
    0xCA02_0084, //  19: EOR X4, X4, X2             (mix buttons)
    0x8B03_0084, //  20: ADD X4, X4, X3             (mix left_stick)
    0x8B05_0084, //  21: ADD X4, X4, X5             (mix iter)
    0xCB07_0088, //  22: SUB X8, X4, X7
    0xAA02_0109, //  23: ORR X9, X8, X2
    0x8A07_012A, //  24: AND X10, X9, X7
    0xF940_0166, //  25: LDR X6, [X11, #0]          (load scratch RAM word)
    0x8B0A_00C6, //  26: ADD X6, X6, X10            (accumulate)
    0xF900_0166, //  27: STR X6, [X11, #0]          (store scratch RAM word)
    0x4E04_0C80, //  28: DUP V0.4S, W4              (broadcast mixed state to V0)
    0x4EA1_8402, //  29: ADD V2.4S, V0.4S, V1.4S    (NEON vector add)
    0xD400_03C1, //  30: SVC #0x1E                  (GetSystemTick -> X0 = cpu.cycles)
    // 7 x BL spin_outer (word 59; 2852 cycles each = 19,964 cycles)
    0x9400_001C, //  31: BL spin_outer
    0x9400_001B, //  32: BL spin_outer
    0x9400_001A, //  33: BL spin_outer
    0x9400_0019, //  34: BL spin_outer
    0x9400_0018, //  35: BL spin_outer
    0x9400_0017, //  36: BL spin_outer
    0x9400_0016, //  37: BL spin_outer
    // 4 ALU ops + B spin_tail (5 cycles; splits JIT block cleanly at frame boundary)
    0x8B08_0084, //  38: ADD X4, X4, X8
    0xCA09_0084, //  39: EOR X4, X4, X9
    0x8B0A_0084, //  40: ADD X4, X4, X10
    0xCB05_0084, //  41: SUB X4, X4, X5
    0x1400_0001, //  42: B spin_tail                (word 43)
    // spin_tail (words 43..59; 16 cycles -> 19,984 + 16 = 20,000 exact per frame)
    0x8B08_0084, //  43: ADD X4, X4, X8
    0xCA09_0084, //  44: EOR X4, X4, X9
    0xCB0A_0108, //  45: SUB X8, X8, X10
    0x9100_1D08, //  46: ADD X8, X8, #7
    0xCA04_0129, //  47: EOR X9, X9, X4
    0x8B08_0129, //  48: ADD X9, X9, X8
    0xAA09_014A, //  49: ORR X10, X10, X9
    0x9100_354A, //  50: ADD X10, X10, #13
    0xD100_0D29, //  51: SUB X9, X9, #3
    0xCA04_014A, //  52: EOR X10, X10, X4
    0x8B0A_0084, //  53: ADD X4, X4, X10
    0xD100_0484, //  54: SUB X4, X4, #1
    0x8B04_0108, //  55: ADD X8, X8, X4
    0xCA0A_0108, //  56: EOR X8, X8, X10
    0x9100_1484, //  57: ADD X4, X4, #5
    0x17FF_FFD6, //  58: B main_loop                (word 16)
    // spin_outer (words 59..72; 1 + 11*259 + 1 = 2,851 cycles; BL = 2,852 cycles)
    0xAA1F_03D6, //  59: ORR X22, X30, XZR          (save LR)
    0x9400_000C, //  60: BL spin_mid
    0x9400_000B, //  61: BL spin_mid
    0x9400_000A, //  62: BL spin_mid
    0x9400_0009, //  63: BL spin_mid
    0x9400_0008, //  64: BL spin_mid
    0x9400_0007, //  65: BL spin_mid
    0x9400_0006, //  66: BL spin_mid
    0x9400_0005, //  67: BL spin_mid
    0x9400_0004, //  68: BL spin_mid
    0x9400_0003, //  69: BL spin_mid
    0x9400_0002, //  70: BL spin_mid
    0xD61F_02C0, //  71: BR X22
    // spin_mid (words 72..90; 1 + 16*16 + 1 = 258 cycles; BL = 259 cycles)
    0xAA1F_03D5, //  72: ORR X21, X30, XZR          (save LR)
    0x9400_0011, //  73: BL spin_leaf
    0x9400_0010, //  74: BL spin_leaf
    0x9400_000F, //  75: BL spin_leaf
    0x9400_000E, //  76: BL spin_leaf
    0x9400_000D, //  77: BL spin_leaf
    0x9400_000C, //  78: BL spin_leaf
    0x9400_000B, //  79: BL spin_leaf
    0x9400_000A, //  80: BL spin_leaf
    0x9400_0009, //  81: BL spin_leaf
    0x9400_0008, //  82: BL spin_leaf
    0x9400_0007, //  83: BL spin_leaf
    0x9400_0006, //  84: BL spin_leaf
    0x9400_0005, //  85: BL spin_leaf
    0x9400_0004, //  86: BL spin_leaf
    0x9400_0003, //  87: BL spin_leaf
    0x9400_0002, //  88: BL spin_leaf
    0xD61F_02A0, //  89: BR X21
    // spin_leaf (words 90..105; 14 ALU + BR X30 = 15 cycles; BL = 16 cycles)
    0x8B08_0084, //  90: ADD X4, X4, X8
    0xCA09_0084, //  91: EOR X4, X4, X9
    0xCB0A_0108, //  92: SUB X8, X8, X10
    0x9100_1D08, //  93: ADD X8, X8, #7
    0xCA04_0129, //  94: EOR X9, X9, X4
    0x8B08_0129, //  95: ADD X9, X9, X8
    0xAA09_014A, //  96: ORR X10, X10, X9
    0x9100_354A, //  97: ADD X10, X10, #13
    0xD100_0D29, //  98: SUB X9, X9, #3
    0xCA04_014A, //  99: EOR X10, X10, X4
    0x8B0A_0084, // 100: ADD X4, X4, X10
    0xD100_0484, // 101: SUB X4, X4, #1
    0x8B04_0108, // 102: ADD X8, X8, X4
    0xCA0A_0108, // 103: EOR X8, X8, X10
    0xD61F_03C0, // 104: BR X30
];

pub fn build_synthetic_nro() -> Vec<u8> {
    let header_size = 0x80usize;
    let text_size = ((NX_E2E_CODE.len() * 4) + 0xFFF) & !0xFFF;
    let text_size = text_size.max(0x1000);
    let nro_size = header_size + text_size;

    let nacp_offset = 0x38usize;
    let nacp_size = 0x300usize;
    let mut rom = vec![0u8; nro_size + nacp_offset + nacp_size];

    rom[0x10..0x14].copy_from_slice(b"NRO0");
    rom[0x18..0x1C].copy_from_slice(&(nro_size as u32).to_le_bytes());
    rom[0x20..0x24].copy_from_slice(&(header_size as u32).to_le_bytes());
    rom[0x24..0x28].copy_from_slice(&(text_size as u32).to_le_bytes());

    for (i, &w) in NX_E2E_CODE.iter().enumerate() {
        let off = header_size + i * 4;
        rom[off..off + 4].copy_from_slice(&w.to_le_bytes());
    }

    let aset = &mut rom[nro_size..];
    aset[0x00..0x04].copy_from_slice(b"ASET");
    aset[0x18..0x20].copy_from_slice(&(nacp_offset as u64).to_le_bytes());
    aset[0x20..0x28].copy_from_slice(&(nacp_size as u64).to_le_bytes());

    let nacp = &mut aset[nacp_offset..];
    nacp[0..NX_E2E_TITLE.len()].copy_from_slice(NX_E2E_TITLE.as_bytes());
    rom
}

fn nx_input_for_frame(frame_idx: usize) -> InputState {
    const BUTTONS: [Buttons; 6] = [
        Buttons::A,
        Buttons::B,
        Buttons::X,
        Buttons::Y,
        Buttons::LEFT,
        Buttons::RIGHT,
    ];
    let f = frame_idx as i32;
    let sx = (((f * 1024) % 32_768) - 16_384) as i16;
    let sy = (((f * 768) % 32_768) - 16_384) as i16;
    InputState {
        buttons: BUTTONS[frame_idx % BUTTONS.len()],
        left_stick: Stick { x: sx, y: sy },
        ..Default::default()
    }
}

fn nx_e2e_checksum(core: &NxCore, fb: &FrameBuffer) -> u64 {
    let mut h = fnv1a_init();
    for &px in &fb.pixels {
        h = fnv1a_u32(h, px);
    }
    for &xv in &core.cpu.x {
        h = fnv1a_u64(h, xv);
    }
    h = fnv1a_u64(h, core.cpu.pc);
    for &vv in &core.cpu.v[0..4] {
        h = fnv1a_u64(h, vv as u64);
        h = fnv1a_u64(h, (vv >> 64) as u64);
    }
    h
}

fn run_nx_core_bench(
    rom: Vec<u8>,
    frames: usize,
    cpu_mode: CpuMode,
    name: &'static str,
) -> Result<(BenchResult, u64), String> {
    let mut core = NxCore::from_bytes(
        rom,
        NxConfig {
            cpu_mode,
            cycles_per_frame: NX_E2E_CYCLES_PER_FRAME,
            ..Default::default()
        },
    )?;
    let mut fb = FrameBuffer::for_console(ConsoleKind::Nx);
    let mut samples = Vec::with_capacity(frames);
    let mut total_ns = 0u64;
    let mut executed_frames = 0u64;

    for f in 0..frames {
        let input = nx_input_for_frame(f);
        core.set_input(&input);
        let t0 = Instant::now();
        let outcome = core
            .run_frame(&mut fb)
            .map_err(|e| format!("NxCore::run_frame failed on frame {f}: {e:?}"))?;
        let dt = t0.elapsed().as_nanos() as u64;
        total_ns += dt;
        samples.push(dt);
        executed_frames += 1;
        if outcome == FrameOutcome::Shutdown {
            break;
        }
    }

    let chk = nx_e2e_checksum(&core, &fb);
    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);
    Ok((
        BenchResult {
            console: "switch",
            name,
            unit: "fps",
            ns: total_ns,
            ops: executed_frames,
            p50_ns,
            p99_ns,
            checksum: chk,
        },
        core.cpu.cycles,
    ))
}

pub fn run_nx_e2e_benches(frames: usize) -> Vec<(&'static str, BenchResult)> {
    let rom = build_synthetic_nro();
    let (interp, interp_cycles) =
        run_nx_core_bench(rom.clone(), frames, CpuMode::Interpreter, "nx_e2e_nro_600f")
            .expect("failed to run Switch E2E interpreter benchmark");
    let (jit, jit_cycles) =
        run_nx_core_bench(rom, frames, CpuMode::Jit, "nx_e2e_nro_600f_jit")
            .expect("failed to run Switch E2E JIT benchmark");
    if jit.checksum != interp.checksum || jit_cycles != interp_cycles {
        eprintln!(
            "WARN: Switch E2E JIT mismatch: interp_chk={} (cycles={}) vs jit_chk={} (cycles={})",
            interp.checksum, interp_cycles, jit.checksum, jit_cycles
        );
    }
    vec![("e2e", interp), ("ref", jit)]
}

pub fn run_nx_rom_bench(path: &Path, frames: usize) -> Result<BenchResult, String> {
    let rom = std::fs::read(path).map_err(|e| format!("failed to read ROM: {e}"))?;
    let (res, _) = run_nx_core_bench(rom, frames, CpuMode::Interpreter, "nx_rom")?;
    Ok(res)
}
