//! Guest-reachable invalid/unpredictable paths must not abort the host.

use dust_core::{
    audio,
    cpu::{interpreter::Interpreter, Engine},
    diag::DiagId,
    ds_slot,
    emu::{Builder, Emu},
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
    fn swap_buffers(
        &mut self,
        _vert_ram: &[ScreenVertex],
        _poly_ram: &[Polygon],
        _state: &RenderingState,
    ) {
    }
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

    let arm9_words: Vec<u32> = if arm9_code.is_empty() {
        vec![0xEAFF_FFFE]
    } else {
        arm9_code.to_vec()
    };
    for (i, &w) in arm9_words.iter().enumerate() {
        let off = 0x8000 + i * 4;
        rom[off..off + 4].copy_from_slice(&w.to_le_bytes());
    }
    let arm7_words: Vec<u32> = if arm7_code.is_empty() {
        vec![0xEAFF_FFFE]
    } else {
        arm7_code.to_vec()
    };
    for (i, &w) in arm7_words.iter().enumerate() {
        let off = 0x10000 + i * 4;
        rom[off..off + 4].copy_from_slice(&w.to_le_bytes());
    }

    let mut boxed = BoxedByteSlice::new_zeroed(128 * 1024);
    boxed.copy_from_slice(&rom);
    Box::new(boxed)
}

fn build_emu<E: Engine>(engine: E, arm9_code: &[u32], arm7_code: &[u32]) -> Emu<E> {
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

fn run_one_frame(arm9_code: &[u32], arm7_code: &[u32]) -> Emu<Interpreter> {
    let mut emu = build_emu(Interpreter, arm9_code, arm7_code);
    emu.run();
    emu
}

#[test]
fn arm9_invalid_vram_mapping_and_pld_do_not_panic() {
    let code = [
        0xE3A0_0085, // mov r0, #0x85 (VRAMCNT: enabled, mst=5)
        0xE3A0_1404, // mov r1, #0x0400_0000 (encoded as imm rotate)
        0xE5C1_0042, // strb r0, [r1, #0x42] (VRAMCNT_C invalid mst)
        0xF5D0_F000, // pld [r0]
        0xEAFF_FFFE, // b .
    ];
    let emu = run_one_frame(&code, &[]);
    assert_eq!(emu.diag.total(DiagId::CpuHint), 1);
    assert!(emu.diag.total(DiagId::CpuUnpredictable) <= 1);
    assert_eq!(emu.arm9.regs().gprs[0], 0x85);
}

#[test]
fn arm9_msr_t_bit_is_logged_and_ignored() {
    let code = [
        0xE321_F033, // msr CPSR_c, #0x33 (SVC + T bit)
        0xEAFF_FFFE, // b .
    ];
    let emu = run_one_frame(&code, &[]);
    assert_eq!(emu.diag.total(DiagId::CpuUnpredictable), 1);
    assert_eq!(emu.arm9.cpsr().raw() & 0x20, 0, "T bit must stay clear");
}

#[test]
fn arm9_invalid_hle_swi_does_not_panic() {
    let code = [
        0xEF00_0000 | (0xFF << 16), // swi 0xFF
        0xEAFF_FFFE,                // b .
    ];
    let emu = run_one_frame(&code, &[]);
    assert_eq!(emu.diag.total(DiagId::HleBiosInvalidSwi), 1);
}

#[test]
fn arm7_halcnt_gba_and_sleep_do_not_panic() {
    let code = [
        0xE3A0_0040, // mov r0, #0x40 (GBA mode)
        0xE3A0_1404, // mov r1, #0x0400_0000
        0xE5C1_0301, // strb r0, [r1, #0x301] (HALTCNT)
        0xE3A0_00C0, // mov r0, #0xC0 (sleep mode)
        0xE5C1_0301, // strb r0, [r1, #0x301]
        0xEAFF_FFFE, // b .
    ];
    let emu = run_one_frame(&[], &code);
    assert_eq!(emu.diag.total(DiagId::HaltGbaMode), 1);
    assert_eq!(emu.diag.total(DiagId::HaltSleepMode), 1);
}

#[cfg(feature = "jit")]
#[test]
fn jit_guest_invalid_paths_do_not_panic() {
    let code = [
        0xE321_F033, // msr CPSR_c, #0x33 (SVC + T bit)
        0xEAFF_FFFE, // b .
    ];
    let mut emu = build_emu(dust_core::cpu::jit::Jit, &code, &[]);
    emu.run();
}
