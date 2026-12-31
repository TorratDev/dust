//! Headless ROM boot/2D-render validator using the real soft-2D scanner.
//!
//! Usage: cargo run --release -p dust-soft-2d --example headless_validate -- <rom.nds> [frames] [interp|jit]

use dust_core::{
    audio,
    cpu::{self, interpreter::Interpreter},
    ds_slot,
    emu::{Builder, Emu, RunOutput},
    flash::Flash,
    gpu::{
        engine_3d::{Polygon, RenderingState, ScreenVertex, SoftRendererRx},
        Framebuffer, Scanline,
    },
    rtc,
    spi::firmware,
    utils::{BoxedByteSlice, Bytes},
    Model, SaveContents,
};
use std::fs;

struct DummySoft3dRx {
    scanline: Scanline<u32>,
}

impl DummySoft3dRx {
    fn new() -> Self {
        Self {
            scanline: Scanline([0; 256]),
        }
    }
}

impl SoftRendererRx for DummySoft3dRx {
    fn start_frame(&mut self) {}
    fn read_scanline(&mut self) -> &Scanline<u32> {
        &self.scanline
    }
    fn skip_scanline(&mut self) {}
}

struct Dummy3dRendererTx;

impl dust_core::gpu::engine_3d::RendererTx for Dummy3dRendererTx {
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

fn build_emu<E: cpu::Engine>(engine: E, rom_bytes: Vec<u8>) -> Emu<E> {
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
    let mut rom = BoxedByteSlice::new_zeroed(rom_bytes.len());
    rom.copy_from_slice(&rom_bytes);
    let spi = ds_slot::spi::Empty::new(
        #[cfg(feature = "log")]
        logger.clone(),
    )
    .into();
    let renderer_2d = dust_soft_2d::sync::Renderer::new(Box::new(DummySoft3dRx::new()));
    let mut builder = Builder::new(
        firmware,
        Some(Box::new(rom)),
        spi,
        Box::new(audio::DummyBackend),
        None,
        Box::new(rtc::DummyBackend),
        Box::new(renderer_2d),
        Box::new(Dummy3dRendererTx),
        None,
        #[cfg(feature = "log")]
        logger,
    );
    builder.model = model;
    builder.direct_boot = true;
    builder.build(engine).ok().unwrap()
}

fn fb_hash(fb: &Framebuffer) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for screen in fb {
        for &px in screen {
            hash ^= u64::from(px);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

fn run<E: cpu::Engine>(engine: E, rom: Vec<u8>, frames: u64, label: &str) {
    let mut emu = build_emu(engine, rom);
    for _ in 0..frames {
        match emu.run() {
            RunOutput::FrameFinished => {}
            RunOutput::Shutdown => {
                println!("{label}: shutdown");
                break;
            }
        }
    }
    let fb = emu.gpu.renderer_2d().framebuffer();
    let a9 = emu.arm9.regs();
    let a7 = emu.arm7.regs();
    println!(
        "{label}: frames={frames} fb_hash={:016x} arm9_pc={:#010x} arm7_pc={:#010x} arm9_r0={:#010x} arm7_r0={:#010x}",
        fb_hash(fb),
        a9.gprs[15],
        a7.gprs[15],
        a9.gprs[0],
        a7.gprs[0]
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let rom_path = args
        .next()
        .expect("usage: headless_validate <rom.nds> [frames] [interp|jit]");
    let frames: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(60);
    let engine = args.next().unwrap_or_else(|| "interp".into());
    let rom = fs::read(&rom_path).expect("failed to read ROM");
    match engine.as_str() {
        "interp" => run(Interpreter, rom, frames, "interp"),
        #[cfg(feature = "jit")]
        "jit" => run(dust_core::cpu::jit::Jit, rom, frames, "jit"),
        other => panic!("unknown/unsupported engine {other}"),
    }
}
