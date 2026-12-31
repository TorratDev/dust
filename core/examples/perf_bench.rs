//! Synthetic CPU/memory benchmark for dust-core.
//!
//! Usage: cargo run --release -p dust-core --features jit --example perf_bench -- [interp|jit] [frames] [workload]

use dust_core::{
    audio,
    cpu::{self, interpreter::Interpreter},
    ds_slot,
    emu::{Builder, Emu, RunOutput},
    flash::Flash,
    gpu::{
        engine_2d::{Engine2d, EngineA, EngineB, Renderer as Renderer2d},
        engine_3d::{Polygon, RendererTx as Renderer3dTx, RenderingState, ScreenVertex},
        vram::Vram,
        Framebuffer,
    },
    rtc,
    spi::firmware,
    utils::{zeroed_box, BoxedByteSlice, Bytes},
    Model, SaveContents,
};
use std::time::Instant;

struct Dummy2dRenderer(Box<Framebuffer>);

impl Dummy2dRenderer {
    fn new() -> Self {
        Self(zeroed_box())
    }
}

impl Renderer2d for Dummy2dRenderer {
    fn uses_bg_obj_vram_tracking(&self) -> bool {
        false
    }
    fn uses_lcdc_vram_tracking(&self) -> bool {
        false
    }
    fn framebuffer(&self) -> &Framebuffer {
        &self.0
    }
    fn start_prerendering_objs(
        &mut self,
        _engines: (&mut Engine2d<EngineA>, &mut Engine2d<EngineB>),
        _vram: &mut Vram,
    ) {
    }
    fn start_scanline(
        &mut self,
        _line: u8,
        _vcount: u8,
        _engines: (&mut Engine2d<EngineA>, &mut Engine2d<EngineB>),
        _vram: &mut Vram,
    ) {
    }
    fn finish_scanline(
        &mut self,
        _line: u8,
        _vcount: u8,
        _engines: (&mut Engine2d<EngineA>, &mut Engine2d<EngineB>),
        _vram: &mut Vram,
    ) {
    }
}

struct Dummy3dRendererTx;

impl Renderer3dTx for Dummy3dRendererTx {
    fn set_capture_enabled(&mut self, _capture_enabled: bool) {}
    fn swap_buffers(&mut self, _vert_ram: &[ScreenVertex], _poly_ram: &[Polygon], _state: &RenderingState) {}
    fn repeat_last_frame(&mut self, _state: &RenderingState) {}
    fn start_rendering(
        &mut self,
        _texture: &Bytes<0x8_0000>,
        _tex_pal: &Bytes<0x1_8000>,
        _state: &RenderingState,
    ) {
    }
    fn skip_rendering(&mut self) {}
}

fn make_minimal_rom(arm9_code: &[u32], arm7_code: &[u32]) -> Box<dyn ds_slot::rom::Contents> {
    let mut rom = vec![0u8; 128 * 1024];
    let arm9_off = 0x8000u32;
    let arm9_addr = 0x0200_0000u32;
    let arm9_size = (arm9_code.len() * 4).max(4) as u32;
    let arm7_off = 0x10000u32;
    let arm7_addr = 0x0230_0000u32;
    let arm7_size = (arm7_code.len() * 4).max(4) as u32;

    rom[0x20..0x24].copy_from_slice(&arm9_off.to_le_bytes());
    rom[0x24..0x28].copy_from_slice(&arm9_addr.to_le_bytes());
    rom[0x28..0x2C].copy_from_slice(&arm9_addr.to_le_bytes());
    rom[0x2C..0x30].copy_from_slice(&arm9_size.to_le_bytes());
    rom[0x30..0x34].copy_from_slice(&arm7_off.to_le_bytes());
    rom[0x34..0x38].copy_from_slice(&arm7_addr.to_le_bytes());
    rom[0x38..0x3C].copy_from_slice(&arm7_addr.to_le_bytes());
    rom[0x3C..0x40].copy_from_slice(&arm7_size.to_le_bytes());

    for (i, &w) in arm9_code.iter().enumerate() {
        let off = 0x8000 + i * 4;
        rom[off..off + 4].copy_from_slice(&w.to_le_bytes());
    }
    for (i, &w) in arm7_code.iter().enumerate() {
        let off = 0x10000 + i * 4;
        rom[off..off + 4].copy_from_slice(&w.to_le_bytes());
    }
    let mut boxed = BoxedByteSlice::new_zeroed(128 * 1024);
    boxed.copy_from_slice(&rom);
    Box::new(boxed)
}

fn build_emu<E: cpu::Engine>(
    engine: E,
    arm9_code: &[u32],
    arm7_code: &[u32],
) -> Emu<E> {
    let model = Model::Ds;
    #[cfg(feature = "log")]
    let logger = dust_core::emu::discard_logger();
    let firmware = Flash::new(
        SaveContents::Existing(firmware::default(model)),
        firmware::id_for_model(model),
        #[cfg(feature = "log")]
        logger.clone(),
    )
    .ok()
    .unwrap();
    let rom = make_minimal_rom(arm9_code, arm7_code);
    let spi = ds_slot::spi::Empty::new(
        #[cfg(feature = "log")]
        logger.clone(),
    )
    .into();
    let mut builder = Builder::new(
        firmware,
        Some(rom),
        spi,
        Box::new(audio::DummyBackend),
        None,
        Box::new(rtc::DummyBackend),
        Box::new(Dummy2dRenderer::new()),
        Box::new(Dummy3dRendererTx),
        None,
        #[cfg(feature = "log")]
        logger,
    );
    builder.model = model;
    builder.direct_boot = true;
    builder.build(engine).ok().unwrap()
}

fn arm_alu() -> Vec<u32> {
    vec![
        0xE3A0_1000, // mov r1, #0
        0xE3A0_2001, // mov r2, #1
        0xE3A0_C000, // mov r12, #0
        0xE081_1002, // loop (0x0C): add r1, r1, r2
        0xE021_3312, // eor r3, r1, r2, lsl #6
        0xE282_2001, // add r2, r2, #1
        0xE28C_C001, // add r12, r12, #1
        0xEAFF_FFFA, // b loop (0x0C)
    ]
}

fn arm_mem() -> Vec<u32> {
    vec![
        0xE3A0_4402, // mov r4, #0x02000000
        0xE284_4B0E, // add r4, r4, #0x3800
        0xE3A0_5000, // mov r5, #0
        0xE3A0_C000, // mov r12, #0
        0xE594_1000, // loop (0x10): ldr r1, [r4]
        0xE081_1005, // add r1, r1, r5
        0xE584_1000, // str r1, [r4]
        0xE5D4_2004, // ldrb r2, [r4, #4]
        0xE282_2001, // add r2, r2, #1
        0xE5C4_2004, // strb r2, [r4, #4]
        0xE1D4_30B8, // ldrh r3, [r4, #8]
        0xE283_3001, // add r3, r3, #1
        0xE1C4_30B8, // strh r3, [r4, #8]
        0xE285_5001, // add r5, r5, #1
        0xE28C_C001, // add r12, r12, #1
        0xEAFF_FFF3, // b loop (0x10)
    ]
}

fn thumb_loop() -> Vec<u32> {
    vec![
        0xE28F_0009, // add r0, pc, #9 -> 0x11 (Thumb at 0x10)
        0xE12F_FF10, // bx r0
        0xE1A0_0000, // nop
        0xE1A0_0000, // nop
        0x3201_189B, // adds r3, r3, r2; adds r2, r2, #1
        0xE7FB_3401, // adds r4, r4, #1; b 0x10
    ]
}

fn arm7_spin() -> Vec<u32> {
    vec![0xEAFF_FFFE]
}

fn main() {
    let mut args = std::env::args().skip(1);
    let engine_name = args.next().unwrap_or_else(|| "interp".into());
    let frames: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(60);
    let workload = args.next().unwrap_or_else(|| "alu".into());

    let (arm9, arm7) = match workload.as_str() {
        "alu" => (arm_alu(), arm7_spin()),
        "mem" => (arm_mem(), arm7_spin()),
        "thumb" => (thumb_loop(), arm7_spin()),
        "dual" => (arm_mem(), arm_alu()),
        "idle" => (vec![0xEAFF_FFFE], arm7_spin()),
        other => panic!("unknown workload {other}"),
    };

    let t0 = Instant::now();
    match engine_name.as_str() {
        "interp" => {
            let emu = run_bench(Interpreter, &arm9, &arm7, frames);
            report(&engine_name, &workload, frames, t0, &emu);
        }
        #[cfg(feature = "jit")]
        "jit" => {
            let emu = run_bench(dust_core::cpu::jit::Jit, &arm9, &arm7, frames);
            report(&engine_name, &workload, frames, t0, &emu);
        }
        other => panic!("unknown/unsupported engine {other}"),
    }
}

fn report<E: cpu::Engine>(
    engine_name: &str,
    workload: &str,
    frames: u64,
    t0: Instant,
    emu: &Emu<E>,
) {
    let elapsed = t0.elapsed();
    let regs = emu.arm9.regs();
    let iterations = if workload == "thumb" {
        regs.gprs[4]
    } else {
        regs.gprs[12]
    } as u64;
    let fps = frames as f64 / elapsed.as_secs_f64();
    let mips = iterations as f64 / elapsed.as_secs_f64() / 1e6;
    eprintln!(
        "engine={engine_name} workload={workload} frames={frames} elapsed={:.3}s fps={fps:.1} ms/frame={:.3} iters={iterations} Miter/s={mips:.3}",
        elapsed.as_secs_f64(),
        elapsed.as_secs_f64() * 1000.0 / frames as f64,
    );
}

fn run_bench<E: cpu::Engine>(
    engine: E,
    arm9: &[u32],
    arm7: &[u32],
    frames: u64,
) -> Emu<E> {
    let mut emu = build_emu(engine, arm9, arm7);
    for _ in 0..frames {
        match emu.run() {
            RunOutput::FrameFinished => {}
            RunOutput::Shutdown => panic!("unexpected shutdown"),
            #[cfg(feature = "debugger-hooks")]
            _ => panic!("unexpected output"),
        }
    }
    emu
}
