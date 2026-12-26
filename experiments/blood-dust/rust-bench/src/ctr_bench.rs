//! Nintendo 3DS benchmark workloads against the real `dust-3ds` and `pica200-wgpu` crates.

use crate::common::{fnv1a_bytes, fnv1a_init, fnv1a_u16, fnv1a_u32, fnv1a_u64, percentiles_ns, BenchResult};
use dust_3ds::audio::decode_adpcm_block;
use dust_3ds::cpu::interp::run_cycles;
use dust_3ds::cpu::{Arm11Jit, Arm11State, CpuMode, MemoryBus};
use dust_3ds::{CtrConfig, CtrCore};
use emu_api::{Buttons, ConsoleCore, ConsoleKind, FrameBuffer, FrameOutcome, InputState};
use pica200_wgpu::{
    evaluate_tev_soft, generate_tev_fragment_wgsl, process_command_list, ColorFormat,
    DisplayTransferParams, Pica200Renderer, PicaRegs, ShaderUnit,
};
use std::path::Path;
use std::time::Instant;

const ARM11_RAM_SIZE: usize = 65_536;
const ARM11_DATA_ADDR: u32 = 0x0000_1000;
const ARM11_EXCL_ADDR: u32 = 0x0000_2000;
const ARM11_CHUNKS: usize = 10;
const ARM11_CYCLES_PER_CHUNK: u64 = 400_000;
const ARM11_TOTAL_CYCLES: u64 = 4_000_000;

const PICA_CHUNKS: usize = 10;
const PICA_ITERS_PER_CHUNK: usize = 200;
const PICA_TOTAL_ITERS: u64 = 2_000;

const DSP_CHUNKS: usize = 10;
const DSP_BLOCKS_PER_CHUNK: usize = 2_000;
const DSP_TOTAL_BLOCKS: usize = 20_000;
const DT_FRAMES_PER_CHUNK: usize = 20;
const DT_WIDTH: u32 = 400;
const DT_HEIGHT: u32 = 240;
const DT_TOTAL_PIXELS: u64 = 19_200_000;

struct FlatRam {
    ram: Vec<u8>,
}

impl FlatRam {
    fn new() -> Self {
        Self {
            ram: vec![0u8; ARM11_RAM_SIZE],
        }
    }
}

impl MemoryBus for FlatRam {
    #[inline]
    fn read8(&mut self, addr: u32) -> u8 {
        self.ram[(addr & 0xFFFF) as usize]
    }

    #[inline]
    fn read16(&mut self, addr: u32) -> u16 {
        let b0 = self.ram[(addr & 0xFFFF) as usize] as u16;
        let b1 = self.ram[(addr.wrapping_add(1) & 0xFFFF) as usize] as u16;
        b0 | (b1 << 8)
    }

    #[inline]
    fn read32(&mut self, addr: u32) -> u32 {
        let b0 = self.ram[(addr & 0xFFFF) as usize] as u32;
        let b1 = self.ram[(addr.wrapping_add(1) & 0xFFFF) as usize] as u32;
        let b2 = self.ram[(addr.wrapping_add(2) & 0xFFFF) as usize] as u32;
        let b3 = self.ram[(addr.wrapping_add(3) & 0xFFFF) as usize] as u32;
        b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)
    }

    #[inline]
    fn write8(&mut self, addr: u32, val: u8) {
        self.ram[(addr & 0xFFFF) as usize] = val;
    }

    #[inline]
    fn write16(&mut self, addr: u32, val: u16) {
        self.ram[(addr & 0xFFFF) as usize] = val as u8;
        self.ram[(addr.wrapping_add(1) & 0xFFFF) as usize] = (val >> 8) as u8;
    }

    #[inline]
    fn write32(&mut self, addr: u32, val: u32) {
        self.ram[(addr & 0xFFFF) as usize] = val as u8;
        self.ram[(addr.wrapping_add(1) & 0xFFFF) as usize] = (val >> 8) as u8;
        self.ram[(addr.wrapping_add(2) & 0xFFFF) as usize] = (val >> 16) as u8;
        self.ram[(addr.wrapping_add(3) & 0xFFFF) as usize] = (val >> 24) as u8;
    }

    #[inline]
    fn fetch16(&mut self, addr: u32) -> u16 {
        self.read16(addr)
    }

    #[inline]
    fn fetch32(&mut self, addr: u32) -> u32 {
        self.read32(addr)
    }
}

fn arm11_setup_bench() -> (Arm11State, FlatRam) {
    let mut cpu = Arm11State::new();
    let mut bus = FlatRam::new();
    let program: [u32; 16] = [
        0xE080_0001, // ADD r0, r0, r1
        0xE042_2003, // SUB r2, r2, r3
        0xE024_4000, // EOR r4, r4, r0
        0xE184_5002, // ORR r5, r4, r2
        0xE006_0794, // MUL r6, r4, r7
        0xE6BF_8F36, // REV r8, r6
        0xE6EF_9478, // UXTB r9, r8, ROR #8
        0xE59B_A000, // LDR r10, [r11, #0]
        0xE08A_A009, // ADD r10, r10, r9
        0xE58B_A000, // STR r10, [r11, #0]
        0xE19C_1F9F, // LDREX r1, [r12]
        0xE18C_DF95, // STREX r13, r5, [r12]
        0xEE30_2A20, // VADD.F32 s4, s0, s1
        0xEE62_2A01, // VMUL.F32 s5, s4, s2
        0xEE32_0AC0, // VSUB.F32 s0, s5, s0
        0xEAFF_FFEF, // B 0x0000
    ];
    for (i, &insn) in program.iter().enumerate() {
        bus.write32((i * 4) as u32, insn);
    }

    cpu.r[0] = 0x1234_5678;
    cpu.r[1] = 0x0102_0304;
    cpu.r[2] = 0xFEDC_BA98;
    cpu.r[3] = 0x1357_2469;
    cpu.r[4] = 0x2468_ACE1;
    cpu.r[5] = 0x55AA_33CC;
    cpu.r[6] = 0x0000_0001;
    cpu.r[7] = 0x9E37_79B1;
    cpu.r[11] = ARM11_DATA_ADDR;
    cpu.r[12] = ARM11_EXCL_ADDR;
    cpu.r[15] = 0x0000_0000;

    bus.write32(ARM11_DATA_ADDR, 0xCAFE_BABE);
    bus.write32(ARM11_EXCL_ADDR, 0xDEAD_BEEF);

    cpu.vfp_s[0] = 0x3F80_0000; // 1.0f32
    cpu.vfp_s[1] = 0x3F00_0000; // 0.5f32
    cpu.vfp_s[2] = 0x4000_0000; // 2.0f32
    (cpu, bus)
}

fn arm11_checksum(cpu: &Arm11State, bus: &mut FlatRam) -> u64 {
    let mut h = fnv1a_init();
    for &rv in &cpu.r {
        h = fnv1a_u32(h, rv);
    }
    h = fnv1a_u32(h, cpu.cpsr);
    for &sv in &cpu.vfp_s {
        h = fnv1a_u32(h, sv);
    }
    h = fnv1a_u64(h, cpu.cycles);
    h = fnv1a_u32(h, bus.read32(ARM11_DATA_ADDR));
    h = fnv1a_u32(h, bus.read32(ARM11_EXCL_ADDR));
    h
}

fn bench_arm11_interp() -> BenchResult {
    let (mut cpu, mut bus) = arm11_setup_bench();
    let mut samples = Vec::with_capacity(ARM11_CHUNKS);
    let mut total_ns = 0u64;

    for _ in 0..ARM11_CHUNKS {
        let t0 = Instant::now();
        let _ = run_cycles(&mut cpu, &mut bus, ARM11_CYCLES_PER_CHUNK);
        let dt = t0.elapsed().as_nanos() as u64;
        total_ns += dt;
        samples.push(dt);
    }

    let chk = arm11_checksum(&cpu, &mut bus);
    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);
    BenchResult {
        console: "3ds",
        name: "ctr_arm11_interp",
        unit: "MIPS",
        ns: total_ns,
        ops: ARM11_TOTAL_CYCLES,
        p50_ns,
        p99_ns,
        checksum: chk,
    }
}

fn bench_arm11_jit_ref(expected_checksum: u64) -> BenchResult {
    let (mut cpu, mut bus) = arm11_setup_bench();
    let mut jit = Arm11Jit::new().expect("failed to initialize Arm11Jit");
    let mut samples = Vec::with_capacity(ARM11_CHUNKS);
    let mut total_ns = 0u64;

    for _ in 0..ARM11_CHUNKS {
        let t0 = Instant::now();
        let _ = jit.run_cycles(&mut cpu, &mut bus, ARM11_CYCLES_PER_CHUNK);
        let dt = t0.elapsed().as_nanos() as u64;
        total_ns += dt;
        samples.push(dt);
    }

    let chk = arm11_checksum(&cpu, &mut bus);
    assert_eq!(
        chk, expected_checksum,
        "Arm11Jit checksum diverged from interpreter"
    );
    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);
    BenchResult {
        console: "3ds",
        name: "ctr_arm11_jit_ref",
        unit: "MIPS",
        ns: total_ns,
        ops: ARM11_TOTAL_CYCLES,
        p50_ns,
        p99_ns,
        checksum: chk,
    }
}

fn build_pica_cmdlist() -> Vec<u32> {
    vec![
        // c[0] as packed float24 [1.0, 0.5, 2.0, -0.5] (w, z, y, x)
        0x0000_0000, (0xF << 16) | 0x02C0,
        0x00BE_0000, 0x802F_02C1,
        0x0000_4000, 0x3F00_003E,
        // c[1] as f32 [0.25, 0.75, 1.5, 1.0]
        0x8000_0001, (0xF << 16) | 0x02C0,
        0x3F80_0000, 0x803F_02C1,
        0x3FC0_0000, 0x3F40_0000,
        0x3E80_0000, 0x0000_0000,
        // c[2] as f32 [0.5, -0.25, 0.125, 1.0]
        0x8000_0002, (0xF << 16) | 0x02C0,
        0x3F80_0000, 0x803F_02C1,
        0x3E00_0000, 0xBE80_0000,
        0x3F00_0000, 0x0000_0000,
        // Swizzles 0, 1, 2
        0x0000_0000, (0xF << 16) | 0x02D5,
        0x0006_C36F, 0x802F_02D6,
        0x0000_1C9F, 0x0DAC_6C67,
        // Vertex shader program: MOV/ADD/MUL/DP4/MAD/MOV/ADD/END
        0x0000_0000, (0xF << 16) | 0x02CB,
        0x4E00_0000, (0x7 << 20) | (0xF << 16) | 0x02CC,
        0x0222_0800, 0x2022_1081,
        0x0802_2880, 0xE200_8222,
        0x4C61_1002, 0x0080_2180,
        0x8800_0000, 0x0000_0000,
        // TEV buffer color & mask
        0xFF40_80C0, (0xF << 16) | 0x00FD,
        0x0000_2200, (0xF << 16) | 0x00E0,
        // Stage 0 (0x0C0)
        0x00E0_00E0, 0x804F_00C0,
        0x0000_0000, 0x0001_0001,
        0xFFFF_8050, 0x0000_0000,
        // Stage 1 (0x0C8)
        0x00EF_00EF, 0x804F_00C8,
        0x0000_0010, 0x0002_0002,
        0xC020_8340, 0x0000_0001,
        // Stage 2 (0x0D0)
        0x0EF4_0EF4, 0x804F_00D0,
        0x0000_3002, 0x0004_0004,
        0xA0B6_6030, 0x0000_0000,
        // Stage 3 (0x0D8)
        0x00DF_00DF, 0x804F_00D8,
        0x0000_0000, 0x0003_0005,
        0x8040_2010, 0x0000_0002,
        // Stage 4 (0x0F0)
        0x0E5F_0E5F, 0x804F_00F0,
        0x0001_0004, 0x0008_0008,
        0xE07F_3F1F, 0x0000_0000,
        // Stage 5 (0x0F8)
        0x0E0F_0E0F, 0x804F_00F8,
        0x0000_0000, 0x0009_0009,
        0xFFCC_AA88, 0x0000_0000,
        // Alpha test: enabled, GreaterOrEqual (7), ref 0x20
        0x0000_2071, (0xF << 16) | 0x0104,
    ]
}

fn bench_pica_vs_tev_wgsl() -> BenchResult {
    let cmdlist = build_pica_cmdlist();
    let mut regs = PicaRegs::new();
    let mut shader = ShaderUnit::new();
    let mut samples = Vec::with_capacity(PICA_CHUNKS);
    let mut total_ns = 0u64;
    let mut chk = fnv1a_init();

    for chunk in 0..PICA_CHUNKS {
        let t0 = Instant::now();
        let base_iter = chunk * PICA_ITERS_PER_CHUNK;
        for k in 0..PICA_ITERS_PER_CHUNK {
            let iter = (base_iter + k) as u64;
            regs.regs.fill(0);
            shader = ShaderUnit::new();
            process_command_list(&cmdlist, &mut regs, &mut shader, |_| {}, || {});

            let delta = (iter & 7) as f32 * 0.125;
            let mut inputs = [[0.0f32; 4]; 16];
            inputs[0] = [0.25 + delta, -0.5, 0.75, 1.0];
            inputs[1] = [0.5, 0.25, 0.875 - delta * 0.5, 1.0];
            inputs[2] = [0.125, 0.625, 0.0, 1.0];
            inputs[3] = [0.375, 0.125, 0.5, 1.0];

            let vs_out = shader.run_vertex_shader(&inputs);
            for slot in &vs_out[..5] {
                for &f in slot {
                    chk = fnv1a_u32(chk, f.to_bits());
                }
            }

            let primary = [0.5 + delta * 0.25, 0.75, 0.625, 1.0];
            let tex = [
                [0.875, 0.5, 0.75, 0.875],
                [0.625, 0.875, 0.5, 0.75],
                [0.5, 0.625, 0.875, 1.0],
            ];
            match evaluate_tev_soft(&regs, primary, tex) {
                Some(col) => {
                    for &f in &col {
                        chk = fnv1a_u32(chk, f.to_bits());
                    }
                }
                None => {
                    chk = fnv1a_u32(chk, 0xDEAD_BEEF);
                }
            }

            let vs_wgsl = shader.translate_vs_to_wgsl();
            chk = fnv1a_bytes(chk, vs_wgsl.as_bytes());
            let fs_wgsl = generate_tev_fragment_wgsl(&regs);
            chk = fnv1a_bytes(chk, fs_wgsl.as_bytes());
        }
        let dt = t0.elapsed().as_nanos() as u64;
        total_ns += dt;
        samples.push(dt);
    }

    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);
    BenchResult {
        console: "3ds",
        name: "ctr_pica_vs_tev_wgsl",
        unit: "sh/s",
        ns: total_ns,
        ops: PICA_TOTAL_ITERS,
        p50_ns,
        p99_ns,
        checksum: chk,
    }
}

fn adpcm_coefs() -> [i16; 16] {
    [
        674, -204, 1528, -512, 2048, -1024, 2944, -1408, 3584, -1792, 1024, 512, 4096, -2048,
        -512, 256,
    ]
}

fn make_adpcm_block(b: u64) -> [u8; 8] {
    let mut blk = [0u8; 8];
    blk[0] = (((b & 7) << 4) | (b % 12)) as u8;
    for j in 1..8usize {
        blk[j] = ((b.wrapping_mul(73).wrapping_add((j as u64).wrapping_mul(41)).wrapping_add(17)) & 0xFF) as u8;
    }
    blk
}

fn build_transfer_src(width: u32, height: u32) -> Vec<u8> {
    let mut src = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as u64 {
        for x in 0..width as u64 {
            src.push(0xFF);
            src.push(((x + y) & 0xFF) as u8);
            src.push(((y * 3 + x) & 0xFF) as u8);
            src.push(((x * 5 + y * 2) & 0xFF) as u8);
        }
    }
    src
}

fn bench_dsp_adpcm_transfer() -> BenchResult {
    let coefs = adpcm_coefs();
    let mut adpcm_out = Vec::with_capacity(DSP_TOTAL_BLOCKS * 14);
    let mut src = build_transfer_src(DT_WIDTH, DT_HEIGHT);
    let mut dst = vec![0u8; (DT_WIDTH * DT_HEIGHT * 2) as usize];
    let mut yn1 = 0i16;
    let mut yn2 = 0i16;
    let px_count = (DT_WIDTH * DT_HEIGHT) as usize;
    let params = DisplayTransferParams {
        src_width: DT_WIDTH,
        src_height: DT_HEIGHT,
        dst_width: DT_WIDTH,
        dst_height: DT_HEIGHT,
        src_format: ColorFormat::Rgba8,
        dst_format: ColorFormat::Rgb565,
        flip_vertical: true,
        downscale_x: false,
        downscale_y: false,
    };

    let mut samples = Vec::with_capacity(DSP_CHUNKS);
    let mut total_ns = 0u64;

    for chunk in 0..DSP_CHUNKS {
        let t0 = Instant::now();
        let b_base = (chunk * DSP_BLOCKS_PER_CHUNK) as u64;
        for k in 0..DSP_BLOCKS_PER_CHUNK as u64 {
            let blk = make_adpcm_block(b_base + k);
            decode_adpcm_block(&blk, &coefs, &mut yn1, &mut yn2, &mut adpcm_out);
        }
        let f_base = chunk * DT_FRAMES_PER_CHUNK;
        for fk in 0..DT_FRAMES_PER_CHUNK {
            let f = f_base + fk;
            src[((f * 997) % px_count) * 4 + 3] = ((f * 37) & 0xFF) as u8;
            Pica200Renderer::display_transfer(&src, &mut dst, params);
        }
        let dt = t0.elapsed().as_nanos() as u64;
        total_ns += dt;
        samples.push(dt);
    }

    let mut chk = fnv1a_init();
    for &s in &adpcm_out {
        chk = fnv1a_u16(chk, s as u16);
    }
    chk = fnv1a_bytes(chk, &dst);

    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);
    BenchResult {
        console: "3ds",
        name: "ctr_dsp_adpcm_transfer",
        unit: "Mpx/s",
        ns: total_ns,
        ops: DT_TOTAL_PIXELS,
        p50_ns,
        p99_ns,
        checksum: chk,
    }
}

pub fn run_ctr_benches() -> Vec<BenchResult> {
    let arm_interp = bench_arm11_interp();
    let arm_jit_ref = bench_arm11_jit_ref(arm_interp.checksum);
    let pica = bench_pica_vs_tev_wgsl();
    let dsp = bench_dsp_adpcm_transfer();
    vec![arm_interp, arm_jit_ref, pica, dsp]
}

const CTR_E2E_CYCLES_PER_FRAME: u64 = 20_000;
const CTR_E2E_TITLE: &str = "DustBench3DS";

const CTR_E2E_CODE: [u32; 64] = [
    // Setup (32 words, 0x0010_0000..0x0010_0080)
    0xE3A0_4201, //  0: MOV r4, #0x1000_0000      (HID_SHARED_MEM)
    0xE3A0_241F, //  1: MOV r2, #0x1F00_0000      (VRAM_BASE)
    0xE3A0_C201, //  2: MOV r12, #0x1000_0000
    0xE28C_CB10, //  3: ADD r12, r12, #0x4000
    0xE28C_CC02, //  4: ADD r12, r12, #0x0200     (GSP_SHARED_MEM top FB info = 0x1000_4200)
    0xE3A0_0000, //  5: MOV r0, #0
    0xE58C_0000, //  6: STR r0, [r12, #0x00]      (idx = 0)
    0xE58C_0004, //  7: STR r0, [r12, #0x04]      (active_fb = 0)
    0xE58C_2008, //  8: STR r2, [r12, #0x08]      (fb_addr_left = 0x1F00_0000)
    0xE58C_000C, //  9: STR r0, [r12, #0x0C]      (fb_addr_right = 0)
    0xE3A0_1D0F, // 10: MOV r1, #0x3C0            (stride = 960 = 240 * 4)
    0xE58C_1010, // 11: STR r1, [r12, #0x10]      (stride = 960)
    0xE58C_0014, // 12: STR r0, [r12, #0x14]      (format = 0 / RGBA8)
    0xE58C_0018, // 13: STR r0, [r12, #0x18]      (shown_fb = 0)
    0xE3A0_05FE, // 14: MOV r0, #0x3F80_0000      (1.0f32)
    0xEE00_0A10, // 15: VMOV s0, r0
    0xE3A0_043F, // 16: MOV r0, #0x3F00_0000      (0.5f32)
    0xEE00_0A90, // 17: VMOV s1, r0
    0xE3A0_0101, // 18: MOV r0, #0x4000_0000      (2.0f32)
    0xEE01_0A10, // 19: VMOV s2, r0
    0xE3A0_5412, // 20: MOV r5, #0x1200_0000
    0xE385_5834, // 21: ORR r5, r5, #0x0034_0000
    0xE385_5C56, // 22: ORR r5, r5, #0x0000_5600
    0xE385_5078, // 23: ORR r5, r5, #0x0000_0078  (r5 = 0x1234_5678)
    0xE3A0_749E, // 24: MOV r7, #0x9E00_0000
    0xE387_7837, // 25: ORR r7, r7, #0x0037_0000
    0xE387_7C79, // 26: ORR r7, r7, #0x0000_7900
    0xE387_70B1, // 27: ORR r7, r7, #0x0000_00B1  (r7 = 0x9E37_79B1)
    0xE50D_5004, // 28: STR r5, [r13, #-4]        (init stack scratch word)
    0xE3A0_E801, // 29: MOV r14, #0x0001_0000
    0xE24E_E004, // 30: SUB r14, r14, #4          (r14 = 0xFFFC VRAM offset mask)
    0xE3A0_8000, // 31: MOV r8, #0                (iter = 0)
    // Loop (32 words, 0x0010_0080..0x0010_0100)
    0xE594_301C, // 32: LDR r3, [r4, #0x1C]       (read HID pad_bits)
    0xE288_8001, // 33: ADD r8, r8, #1            (iter += 1)
    0xE025_5003, // 34: EOR r5, r5, r3            (mix buttons)
    0xE085_5008, // 35: ADD r5, r5, r8            (mix iter)
    0xE005_0795, // 36: MUL r5, r5, r7            (mix *= 0x9E37_79B1)
    0xE51D_9004, // 37: LDR r9, [r13, #-4]        (load stack scratch)
    0xE089_9005, // 38: ADD r9, r9, r5            (accumulate)
    0xE50D_9004, // 39: STR r9, [r13, #-4]        (store stack scratch)
    0xEE30_2A20, // 40: VADD.F32 s4, s0, s1       (s4 = s0 + s1)
    0xEE62_2A01, // 41: VMUL.F32 s5, s4, s2       (s5 = s4 * s2)
    0xEE32_0AC0, // 42: VSUB.F32 s0, s5, s0       (s0 = s5 - s0)
    0xEE12_0A90, // 43: VMOV r0, s5               (move s5 bits to r0)
    0xE025_6000, // 44: EOR r6, r5, r0            (mix ALU + VFP into pixel)
    0xE386_60FF, // 45: ORR r6, r6, #0xFF         (alpha = 0xFF)
    0xE00A_A00E, // 46: AND r10, r10, r14         (wrap offset into 0..0xFFFC)
    0xE082_B00A, // 47: ADD r11, r2, r10          (r11 = VRAM_BASE + r10)
    0xE58B_6000, // 48: STR r6, [r11, #0]         (pixel 0)
    0xE086_6009, // 49: ADD r6, r6, r9
    0xE386_60FF, // 50: ORR r6, r6, #0xFF
    0xE58B_6004, // 51: STR r6, [r11, #4]         (pixel 1)
    0xE026_6003, // 52: EOR r6, r6, r3
    0xE386_60FF, // 53: ORR r6, r6, #0xFF
    0xE58B_6008, // 54: STR r6, [r11, #8]         (pixel 2)
    0xE086_6008, // 55: ADD r6, r6, r8
    0xE386_60FF, // 56: ORR r6, r6, #0xFF
    0xE58B_600C, // 57: STR r6, [r11, #12]        (pixel 3)
    0xE28A_A010, // 58: ADD r10, r10, #16         (advance 4 pixels)
    0xE045_5009, // 59: SUB r5, r5, r9
    0xE3A0_0000, // 60: MOV r0, #0                (SleepThread ns lo = 0)
    0xE3A0_1000, // 61: MOV r1, #0                (SleepThread ns hi = 0)
    0xEF00_000A, // 62: SVC #0x0A                 (SleepThread(0) yield)
    0xEAFF_FFDF, // 63: B 0x0010_0080             (branch back to word 32)
];

pub fn build_synthetic_3dsx() -> Vec<u8> {
    let code_bytes: Vec<u8> = CTR_E2E_CODE.iter().flat_map(|w| w.to_le_bytes()).collect();
    let header_size = 0x2Cu16;
    let reloc_hdr_size = 0x08u16;
    let smdh_offset = header_size as usize + 3 * reloc_hdr_size as usize + code_bytes.len();
    let smdh_size = 0x36C0usize;
    let mut out = vec![0u8; smdh_offset + smdh_size];
    out[0..4].copy_from_slice(b"3DSX");
    out[4..6].copy_from_slice(&header_size.to_le_bytes());
    out[6..8].copy_from_slice(&reloc_hdr_size.to_le_bytes());
    out[0x10..0x14].copy_from_slice(&(code_bytes.len() as u32).to_le_bytes());
    out[0x20..0x24].copy_from_slice(&(smdh_offset as u32).to_le_bytes());
    out[0x24..0x28].copy_from_slice(&(smdh_size as u32).to_le_bytes());

    let seg_start = header_size as usize + 3 * reloc_hdr_size as usize;
    out[seg_start..seg_start + code_bytes.len()].copy_from_slice(&code_bytes);

    let smdh = &mut out[smdh_offset..];
    smdh[0..4].copy_from_slice(b"SMDH");
    for (i, u) in CTR_E2E_TITLE.encode_utf16().enumerate() {
        smdh[0x208 + i * 2..0x208 + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
    }
    out
}

fn ctr_input_for_frame(frame_idx: usize) -> InputState {
    const SCHEDULE: [Buttons; 6] = [
        Buttons::A,
        Buttons::B,
        Buttons::LEFT,
        Buttons::RIGHT,
        Buttons::UP,
        Buttons::DOWN,
    ];
    InputState {
        buttons: SCHEDULE[frame_idx % SCHEDULE.len()],
        ..Default::default()
    }
}

fn ctr_e2e_checksum(core: &CtrCore, fb: &FrameBuffer) -> u64 {
    let mut h = fnv1a_init();
    for &px in &fb.pixels {
        h = fnv1a_u32(h, px);
    }
    for &rv in &core.cpu.r {
        h = fnv1a_u32(h, rv);
    }
    h = fnv1a_u32(h, core.cpu.cpsr);
    h
}

fn run_ctr_core_bench(
    rom: Vec<u8>,
    frames: usize,
    cpu_mode: CpuMode,
    name: &'static str,
) -> Result<(BenchResult, u64), String> {
    let mut core = CtrCore::from_bytes(
        rom,
        CtrConfig {
            cpu_mode,
            cycles_per_frame: CTR_E2E_CYCLES_PER_FRAME,
            ..Default::default()
        },
    )?;
    let mut fb = FrameBuffer::for_console(ConsoleKind::Ctr);
    let mut samples = Vec::with_capacity(frames);
    let mut total_ns = 0u64;
    let mut executed_frames = 0u64;

    for f in 0..frames {
        let input = ctr_input_for_frame(f);
        core.set_input(&input);
        let t0 = Instant::now();
        let outcome = core
            .run_frame(&mut fb)
            .map_err(|e| format!("CtrCore::run_frame failed on frame {f}: {e:?}"))?;
        let dt = t0.elapsed().as_nanos() as u64;
        total_ns += dt;
        samples.push(dt);
        executed_frames += 1;
        if outcome == FrameOutcome::Shutdown {
            break;
        }
    }

    let chk = ctr_e2e_checksum(&core, &fb);
    let (p50_ns, p99_ns) = percentiles_ns(&mut samples);
    Ok((
        BenchResult {
            console: "3ds",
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

pub fn run_ctr_e2e_benches(frames: usize) -> Vec<(&'static str, BenchResult)> {
    let rom = build_synthetic_3dsx();
    let (interp, interp_cycles) =
        run_ctr_core_bench(rom.clone(), frames, CpuMode::Interpreter, "ctr_e2e_3dsx_600f")
            .expect("failed to run 3DS E2E interpreter benchmark");
    let (jit, jit_cycles) =
        run_ctr_core_bench(rom, frames, CpuMode::Jit, "ctr_e2e_3dsx_600f_jit")
            .expect("failed to run 3DS E2E JIT benchmark");
    if jit.checksum != interp.checksum || jit_cycles != interp_cycles {
        eprintln!(
            "WARN: 3DS E2E JIT mismatch: interp_chk={} (cycles={}) vs jit_chk={} (cycles={})",
            interp.checksum, interp_cycles, jit.checksum, jit_cycles
        );
    }
    vec![("e2e", interp), ("ref", jit)]
}

pub fn run_ctr_rom_bench(path: &Path, frames: usize) -> Result<BenchResult, String> {
    let rom = std::fs::read(path).map_err(|e| format!("failed to read ROM: {e}"))?;
    let (res, _) = run_ctr_core_bench(rom, frames, CpuMode::Interpreter, "ctr_rom")?;
    Ok(res)
}
